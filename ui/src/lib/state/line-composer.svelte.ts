// The new review thread composer under a line of the diff, and the Unsent text stranded by a
// changed-lines refusal above its file's threads (#404, #407, #420). The Files tab owns the diff
// this reads and places; this owns which composer is open, its anchor and its stranded text.
import { SvelteMap, SvelteSet } from "svelte/reactivity";
import type {
  DiffFile_Serialize as DiffFile,
  NewThreadTarget_Serialize as NewThreadTarget,
  PrFiles_Serialize as PrFiles,
  SavedUnsent,
  UnsentState,
  Side as ReviewSide,
} from "$lib/data/bindings";
import { moveUnsentText } from "./item-write";
import type { Column } from "./pick";
import { newThreadKey } from "./new-thread-key";
import { UnsentPlaces } from "./unsent-places.svelte";
import { hasText, needsPlacement } from "./unsent-text";

/** A diff the tab shows, from its merge base to its head. */
export type ReadyFiles = Extract<PrFiles, { state: "ready" }>;
/** A new review thread's target on a line or range. */
type LineTarget = Extract<NewThreadTarget, { kind: "line" }>;

/** The slice of the Files tab the line composer reads and moves: the diff on show, the repository
 * and PR it names, and the other composers it gives way to. */
export interface LineComposerHost {
  /** The diff on show, or why it isn't there yet. */
  readonly view: PrFiles | null | undefined;
  /** The loaded row of the diff at `row`. */
  row(row: number): { kind: string; new?: number; old?: number } | undefined;
  /** The repository whose PR the diff is of. */
  readonly repository: string;
  /** The PR's number. */
  readonly number: number;
  /** The DiffLayout's places, read where a range gesture walks them. */
  readonly layout: { at(place: number): unknown; placeOfRow(row: number): number | undefined };
  /** The view the tab shows diffs in. */
  readonly shownAs: string;
  /** Closes every other composer, keeping its Unsent text. */
  closeOthers(): void;
  /** Forgets a submitted-edit reveal waiting for the diff. */
  forgetEditReveal(): void;
  /** Forgets which places the open threads take in the layout. */
  forgetMeasured(id: string): void;
}

/** The new review thread composer's id among the blocks under the diff's rows, distinct from GitHub's thread
 * ids. */
export const COMPOSER_ID = "new thread composer";
/** The id of the stranded composer for target key `key` among the blocks under the diff's rows (#420). */
export const strandedId = (key: string) => `stranded composer:${key}`;
/** The places the new thread composer guesses it takes before the tab measures it. */
export const COMPOSER_ROWS = 12;

/** Whether two new review thread targets name the same place. */
export const sameTarget = (one: NewThreadTarget, other: NewThreadTarget): boolean =>
  newThreadKey(one) === newThreadKey(other);

/** Whether `target` sits on a line a stranded entry names: either end of `target` against either end of
 * the entry, or the entry itself. Path, side and line decide; head plays no part, as a stranded entry
 * keeps the head it was stranded at while a row's target is built at the view's (#1366). The one test
 * the render guard and the composer refusal share, so they cannot drift. */
function touchesEntry(stranded: readonly { target: NewThreadTarget }[], target: LineTarget): boolean {
  const ends: { side: ReviewSide; line: number }[] = [{ side: target.side, line: target.line }];
  if (target.start !== null) ends.push(target.start);
  return stranded.some((entry) => {
    if (entry.target.kind !== "line" || entry.target.path !== target.path) return false;
    const entryEnds: { side: ReviewSide; line: number }[] = [
      { side: entry.target.side, line: entry.target.line },
    ];
    if (entry.target.start !== null) entryEnds.push(entry.target.start);
    return ends.some((end) =>
      entryEnds.some((entryEnd) => entryEnd.side === end.side && entryEnd.line === end.line),
    );
  });
}

/** The row `row` sits under among `files`, or -1 when it is above every file. */
export function fileOf(files: readonly DiffFile[], row: number): number {
  return files.findLastIndex((file) => file.row < row);
}

