// The word picked in the diff and the keyboard caret on it (#437, #839, #1236, #1240): a double-click
// picks a word for Go to definition, the caret moves through code lines, and the picked symbol's other
// occurrences highlight. The Files tab owns the diff and layout this reads, and the file view over it.
import { diffKey } from "./diff-ends";
import type { DiffLayout } from "./diff-layout";
import { HighlightState } from "./highlights.svelte";
import { fileOf } from "./line-composer.svelte";
import type { JumpDestination } from "./file-pages";
import {
  columnOfOffset,
  offsetAtColumn,
  samePickedLine,
  stepOffset,
  wordAt,
  type Caret,
  type Column,
  type Occurrence,
  type Pick,
  type Picked,
  type PickedLine,
  type Side,
} from "./pick";
import type {
  DiffEnd,
  DiffFile_Serialize as DiffFile,
  DiffRow_Serialize as DiffRow,
  HeadLine,
  PrFiles_Serialize as PrFiles,
} from "$lib/data/bindings";

/** A diff the tab shows, from its merge base to its head. */
type Ready = Extract<PrFiles, { state: "ready" }>;

/** A line of code the keyboard caret can sit on, with its displayed text and lookup identity (#1240). */
type CodeTarget = {
  at: PickedLine;
  column: Column;
  text: string;
  file: number;
  side: Side;
  line: number;
};

/** Result of inspecting a diff layout place for the keyboard caret (#1240). */
type PlaceCheck = { kind: "code"; target: CodeTarget } | { kind: "skip" } | { kind: "unloaded"; row: number };

/** A keyboard caret move waiting for an unread chunk to arrive (#1240). */
type PendingMove =
  | {
      kind: "horizontal";
      step: 1 | -1;
      chunk: number;
      origin: { at: PickedLine; place: number; column: Column; offset: number };
    }
  | { kind: "vertical"; from: number; step: 1 | -1; column: Column; preferred: number; chunk: number };

/** Rows asked for at a time, as the diff prototype found best. */
export const CHUNK = 512;

/** Whether a stored side-by-side column matches the rendered column (null matches either side). */
function columnMatches(stored: Column, rendered: Column): boolean {
  return stored === null || rendered === null || stored === rendered;
}

/** Whether two diff picks name the exact same symbol position. */
function samePickedWord(one: Pick | undefined, other: Pick | undefined): boolean {
  return (
    one !== undefined &&
    other !== undefined &&
    one.file === other.file &&
    one.side === other.side &&
    one.line === other.line &&
    one.start === other.start &&
    one.end === other.end
  );
}

/** Whether `row` shows code on `side`: a removed row is at the base, an added row at the head, and a context
 * row on both. */
export function rowMatchesSide(row: DiffRow, side: DiffEnd): boolean {
  if (row.kind === "context") return true;
  return side === "base" ? row.kind === "removed" : row.kind === "added";
}

/** The path of `file` on `side`: its old path at the base for a rename, and its path otherwise. */
export function pathOf(file: DiffFile, side: DiffEnd): string {
  return side === "base" ? (file.old_path ?? file.path) : file.path;
}

/** The slice of the Files tab the pick and caret read and move: the diff on show, its layout, and the
 * file view over it. */
export interface DiffPickHost {
  /** The diff on show, or why it isn't there yet. */
  readonly view: PrFiles | null | undefined;
  /** The layout of the diff on show. */
  readonly layout: DiffLayout;
  /** The view the tab shows diffs in. */
  readonly shownAs: string;
  /** The loaded row of the diff at `row`. */
  row(row: number): DiffRow | undefined;
  /** Line `line` at the head of file `file`, held or blank. */
  line(file: number, line: number): HeadLine;
  /** The held line `file:line` of an expanded gap, when the core sent it. */
  heldLine(key: string): HeadLine | undefined;
  /** Asks for the rows at `places`, so a pending move can finish when they come. */
  need(first: number, last: number): void;
  /** Sets where the tab scrolls next: a reveal of a place, as the caret moves set it. */
  setJump(next: JumpDestination | undefined): void;
  /** The repository whose PR the diff is of. */
  readonly repository: string;
  /** Whether this tab has stopped listening, so a highlight reply no longer lands. */
  readonly stopped: boolean;
  /** The diff's key, which names the diff a highlight request was made on. */
  diffKeyOf(view: PrFiles | null | undefined): string | undefined;
  /** Cancels a pick waiting on a chunk in the file view over the diff. */
  cancelFileViewPick(): void;
}

