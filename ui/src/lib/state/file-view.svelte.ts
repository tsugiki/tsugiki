// The file view (#453): Go to definition into a file the PR doesn't change opens that file read-only over the
// Files tab, at the hit's commit, with the hit's line marked. Its lines come a chunk at a time, as the
// Definition peek's code does, so a big file opens without the window waiting for all of it. The user follows
// symbols inside it as in the diff (#457): Go to definition from it lands in it, in another file view or in
// the diff, and the Definition peek opens under one of its lines.

import type { DiffEnd, FileChange, Hit, Place } from "$lib/data/bindings";
import type { FilesMode } from "./file-pages";
import type { CodePick, HitCode } from "./hit-code.svelte";
import type { Pick, PickedLine } from "./pick";
import { sameStop, type Stop } from "./workbench.svelte";

/** A place in a file of the Repository, at a commit. */
type InRepository = Extract<Place, { kind: "repository" }>;

/** A hit in a file of the Repository. */
export type RepositoryHit = Hit & { place: InRepository };

/** Whether `hit` is in a file of the Repository, and not one on disk outside it. */
export function inRepository(hit: Hit): hit is RepositoryHit {
  return hit.place.kind === "repository";
}

/** The file a hit is in, at the hit's commit, its lines, and the line the view marks. */
export class FileView {
  readonly place: InRepository;
  readonly code: HitCode;
  /** The line the view marks, counted from 1: the hit's line it opened on, then the line Go to definition
   * last landed on in it (#457). Each landing is a new one, so the view scrolls to it again on the same
   * line. */
  landing = $state.raw<{ line: number }>({ line: 1 });

  constructor(place: InRepository, line: number, code: HitCode) {
    this.place = place;
    this.code = code;
    this.landing = { line };
  }

  /** Lands on line `line`, marking it and scrolling to it from wherever the user left it (#457, #1238).
   * With `column`, in UTF-16 code units, the caret moves to the word there (or once its chunk arrives) so
   * the next `F12` looks up from it. Without `column`, as for a search match, any pending pick clears and
   * the current pick stays. */
  land(line: number, column?: number) {
    this.code.scrollTop = undefined;
    if (column !== undefined) this.code.pickAt(line, column);
    else this.code.cancelPendingPick();
    this.landing = { line };
  }

  /** Restores a history stop inside this file view: its marked line, caret and scroll position (#1236). */
  restore(spot: FileSpot) {
    this.code.scrollTop = spot.scrollTop;
    if (spot.caret?.kind === "pick") this.code.restorePick(spot.caret.pick);
    else if (spot.caret?.kind === "column") this.code.pickAt(spot.line, spot.caret.column);
    else this.code.dropPick();
    this.landing = { line: spot.line };
  }
}

/** A caret saved for a diff stop: the resolved word pick, or a column waiting on an unread chunk (#1236). */
export type DiffCaret = { kind: "pick"; pick: Pick } | { kind: "column"; column: number };

/** A caret saved for a file-view stop: the resolved word pick, or a column waiting on an unread chunk
 * (#1236). */
export type FileCaret = { kind: "pick"; pick: CodePick } | { kind: "column"; column: number };

/** A saved stop inside a PR's diff: its file, line, caret and scroll position (#1236). */
export type DiffSpot = {
  /** The diff's commit pair (`diffKey`), so a stop from an older diff isn't applied to a newer one. */
  diff: string;
  file: number;
  path: string;
  line: number;
  at: PickedLine;
  side: DiffEnd;
  caret: DiffCaret | undefined;
  scrollTop: number | undefined;
  mode: FilesMode;
};

/** A saved stop inside a file view: its line, caret and scroll position (#1236). */
export type FileSpot = {
  line: number;
  caret: FileCaret | undefined;
  scrollTop: number | undefined;
};

/** A code stop inside a PR's Files tab, either in the diff or in a file view over it (#1236). */
export type CodeLocation =
  { kind: "diff"; spot: DiffSpot } | { kind: "file"; view: FileView; spot: FileSpot };