/** The open, anchor and stranded state of the new review thread composer, with its Unsent text. */
export class LineComposer {
  /** The new review thread composer open under a line of the diff, if any (#404). */
  composer = $state<{ row: number; target: NewThreadTarget }>();
  /** The last commentable gutter line clicked or dragged from, which Shift+click extends (#407). */
  #anchor: { row: number; target: LineTarget } | undefined;
  /** Unsent text for new review threads as the composers last saved it, before a read of the PR brings it. */
  readonly #places = new UnsentPlaces();
  /** New-thread targets a composer stranded locally, by their key (#420). */
  readonly #strandedLocal = new SvelteMap<string, NewThreadTarget>();
  /** Refusals of stranded placements, by source target key (#420, #1334). An entry lives while its
   * target stays stranded. Paths that stop stranding it are dismissal, a local stranding, a saved
   * state that is no longer stranded, and a read that drops the mark. Each deletes the entry, so a
   * later stranding under the same key starts with none. */
  readonly #placementProblem = new SvelteMap<string, string>();
  /** The flush each open stranded composer's registered, by its target's key, so a click on a line
   * number can save that composer's latest edit before the Store moves its text (#420). */
  readonly #flushStranded = new SvelteMap<string, () => Promise<void>>();
  /** The settle each open new-thread composer's draft registered, by its target's key, so a
   * confirmed move can settle that draft on the state the Store holds at the place (#1384, #1401).
   * A read cannot do it: the draft's own edits can sit at or above the landing, where `follow`
   * leaves them standing. */
  readonly #settled = new SvelteMap<string, (state: SavedUnsent) => void>();
  /** The stranded composer the user used last, by its target's key and a sequence stamp (#1331).
   * All stranded composers stay mounted above their files, so a line click needs this to pick one.
   * The stamp is a running count over claims, not a composer's Unsent revision: revisions count per
   * place, so a stale high-revision composer would otherwise beat a fresh edit in a low-revision
   * one, and a claim from long ago would beat the composer the user is in now. */
  #editingStranded = $state<{ key: string; sequence: number }>();
  /** The stamp counter for stranded claims in this tab (#1331). */
  #strandedClaims = 0;
  /** Each mounted stranded composer's own latest claim stamp, by its target's key (#1331), so its
   * unregister clears the placement claim only while the claim is still its own. */
  readonly #ownClaim = new SvelteMap<string, number>();
  /** Whether a placement of stranded text is already in flight (#420). */
  #placing = false;
  /** Stranded targets dismissed in this tab (#420). */
  readonly #dismissedStranded = new SvelteSet<string>();

  readonly #host: LineComposerHost;

  constructor(host: LineComposerHost) {
    this.#host = host;
  }

  /** Unsent new-thread text whose lines changed in a newer push, waiting for the user to place it again
   * (#420): each saved target flagged as needing placement, with its text, and the file it sits in when
   * the current diff still has that file. A target this tab dismissed is kept out of this list, but
   * stays in the line guard's set (`#waiting`), so dismissal hides the composer without freeing the
   * line (#1385). */
  get stranded(): { target: NewThreadTarget; saved: SavedUnsent; file: number | undefined }[] {
    return this.#waiting.filter((entry) => !this.#dismissedStranded.has(newThreadKey(entry.target)));
  }

  /** Every place still waiting for placement, dismissed or not: the set the line guard judges
   * against. Dismissal hides a place's composer for this tab (#420); the text stays stranded in the
   * Store, so its line stays plain text (#1385). */
  get #waiting(): { target: NewThreadTarget; saved: SavedUnsent; file: number | undefined }[] {
    const view = this.#host.view;
    if (view?.state !== "ready") return [];
    const keys = new SvelteSet<string>();
    for (const entry of view.unsent) keys.add(newThreadKey(entry.target));
    for (const key of this.#places.keys()) keys.add(key);
    const found: { target: NewThreadTarget; saved: SavedUnsent; file: number | undefined }[] = [];
    for (const key of keys) {
      const saved = this.savedAt(key, view);
      if (!needsPlacement(saved)) continue;
      const target = this.targetOfStranded(key, view);
      if (target === undefined) continue;
      const index = view.files.findIndex((file) => file.path === target.path);
      found.push({ target, saved: saved as SavedUnsent, file: index === -1 ? undefined : index });
    }
    return found;
  }

  /** The target key `key` names, from the read or from a local stranding (#420). */
  targetOfStranded(key: string, view: ReadyFiles): NewThreadTarget | undefined {
    return (
      view.unsent.find((entry) => newThreadKey(entry.target) === key)?.target ?? this.#strandedLocal.get(key)
    );
  }

  /** The refusal of `target`'s placement, when placing its stranded text was refused (#420, #1334).
   * `undefined` means the composer is no new-thread one and so holds no placement refusal. */
  placementProblem(target: NewThreadTarget | undefined): string | undefined {
    return target === undefined ? undefined : this.#placementProblem.get(newThreadKey(target));
  }

