// What the Detail pane shows, an Issue or a PR: opened once, and asked for again each time the core says its
// Repository changed (ADR 0008). The core reads it from GitHub again about once a minute while the user can
// see it (ADR 0015), so the view tells the core when it hides, shows again and closes.
// An Issue view stays hidden while a PR from its tree is on show, and asks the core nothing until it shows.
import {
  commands,
  events,
  type ReadFailure,
  type SavedPostedUnsent,
  type SavedUnsent,
} from "$lib/data/bindings";
import { SvelteMap, SvelteSet } from "svelte/reactivity";
import { hasText, normalizedDraft } from "./unsent-text";
import { ask, problemIn } from "./answer";
import { hud, type ItemKind } from "./hud.svelte";

export type { ReadFailure };

/** What a command answers, as the generated bindings type it. */
type Result<T, E> = { status: "ok"; data: T } | { status: "error"; error: E };

/** Whether a note at `revision` is no newer than the one a read retired, so it cannot resurrect
 * the retired text (#1410). A genuinely newer edit after the drop saves normally. */
export function beats(retired: number | undefined, revision: number): boolean {
  return retired !== undefined && revision <= retired;
}

/** Whether a read from `before` to `next` drops the entry that outranked a local note at a place
 * (#1410): the entry stood in `before`, is gone in `next`, and the local note is older than it. */
export function retirePlace(
  local: SavedUnsent | undefined,
  before: SavedUnsent | null | undefined,
  next: SavedUnsent | null | undefined,
): { retired: true; outranked: number } | { retired: false } {
  if (local === undefined || before == null || next != null) return { retired: false };
  if (local.revision >= before.revision) return { retired: false };
  return { retired: true, outranked: before.revision };
}

/** A command that tells the core what the user did with an item. */
type ItemMove = (repository: string, number: number) => Promise<Result<null, { message: string }>>;

/** How the core opens and reads one kind of item. */
export type DetailCommands<View> = {
  open: ItemMove;
  read: (repository: string, number: number) => Promise<Result<View | null, { message: string }>>;
};

export class DetailState<
  View extends {
    content: unknown;
    unsent?: SavedUnsent | null;
    unsent_posted_edits?: SavedPostedUnsent[];
    unsent_submitted_edits?: SavedPostedUnsent[];
    unsent_title?: SavedUnsent | null;
    unsent_body?: SavedUnsent | null;
  },