/** A navigation event the Files tab reports to the Detail pane's history (#456, #1236): a file view opened
 * or closed on its own, or a successful Go to definition jump from one code stop to another. */
export type HistoryMove =
  { kind: "file"; view: FileView | undefined } | { kind: "jump"; from: CodeLocation; to: CodeLocation };

/** A line of the file a file view shows, counted from 1, which a Definition peek opens under (#457). */
export type ViewLine = { kind: "view"; view: FileView; line: number };

/** A place in the Detail pane's history (#456, #1236): an Issue or a PR on its line of the list, a diff
 * stop inside a PR's Files tab, or a file view over it, which may carry its own line, caret and scroll. */
export type HistoryPlace =
  | Stop
  | { kind: "diff"; line: Stop; spot: DiffSpot }
  | { kind: "file"; line: Stop; view: FileView; spot?: FileSpot };

/** The word start column a diff or file-view caret names, for comparing two stops on the same line. */
const caretStart = (caret: DiffCaret | FileCaret | undefined): number | undefined =>
  caret === undefined ? undefined : caret.kind === "pick" ? caret.pick.start : caret.column;

/** Whether two picked diff lines name the same line. */
function samePickedLine(one: PickedLine, other: PickedLine): boolean {
  if (one.kind === "row" && other.kind === "row") return one.row === other.row;
  return one.kind === "line" && other.kind === "line" && one.file === other.file && one.line === other.line;
}

/** Whether two diff stops name the same word on the same line of the same diff. */
function sameDiffSpot(one: DiffSpot, other: DiffSpot): boolean {
  return (
    one.diff === other.diff &&
    one.side === other.side &&
    samePickedLine(one.at, other.at) &&
    caretStart(one.caret) === caretStart(other.caret)
  );
}

/** Whether two file-view stops name the same word on the same line. */
function sameFileSpot(one: FileSpot | undefined, other: FileSpot | undefined): boolean {
  if (one === undefined && other === undefined) return true;
  if (one === undefined || other === undefined) return false;
  return one.line === other.line && caretStart(one.caret) === caretStart(other.caret);
}

/** Whether two places are one: the same line of the list, the same stop in a PR's diff, or the same stop in
 * a file view. */
export function samePlace(one: HistoryPlace, other: HistoryPlace): boolean {
  if (one.kind === "file" || other.kind === "file") {
    return (
      one.kind === "file" &&
      other.kind === "file" &&
      one.view === other.view &&
      sameFileSpot(one.spot, other.spot)
    );
  }
  if (one.kind === "diff" || other.kind === "diff") {
    return (
      one.kind === "diff" &&
      other.kind === "diff" &&
      sameStop(one.line, other.line) &&
      sameDiffSpot(one.spot, other.spot)
    );
  }
  return sameStop(one, other);
}

/** The line of the list `place` belongs to, which takes the cursor while it shows. */
export const lineOf = (place: HistoryPlace): Stop =>
  place.kind === "file" || place.kind === "diff" ? place.line : place;

/** Whether the diff of `files` shows lines of the file `place` names: at the base a renamed file goes by
 * its old path, and at the head by its new one. A file the PR only renames, or whose mode alone changes,
 * shows none, so the file view shows it. */
export function diffShows(
  files: readonly { path: string; old_path?: string | null; change: FileChange }[],
  place: InRepository,
): boolean {
  return files.some(
    (file) =>
      (place.side === "base" ? (file.old_path ?? file.path) : file.path) === place.path &&
      file.change.kind === "lines" &&
      file.change.added + file.change.removed > 0,
  );
}

/** What the file view's header says, for PR `number`. */
export function fileViewWords(view: FileView, number: number): { back: string; commit: string } {
  const pr = `PR #${String(number)}`;
  const side = view.place.side === "base" ? "the PR's base" : "the PR's head";
  return {
    back: `← Back to ${pr}'s diff`,
    commit: `at ${view.place.commit.slice(0, 7)} · ${side} of ${pr}`,
  };
}