/** The picked word, the keyboard caret and the symbol highlights in the diff. */
export class DiffPick {
  /** The word the user picked in the diff `view` shows. */
  #pick = $state.raw<Pick>();
  /** The keyboard caret in the diff `view` shows, kept between words and across short lines (#1240). */
  #caret = $state.raw<Caret>();
  /** A keyboard caret move waiting for an unread chunk (#1240). */
  #pendingMove: PendingMove | undefined;
  /** Other occurrences of the word picked in the diff, from the language server (#839). */
  readonly #highlights = new HighlightState<{ file: number; side: Side }>();
  /** A diff pick waiting for its row's chunk to arrive (#1236, #1238). */
  #pendingPick: { at: { kind: "row"; row: number }; side: DiffEnd; offset: number } | undefined;

  readonly #host: DiffPickHost;

  constructor(host: DiffPickHost) {
    this.#host = host;
  }

  /** The word the user picked. A newer diff drops it, as its rows are other lines. */
  get picked(): Pick | undefined {
    return this.#pick;
  }

  /** The keyboard caret in the diff, even on punctuation, whitespace or an empty line (#1240). */
  get caret(): Caret | undefined {
    return this.#caret;
  }

  /** Drops a new diff's pick, caret, pending move and highlights. */
  resetOnNewDiff(): void {
    this.#pick = undefined;
    this.#caret = undefined;
    this.#pendingPick = undefined;
    this.#pendingMove = undefined;
    this.#highlights.clear();
  }

  /** Clears the symbol occurrences, as the tab stops hearing the core. */
  clearOccurrences(): void {
    this.#highlights.clear();
  }

  /** Whether a pick destination waits for its row's chunk to arrive. */
  get hasPendingPick(): boolean {
    return this.#pendingPick !== undefined;
  }

  /** Clears the pending destinations awaiting an unread chunk, as a move or a view change leaves them. */
  clearPending(): void {
    this.#pendingPick = undefined;
    this.#pendingMove = undefined;
  }

  /** Clears only the pending pick awaiting an unread chunk, as a view change leaves it (#1238). */
  clearPendingPick(): void {
    this.#pendingPick = undefined;
  }

  /** Clears only the pending caret move awaiting an unread chunk, as a collapse leaves it. */
  clearPendingMove(): void {
    this.#pendingMove = undefined;
  }

  /** Whether the pending pick's row sits in file `file`, so collapsing that file can clear it. */
  pendingPickInFile(file: number, files: readonly { row: number }[]): boolean {
    const pending = this.#pendingPick;
    return pending !== undefined && files.findLastIndex((one) => one.row < pending.at.row) === file;
  }

  /** Clears the pending pick when its row sits in file `file`. */
  clearPendingPickInFile(file: number, files: readonly { row: number }[]): void {
    if (this.pendingPickInFile(file, files)) this.#pendingPick = undefined;
  }

  /** The pending pick waiting for `chunk`, when its row arrived with that chunk. */
  pendingPickFor(
    chunk: number,
  ): { at: { kind: "row"; row: number }; side: DiffEnd; offset: number } | undefined {
    const pending = this.#pendingPick;
    return pending !== undefined && Math.floor(pending.at.row / CHUNK) === chunk ? pending : undefined;
  }

  /** Clears the pending pick for `chunk` once its row arrived. */
  takePendingPick(chunk: number): void {
    if (this.pendingPickFor(chunk) !== undefined) this.#pendingPick = undefined;
  }

  /** Restores a pick from a saved diff stop, syncing its caret and highlights (#1236). */
  restorePick(pick: Pick): void {
    this.#pendingPick = undefined;
    this.#pendingMove = undefined;
    this.#pick = pick;
    const view = this.#host.view;
    const line = view?.state === "ready" ? this.pickable(view, pick.at) : undefined;
    this.#caret =
      pick.caret === null
        ? undefined
        : {
            at: pick.at,
            column: pick.column,
            offset: pick.caret,
            preferred: line === undefined ? pick.caret : columnOfOffset(line.text, pick.caret),
          };
    this.#refreshHighlights();
  }