  /** Registers `flush` as `target`'s stranded composer's way to save its latest edit, and returns its
   * unregister (#420). The unregister clears the placement claim when the claim is still this
   * composer's own, by key and sequence: a newer claim elsewhere keeps it (#1331). */
  registerStrandedFlush(target: NewThreadTarget, flush: () => Promise<void>): () => void {
    const key = newThreadKey(target);
    this.#flushStranded.set(key, flush);
    return () => {
      if (this.#flushStranded.get(key) === flush) this.#flushStranded.delete(key);
      const own = this.#ownClaim.get(key);
      this.#ownClaim.delete(key);
      if (own !== undefined && this.#editingStranded?.key === key && this.#editingStranded.sequence === own) {
        this.#editingStranded = undefined;
      }
    };
  }

  /** Registers `settle` as `target`'s open composer's way to take the state a confirmed move left
   * at the place, and returns its unregister (#1384, #1401). The unregister removes only its own
   * registration, so a later composer's settle at the same place stands. */
  registerLandedSettle(target: NewThreadTarget, settle: (state: SavedUnsent) => void): () => void {
    const key = newThreadKey(target);
    this.#settled.set(key, settle);
    return () => {
      if (this.#settled.get(key) === settle) this.#settled.delete(key);
    };
  }

  /** Claims `target`'s stranded composer as the one a line click places (#1331): on its mount, on
   * focus, and on each edit, so the newest use wins whatever the composers' Unsent revisions are.
   * Returns the claim's sequence. */
  noteStrandedEdit(target: NewThreadTarget): number {
    const key = newThreadKey(target);
    this.#strandedClaims += 1;
    const sequence = this.#strandedClaims;
    this.#editingStranded = { key, sequence };
    this.#ownClaim.set(key, sequence);
    return sequence;
  }

  /** The saved state of the new review thread whose key is `key`, as the view last read or a composer last
   * saved it. A newer read wins over what a composer saved before it. */
  savedAt(key: string, view: ReadyFiles | undefined): SavedUnsent | undefined {
    const remote = view === undefined ? undefined : this.#remote(key, view);
    return this.#places.at(key, remote);
  }

  /** The read's saved state of the new review thread whose key is `key`. */
  #remote(key: string, view: ReadyFiles): SavedUnsent | undefined {
    return view.unsent.find((entry) => newThreadKey(entry.target) === key)?.saved;
  }

  /** Retires notes a ready read from `before` to `next` left outranked by dropping their entries
   * (#1425). */
  retireDropped(before: ReadyFiles, next: ReadyFiles): void {
    this.#places.retireDropped(
      (key) => this.#remote(key, before),
      (key) => this.#remote(key, next),
    );
  }

  /** The read's keys for `hasUnsentText`, with the noted ones. */
  keysOf(view: ReadyFiles | undefined): string[] {
    return this.#places.allKeys(view?.unsent.map((entry) => newThreadKey(entry.target)) ?? []);
  }

  /** Whether any noted or read place holds Unsent text. */
  anyText(view: ReadyFiles | undefined): boolean {
    return this.#places.anyText(this.keysOf(view), (key) => this.savedAt(key, view));
  }

  /** Drops a new diff's anchor and open composer. */
  resetOnNewDiff(): void {
    this.composer = undefined;
    this.#anchor = undefined;
  }

  /** Judges a landed answer's stranded places (#1334): on a ready answer, a place the answer holds
   * absent ends the wait, and a place whose merged saved state is a draft or empty has stopped
   * waiting. Either way its stored refusal goes, and an old dismissal of that place goes with it
   * (#1385). Absence ends the wait even over a local stranded note: absence carries no revision for
   * the merge to weigh, and a read issued after the note that omits the place means the Store no
   * longer holds it, as #1334 documents for refusals. A present entry the merged state still holds
   * as waiting — a local stranded note newer than a stale draft in the read — ends neither. A
   * non-ready answer says nothing about any place and deletes none. */
  judgeAnswer(answer: PrFiles | null | undefined): void {
    if (answer?.state !== "ready") return;
    for (const key of [...this.#placementProblem.keys(), ...this.#dismissedStranded]) {
      const remote = answer.unsent.find((one) => newThreadKey(one.target) === key)?.saved;
      if (remote !== undefined && needsPlacement(this.savedAt(key, answer))) continue;
      this.#placementProblem.delete(key);
      this.#dismissedStranded.delete(key);
    }
  }

  /** The target of a new review thread on line row `row`, or nothing when the row takes no comment. Expanded
   * lines take none. Side by side, `picked` is the half the number was clicked in: a removed line's number
   * sits on the left and an added line's on the right, and a context line counts as RIGHT from either side;
   * unified, the row's kind decides, as a removed line is LEFT and the rest RIGHT. */
  lineTarget(row: number, picked?: Column): LineTarget | undefined {
    const view = this.#host.view;
    if (view?.state !== "ready") return undefined;
    const diffRow = this.#host.row(row);
    let side: ReviewSide;
    let line: number;
    switch (diffRow?.kind) {
      case "added":
        side = "RIGHT";
        line = diffRow.new as number;
        break;
      case "removed":
        side = "LEFT";
        line = diffRow.old as number;
        break;
      case "context":
        side = "RIGHT";
        line = diffRow.new as number;
        break;
      default:
        return undefined;
    }
    if (picked === "left") side = "LEFT";
    else if (picked === "right") side = "RIGHT";
    if (diffRow?.kind === "context") side = "RIGHT";
    const file = view.files[fileOf(view.files, row)];
    if (file === undefined) return undefined;
    return { kind: "line", path: file.path, side, line, start: null, head: view.head };
  }

  /** Whether rows `one` and `other` are code rows of one hunk of one file, with the rows between them in
   * that hunk (#407). */
  #sameHunk(one: number, other: number): boolean {
    const [low, high] = one <= other ? [one, other] : [other, one];
    for (let row = low + 1; row < high; row++) {
      const kind = this.#host.row(row)?.kind;
      if (kind === undefined || kind === "file" || kind === "hunk") return false;
    }
    return true;
  }

