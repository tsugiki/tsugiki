// The Unsent text, edit revision, debounced save and send status of one composer (#394, #404). SQLite owns
// the text; this keeps the live edit, the send in flight and a refusal for the session.
import { untrack } from "svelte";
import { SvelteMap } from "svelte/reactivity";
import { pointsBackIn } from "./answer";
import { saveUnsentText, type SavedUnsent, type UnsentKey, type UnsentRevision } from "./item-write";

/** A composer's status: its last write state, or ready to write. */
export type Status =
  | { kind: "ready" | "sending" | "checking" }
  | { kind: "refused"; message: string; resetsAt: string | null }
  | { kind: "uncertain"; message: string };

type SendState =
  | { kind: "sending"; body: string; revision: number }
  | { kind: "checking"; body: string; revision: number }
  | { kind: "accepted"; revision: number }
  | { kind: "refused"; message: string; resetsAt: string | null; revision: number }
  | { kind: "uncertain"; message: string; body: string; revision: number };

/** A command's answer, as the draft settles a send. */
type Answer<Data> =
  | { status: "ok"; data: Data }
  | { status: "error"; error: { kind?: string; message: string; resets_at?: number | null } };

const DEBOUNCE_MS = 500;

// Tracks live send requests in flight and session-only refusal messages across composer mounts.
const activeSends = new SvelteMap<string, SendState>();

/** One composer's Unsent text and its send state, keyed by `id` in the module's live sends and by `key` in
 * the Store. */
export class UnsentDraft {
  readonly id: string;
  readonly key: UnsentKey;
  body = $state("");
  revision = $state(0);
  /** The saved state the view last handed over. */
  saved = $state<SavedUnsent | null | undefined>();
  readonly #onsaved: ((saved: SavedUnsent) => void) | undefined;
  #dirty = false;
  #timer: ReturnType<typeof setTimeout> | undefined;
  #inFlight: Promise<void> = Promise.resolve();
  /** Whether a save is in flight, so the next flush queues behind it instead of issuing at once. */
  #saving = false;
  #destroyed = false;
  /** The last revision the Store acknowledged for this place. Each save is based on it, and the Store
   * applies a save while its stored revision still equals it (#1400). */
  #basedOn = 0;
  /** Bumped on each adoption from elsewhere (a follow, an accepted settlement, a refused save's kept
   * state). A save queued before the adoption drops with the old generation and issues at no base. */
  #generation = 0;
  /** The state the Store moved this place to while a send held the lock, with the revision that send
   * submitted. The send settles onto it explicitly when it typed-refuses (#1400, #1401). The record
   * dies with that send: an accepted settlement, a newer read's adoption, or a superseding send
   * clears it, and an uncertain outcome clears it without settling. */
  #movedUnder: { at: number; state: SavedUnsent } | undefined;

  constructor(
    id: string,
    key: UnsentKey,
    unsent: SavedUnsent | null | undefined,
    onsaved?: (saved: SavedUnsent) => void,
    seed?: string,
  ) {
    this.id = id;
    this.key = key;
    this.#onsaved = onsaved;
    const initialUnsent = untrack(() => unsent);
    this.saved = initialUnsent;
    this.revision = Math.max(initialUnsent?.revision ?? 0, activeSends.get(id)?.revision ?? 0);
    // Seeded from the saved state opened with, or from a live send already holding a newer revision
    // (its flush saved there before sending): the last revision the Store acknowledged (#1400).
    this.#basedOn = this.revision;
    // A seeded edit starts at revision 1, so saving it untouched sends a positive revision (#1327,
    // #1346). An empty seed is still a seed: an edit of an empty description takes it too.
    if (this.revision === 0 && seed !== undefined) this.revision = 1;
    const initialLive = this.live;
    this.body =
      initialLive &&
      (initialLive.kind === "sending" || initialLive.kind === "checking" || initialLive.kind === "uncertain")
        ? initialLive.body
        : initialLive?.kind === "accepted"
          ? ""
          : initialUnsent && initialUnsent.state.kind !== "empty"
            ? initialUnsent.state.body
            : (seed ?? "");
  }