  /** Picks the word at `offset` on `at` for `side`, or once its row's chunk arrives (#1236, #1238). */
  pickAt(at: PickedLine, side: DiffEnd, offset: number) {
    this.#pickAt(at, side, offset);
  }

  /** The side-by-side column for `side`, or null in the unified view. */
  columnFor(side: DiffEnd): Column {
    return this.#columnFor(side);
  }

  /** Completes a pending caret move once its chunk arrives (#1240). */
  resumePendingMove(view: Ready, chunk: number) {
    this.#resumePendingMove(view, chunk);
  }

  /** Picks the word at offset `offset` of the line `at` shows in `column`, selected for a double-click, and
   * returns the pick. With no word there, or no line the core has sent, it drops the pick. A single-click
   * pick places the caret for the next keypress (#1240). */
  pickWord(at: PickedLine, column: Column, offset: number, selected: boolean): Pick | undefined {
    this.#pendingPick = undefined;
    this.#pendingMove = undefined;
    const before = this.#pick;
    const view = this.#host.view;
    const line = view?.state === "ready" ? this.pickable(view, at) : undefined;
    const word = line && wordAt(line.text, offset);
    this.#pick =
      line === undefined || word === undefined
        ? undefined
        : {
            at,
            column,
            file: line.file,
            side: line.side,
            line: line.line,
            word: line.text.slice(word.start, word.end),
            start: word.start,
            end: word.end,
            caret: selected ? null : offset,
          };
    this.#caret =
      line === undefined || word === undefined || selected
        ? undefined
        : { at, column, offset, preferred: columnOfOffset(line.text, offset) };
    if (!(selected && samePickedWord(before, this.#pick))) this.#refreshHighlights();
    return this.#pick;
  }

  dropPick() {
    this.#pendingPick = undefined;
    this.#pendingMove = undefined;
    this.#pick = undefined;
    this.#caret = undefined;
    this.#highlights.clear();
  }

  /** Clears any destination word pick waiting on an unread chunk, as when leaving the Files tab (#1238). */
  cancelPendingPick() {
    this.#pendingPick = undefined;
    this.#pendingMove = undefined;
    this.#host.cancelFileViewPick();
  }

  /** Moves the keyboard caret through displayed code lines, or places it at the start of the first visible
   * code line when there is no caret or visible pick (#1240). Returns `"scroll"` when neither exists and no
   * code line is visible in `visible`, so vertical arrows fall back to scrolling the viewport. */
  moveCaret(
    direction: "left" | "right" | "up" | "down",
    visible: { first: number; last: number },
  ): "moved" | "scroll" | "none" {
    const view = this.#host.view;
    if (view?.state !== "ready") return "none";
    const origin = this.#caretOrigin(view, visible);
    if (origin === undefined) return this.#placeInitialCaret(view, direction, visible);
    if (direction === "left" || direction === "right") {
      return this.#moveHorizontal(view, origin, direction === "right" ? 1 : -1);
    }
    return this.#moveVertical(
      view,
      origin.place,
      origin.column,
      origin.preferred,
      direction === "down" ? 1 : -1,
    );
  }

  /** The starting caret position for a keyboard move: the existing caret (even off screen), else the current
   * pick if it is visible (#1240). */
  #caretOrigin(
    view: Ready,
    visible: { first: number; last: number },
  ): { at: PickedLine; place: number; column: Column; offset: number; preferred: number } | undefined {
    const caret = this.#caret;
    if (caret !== undefined) {
      const place = this.#host.layout.placeOf(caret.at);
      if (place !== undefined) {
        return {
          at: caret.at,
          place,
          column: this.#resolvedColumn(caret.at, caret.column),
          offset: caret.offset,
          preferred: caret.preferred,
        };
      }
    }
    const pick = this.#pick;
    if (pick !== undefined) {
      const place = this.#host.layout.placeOf(pick.at);
      if (place !== undefined && place >= visible.first && place <= visible.last) {
        const line = this.pickable(view, pick.at);
        return {
          at: pick.at,
          place,
          column: this.#resolvedColumn(pick.at, pick.column),
          offset: pick.start,
          preferred: line === undefined ? pick.start : columnOfOffset(line.text, pick.start),
        };
      }
    }
    return undefined;
  }

  /** Places the caret at column 0 of the first visible code line, or asks vertical arrows to scroll when no
   * code line is visible (#1240). */
  #placeInitialCaret(
    view: Ready,
    direction: "left" | "right" | "up" | "down",
    visible: { first: number; last: number },
  ): "moved" | "scroll" | "none" {
    const first = Math.max(0, visible.first);
    const last = Math.min(this.#host.layout.count - 1, visible.last);
    for (let place = first; place <= last; place++) {
      const check = this.#codeAt(view, place, "initial");
      if (check.kind === "code") {
        this.#setCaret(check.target, 0, 0);
        this.#host.setJump({ reveal: place });
        return "moved";
      }
    }
    return direction === "up" || direction === "down" ? "scroll" : "none";
  }

  /** Moves the caret one character left or right within its line, stopping at the line's ends (#1240). */
  #moveHorizontal(
    view: Ready,
    origin: { at: PickedLine; place: number; column: Column; offset: number },
    step: 1 | -1,
  ): "moved" {
    const line = this.pickable(view, origin.at);
    if (line === undefined) {
      const row = (origin.at as { kind: "row"; row: number }).row;
      this.#pendingMove = { kind: "horizontal", step, chunk: Math.floor(row / CHUNK), origin };
      this.#host.need(origin.place, origin.place);
      this.#host.setJump({ reveal: origin.place });
      return "moved";
    }
    const next = stepOffset(line.text, origin.offset, step);
    const preferred = columnOfOffset(line.text, next);
    this.#setCaret({ at: origin.at, column: origin.column, ...line }, next, preferred);
    this.#host.setJump({ reveal: origin.place });
    return "moved";
  }