> {
  #view = $state<View | null>();

  /** Undefined until the core answers, and null if Tsugiki doesn't hold this item. */
  get view(): View | null | undefined {
    return this.#view;
  }

  /** A read that drops the entry that outranked a local note retires that note with it (#1410): the
   * confirmed state says the text is gone, so the superseded note does not resurface once the entry
   * that outranked it goes. */
  set view(next: View | null | undefined) {
    const before = this.#view;
    this.#view = next;
    if (before !== undefined && before !== next) {
      this.#retireDropped(before, next);
      this.retiredRead(before, next);
    }
  }
  error = $state<string>();
  /** The reason the last read from GitHub failed. Nothing, until one fails, and nothing again once a later
   * read saves an item Tsugiki didn't hold. A view that holds what the item says shows that instead. */
  failedRead = $state<ReadFailure>();
  readonly number: number;
  readonly kind: ItemKind;
  #repository: string;
  #commands: DetailCommands<View>;
  #lastQuestion = 0;
  #stopListening: (() => void) | undefined;
  #stopped = false;
  #hidden = false;
  /** Whether the core announced a change to the Repository while this view was hidden. */
  #missedChange = false;
  /** Whether this view told the core the user opened its item. Until then it has nothing else to tell. */
  #opened = false;
  /** The last thing this view told the core, once the core has answered it. */
  #told: Promise<unknown> = Promise.resolve();

  constructor(repository: string, number: number, kind: ItemKind, commands: DetailCommands<View>) {
    this.#repository = repository;
    this.number = number;
    this.kind = kind;
    this.#commands = commands;
  }

  /** Listens before it opens the item, so it hears the core saving what GitHub says, or why it couldn't. */
  async load() {
    const listening = await Promise.allSettled([
      // A change can touch a PR in an Issue's tree, or give the Issue a new one, so any change asks again.
      events.changed.listen(({ payload }) => {
        if (payload.repository !== this.#repository) return;
        // Only a read from GitHub changes an item Tsugiki doesn't hold, so the last failure no longer stands.
        // A held item's failure stays, as Mark Seen changes it too, and what the item says replaces it.
        if (this.view === null && payload.items.includes(this.number)) this.failedRead = undefined;
        if (this.#hidden) this.#missedChange = true;
        else void this.#ask();
      }),
      events.readFailed.listen(({ payload }) => {
        if (payload.repository === this.#repository && payload.number === this.number)
          this.failedRead = payload.why;
      }),
    ]);
    // A listener that did start stops with the view, even when the other one couldn't.
    const stops = listening.flatMap((result) => (result.status === "fulfilled" ? [result.value] : []));
    const stopListening = () => {
      for (const stop of stops) stop();
    };
    const refused = listening.find((result) => result.status === "rejected");
    if (refused) {
      // With no listener the view would go stale, and the next good answer would clear this error.
      stopListening();
      this.error = String(refused.reason);
      return;
    }
    if (this.#stopped) {
      stopListening();
      return;
    }
    this.#stopListening = stopListening;
    await this.open();
  }

  /** Shows what the core holds until GitHub answers, and tells the core the user opened this item, which
   * reads it from GitHub now and about once a minute while the user can see it. The view asks first, as
   * opening a PR waits for git to say whether the mirror holds its head. Opening asks the core and GitHub
   * afresh, so a hidden view has nothing left to catch up on when it shows. */
  async open() {
    this.#missedChange = false;
    // The core counts the views of each item, which each open once, so opening again closes first.
    this.#tell(commands.closeItem);
    this.#opened = true;
    const asking = this.#ask();
    const opening = this.#after(() => this.#commands.open(this.#repository, this.number));
    // Opening shows the item to the core, so a view opened while hidden says so after.
    if (this.#hidden) this.#tell(commands.hideItem);
    const problem = await opening;
    if (problem !== undefined) this.error = problem;
    await asking;
  }

  /** The posted-comment edit the composer of `comment` last handed over, kept until a read brings it
   * back (#1327). One entry per edited comment. */
  #postedEdits = new SvelteMap<string, SavedPostedUnsent>();
  /** The submitted-comment edit the composer of `comment` last handed over, kept until a read brings it
   * back (#1327). One entry per edited comment. The PR view carries it, so both tabs read it without
   * the Files diff loaded. */
  #submittedEdits = new SvelteMap<string, SavedPostedUnsent>();
  /** The submitted edits the last Files read handed to this owner, by comment (#1347). Read entries,
   * not local notes, so dropping their entry drops them too (#1425). */
  #submittedRead = new SvelteMap<string, SavedUnsent>();
  /** The revision at which a read retired a superseded submitted edit's note, per comment (#1425),
   * kept as posted edits keep theirs (#1410). */
  #submittedRetired = new SvelteMap<string, number>();
  /** The revision at which a read retired a superseded posted edit's note, per comment (#1410).
   * Clearing it when a newer note lands is what keeps it singular: a place retires only while a
   * stored note stands there, and the only way a note comes to stand there again is past this guard,
   * which clears the tombstone first. A second retirement therefore never finds an old tombstone
   * behind the new one, so it stores the dropped entry's revision outright. */
  #postedRetired = new SvelteMap<string, number>();

  /** The saved state of the edit of posted `comment`, as the view last read or a composer last saved it
   * (#1327). */
  postedEditUnsent(comment: string): SavedUnsent | undefined {
    return this.#postedAt(comment);
  }

  /** The saved state of the edit of posted `comment`, with a newer read winning over what a composer
   * saved before it (#1327). */
  #postedAt(comment: string): SavedUnsent | undefined {
    const local = this.#postedEdits.get(comment)?.saved;
    const remote = this.view?.unsent_posted_edits?.find((entry) => entry.comment === comment)?.saved;
    if (local === undefined) return remote;
    if (remote === undefined || local.revision >= remote.revision) return local;
    return remote;
  }

  /** Keeps the saved state a posted-edit composer handed over before a read brings it back (#1327).
   * The guard compares against the merged state this reader answers with — note and read alike — so
   * a note older than either never replaces the newer one (#1383). A read that drops the entry that
   * outranked the note retires the note with it, so it does not resurface (#1410). */
  notePostedEditUnsent(comment: string, saved: SavedUnsent) {
    const held = this.#postedAt(comment);
    if (held !== undefined && saved.revision < held.revision) return;
    if (beats(this.#postedRetired.get(comment), saved.revision)) return;
    this.#postedEdits.set(comment, { comment, saved });
    this.#postedRetired.delete(comment);
  }

  /** Whether a posted comment edit of this item holds Unsent text (#1327). */
  get hasPostedEditText(): boolean {
    const edited: { comment: string }[] = [
      ...(this.view?.unsent_posted_edits ?? []),
      ...this.#postedEdits.values(),
    ];
    return edited.some(
      (entry, at) =>
        edited.findIndex((one) => one.comment === entry.comment) === at &&
        hasText(this.#postedAt(entry.comment)),
    );
  }

  /** The saved state of the edit of submitted `comment`, as the view last read or a composer last saved
   * it (#1327). */
  submittedEditUnsent(comment: string): SavedUnsent | undefined {
    return this.#submittedAt(comment);
  }

  /** The saved state of the edit of submitted `comment`, with a newer read winning over what a composer
   * saved before it (#1327). An Issue view holds no submitted edits, so only a composer note counts. */
  #submittedAt(comment: string): SavedUnsent | undefined {
    const local = this.#submittedEdits.get(comment)?.saved;
    const remote = this.#submittedRemote(comment);
    const fed = this.#submittedRead.get(comment);
    const read =
      fed === undefined ? remote : remote === undefined || fed.revision >= remote.revision ? fed : remote;
    if (local === undefined) return read;
    if (read === undefined || local.revision >= read.revision) return local;
    return read;
  }

  /** The read's saved state of the edit of submitted `comment`, where the view carries submitted edits
   * (#1327). */
  #submittedRemote(comment: string): SavedUnsent | undefined {
    const view: { unsent_submitted_edits?: SavedPostedUnsent[] } | null | undefined = this.view;
    return view?.unsent_submitted_edits?.find((entry) => entry.comment === comment)?.saved;
  }

  /** Keeps the saved state a submitted-edit composer handed over before a read brings it back (#1327).
   * The guard compares against the merged state this reader answers with — note and read alike — so
   * a note older than either never replaces the newer one (#1347). A read that drops the entry that
   * outranked the note retires the note with it, so it does not resurface (#1425). */
  noteSubmittedEditUnsent(comment: string, saved: SavedUnsent) {
    const held = this.#submittedAt(comment);
    if (held !== undefined && saved.revision < held.revision) return;
    if (beats(this.#submittedRetired.get(comment), saved.revision)) return;
    this.#submittedEdits.set(comment, { comment, saved });
    this.#submittedRetired.delete(comment);
  }

  /** Takes the submitted edits a ready Files read brought (#1347), replacing the entries its last
   * ready read handed over. A read that drops an entry that outranked a local note retires the note
   * with it (#1425); entries the read itself drops do not stay (#1425). */
  readSubmittedEdits(next: readonly SavedPostedUnsent[]) {
    const before = [...this.#submittedRead];
    this.#retireSubmitted(
      (comment) => before.find(([key]) => key === comment)?.[1],
      (comment) => next.find((entry) => entry.comment === comment)?.saved,
    );
    for (const entry of next) {
      const old = before.find(([key]) => key === entry.comment)?.[1];
      if (old === undefined || entry.saved.revision >= old.revision)
        this.#submittedRead.set(entry.comment, entry.saved);
    }
  }

  /** The comments whose submitted edits this view holds a saved state for, from its reads and its
   * notes alike (#1347). One enumeration for this view's count and the Files tab's alike. */
  submittedEditComments(): string[] {
    const remote = this.view?.unsent_submitted_edits ?? [];
    const comments = new SvelteSet<string>();
    for (const entry of remote) comments.add(entry.comment);
    for (const entry of this.#submittedEdits.values()) comments.add(entry.comment);
    for (const comment of this.#submittedRead.keys()) comments.add(comment);
    return [...comments];
  }

  /** Saving submitted `comment`'s edit from `original` is unsafe once the Conversation no longer
   * holds it as submitted, or holds another body; undefined while it still holds it with that text or
   * while this view hasn't read the item (#1327). The PR view's Conversation content says so before
   * the Files diff loads. */
  submittedEditProblem(comment: string, original: string): string | undefined {
    const content = (this.view as { content?: unknown } | null | undefined)?.content as
      | {
          reviews?: {
            threads: {
              opening_comment?: { posted?: string | null; body: string; submission: string } | null;
            }[];
          }[];
        }
      | null
      | undefined;
    if (content == null) return undefined;
    if (content.reviews === undefined) return undefined;
    const held = content.reviews
      .flatMap((review) => review.threads)
      .find(
        (thread) =>
          thread.opening_comment !== undefined &&
          thread.opening_comment !== null &&
          thread.opening_comment.posted === comment &&
          thread.opening_comment.submission === "submitted",
      )?.opening_comment;
    if (held === undefined || held === null) {
      return "This comment is no longer in the PR. Your edit is kept; reopen the PR to see it.";
    }
    if (normalizedDraft(held.body) !== normalizedDraft(original)) {
      return "This comment has changed on GitHub since you opened it. Your edit is kept; reopen the PR to see the change.";
    }
    return undefined;
  }

  /** Whether a submitted comment edit of this item holds Unsent text (#1327). */
  get hasSubmittedEditText(): boolean {
    return this.submittedEditComments().some((comment) => hasText(this.#submittedAt(comment)));
  }

  /** The title edit the composer last handed over, kept until a read brings it back (#1328). */
  #itemTitleSaved: SavedUnsent | undefined;
  /** The description edit the composer last handed over, kept until a read brings it back (#1328). */
  #itemBodySaved: SavedUnsent | undefined;
  /** The revision at which a read retired a superseded title or body note (#1410). Clearing each
   * when a newer note lands is what keeps it singular, as with posted edits: a place retires only
   * while a stored note stands there, and a note comes to stand there again only past the guard,
   * which clears the tombstone first, so a second retirement never finds an old one behind it. */
  #titleRetired: number | undefined;
  #bodyRetired: number | undefined;

  /** The saved state of the title edit, as the view last read or a composer last saved it (#1328). */
  itemTitleUnsent(): SavedUnsent | undefined {
    return this.#itemPlaceAt(this.#itemTitleSaved, this.view?.unsent_title);
  }

  /** The saved state of the description edit, as the view last read or a composer last saved it
   * (#1328). */
  itemBodyUnsent(): SavedUnsent | undefined {
    return this.#itemPlaceAt(this.#itemBodySaved, this.view?.unsent_body);
  }

  /** The newer of a composer's saved place and the read's, as with posted edits (#1328). */
  #itemPlaceAt(
    local: SavedUnsent | undefined,
    remote: SavedUnsent | null | undefined,
  ): SavedUnsent | undefined {
    if (local === undefined) return remote ?? undefined;
    if (remote == null || local.revision >= remote.revision) return local;
    return remote;
  }

  /** Keeps the saved state a title-edit composer handed over before a read brings it back (#1328).
   * The guard compares against the merged state this reader answers with, as posted edits do
   * (#1383). A read that drops the entry that outranked the note retires the note with it (#1410). */
  noteItemTitleUnsent(saved: SavedUnsent) {
    const held = this.itemTitleUnsent();
    if (held !== undefined && saved.revision < held.revision) return;
    if (beats(this.#titleRetired, saved.revision)) return;
    this.#itemTitleSaved = saved;
    this.#titleRetired = undefined;
  }

  /** Keeps the saved state a description-edit composer handed over before a read brings it back
   * (#1328). The guard compares against the merged state this reader answers with, as posted
   * edits do (#1383). A read that drops the entry that outranked the note retires the note with
   * it (#1410). */
  noteItemBodyUnsent(saved: SavedUnsent) {
    const held = this.itemBodyUnsent();
    if (held !== undefined && saved.revision < held.revision) return;
    if (beats(this.#bodyRetired, saved.revision)) return;
    this.#itemBodySaved = saved;
    this.#bodyRetired = undefined;
  }

  /** Whether a title or description edit of this item holds Unsent text (#1328). */
  get hasItemEditText(): boolean {
    return hasText(this.itemTitleUnsent()) || hasText(this.itemBodyUnsent());
  }

  /** Keeps what it holds, and stops asking the core until `show`, which stops reading it from GitHub. */
  hide() {
    this.#hidden = true;
    this.#tell(commands.hideItem);
  }

  /** Shows what it held, then asks the core again if the Repository changed meanwhile. The core reads the
   * item from GitHub at once if its minute came round meanwhile. */
  show() {
    this.#hidden = false;
    this.#tell(commands.showItem);
    if (this.#missedChange) void this.#ask();
    this.#missedChange = false;
  }

  /** Keeps the view's cached Unsent text at least as new as the composer's latest edit or clear (#394). */
  noteUnsent(saved: SavedUnsent) {
    if (this.view == null) return;
    if (this.view.unsent != null && saved.revision < this.view.unsent.revision) return;
    this.view = { ...this.view, unsent: saved };
  }

  /** Stops listening, and tells the core the user left this item. */
  stop() {
    this.#tell(commands.closeItem);
    this.#stopped = true;
    this.#stopListening?.();
  }

  /** Hears each answer the core gives, once `view` holds it, for a view to pass on what it reads. */
  protected heard?(view: View | null): void;

  /** Retires the local notes a read from `before` to `next` superseded by dropping their entries
   * (#1410): a posted-edit, submitted-edit, title or body note the dropped entry outranked goes with
   * it. One rule for every place: the local note holds only while it is at least the dropped entry's
   * revision. */
  #retireDropped(before: View | null, next: View | null | undefined) {
    if (before === null) return;
    for (const [comment, entry] of this.#postedEdits) {
      const dropped = before.unsent_posted_edits?.find((one) => one.comment === comment)?.saved;
      const kept = next?.unsent_posted_edits?.find((one) => one.comment === comment)?.saved;
      const posted = retirePlace(entry.saved, dropped, kept);
      if (posted.retired) {
        this.#postedEdits.delete(comment);
        this.#postedRetired.set(comment, posted.outranked);
      }
    }
    this.#retireSubmitted(
      (comment) => before.unsent_submitted_edits?.find((one) => one.comment === comment)?.saved,
      (comment) => next?.unsent_submitted_edits?.find((one) => one.comment === comment)?.saved,
    );
    const title = retirePlace(this.#itemTitleSaved, before.unsent_title, next?.unsent_title);
    if (title.retired) {
      this.#itemTitleSaved = undefined;
      this.#titleRetired = title.outranked;
    }
    const body = retirePlace(this.#itemBodySaved, before.unsent_body, next?.unsent_body);
    if (body.retired) {
      this.#itemBodySaved = undefined;
      this.#bodyRetired = body.outranked;
    }
  }

  /** Retires a submitted-edit note that a read from `before` to `next` left outranked by dropping
   * its entry (#1425), as the other places do. A read entry the owner held from a Files read goes
   * when the PR view drops its entry, or when a later Files read drops it (#1425). */
  #retireSubmitted(
    before: (comment: string) => SavedUnsent | undefined,
    next: (comment: string) => SavedUnsent | undefined,
  ) {
    for (const [comment, entry] of this.#submittedEdits) {
      const submitted = retirePlace(entry.saved, before(comment), next(comment));
      if (submitted.retired) {
        this.#submittedEdits.delete(comment);
        this.#submittedRetired.set(comment, submitted.outranked);
      }
    }
    for (const comment of [...this.#submittedRead.keys()]) {
      if (before(comment) != null && next(comment) == null) this.#submittedRead.delete(comment);
    }
  }

  /** The revision at which this detail's own one place retired, for a subclass that keeps one
   * (#1410), kept so a note no newer than it cannot resurrect the retired text. Clearing it when
   * a newer note lands is what keeps it singular, as with the other places: the place retires only
   * while a stored note stands there, and a note comes to stand there again only past the guard,
   * which clears the tombstone first. */
  #placeRetired: number | undefined;

  /** Whether an older note against a retired place may stand: only one newer than the revision
   * the read that retired the place carried (#1410). */
  protected retiredPlace(revision: number): boolean {
    return beats(this.#placeRetired, revision);
  }

  /** Retires this detail's own one place when a read drops the entry that outranked its note
   * (#1410), keeping the dropped entry's revision so an older note cannot resurrect the text. */
  protected retireOwnPlace(revision: number): void {
    this.#placeRetired = revision;
  }

  /** Clears this detail's own place's retirement once a newer note stands there (#1410), so the
   * place carries no stale tombstone for the rest of the view's life. As with the other places'
   * clears, it is what keeps the tombstone singular: a note stands there again only past the
   * guard, which clears first, so the next retirement stores its revision outright. */
  protected clearOwnRetired(): void {
    this.#placeRetired = undefined;
  }

  /** Sees each read that replaces the view, after the posted-edit, title and body notes a read
   * drops have been retired (#1410). A subclass retires a place of its own here, as the PR view
   * retires its Submit summary. */
  protected retiredRead(before: View | null, next: View | null | undefined): void {
    void before;
    void next;
  }

  /** Tells the core the user did `move` with this item, once it has opened it. A refusal shows nothing: the
   * user asked for none of this, and the view still holds what it read. */
  #tell(move: ItemMove) {
    if (this.#opened) void this.#after(() => move(this.#repository, this.number));
  }

  /** Runs `telling` once the core has answered what this view told it before, as opening a PR answers
   * only once git has spoken, and a close sent meanwhile could reach the core first. Answers with the
   * problem the core ran into, if any. */
  #after(telling: () => ReturnType<ItemMove>): Promise<string | undefined> {
    const told = this.#told.then(() => problemIn(telling));
    this.#told = told;
    return told;
  }

  async #ask() {
    this.#lastQuestion += 1;
    const question = this.#lastQuestion;
    const answer = await ask(hud.timed(() => this.#commands.read(this.#repository, this.number)));
    // A newer question reads newer facts, so this drops an older answer that arrives late.
    if (question !== this.#lastQuestion) return;
    if (answer.status === "ok") {
      const current = this.view?.unsent;
      const incoming = answer.data?.unsent;
      const merged =
        answer.data !== null && current != null && (incoming == null || incoming.revision < current.revision)
          ? { ...answer.data, unsent: current }
          : answer.data;
      this.view = merged;
      this.heard?.(merged);
      this.error = undefined;
      // A view that has stopped or hidden is no longer on screen, though its last answer can still arrive.
      if (!this.#stopped && !this.#hidden)
        hud.itemShown(this.kind, this.number, answer.data !== null && answer.data.content !== null);
    } else {
      this.error = answer.error.message;
    }
  }
}