  /** The live send state at this revision or a newer one, if the window holds one. */
  get live(): SendState | undefined {
    const entry = activeSends.get(this.id);
    return entry !== undefined && entry.revision >= this.revision ? entry : undefined;
  }

  /** The composer's status: its last write state, or ready to write. */
  get status(): Status {
    const entry = this.live;
    if (entry !== undefined && entry.kind !== "accepted") {
      if (entry.kind === "sending" || entry.kind === "checking") return { kind: entry.kind };
      if (entry.kind === "uncertain") return { kind: "uncertain", message: entry.message };
      return { kind: "refused", message: entry.message, resetsAt: entry.resetsAt };
    }
    if (this.saved != null && this.saved.revision === this.revision) {
      if (this.saved.state.kind === "checking") return { kind: "checking" };
      if (
        (this.saved.state.kind === "draft" || this.saved.state.kind === "stranded") &&
        this.saved.state.not_sent
      ) {
        return { kind: "refused", message: "Not sent", resetsAt: null };
      }
    }
    return { kind: "ready" };
  }

  /** The accepted entry the view hasn't settled yet, for the component's effect to clear. */
  get accepted(): SendState | undefined {
    const entry = activeSends.get(this.id);
    return entry?.kind === "accepted" ? entry : undefined;
  }

  /** Clears the composer once a send answered while it was mounted or gone. */
  settleAccepted(entry: SendState): void {
    if (entry.revision >= this.revision) {
      this.#clearTimer();
      this.#dirty = false;
      this.#movedUnder = undefined;
      this.#generation += 1;
      this.body = "";
      this.revision = entry.revision;
      this.#basedOn = entry.revision;
      this.#notify({ revision: entry.revision, state: { kind: "empty" } });
    }
    activeSends.delete(this.id);
  }

  /** Takes the state the Store holds at this place — a confirmed move's landing, or the kept state
   * a refused save's answer carried (#1400, #1401) — whatever this draft holds. `follow` cannot do
   * it: a during-flight edit can sit at or above the landing, where `follow` leaves both the edit
   * and its pending save standing. The pending save drops with the generation, and the local
   * revision and base settle on the state's revision, so the next edit saves from the revision the
   * Store holds. A live send keeps its lock and its text: the move is recorded against the
   * revision it submitted, and the send settles onto the state explicitly when it refuses — never
   * a silent rebase under it. A refused send's entry clears with the adoption, as `edited` clears
   * it. A destroyed draft has nothing left to adopt into. */
  adoptLanded(state: { revision: number; state: SavedUnsent["state"] }): void {
    if (this.#destroyed) return;
    const entry = activeSends.get(this.id);
    if (entry !== undefined && entry.kind !== "accepted" && entry.kind !== "refused") {
      this.#movedUnder = { at: entry.revision, state: { revision: state.revision, state: state.state } };
      this.#generation += 1;
      return;
    }
    if (entry?.kind === "refused") activeSends.delete(this.id);
    this.#generation += 1;
    this.#clearTimer();
    this.#dirty = false;
    this.#movedUnder = undefined;
    this.#basedOn = state.revision;
    this.revision = state.revision;
    this.body = state.state.kind === "empty" ? "" : state.state.body;
    this.#notify({ revision: state.revision, state: state.state });
  }

  /** Takes the saved state the view now holds. A newer revision replaces newer edits; delayed reads of
   * older revisions change nothing. */
  follow(incoming: SavedUnsent | null | undefined): void {
    // Held stranded text keeps its saved state against a delayed read at an older-or-equal revision —
    // or of nothing at all: a demotion to a draft would let the next edit re-enable Send at the old
    // anchor, and a rollback would show the text from before the last edit (#1332). Only a new
    // thread's stranded saved state is held back; every other composer's follow keeps its behaviour.
    const demotesStranded = untrack(
      () =>
        this.key.kind === "new_thread" &&
        this.saved?.state.kind === "stranded" &&
        (incoming == null || incoming.revision <= this.revision),
    );
    if (!demotesStranded) this.saved = incoming;
    if (incoming == null) return;
    untrack(() => {
      if (incoming.revision <= this.revision) return;
      this.#clearTimer();
      this.#dirty = false;
      this.#generation += 1;
      // A newer read adopts over the recorded move: the landing it carried is superseded, and a
      // later refusal of the send must not settle backwards onto it (#1401).
      this.#movedUnder = undefined;
      this.revision = incoming.revision;
      this.#basedOn = incoming.revision;
      this.body = incoming.state.kind === "empty" ? "" : incoming.state.body;
      const entry = activeSends.get(this.id);
      if (entry !== undefined && entry.revision < incoming.revision) activeSends.delete(this.id);
    });
  }

  #clearTimer(): void {
    if (this.#timer !== undefined) {
      clearTimeout(this.#timer);
      this.#timer = undefined;
    }
  }

  #notify(saved?: SavedUnsent): void {
    const value = saved ?? {
      revision: this.revision,
      state:
        this.body === ""
          ? ({ kind: "empty" } as const)
          : // A live edit of stranded text keeps it stranded (#420), on a new thread's key alone; any
            // other composer is a plain draft.
            this.key.kind === "new_thread" && this.saved?.state.kind === "stranded"
            ? ({ kind: "stranded", body: this.body, not_sent: false } as const)
            : ({ kind: "draft", body: this.body, not_sent: false } as const),
    };
    this.saved = value;
    this.#onsaved?.(value);
  }