  /** Moves the caret to the next displayed code line up or down, keeping `preferred` across short lines and
   * staying on `column` in split mode (#1240). */
  #moveVertical(view: Ready, fromPlace: number, column: Column, preferred: number, step: 1 | -1): "moved" {
    const count = this.#host.layout.count;
    for (let place = fromPlace + step; place >= 0 && place < count; place += step) {
      const check = this.#codeAt(view, place, column);
      if (check.kind === "skip") continue;
      if (check.kind === "unloaded") {
        this.#pendingMove = {
          kind: "vertical",
          from: place - step,
          step,
          column,
          preferred,
          chunk: Math.floor(check.row / CHUNK),
        };
        this.#host.need(place, place);
        this.#host.setJump({ reveal: place });
        return "moved";
      }
      const offset = offsetAtColumn(check.target.text, preferred);
      this.#setCaret(check.target, offset, preferred);
      this.#host.setJump({ reveal: place });
      return "moved";
    }
    this.#pendingMove = undefined;
    this.#host.setJump({ reveal: fromPlace });
    return "moved";
  }

  /** Completes a pending caret move once its chunk arrives (#1240). */
  #resumePendingMove(view: Ready, chunk: number) {
    const move = this.#pendingMove;
    if (move === undefined || move.chunk !== chunk) return;
    this.#pendingMove = undefined;
    if (move.kind === "horizontal") this.#moveHorizontal(view, move.origin, move.step);
    else this.#moveVertical(view, move.from, move.column, move.preferred, move.step);
  }

  /** Resolves `stored` for the active diff view: null unified, left for a removed row side by side, and
   * right for a two-sided line when no side was stored (#1240). */
  #resolvedColumn(at: PickedLine, stored: Column): Column {
    if (this.#host.shownAs === "unified") return null;
    if (stored !== null) return stored;
    return at.kind === "row" && this.#host.row(at.row)?.kind === "removed" ? "left" : "right";
  }

  /** Inspects layout `place` for the keyboard caret on `column`, or `"initial"` for initial placement
   * (preferring the right side on two-sided rows) (#1240). */
  #codeAt(view: Ready, place: number, column: Column | "initial"): PlaceCheck {
    const shown = this.#host.layout.at(place);
    if (shown.kind === "line") {
      const col: Column =
        this.#host.shownAs === "side-by-side" ? (column === "initial" ? "right" : column) : null;
      return {
        kind: "code",
        target: {
          at: { kind: "line", file: shown.file, line: shown.new },
          column: col,
          text: this.#host.line(shown.file, shown.new).text,
          file: shown.file,
          side: "head",
          line: shown.new,
        },
      };
    }
    if (shown.kind === "pair") {
      if (column === "initial") {
        if (shown.added !== null) {
          const right = this.#rowTarget(view, shown.added, "right");
          if (right.kind !== "skip") return right;
        }
        return shown.removed === null ? { kind: "skip" } : this.#rowTarget(view, shown.removed, "left");
      }
      const row = column === "left" ? shown.removed : shown.added;
      return row === null ? { kind: "skip" } : this.#rowTarget(view, row, column);
    }
    if (shown.kind === "row") {
      if (
        this.#host.layout.fileAt(shown.row) !== undefined ||
        this.#host.layout.gapAt(shown.row) !== undefined
      ) {
        return { kind: "skip" };
      }
      const col: Column =
        this.#host.shownAs === "side-by-side" ? (column === "initial" ? "right" : column) : null;
      return this.#rowTarget(view, shown.row, col);
    }
    return { kind: "skip" };
  }

  /** Inspects diff row `row` as a caret target on `column` (#1240). */
  #rowTarget(view: Ready, row: number, column: Column): PlaceCheck {
    const data = this.#host.row(row);
    if (data === undefined) return { kind: "unloaded", row };
    if (data.kind === "removed") {
      return {
        kind: "code",
        target: {
          at: { kind: "row", row },
          column,
          text: data.text,
          file: fileOf(view.files, row),
          side: "base",
          line: data.old,
        },
      };
    }
    if (data.kind === "added" || data.kind === "context") {
      return {
        kind: "code",
        target: {
          at: { kind: "row", row },
          column,
          text: data.text,
          file: fileOf(view.files, row),
          side: "head",
          line: data.new,
        },
      };
    }
    return { kind: "skip" };
  }

  /** Places the caret on `target` at UTF-16 `offset` with `preferred` character column, syncing the word
   * pick when on an identifier and clearing it on punctuation, whitespace or an empty line (#1240). */
  #setCaret(target: CodeTarget, offset: number, preferred: number) {
    this.#pendingPick = undefined;
    this.#pendingMove = undefined;
    this.#caret = { at: target.at, column: target.column, offset, preferred };
    const before = this.#pick;
    const word = wordAt(target.text, offset);
    this.#pick =
      word === undefined
        ? undefined
        : {
            at: target.at,
            column: target.column,
            file: target.file,
            side: target.side,
            line: target.line,
            word: target.text.slice(word.start, word.end),
            start: word.start,
            end: word.end,
            caret: offset,
          };
    if (!samePickedWord(before, this.#pick)) this.#refreshHighlights();
  }

  /** Requests symbol occurrence highlights for the diff's current pick (#839). */
  #refreshHighlights() {
    const pick = this.#pick;
    const view = this.#host.view;
    const file = pick !== undefined && view?.state === "ready" ? view.files[pick.file] : undefined;
    if (pick === undefined || view?.state !== "ready" || file === undefined) {
      this.#highlights.clear();
      return;
    }
    const key = diffKey(view);
    void this.#highlights.ask(
      {
        repository: this.#host.repository,
        base: view.base,
        head: view.head,
        path: pathOf(file, pick.side),
        side: pick.side,
        line: pick.line,
        column: pick.start,
      },
      { file: pick.file, side: pick.side },
      () =>
        !this.#host.stopped &&
        this.#host.diffKeyOf(this.#host.view) === key &&
        samePickedWord(this.#pick, pick),
    );
  }

  /** Other occurrences of the picked symbol on the diff line `at` in `column`, with `old` as the base line
   * number of an expanded gap line (#839). */
  occurrencesIn(at: PickedLine, column: Column, old?: number): readonly Occurrence[] {
    const current = this.#highlights.current;
    const view = this.#host.view;
    if (current === undefined || view?.state !== "ready") return [];
    const { file, side } = current.meta;
    const line = this.#occurrenceLine(view, at, column, side, file, old);
    return line === undefined ? [] : (current.byLine.get(line) ?? []);
  }

  /** The 1-based line number in `side` that diff line `at` in `column` maps to, if it belongs to `file`. */
  #occurrenceLine(
    view: Ready,
    at: PickedLine,
    column: Column,
    side: Side,
    file: number,
    old: number | undefined,
  ): number | undefined {
    if (at.kind === "line") {
      if (at.file !== file) return undefined;
      return side === "base"
        ? column === "right"
          ? undefined
          : old
        : column === "left"
          ? undefined
          : at.line;
    }
    if (fileOf(view.files, at.row) !== file) return undefined;
    const row = this.#host.row(at.row);
    if (row?.kind === "removed") return side === "base" ? row.old : undefined;
    if (row?.kind === "added") return side === "head" ? row.new : undefined;
    if (row?.kind === "context") {
      return side === "base"
        ? column === "right"
          ? undefined
          : row.old
        : column === "left"
          ? undefined
          : row.new;
    }
    return undefined;
  }

  /** Picks the word at `offset` on `at` for `side`, or once its row's chunk arrives if it hasn't been read
   * yet (#1236, #1238). */
  #pickAt(at: PickedLine, side: DiffEnd, offset: number) {
    this.#pendingPick = undefined;
    if (at.kind === "row") {
      const row = this.#host.row(at.row);
      if (row === undefined) {
        this.dropPick();
        this.#pendingPick = { at, side, offset };
        return;
      }
      if (!rowMatchesSide(row, side)) {
        this.dropPick();
        return;
      }
    }
    this.pickWord(at, this.#columnFor(side), offset, false);
  }

  /** The side-by-side column for `side`, or null in the unified view. */
  #columnFor(side: DiffEnd): Column {
    return this.#host.shownAs === "side-by-side" ? (side === "base" ? "left" : "right") : null;
  }

  /** The pick's place in the line `at` shows in `column`, if the pick is on that line. A pick made unified
   * shows on both halves of a line of context side by side. */
  pickedIn(at: PickedLine, column: Column): Picked | undefined {
    const pick = this.picked;
    if (pick === undefined || !samePickedLine(at, pick.at) || !columnMatches(pick.column, column))
      return undefined;
    return { start: pick.start, end: pick.end, caret: pick.caret };
  }

  /** Whether the code line `at` shows in `column` takes the line tint (#1257): the caret's line, or the
   * picked word's while a double-click leaves the caret off. A unified pick or caret maps to its side in
   * side-by-side view as a move does (#1240). */
  tintedIn(at: PickedLine, column: Column): boolean {
    const caret = this.#caret;
    if (caret !== undefined) {
      return samePickedLine(at, caret.at) && this.#resolvedColumn(caret.at, caret.column) === column;
    }
    const pick = this.#pick;
    return (
      pick !== undefined &&
      samePickedLine(at, pick.at) &&
      this.#resolvedColumn(pick.at, pick.column) === column
    );
  }

  /** The keyboard caret's UTF-16 offset in the line `at` shows in `column`, if the caret sits on that line
   * (#1240). */
  caretIn(at: PickedLine, column: Column): number | undefined {
    const caret = this.#caret;
    if (caret === undefined || !samePickedLine(at, caret.at) || !columnMatches(caret.column, column))
      return undefined;
    return caret.offset;
  }

  /** The text of the line `at` shows, with where a lookup finds it, if it's a line of code the core sent. */
  pickable(
    view: Ready,
    at: PickedLine,
  ): { text: string; file: number; side: Side; line: number } | undefined {
    if (at.kind === "line") {
      const held = this.#host.heldLine(`${String(at.file)}:${String(at.line)}`);
      return held && { text: held.text, file: at.file, side: "head", line: at.line };
    }
    const row = this.#host.row(at.row);
    const file = fileOf(view.files, at.row);
    if (row?.kind === "removed") return { text: row.text, file, side: "base", line: row.old };
    if (row?.kind === "added" || row?.kind === "context")
      return { text: row.text, file, side: "head", line: row.new };
    return undefined;
  }
}