  /** The range between two rows, whose clicked targets are `one` and `other`: its composer opens under the
   * lower row, and its target starts at the upper one (#407). */
  #range(
    one: { row: number; target: LineTarget },
    other: { row: number; target: LineTarget },
  ): { row: number; target: LineTarget } {
    const [first, last] = one.row < other.row ? [one, other] : [other, one];
    return {
      row: last.row,
      target: {
        kind: "line",
        path: last.target.path,
        side: last.target.side,
        line: last.target.line,
        start: { side: first.target.side, line: first.target.line },
        head: last.target.head,
      },
    };
  }

  /** The line side by side shows at `place` on `side`, with its target; nothing when that half is empty
   * or holds a note or a block that isn't a line (#407). */
  #sideLine(place: number, side: ReviewSide): { row: number; target: LineTarget } | undefined {
    const at = this.#host.layout.at(place) as {
      kind: string;
      removed?: number | null;
      added?: number | null;
      row?: number;
    };
    const index =
      at.kind === "pair" ? (side === "LEFT" ? at.removed : at.added) : at.kind === "row" ? at.row : null;
    if (index === null || index === undefined) return undefined;
    const target = this.lineTarget(index);
    return target === undefined ? undefined : { row: index, target };
  }

  /** The target for a range between `anchor` and `row`, whose clicked target is `target`, or nothing when
   * they are not in one hunk of one file, or side by side not on one side (#407). */
  #rangeFrom(
    anchor: { row: number; target: LineTarget },
    row: number,
    target: LineTarget,
  ): { row: number; target: LineTarget } | undefined {
    if (anchor.target.path !== target.path || !this.#sameHunk(anchor.row, row)) return undefined;
    if (anchor.row === row) return { row, target };
    if (this.#host.shownAs === "side-by-side") {
      if (anchor.target.side !== target.side) return undefined;
      const side = anchor.target.side;
      const fromPlace = this.#host.layout.placeOfRow(anchor.row) as number;
      const toPlace = this.#host.layout.placeOfRow(row) as number;
      const step = fromPlace < toPlace ? 1 : -1;
      for (let place = fromPlace + step; place !== toPlace; place += step) {
        const found = this.#sideLine(place, side);
        if (found !== undefined && found.target.side !== side) return undefined;
      }
    }
    return this.#range(anchor, { row, target });
  }

  /** The range a drag from `from` to `to` makes (#407): it stops at the last eligible line of the starting
   * hunk and file, and side by side before a line on another side. */
  #dragged(
    from: number,
    start: LineTarget,
    to: number,
    toPicked: Column | undefined,
  ): { row: number; target: LineTarget } {
    if (to === from) return { row: from, target: start };
    if (this.#host.shownAs === "side-by-side") {
      const fromPlace = this.#host.layout.placeOfRow(from) as number;
      const toPlace = this.#host.layout.placeOfRow(to) as number;
      if (fromPlace === toPlace) return { row: from, target: start };
      const step = toPlace > fromPlace ? 1 : -1;
      const stopBefore = this.lineTarget(to, toPicked)?.side !== start.side;
      let last = { row: from, target: start };
      for (let place = fromPlace + step; ; place += step) {
        if (place === toPlace && stopBefore) break;
        const found = this.#sideLine(place, start.side);
        if (found !== undefined) {
          if (!this.#sameHunk(from, found.row) || found.target.side !== start.side) break;
          last = found;
        }
        if (place === toPlace) break;
      }
      if (last.row === from) return last;
      return this.#range({ row: from, target: start }, last);
    }
    const step = to > from ? 1 : -1;
    let last = { row: from, target: start };
    for (let row = from + step; ; row += step) {
      const kind = this.#host.row(row)?.kind;
      if (kind === undefined || kind === "file" || kind === "hunk") break;
      if (kind !== "note") {
        // A code row of a hunk is commentable, so lineTarget has a target for this row.
        const at = this.lineTarget(row, row === to ? toPicked : undefined) as LineTarget;
        last = { row, target: at };
      }
      if (row === to) break;
    }
    if (last.row === from) return last;
    return this.#range({ row: from, target: start }, last);
  }

  /** Whether a click on row `row`'s line number offers anything: the composer, or placing stranded text
   * there (#420) while stranded text waits, or a writable Repository or Unsent text already saved there.
   * A line a waiting entry touches offers nothing (#1366): a click there places nothing and opens no
   * second composer (#1333), so it renders as plain text. A dismissed entry still touches its line
   * (#1385): dismissal hides its composer, not its hold on the line. */
  canOpenLine(row: number, readOnly: boolean, picked?: Column): boolean {
    const target = this.lineTarget(row, picked);
    if (target === undefined) return false;
    const waiting = this.#waiting;
    if (waiting.length === 0) return !readOnly || hasText(this.unsentFor(target));
    // A side-by-side pair shares one place, its two halves two rows: a waiting entry on either half's
    // line touches the whole place, so neither number is a button (#1366).
    const place = this.#host.layout.placeOfRow(row);
    const shown =
      place === undefined
        ? undefined
        : (this.#host.layout.at(place) as { kind: string; removed?: number | null; added?: number | null });
    const halves =
      shown?.kind === "pair"
        ? [shown.removed, shown.added].filter((half): half is number => half !== null && half !== undefined)
        : [];
    const touched =
      touchesEntry(waiting, target) ||
      halves.some((half) => {
        const at = this.lineTarget(half);
        return at !== undefined && touchesEntry(waiting, at);
      });
    return !touched && (!readOnly || hasText(this.unsentFor(target)) || this.stranded.length > 0);
  }

  /** Strands the Unsent text at `target` locally (#420): the core's changed-lines refusal marked it in the
   * Store, and this keeps the tab showing it waiting for placement until a read brings the mark back. A
   * stored stranding clears any stored placement refusal (#1334) and gives the inline composer up for
   * the stranded one; a stale note the guard drops leaves the held state, its refusal and any open
   * composer alone (#1372). */
  strandLocally(target: NewThreadTarget, saved: SavedUnsent) {
    if (!this.noteLineUnsent(target, saved)) return;
    const key = newThreadKey(target);
    this.#strandedLocal.set(key, target);
    this.#placementProblem.delete(key);
    this.closeComposer();
  }

  /** Hides the stranded composer for `target` in this tab, keeping its Unsent text (#420). The mark
   * lasts while the place waits: a read that ends the stranding, or a note that does, clears it
   * (#1385), and a restart shows the composer again. Its placement refusal clears with it (#1334).
   * The target is kept beside the mark so the line guard still resolves the place after a read
   * omits its entry (#1385). */
  dismissStranded(target: NewThreadTarget) {
    const key = newThreadKey(target);
    this.#dismissedStranded.add(key);
    this.#strandedLocal.set(key, target);
    this.#placementProblem.delete(key);
  }

  /** Places the stranded Unsent text of `entry` on `destination` at row `row` (#420): flushes the active
   * edit first, then asks the Store to move the text in one transaction, and opens the composer at the
   * new place only once the Store confirms. A refusal keeps both places and says why at the stranded
   * composer. Both waits can be overtaken, so the place is re-checked after the flush and judged again
   * when the answer lands. An ok answer has moved the text in the Store, so the tab takes its notes;
   * a refusal shows while the place waits for placement (#1334). */
  async placeStranded(
    entry: { target: NewThreadTarget; saved: SavedUnsent },
    destination: NewThreadTarget,
    row: number,
  ): Promise<void> {
    if (this.#placing) return;
    this.#placing = true;
    try {
      const key = newThreadKey(entry.target);
      const before = this.unsentFor(entry.target)?.revision;
      await this.#flushStranded.get(key)?.();
      const current = this.unsentFor(entry.target);
      // Cleared (or started checking) text has nothing to place: the stranded composer gives way.
      // A read that dropped the place while the flush ran leaves nothing to place there either (#1425).
      if (current === undefined || (current.state.kind !== "draft" && current.state.kind !== "stranded"))
        return;
      // The flush was overtaken: dismissed, or edited past the saved state the flush started from.
      // Send no move then; the next click places the text as it now stands. A flush that saved an
      // edit lands at the composer's current revision, the pass case here.
      if (this.#dismissedStranded.has(key) || current.revision !== before) return;
      const { revision } = current;
      const { body } = current.state;
      const answer = await moveUnsentText(
        {
          repository: this.#host.repository,
          kind: "new_thread",
          number: this.#host.number,
          target: entry.target,
        },
        {
          repository: this.#host.repository,
          kind: "new_thread",
          number: this.#host.number,
          target: destination,
        },
        revision,
      );
      if (answer.status === "error") {
        // The move kept both places. Say why only while this place still waits for placement and its
        // composer is still on show: a read that ended the stranding during the flight leaves no
        // refusal for a later stranding to inherit, and a dismissed composer shows none either, while
        // an edit during the move still earns its answer at the stranded composer.
        if (needsPlacement(this.unsentFor(entry.target)) && !this.#dismissedStranded.has(key)) {
          this.#placementProblem.set(key, answer.error.message);
        }
        return;
      }
      const landed = answer.data;
      // The Store moved the text, whatever happened during the flight: take the notes that say so, or
      // the tab disagrees with the Store until a later read. The dismissal mark clears with them, and
      // opening the destination composer is the one part that belongs to the moment: skip it when the
      // source composer was dismissed during the move, and `#showComposer` itself stays shut for a
      // stranded destination.
      const dismissed = this.#dismissedStranded.has(key);
      this.#placementProblem.delete(key);
      this.#dismissedStranded.delete(key);
      const tombstone: SavedUnsent & { state: Extract<UnsentState, { kind: "empty" }> } = {
        revision: revision + 1,
        state: { kind: "empty" },
      };
      // During the flight an edit can outrank the tombstone, so the guard drops the note. Or it can
      // sit at the tombstone's revision, so the note lands, the draft never follows it (`follow`
      // takes only newer revisions), and its pending save writes its text back over the cleared
      // source (#1384). Look at the editable text held at the source before noting. A draft or
      // stranded draft there is an edit from this flight. The Store's confirmed move outranks it.
      // The edit does not survive the move: the destination carries the text as it stood when the
      // move was asked, and nothing keeps the flight's revision of it. A `checking` state above
      // the tombstone is an uncertain send awaiting its read-back, not an edit, so it stays held;
      // at the tombstone it is stale-local and forces like the rest, as at the destination
      // (#1401). Force the tombstone at its own revision — the one the Store holds — and settle
      // the still-mounted composer's draft onto it, dropping its pending save and taking that
      // revision as its base (#1400).
      const held = this.unsentFor(entry.target);
      if (
        held !== undefined &&
        held.revision >= tombstone.revision &&
        held.state.kind !== "empty" &&
        !(held.state.kind === "checking" && held.revision > tombstone.revision)
      ) {
        this.forceNote(entry.target, tombstone);
      }
      this.noteLineUnsent(entry.target, tombstone);
      // The destination takes the same rule as the source (#1401): an edit handed over during the
      // flight, or a read that landed in it, can leave a local note at or above the landing the
      // Store confirmed. Above it, the guarded note drops; at it, the note lands but the
      // destination draft never follows it, so its pending save writes over the moved copy once
      // the Store's conditional save accepts it (#1400). The tab would show the local text over
      // the Store's confirmed landing either way. The Store's confirmed move outranks a held local
      // note, so force the moved text at the landing — the revision the Store itself holds — and
      // settle the still-mounted destination draft onto it, dropping its pending save. A
      // `checking` state above the landing is an uncertain send awaiting its read-back, not an
      // edit, so it stays held, as at the source (#1384). At or below the landing a `checking`
      // note is stale-local — left by a read during the flight whose check has since cleared — so
      // it forces like the rest; the guarded note would overwrite it without settling its draft,
      // whose `follow` no-ops at the landing's revision.
      const landedState: SavedUnsent & { state: Extract<UnsentState, { kind: "draft" }> } = {
        revision: landed,
        state: { kind: "draft", body, not_sent: false },
      };
      const heldDestination = this.unsentFor(destination);
      if (
        heldDestination !== undefined &&
        heldDestination.revision >= landed &&
        heldDestination.state.kind !== "empty" &&
        !(heldDestination.state.kind === "checking" && heldDestination.revision > landed)
      ) {
        this.forceNote(destination, landedState);
      } else {
        this.noteLineUnsent(destination, landedState);
      }
      if (!dismissed) {
        this.#anchor = undefined;
        this.showComposer(row, destination);
      }
    } finally {
      this.#placing = false;
    }
  }

  /** Shows the composer under row `row` for `target`, unless it is already open there, or the target is
   * stranded (#1333). The stranded composer above the file is the one place for that text. */
  showComposer(row: number, target: NewThreadTarget) {
    if (this.strandedAt(target)) return;
    if (this.composer?.row === row && sameTarget(this.composer.target, target)) return;
    this.#host.forgetMeasured(COMPOSER_ID);
    this.#host.forgetEditReveal();
    this.#host.closeOthers();
    this.composer = { row, target };
  }

  /** Whether `target` is stranded, waiting for placement (#1333): dismissed just as much, since the
   * text stays stranded in the Store (#1385). Its composer above the file is the only one for that
   * text, so no inline composer opens for the same target. */
  strandedAt(target: NewThreadTarget): boolean {
    return this.#waiting.some((entry) => sameTarget(entry.target, target));
  }

  /** Whether either end line of `target` is a stranded single-line target (#1333). The test runs
   * against the stranded entries' own targets, so a range that starts or ends on a stranded draft's
   * line is refused, as a click on that line is. Head plays no part: a stranded entry keeps its former
   * head while a row's target is built at the view's, so exact-target equality would miss the own line
   * after a push (#1366). */
  touchesStranded(target: LineTarget): boolean {
    return touchesEntry(this.#waiting, target);
  }

  /** The stranded entry a line click places (#1331): the composer from `#editingStranded`, the one
   * the user used last, when one waits; otherwise the single waiting entry, which is also the only
   * choice in a Read-only Repository, whose composers take no edit and claim only on mount.
   * Clicking the claimed entry's own line places nothing, as it did before #1331: the text already
   * sits at that anchor, and the stranded composer above the file is the one place for that text
   * (#1333). With several waiting and none claimed, the click places nothing. */
  toPlace(target: LineTarget, readOnly = false) {
    const entries = this.stranded;
    const editingKey = this.#editingStranded?.key;
    const editing =
      editingKey === undefined
        ? undefined
        : entries.find((entry) => newThreadKey(entry.target) === editingKey);
    // The own-line exemption is head-aside (#1366): a drag or click can still reach the row through a
    // range gesture, and the entry keeps its former head while `target` is built at the view's, so
    // exact-target equality would place the text back onto its own line.
    if (editing !== undefined) {
      return touchesEntry([editing], target) ? undefined : editing;
    }
    if (readOnly) {
      return entries.find((entry) => !touchesEntry([entry], target));
    }
    if (entries.length !== 1) return undefined;
    // Length one gives the entry; the assertion answers the type checker, which indexes unchecked.
    const only = entries[0]!;
    return touchesEntry([only], target) ? undefined : only;
  }

  /** Opens the composer under row `row`, unless it is already open there. `picked` is the half a
   * side-by-side number was clicked in, which says the target's side. With `shift`, it extends a range
   * from the last commentable line clicked, or starts a single-line anchor where they are not in one hunk
   * of one file or side by side not on one side (#407). */
  openLine(row: number, readOnly = false, picked?: Column, shift = false) {
    const target = this.lineTarget(row, picked);
    if (target === undefined) return;
    // A plain click on a commentable line places stranded text there, on that single line (#420); a
    // range gesture (Shift, drag) opens a fresh composer as usual. It places the stranded text whose
    // composer the user is using, or the only waiting one (#1331).
    if (!shift) {
      const entry = this.toPlace(target, readOnly);
      if (entry !== undefined) {
        void this.placeStranded(entry, target, row);
        return;
      }
    }
    let chosen: LineTarget = target;
    let at = row;
    let nextAnchor: { row: number; target: LineTarget } | undefined = { row, target };
    if (shift && this.#anchor !== undefined) {
      const extended = this.#rangeFrom(this.#anchor, row, target);
      if (extended !== undefined) {
        chosen = extended.target;
        at = extended.row;
        nextAnchor = undefined;
      }
    }
    if (readOnly && !hasText(this.unsentFor(chosen))) return;
    // A stranded line has its composer above the file (#1333): a click on it, or a Shift-range that
    // starts or ends on it, opens no inline composer, which would share the stranded draft's Unsent
    // place. The click still moves the anchor, as a plain click does, so a later Shift-click ranges
    // from this line.
    if (this.touchesStranded(chosen)) {
      this.#anchor = { row, target };
      return;
    }
    if (nextAnchor !== undefined) this.#anchor = nextAnchor;
    this.showComposer(at, chosen);
  }

  /** Opens the composer for a drag from the line number row `from` to row `to` (#407). The range stops at
   * the last eligible line in the starting hunk and file, and side by side on one side. */
  dragLines(
    from: number,
    fromPicked: Column | undefined,
    to: number,
    toPicked: Column | undefined,
    readOnly = false,
  ) {
    const start = this.lineTarget(from, fromPicked);
    if (start === undefined) return;
    // While stranded text waits, a drag's press on a line number places it on that single line (#420),
    // as a click does, placing the same stranded text a click would (#1331). A drag to other lines
    // still opens a range composer.
    if (from !== to) {
      const entry = this.toPlace(start, readOnly);
      if (entry !== undefined) {
        void this.placeStranded(entry, start, from);
        return;
      }
    }
    const dragged = this.#dragged(from, start, to, toPicked);
    if (readOnly && !hasText(this.unsentFor(dragged.target))) return;
    // A drag on a stranded line, or whose range starts or ends on one, opens no inline composer
    // (#1333), as a click on that line does not. The drag still moves the anchor to its start, as a
    // drag that opened a composer does.
    if (this.touchesStranded(dragged.target)) {
      this.#anchor = { row: from, target: start };
      return;
    }
    this.#anchor = { row: from, target: start };
    this.showComposer(dragged.row, dragged.target);
  }

  /** Closes the composer under the diff's rows, keeping its Unsent text. */
  closeComposer() {
    this.#host.forgetMeasured(COMPOSER_ID);
    this.composer = undefined;
  }

  /** The saved state of new review thread `target`, as the view last read or a composer last saved it. */
  unsentFor(target: NewThreadTarget): SavedUnsent | undefined {
    const view = this.#host.view;
    return this.savedAt(newThreadKey(target), view?.state === "ready" ? view : undefined);
  }

  /** Keeps the saved state a composer handed over before a read brings it back in the view. A note
   * older than the merged state this reader answers with is dropped (#1372). A stored note that is
   * itself no longer stranded text ends that place's wait, so its stored refusal goes with it
   * (#1334); a dropped note changes nothing, so its refusal stays. No answer reaches this site, so
   * it judges the note it stored; `ask` judges the landed answer. */
  noteLineUnsent(target: NewThreadTarget, saved: SavedUnsent): boolean {
    const key = newThreadKey(target);
    const stored = this.#places.note(key, saved, this.unsentFor(target));
    // A place that stops waiting ends its dismissal too (#1385): a later stranding of the same
    // place shows its composer again rather than inheriting an old Cancel.
    if (stored && !needsPlacement(saved)) {
      this.#placementProblem.delete(key);
      this.#dismissedStranded.delete(key);
    }
    // A note can strand the open composer's own target (#1333): settle it here, where the saved
    // state changes, so no hidden composer later resurrects beside the stranded one.
    this.settleComposer();
    return stored;
  }

  /** Forces `saved` — the state a confirmed move left at `target`, at the revision the Store
   * itself holds — over whatever a during-flight edit or read left there, and settles the open
   * composer's draft onto it (#1384, #1401). The bookkeeping is `noteLineUnsent`'s, minus the
   * guard the force exists to pass: a place that stops waiting ends its dismissal and refusal, an
   * inline composer stranded by the note closes, and the draft drops its pending save and takes
   * `saved.revision` as its base, so its next save goes out from the revision the Store holds
   * (#1400). Never for a composer's own handover: `noteLineUnsent` is that. Only a tombstone or
   * a landed draft is ever forced — the two callers in `placeStranded` — so `saved` never waits
   * for placement and the place's dismissal and refusal always end with the force. */
  forceNote(
    target: NewThreadTarget,
    saved: SavedUnsent & { state: Extract<UnsentState, { kind: "empty" } | { kind: "draft" }> },
  ) {
    const key = newThreadKey(target);
    this.#places.set(key, saved);
    this.#placementProblem.delete(key);
    this.#dismissedStranded.delete(key);
    // Settle the draft before closing an inline composer the note strands: unmounting that
    // composer flushes its pending save, which the settle has just dropped.
    this.#settled.get(key)?.(saved);
    this.settleComposer();
  }

  /** Closes the inline composer when its target is stranded (#1333). The stranded composer above
   * the file is the one place for that text; a composer left set would disagree with the tab and
   * could reappear when the stranded entry leaves. */
  settleComposer() {
    if (this.composer !== undefined && this.strandedAt(this.composer.target)) this.closeComposer();
  }

  /** Stranded drafts on files the current diff no longer has, which the tab shows above the diff (#420). */
  get orphanStranded(): { target: NewThreadTarget; saved: SavedUnsent }[] {
    return this.stranded.filter((entry) => entry.file === undefined);
  }
}