  /** Flushes a pending edit straight to the Store. A flush issued while another save is in flight
   * queues behind it, so this composer's own saves reach the Store in issue order and a refusal can
   * only mean the Store changed underneath it (#1400); an idle flush issues at once. */
  flushSave(): Promise<void> {
    this.#clearTimer();
    if (!this.#dirty) return this.#inFlight;
    this.#dirty = false;
    const saveRevision = this.revision;
    const saveBody = this.body === "" ? null : this.body;
    const generation = this.#generation;
    const issue = async (): Promise<void> => {
      // An adoption landed while this save queued behind the one in flight. The save was based on
      // the old base, so it drops here. A retry against the new base would resurrect the old text.
      if (generation !== this.#generation) return;
      const basedOn = this.#basedOn;
      const answer = await saveUnsentText(this.key, saveBody, saveRevision, basedOn);
      if (generation !== this.#generation) return;
      if (answer.status === "ok") {
        if (answer.data.kind === "saved") {
          this.#basedOn = saveRevision;
          return;
        }
        this.#adoptKept(answer.data);
        return;
      }
      // A typed refusal refuses deterministically: reissuing the same save refuses again on the same
      // base. Re-arm the edit: the next flush retries it once the Store moves, and a send's flush
      // surfaces the refusal instead of settling on a stale base.
      if ("kind" in answer.error) {
        this.#dirty = true;
        return;
      }
      // The answer never arrived: the save may have landed, or never reached the Store. Reissue the
      // same save once, at the same base. A landed save answers kept at its own revision carrying
      // this save's body, which settles the base there; an unlanded one applies now. Either way the
      // next chained flush goes out on a settled base, never a stale one.
      const retry = await saveUnsentText(this.key, saveBody, saveRevision, basedOn);
      if (generation !== this.#generation) return;
      if (retry.status === "ok" && retry.data.kind === "saved") {
        this.#basedOn = saveRevision;
        return;
      }
      if (retry.status === "ok" && retry.data.kind === "kept") {
        const keptBody = retry.data.state.kind === "empty" ? null : retry.data.state.body;
        if (retry.data.revision === saveRevision && keptBody === saveBody) {
          this.#basedOn = saveRevision;
          return;
        }
        this.#adoptKept(retry.data);
        return;
      }
      // Both answers were lost. Re-arm the edit: the next debounce or send flush retries the save
      // instead of chaining the next edit onto a base the Store may already have passed.
      this.#dirty = true;
    };
    const run = this.#saving ? this.#inFlight.then(issue) : issue();
    this.#saving = true;
    this.#inFlight = run;
    void run.then(
      () => {
        if (this.#inFlight === run) this.#saving = false;
      },
      () => {
        if (this.#inFlight === run) this.#saving = false;
      },
    );
    return run;
  }

  /** Adopts the state a refused save's answer kept (#1400): the Store moved underneath this composer
   * (a move's tombstone at its source, an accepted send's clearing), and the local edit gives way to
   * the kept state. A retry against the new base would write the refused text back. The one
   * adoption is `adoptLanded`'s. */
  #adoptKept(kept: { revision: number; state: SavedUnsent["state"] }): void {
    this.adoptLanded(kept);
  }

  /** Records a new edit, notifying the view and scheduling the debounced save. */
  edited(): void {
    this.revision += 1;
    this.#dirty = true;
    if (activeSends.get(this.id)?.kind === "refused") activeSends.delete(this.id);
    this.#notify();
    this.#clearTimer();
    this.#timer = setTimeout(() => {
      this.#timer = undefined;
      void this.flushSave();
    }, DEBOUNCE_MS);
  }

  /** Marks the draft gone and flushes any pending edit as it unmounts. */
  destroy(): void {
    this.#destroyed = true;
    void this.flushSave();
  }

  /** Clears the draft and saves the empty tombstone. */
  clear(): Promise<void> {
    this.#clearTimer();
    activeSends.delete(this.id);
    this.revision += 1;
    this.body = "";
    this.#dirty = true;
    this.#notify({ revision: this.revision, state: { kind: "empty" } });
    return this.flushSave();
  }

  /** Sends the current text through `request`, locking the composer and settling the answer. Returns the
   * answer's data once GitHub accepted it and the Store cleared it, or null on a refusal, an unknown outcome
   * or when `allowed` is false. */
  async send<Data>(
    allowed: boolean,
    request: (body: string, revision: UnsentRevision, onChecking: () => void) => Promise<Answer<Data>>,
  ): Promise<Data | null> {
    if (!allowed) return null;
    // A new send supersedes any move recorded against the send it replaces (#1401).
    this.#movedUnder = undefined;
    const submittedBody = this.body;
    const submittedRevision = this.revision;
    const sent: SendState = { kind: "sending", body: submittedBody, revision: submittedRevision };
    activeSends.set(this.id, sent);
    await this.flushSave();
    const onChecking = () => {
      if (activeSends.get(this.id) === sent) {
        activeSends.set(this.id, {
          kind: "checking",
          body: submittedBody,
          revision: submittedRevision,
        });
      }
    };
    const answer = await request(submittedBody, submittedRevision, onChecking);
    if (answer.status === "ok") {
      this.#accepted(submittedRevision);
      return answer.data;
    }
    const { error } = answer;
    const failed: SendState =
      !("kind" in error) || error.kind === "write_outcome_unknown"
        ? { kind: "uncertain", message: error.message, body: submittedBody, revision: submittedRevision }
        : {
            kind: "refused",
            message: error.message,
            resetsAt: pointsBackIn(error),
            revision: submittedRevision,
          };
    if (activeSends.get(this.id)?.revision === submittedRevision) {
      activeSends.set(this.id, failed);
    }
    // The place moved under this send while it held the lock (a confirmed landing, or a kept state
    // a refused save carried). A typed refusal settles onto the state the Store holds there,
    // explicitly, instead of leaving the refused text standing over it (#1400, #1401). The record
    // is keyed to this send's submitted revision, and a newer read's adoption clears it (`follow`),
    // so it cannot settle backwards over a state adopted since. An uncertain outcome settles
    // nothing: the send may have landed, so the record clears and the read-back decides, never an
    // adoption over the uncertain text.
    const moved = this.#movedUnder as { at: number; state: SavedUnsent } | undefined;
    if (moved !== undefined && moved.at === submittedRevision) {
      this.#movedUnder = undefined;
      if (failed.kind === "refused") this.adoptLanded(moved.state);
    }
    return null;
  }

  #accepted(submittedRevision: number): void {
    const clearedRevision = submittedRevision + 1;
    if (activeSends.get(this.id)?.revision !== submittedRevision) return;
    this.#movedUnder = undefined;
    if (this.#destroyed) {
      activeSends.set(this.id, { kind: "accepted", revision: clearedRevision });
      return;
    }
    activeSends.delete(this.id);
    this.#clearTimer();
    this.#dirty = false;
    this.#generation += 1;
    this.body = "";
    this.revision = clearedRevision;
    this.#basedOn = clearedRevision;
    this.#notify({ revision: clearedRevision, state: { kind: "empty" } });
  }
}
