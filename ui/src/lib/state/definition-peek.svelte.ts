// The Definition peek, Go to definition, the file view over the diff and their history stops (#437,
// #441, #444, #445, #446, #447, #453, #457, #459, #680, #1236): asking ty where a word is defined, showing
// its hits in the peek, landing on one in the diff or a file view, and restoring a saved stop. The Files
// tab owns the diff, the layout and the navigation this lands through.
import { Channel } from "$lib/data/channel";
import {
  commands,
  type Answer,
  type DiffEnd,
  type Hit,
  type LineInDiff,
  type Waiting,
} from "$lib/data/bindings";
import {
  diffShows,
  FileView,
  inRepository,
  type CodeLocation,
  type DiffSpot,
  type FileSpot,
  type HistoryMove,
  type HistoryPlace,
  type RepositoryHit,
  type ViewLine,
} from "./file-view.svelte";
import { HitCode, type CodePick } from "./hit-code.svelte";
import { ask } from "./answer";
import { diffKey } from "./diff-ends";
import type { DiffEnds } from "./diff-ends";
import {
  noDefinitionMs,
  noDefinitionWords,
  type Crumb,
  type IndexNews,
  type Peek,
  type PeekLayout,
} from "./peek";
import type { Column, Pick, PickedLine } from "./pick";
import { pathOf } from "./diff-pick.svelte";
import type { DiffFile_Serialize as DiffFile } from "$lib/data/bindings";
import { fileOf } from "./line-composer.svelte";
import type { JumpDestination } from "./file-pages";

/** A diff the tab shows, from its merge base to its head. */
type Ready = import("$lib/data/bindings").PrFiles_Serialize extends infer P
  ? Extract<P, { state: "ready" }>
  : never;

/** The time a notice over the diff stays, unless the notice says otherwise. */
export const NOTICE_MS = 4000;

/** Where Go to definition lands: the diff's row that shows the hit's line, or its line at the head where
 * no hunk shows it (#445), and the side the hit is at. */
export type Landing = { at: LineInDiff; side: DiffEnd };

/** Where Go to definition goes: a line of the diff, the file view of a file the PR doesn't change, or
 * another line of the file view it went from (#457). */
type Goal =
  | { kind: "diff"; landing: Landing; path: string; line: number; column: number; text: string }
  | { kind: "file"; view: FileView; line: number; column: number }
  | { kind: "line"; view: FileView; line: number; column: number };

/** A lookup's question: the peek that shows its answer, before it has one, and the word's place as the core
 * takes it: the file's path at the peek's side, the line and the word's column. */
type Asked = { peek: Omit<Peek, "lookup" | "layout">; path: string; line: number; column: number };

/** The newest lookup's ticket (#440). The core matches a cancel to its lookup by ticket, so no two lookups
 * share one while the window is open, whichever PR they are in. */
let lastTicket = 0;
const nextTicket = () => (lastTicket += 1);

/** The place `answer` names at `index`, counted from 0, if it found any there. */
const hitAt = (answer: Answer, index: number) => (answer.state === "found" ? answer.hits[index] : undefined);

/** The hits `peek` lists, once its lookup found them. */
const hitsOf = (peek: Peek | undefined): Hit[] | undefined => {
  const lookup = peek?.lookup;
  return lookup?.state === "answered" && lookup.answer.state === "found" ? lookup.answer.hits : undefined;
};

/** The hit `peek` shows and its code, with the hits it lists, while it shows one. */
function shownHit(peek: Peek | undefined): { hit: Hit; code: HitCode; hits: Hit[] } | undefined {
  const code = peek?.code;
  const hits = hitsOf(peek);
  const hit = code && hits?.[code.index];
  return code && hits && hit && { hit, code, hits };
}

/** Whether two hits are at the same place and line. */
const sameHit = (one: Hit, other: Hit) =>
  one.line === other.line && JSON.stringify(one.place) === JSON.stringify(other.place);

/** The lookup of the word `pick` picked in the code of a file at `place`, for a peek under `at` that names
 * the peeks of `trail` before it: in the peek's code (#447), or in the file view's (#457). `column` is the
 * half of a side-by-side row the peek stays in, if the word was picked in the diff. */
function askedIn(
  at: Peek["at"],
  place: RepositoryHit["place"],
  pick: CodePick,
  trail?: readonly Crumb[],
  column: Column = null,
): Asked {
  return {
    peek: {
      at,
      symbol: pick.word,
      path: place.path,
      side: place.side,
      commit: place.commit,
      column,
      ...(trail && { trail }),
    },
    path: place.path,
    line: pick.line,
    column: pick.start,
  };
}

/** The slice of the Files tab the peek reads and lands through: the diff on show, its pick, and the
 * tab's own moves. */
export interface DefinitionPeekHost {
  /** The diff on show, or why it isn't there yet. */
  readonly view: import("$lib/data/bindings").PrFiles_Serialize | null | undefined;
  /** The repository whose PR the diff is of. */
  readonly repository: string;
  /** The PR's number. */
  readonly number: number;
  /** The picked word in the diff. */
  readonly picked: Pick | undefined;
  /** The pick and caret in the diff. */
  readonly diffPick: import("./diff-pick.svelte").DiffPick;
  /** Whether the diff view shows one file at a time or all files, as `[diff] files` names it. */
  readonly mode: import("./file-pages").FilesMode;
  /** The diff's key, which names the diff a landing was on. */
  diffKeyOf(view: import("$lib/data/bindings").PrFiles_Serialize | null | undefined): string | undefined;
  /** Where the tab scrolls next. */
  jump: JumpDestination | undefined;
  /** Whether the file view's code hands the diff its focus back. */
  diffWantsFocus: boolean;
  /** Whether the file view's code should take the focus. */
  viewWantsFocus: boolean;
  /** Tells the Detail pane's history when a file view opens or closes, or Go to definition jumps. */
  historyMoved(move: HistoryMove): void;
  /** What `[diff] peek` says now, which each new peek asks for. */
  peekSetting(): PeekLayout;
  /** Scrolls to the diff's row `row`, opening its file if collapsed. */
  moveTo(files: import("$lib/data/bindings").DiffFile_Serialize[], row: number): void;
  /** Scrolls to line `line` at the head of file `file`, opening its file if collapsed. */
  moveToLine(file: number, line: number): void;
  /** Opens file `file` if it is collapsed, and turns to its page. */
  openFile(file: number): void;
  /** Opens the lines around line `line` of file `file`, once. */
  openAround(file: number, line: number): Promise<boolean>;
  /** Whether the held expanded lines include `file:line`. */
  hasHeldLine(key: string): boolean;
  /** Shows `landing` in the diff `view`, marking it for a moment. */
  land(landing: Landing, view: Ready, destination?: { column: number; text: string }): void;
  /** Drops the pick and caret, clearing highlights. */
  dropPick(): void;
}

/** The Definition peek and the file view over the diff. */
export class DefinitionPeek {
  /** Whether a peek opened that the diff hasn't yet scrolled into view, until the diff takes it (#458). */
  peekOpened = $state(false);
  /** Whether Go to definition looks a word up, or Open in the peek finds its hit's row, which Escape
   * stops. */
  going = $state(false);
  /** Where the peek should take the focus, once the diff draws it: "take" for its list, or the peek itself
   * while it has none, or "keep" once that lookup answers. */
  peekFocus = $state<"take" | "keep">();
  /** A line over the diff while Go to definition looks a word up, or for a moment once it found nothing. */
  notice = $state<string>();
  /** The line Go to definition landed on, at the side of the diff its hit is at (#444). */
  marked = $state.raw<Landing>();
  /** The Definition peek, while it shows. */
  #peek = $state.raw<Peek>();
  /** The file view over the tab, while it shows (#453). */
  #fileView = $state.raw<FileView>();
  /** How to read the mounted diff scroller's live `scrollTop` (#1236). */
  #readDiffScroll: (() => number) | undefined;
  /** The last known `scrollTop` of the diff scroller (#1236). */
  #diffScrollTop = 0;
  /** A diff history stop waiting for the diff to load before it can be restored (#1236). */
  #restoring: DiffSpot | undefined;
  /** Monotonic sequence for async diff history restores. */
  #restoreSeq = 0;
  /** The ticket of the newest lookup, so only its answer shows. */
  #lookups = 0;
  /** The core's latest news of the index of the server that answered the newest lookup. */
  #news: { lookup: number; news: IndexNews } | undefined;
  /** The timer that takes a notice away. */
  #noticeTimer: ReturnType<typeof setTimeout> | undefined;

  readonly #host: DefinitionPeekHost;

  constructor(host: DefinitionPeekHost) {
    this.#host = host;
  }

  /** Stops a pending notice timer, as the tab stops hearing the core. */
  stopNotice(): void {
    clearTimeout(this.#noticeTimer);
  }

  /** A diff history stop waiting for the diff to load before it can be restored (#1236). */
  get pendingRestore(): DiffSpot | undefined {
    return this.#restoring;
  }

  /** Drops a new diff's peek and marked line. The file view survives a new diff, as it did before
   * this extraction, showing its lines over the new rows. */
  resetOnNewDiff(): void {
    this.#diffScrollTop = 0;
    this.#dropPeek();
    this.marked = undefined;
  }

  /** Drops the peek, as a new diff brings other rows under it. */
  dropPeek(): void {
    this.#dropPeek();
  }

  /** Registers how to read the mounted diff scroller's live `scrollTop`, returning a cleanup that keeps the
   * last value on unmount (#1236). */
  attachDiffScroll(read: () => number): () => void {
    this.#readDiffScroll = read;
    return () => {
      if (this.#readDiffScroll === read) {
        this.#diffScrollTop = read();
        this.#readDiffScroll = undefined;
      }
    };
  }

  /** Records the diff scroller's latest `scrollTop` (#1236). */
  noteDiffScroll(top: number) {
    this.#diffScrollTop = top;
  }

  /** The diff scroller's live `scrollTop` while mounted, or the last known value otherwise (#1236). */
  get diffScrollTop(): number {
    return this.#readDiffScroll ? this.#readDiffScroll() : this.#diffScrollTop;
  }

  /** The Definition peek, while it shows. */
  get peek(): Peek | undefined {
    return this.#peek;
  }

  /** The peek while it shows on `view`, under one of its lines or split below its code as `layout` says, or
   * on the diff for no view (#459). */
  peekOn(view: FileView, layout: PeekLayout): (Peek & { at: ViewLine }) | undefined;
  peekOn(view: undefined, layout: PeekLayout): (Peek & { at: PickedLine }) | undefined;
  peekOn(view: FileView | undefined, layout: PeekLayout): Peek | undefined {
    const peek = this.#peek;
    if (peek?.layout !== layout) return undefined;
    return (peek.at.kind === "view" ? peek.at.view : undefined) === view ? peek : undefined;
  }

  /** Opens the Definition peek under the picked word's line, and asks ty where the word is defined, with the
   * PR's files at the line's commit: the diff's base for a removed line, and its head for the rest, even
   * while the PR's newer head is fetched. The peek shows at once and says what the lookup waits for, and ty
   * answers in the core while the window goes on. A newer lookup cancels this one in the core, and closing
   * the peek cancels it too. A lookup that answers after a newer one started, or after the peek closed,
   * changes nothing. While the file view shows, the peek opens under the line of the word picked there, and
   * asks at the view's commit (#457). */
  async peekDefinition() {
    const looked = await this.#lookUp((looking) => {
      this.#peek = looking;
      this.peekOpened = true;
    });
    if (looked !== undefined) this.#peek = this.#withHeld(looked.peek, looked.lookup);
  }

  /** Goes to where the picked word is defined (#444), with the lookup `Alt+F12` runs. A single hit on a
   * line of a file the PR changes is where the diff scrolls to and marks for a moment, on the line's old
   * side for a hit at the base, after it opens the lines around one no hunk shows (#445). One in a file the
   * PR doesn't change opens the file view at the hit's commit (#453). Several hits open the peek with their
   * list, where the user picks the one to go to (#446). With no hit it says so for a moment. An answer with
   * no hit to go to, and a hit whose line the diff can't show, open the peek. It is `going` until it knows
   * where to go, so Escape stops it while it finds the hit's row or opens the lines around it. While the
   * file view shows, it looks up the word picked there, at the view's commit, and a hit in the same file
   * lands on its line there (#457). */
  async goToDefinition() {
    const looked = await this.#lookUp((looking) => {
      // A peek on another word would say nothing of this one.
      this.#peek = undefined;
      this.going = true;
      this.say(`Searching for the definition of ${looking.symbol}…`);
    });
    if (looked === undefined) return;
    const { lookup, view } = looked;
    // What the core said of the server's index before the answer may name other places (#680).
    const peek = this.#withHeld(looked.peek, lookup);
    const hits = hitsOf(peek);
    if (hits?.length === 0) {
      this.going = false;
      this.say(
        `No definition of ${peek.symbol} at ${peek.commit.slice(0, 7)}. ${noDefinitionWords(peek.path)}`,
        noDefinitionMs(peek.path),
      );
      this.#unwatch(lookup);
      return;
    }
    // It goes on while it finds the hit's row or opens the lines around it, so Escape still stops it.
    const only = hits?.length === 1 ? shownHit(peek) : undefined;
    const goal = only && (await this.#goal(only.hit, view, only.code, peek));
    if (lookup !== this.#lookups || this.#host.diffKeyOf(this.#host.view) !== this.#host.diffKeyOf(view))
      return;
    this.#stopGoing();
    // The places the core names once the index is built, while it found the row, replace the hit, which
    // the peek then shows rather than go to the old one.
    const now = this.#withHeld(peek, lookup);
    if (goal === undefined || hitsOf(now) !== hits) {
      this.#peek = now;
      this.peekOpened = true;
      this.peekFocus = (hitsOf(now)?.length ?? 0) > 1 ? "take" : undefined;
      return;
    }
    this.#go(goal, view, lookup);
  }

  /** What Open in the peek's header does for the hit the peek shows (#446): go, or wait while it finds the
   * hit's row. A hit outside the Repository has nowhere to go, so the peek offers no Open. */
  get openable(): "ready" | "going" | undefined {
    const shown = shownHit(this.#peek);
    if (shown === undefined || !inRepository(shown.hit)) return undefined;
    return this.going ? "going" : "ready";
  }

  /** Goes to the hit the peek shows, as Go to definition goes to a single hit, and closes the peek (#446).
   * A landing in the diff hands the diff the focus the peek had. While the core finds the hit's row it is
   * `going`, and another Open waits for it, as it does while the lines around a line no hunk shows come. A
   * line the core can't find, or whose lines don't come, is said over the diff for a moment, and the peek
   * stays. A peek that shows another hit by then, or a newer diff, leaves it be, and a hit
   * outside the Repository goes nowhere. */
  async openHit() {
    const view = this.#host.view;
    const shown = shownHit(this.#peek);
    if (this.going || shown === undefined || !inRepository(shown.hit) || view?.state !== "ready") return;
    const lookup = this.#lookups;
    this.going = true;
    const goal = await this.#goal(shown.hit, view, shown.code, this.#peek);
    // Escape, a newer lookup or a newer diff stopped it.
    if (lookup !== this.#lookups) return;
    this.going = false;
    if (
      this.#peek?.code !== shown.code ||
      this.#host.diffKeyOf(this.#host.view) !== this.#host.diffKeyOf(view)
    )
      return;
    if (goal === undefined) {
      const { place, line } = shown.hit;
      this.say(`No line of the diff shows ${place.path}:${String(line)}.`, NOTICE_MS);
      return;
    }
    this.#go(goal, view, lookup);
  }

  /** Goes to line `line` of file `path` at the head of the diff between `ends`, where the rail's Search
   * found a match (#686), as Go to definition goes to a single hit: to its line in a file the diff shows
   * lines of, opening the lines around it if no hunk shows it, and handing the diff the focus, and to the
   * file view of any other file, at the base for a file the PR doesn't touch, as a lookup names one. The
   * file view on show lands on the line if it shows that file at that commit, and a peek in it closes, as
   * Go to definition's landing there closes it. A line the core can't find, or whose lines don't come, is
   * said over the diff for a moment, and so is a match the search found in an older diff. A newer diff by
   * then leaves it be. */
  async openMatch(path: string, line: number, ends: DiffEnds) {
    const view = this.#host.view;
    if (view?.state !== "ready") return;
    if (diffKey(view) !== diffKey(ends)) {
      this.say("The search ran on an older diff of the PR, and runs again on this one.", NOTICE_MS);
      return;
    }
    const touched = view.files.some((file) => file.path === path);
    const place = touched
      ? { kind: "repository" as const, path, side: "head" as const, commit: view.head }
      : { kind: "repository" as const, path, side: "base" as const, commit: view.base };
    const open = this.#fileView;
    if (open?.place.path === path && open.place.commit === place.commit) {
      this.#dropPeek();
      open.land(line);
      this.#host.viewWantsFocus = true;
      return;
    }
    const hit: RepositoryHit = { place, line, column: 0, text: "" };
    const goal = await this.#goal(hit, view, this.hitCode(hit, 0), undefined);
    if (this.#host.diffKeyOf(this.#host.view) !== this.#host.diffKeyOf(view)) return;
    if (goal === undefined) {
      this.say(`No line of the diff shows ${path}:${String(line)}.`, NOTICE_MS);
    } else if (goal.kind === "diff") {
      if (this.#fileView !== undefined) this.closeFileView();
      this.#dropPeek();
      this.#host.land(goal.landing, view);
      this.#host.diffWantsFocus = true;
    } else {
      // With no lookup to have asked from, the goal is a file view of its own.
      this.openFileView(goal.view);
    }
  }

  /** Goes to `goal`, which lookup `lookup` found in the diff `view`, closes the peek, and records the jump's
   * source and destination in the Detail pane's history (#457, #1236). Cross-view jumps notify history once,
   * so they count as a single step. */
  #go(goal: Goal, view: Ready, lookup: number) {
    const from = this.#captureSource(view);
    this.#unwatch(lookup);
    this.#peek = undefined;
    let to: CodeLocation;
    if (goal.kind === "file") {
      goal.view.land(goal.line, goal.column);
      this.#setFileView(goal.view);
      to = { kind: "file", view: goal.view, spot: this.#fileSpot(goal.view, goal.line, goal.column) };
    } else if (goal.kind === "line") {
      this.#host.diffPick.clearPendingPick();
      goal.view.land(goal.line, goal.column);
      this.#host.viewWantsFocus = true;
      to = { kind: "file", view: goal.view, spot: this.#fileSpot(goal.view, goal.line, goal.column) };
    } else {
      this.#setFileView(undefined);
      this.#host.land(goal.landing, view, { column: goal.column, text: goal.text });
      this.#host.diffWantsFocus = true;
      const at = goal.landing.at;
      const file = at.kind === "row" ? fileOf(view.files, at.row) : at.file;
      const pickedLine: PickedLine =
        at.kind === "row"
          ? { kind: "row", row: at.row }
          : { kind: "line", file: at.file, line: at.head_line };
      const picked = this.#host.picked;
      const caret =
        picked !== undefined
          ? { kind: "pick" as const, pick: picked }
          : this.#host.diffPick.hasPendingPick
            ? { kind: "column" as const, column: goal.column }
            : undefined;
      to = {
        kind: "diff",
        spot: {
          diff: diffKey(view),
          file,
          path: goal.path,
          line: goal.line,
          at: pickedLine,
          side: goal.landing.side,
          caret,
          scrollTop: undefined,
          mode: this.#host.mode,
        },
      };
    }
    if (from !== undefined) this.#host.historyMoved({ kind: "jump", from, to });
    else if (to.kind === "file") this.#host.historyMoved({ kind: "file", view: to.view });
  }

  /** Builds a file-view stop from `view`'s current pick, or the hit's column while its chunk is unread. */
  #fileSpot(view: FileView, line: number, column: number): FileSpot {
    const pick = view.code.pick;
    return {
      line,
      caret: pick
        ? { kind: "pick", pick }
        : view.code.hasPendingPick
          ? { kind: "column", column }
          : undefined,
      scrollTop: undefined,
    };
  }

  /** Captures the current diff or file-view stop before a Go to definition jump lands (#1236). */
  #captureSource(view: Ready): CodeLocation | undefined {
    const open = this.#fileView;
    if (open !== undefined) {
      const pick = open.code.pick;
      return {
        kind: "file",
        view: open,
        spot: {
          line: pick?.line ?? open.landing.line,
          caret: pick ? { kind: "pick", pick } : undefined,
          scrollTop: open.code.currentScrollTop,
        },
      };
    }
    const pick = this.#host.picked;
    const file = pick && view.files[pick.file];
    if (pick === undefined || file === undefined) return undefined;
    return {
      kind: "diff",
      spot: {
        diff: diffKey(view),
        file: pick.file,
        path: pathOf(file, pick.side),
        line: pick.line,
        at: pick.at,
        side: pick.side,
        caret: { kind: "pick", pick },
        scrollTop: this.diffScrollTop,
        mode: this.#host.mode,
      },
    };
  }

  /** The file view, while it shows over the tab (#453). */
  get fileView(): FileView | undefined {
    return this.#fileView;
  }

  /** Opens `view` over the tab, as search or a test does, which the history records (#456). The peek closes,
   * as it shows on what the view covers or on another view. */
  openFileView(view: FileView) {
    this.#dropPeek();
    this.#host.historyMoved({ kind: "file", view });
    this.#setFileView(view);
  }

  /** Closes the file view, as Back and Esc do, which the history records (#456), and hands the diff under
   * it its focus back, scrolled where the user left it. A diff still on its way takes no focus when it
   * comes, as the user may have moved on by then. A peek in the view closes with it (#457). */
  closeFileView() {
    this.#dropPeek();
    this.#host.historyMoved({ kind: "file", view: undefined });
    this.#host.diffPick.clearPendingPick();
    this.#setFileView(undefined);
    this.#host.diffWantsFocus = this.#host.view?.state === "ready";
  }

  /** Shows `view` over the tab, or the diff with none, as `Alt+←` and `Alt+→` go through the Detail
   * pane's history (#456, #1236), which records nothing. With `spot`, restores that visit's line, caret,
   * scroll position and code focus. A view whose file couldn't be read reads it again. A move to another
   * view, another stop, or the diff closes the peek, which showed on the one left (#457). */
  showFileView(view: FileView | undefined, spot?: FileSpot) {
    this.#restoring = undefined;
    this.#restoreSeq += 1;
    this.#host.diffPick.clearPendingPick();
    view?.code.retry();
    if (view !== this.#fileView || spot !== undefined) this.#dropPeek();
    this.#setFileView(view);
    if (view !== undefined && spot !== undefined) {
      view.restore(spot);
      this.#host.viewWantsFocus = true;
    }
  }

  /** Restores a saved diff stop from the Detail pane's history without adding a visit or running another
   * lookup (#1236). Waits for the diff to load if the PR reopened. */
  restoreDiff(spot: DiffSpot) {
    this.#dropPeek();
    this.#setFileView(undefined);
    this.#host.diffPick.clearPendingPick();
    const seq = ++this.#restoreSeq;
    const view = this.#host.view;
    if (view?.state !== "ready") {
      this.#restoring = spot;
      return;
    }
    this.#restoring = undefined;
    if (diffKey(view) !== spot.diff) {
      this.#host.diffWantsFocus = true;
      return;
    }
    if (
      spot.at.kind === "line" &&
      !this.#host.hasHeldLine(`${String(spot.at.file)}:${String(spot.at.line)}`)
    ) {
      void this.#host.openAround(spot.at.file, spot.at.line).then(() => {
        if (
          seq === this.#restoreSeq &&
          this.#host.view?.state === "ready" &&
          diffKey(this.#host.view) === spot.diff
        ) {
          this.#applyDiffSpot(spot);
        }
      });
      return;
    }
    this.#applyDiffSpot(spot);
  }

  #applyDiffSpot(spot: DiffSpot) {
    this.#host.openFile(spot.file);
    if (spot.caret?.kind === "pick") {
      this.#host.diffPick.restorePick(spot.caret.pick);
    } else if (spot.caret?.kind === "column") {
      this.#host.diffPick.pickAt(spot.at, spot.side, spot.caret.column);
    } else {
      this.#host.dropPick();
    }
    if (spot.scrollTop !== undefined && spot.mode === this.#host.mode) {
      this.#host.jump = { scrollTop: spot.scrollTop };
    } else if (spot.at.kind === "row") {
      this.#host.jump = { row: spot.at.row };
    } else {
      this.#host.jump = { file: spot.at.file, line: spot.at.line };
    }
    this.#host.diffWantsFocus = true;
  }

  /** Updates `place`'s saved caret and scroll position from what this tab shows, before history moves away
   * from it (#1236). */
  snapshotPlace(place: HistoryPlace) {
    if (place.kind === "file") {
      if (this.#fileView !== place.view || place.spot === undefined) return;
      const top = place.view.code.currentScrollTop;
      if (top !== undefined) place.spot.scrollTop = top;
      if (place.view.code.pick !== undefined) {
        place.spot.caret = { kind: "pick", pick: place.view.code.pick };
        place.spot.line = place.view.code.pick.line;
      }
      return;
    }
    if (place.kind !== "diff" || this.#fileView !== undefined || this.#host.view?.state !== "ready") return;
    if (diffKey(this.#host.view) !== place.spot.diff) return;
    place.spot.scrollTop = this.diffScrollTop;
    place.spot.mode = this.#host.mode;
    const pick = this.#host.picked;
    if (pick !== undefined) {
      place.spot.caret = { kind: "pick", pick };
      place.spot.at = pick.at;
      place.spot.side = pick.side;
      place.spot.line = pick.line;
      place.spot.file = pick.file;
      place.spot.path = pathOf(this.#host.view.files[pick.file] as DiffFile, pick.side);
    }
  }

  /** Where Go to definition goes for `hit`, which the lookup `asked` found: another line of the file view
   * it asked from, if the hit is in that view's file at its commit (#457), its line in a file the diff
   * `view` changes, which a hunk shows or a gap hides, or the file view of a file the diff shows no lines
   * of, which shows `code`, the hit's code the peek made. A hidden line opens the lines around it first, as
   * a thread there does (#445), even from the file view, which covers them until the landing closes it. A
   * line the core can't find, one whose lines don't come, and a hit outside the Repository go nowhere. */
  async #goal(hit: Hit, view: Ready, code: HitCode, asked: Peek | undefined): Promise<Goal | undefined> {
    if (!inRepository(hit)) return undefined;
    const place = hit.place;
    const from = asked?.at.kind === "view" ? asked.at.view : undefined;
    if (from?.place.path === place.path && from.place.commit === place.commit)
      return { kind: "line", view: from, line: hit.line, column: hit.column };
    if (!diffShows(view.files, place))
      return { kind: "file", view: new FileView(place, hit.line, code), line: hit.line, column: hit.column };
    const line = {
      repository: this.#host.repository,
      number: this.#host.number,
      head: view.head,
      base: view.base,
      path: place.path,
      side: place.side,
      line: hit.line,
    };
    const row = await commands.pullRequestRow(line).catch(() => undefined);
    if (row?.status !== "ok" || row.data === null) return undefined;
    const at = row.data;
    if (at.kind === "hidden" && !(await this.#host.openAround(at.file, at.head_line))) return undefined;
    return {
      kind: "diff",
      landing: { at, side: place.side },
      path: place.path,
      line: hit.line,
      column: hit.column,
      text: hit.text,
    };
  }

  /** Shows `words` over the diff, for `forMs` if it is given, or takes the words away. */
  say(words: string | undefined, forMs?: number) {
    clearTimeout(this.#noticeTimer);
    this.notice = words;
    if (words !== undefined && forMs !== undefined) {
      this.#noticeTimer = setTimeout(() => {
        this.notice = undefined;
      }, forMs);
    }
  }

  /** The lookup of the word picked in the diff `view`, at its line's commit, if a word is picked. */
  #askedInDiff(view: Ready): Asked | undefined {
    const pick = this.#host.picked;
    const file = pick && view.files[pick.file];
    if (pick === undefined || !file) return undefined;
    const commit = pick.side === "base" ? view.base : view.head;
    return {
      peek: {
        at: pick.at,
        symbol: pick.word,
        path: pathOf(file, pick.side),
        side: pick.side,
        commit,
        // A word picked in the unified view has no half of the row, so the peek takes its line's commit's
        // column, which a followed word then keeps (#1080).
        column: pick.column ?? (pick.side === "base" ? "left" : "right"),
      },
      path: pathOf(file, pick.side),
      line: pick.line,
      column: pick.start,
    };
  }

  /** The lookup of the word picked in the file view, at the view's commit, if a word is picked there
   * (#457). The core looks up at the commits of the diff on show, `diff`, so a view left at a commit the PR
   * has moved on from says so for a moment instead: its lines and columns would name other text. */
  #askedInView(view: FileView, diff: Ready): Asked | undefined {
    const pick = view.code.pick;
    if (pick === undefined) return undefined;
    const place = view.place;
    if (place.commit !== (place.side === "base" ? diff.base : diff.head)) {
      const commit = place.commit.slice(0, 7);
      this.say(`The PR has moved on from ${commit}, so Tsugiki can't go to definitions from it.`, NOTICE_MS);
      return undefined;
    }
    return askedIn({ kind: "view", view, line: pick.line }, place, pick);
  }

  /** Asks ty where a word is defined, the one `asking` names in the diff on show, which is the word picked
   * in the file view while it shows (#457), and else the word picked in the diff, unless it says another.
   * It gives the peek that shows the answer, the lookup's number and the diff it asked in. `starting` hears
   * the peek while it looks, as the lookup starts. It gives nothing with no word to ask about, or once a
   * newer lookup has started or the peek has closed. The peek shows where `layout` says, which for a new
   * peek is what `[diff] peek` says as the lookup starts (#459). */
  async #lookUp(
    starting: (looking: Peek) => void,
    layout: PeekLayout = this.#host.peekSetting(),
    asking: (view: Ready) => Asked | undefined = (view) =>
      this.#fileView ? this.#askedInView(this.#fileView, view) : this.#askedInDiff(view),
  ): Promise<{ peek: Peek; lookup: number; view: Ready } | undefined> {
    const view = this.#host.view;
    const asked = view?.state === "ready" ? asking(view) : undefined;
    if (view?.state !== "ready" || asked === undefined) return undefined;
    // A peek a newer lookup opens is for that lookup to focus.
    this.peekFocus = undefined;
    this.#lookups = nextTicket();
    const lookup = this.#lookups;
    const peek = { ...asked.peek, layout };
    this.#stopGoing();
    starting({ ...peek, lookup: { state: "looking" } });
    const lookedUp = {
      repository: this.#host.repository,
      base: view.base,
      head: view.head,
      path: asked.path,
      side: peek.side,
      line: asked.line,
      column: asked.column,
      ticket: lookup,
    };
    // The core says what the lookup waits for: ty to start, or to answer (#440). A step may come after the
    // answer, which it leaves be.
    const waiting = new Channel<Waiting>();
    waiting.onmessage = (step) => {
      if (lookup !== this.#lookups || this.#peek?.lookup.state !== "looking") return;
      this.#peek = { ...peek, lookup: { state: "looking", waiting: step, since: Date.now() } };
    };
    // The core says how the index of a server that answers while it builds it goes (#680).
    const index = new Channel<IndexNews>();
    index.onmessage = (news) => {
      this.#heard(lookup, news);
    };
    // The core cancels the lookup running, if one is.
    const answer = await ask(commands.definitions(lookedUp, waiting, index));
    if (lookup !== this.#lookups) return undefined;
    if (answer.status === "error") {
      return { peek: { ...peek, lookup: { state: "failed", problem: answer.error.message } }, lookup, view };
    }
    // The hit's code lives with the peek, so the diff drawing the peek again doesn't read it again.
    const hit = hitAt(answer.data, 0);
    const answered: Peek = {
      ...peek,
      lookup: { state: "answered", answer: answer.data },
      ...(hit && { code: this.hitCode(hit, 0) }),
    };
    return { peek: answered, lookup, view };
  }

  /** Hears `news` of the index of the server that answered lookup `lookup` (#680). The peek that shows the
   * answer takes it, and else it waits for the peek: the window may hear it before the answer, or while Go to
   * definition finds the hit's row. */
  #heard(lookup: number, news: IndexNews) {
    if (lookup !== this.#lookups) return;
    const peek = this.#peek;
    if (peek?.lookup.state === "answered") this.#peek = this.#withNews(peek, peek.lookup.answer, news);
    else this.#news = { lookup, news };
  }

  /** `peek`, the answer of lookup `lookup`, with what the core said of the server's index that no peek has
   * shown yet, which it then lets go of. */
  #withHeld(peek: Peek, lookup: number): Peek {
    const held = this.#news;
    this.#news = undefined;
    return peek.lookup.state === "answered" && held?.lookup === lookup
      ? this.#withNews(peek, peek.lookup.answer, held.news)
      : peek;
  }

  /** Tells the core that no peek shows lookup `lookup`'s answer, so it stops watching the index of the
   * server that answered, and asks it nothing more (#680). */
  #unwatch(lookup: number) {
    this.#news = undefined;
    void commands.cancelDefinitions(lookup);
  }

  /** `peek`, which shows `answer`, with `news` of the index of the server that answered: how far it has
   * got, which a line under the header says, or the places it names once it has built its index, or that it
   * stopped. The places replace the hits, and the peek shows the first, unless the one it shows is at the
   * same place and line in the new list: that keeps its code, so the peek reads nothing again and keeps its
   * scroll. */
  #withNews(peek: Peek, answer: Answer, news: IndexNews): Peek {
    if (news.state === "building") return { ...peek, indexing: news };
    const shown = { ...peek };
    delete shown.indexing;
    if (news.state === "stopped") return shown;
    const index = peek.code?.index ?? 0;
    const was = hitAt(answer, index);
    const same = news.hits[index];
    delete shown.code;
    const kept = peek.code && was && same && sameHit(was, same) ? peek.code : undefined;
    const hit = news.hits[0];
    const code = kept ?? (hit && this.hitCode(hit, 0));
    const found: Answer = { state: "found", hits: news.hits };
    return { ...shown, lookup: { state: "answered", answer: found }, ...(code && { code }) };
  }

  /** Shows the peek's hit `index`, counted from 0, with its code (#441). An index past either end of the
   * hits changes nothing, and so does the hit the peek shows, whose code keeps where the user scrolled it,
   * unless its file couldn't be read: that reads it again. */
  showHit(index: number) {
    const peek = this.#peek;
    const hit = hitsOf(peek)?.[index];
    const shown = peek?.code?.index === index && peek.code.problem === undefined;
    if (peek === undefined || hit === undefined || shown) return;
    peek.code?.clearHighlights();
    this.#peek = { ...peek, code: this.hitCode(hit, index) };
  }

  /** Looks up the word the user picked in the code of the hit the peek shows (#447), at that hit's commit,
   * and shows its answer in the peek in place of the one it showed, which the breadcrumb then names. The
   * peek stays under its line. The servers read only the Repository's files, so a word picked in a file
   * outside it is said over the diff for a moment instead. */
  async followPick() {
    const peek = this.#peek;
    const shown = shownHit(peek);
    const pick = shown?.code.pick;
    if (peek === undefined || shown === undefined || pick === undefined) return;
    const hit = shown.hit;
    if (!inRepository(hit)) {
      this.say("Tsugiki can't go to definitions from a file outside the Repository yet.", NOTICE_MS);
      return;
    }
    const crumb: Crumb = {
      at: peek.at,
      layout: peek.layout,
      symbol: peek.symbol,
      path: peek.path,
      side: peek.side,
      commit: peek.commit,
      column: peek.column,
      lookup: { state: "answered", answer: { state: "found", hits: shown.hits } },
      code: shown.code,
    };
    const asked = askedIn(peek.at, hit.place, pick, [...(peek.trail ?? []), crumb], peek.column);
    shown.code.clearHighlights();
    const looked = await this.#lookUp(
      (looking) => {
        this.#peek = looking;
        // The code that had the focus goes while the peek looks, so the focus waits in the peek.
        this.peekFocus = "take";
      },
      // The peek stays where it opened.
      peek.layout,
      () => asked,
    );
    if (looked === undefined) return;
    this.#peek = this.#withHeld(looked.peek, looked.lookup);
    this.peekFocus = "keep";
  }

  /** Brings back the peek that crumb `index` of the breadcrumb names, counted from the first, as the user
   * left it, and drops the crumbs after it (#447). A lookup that still runs is cancelled. */
  backTo(index: number) {
    const peek = this.#peek;
    const trail = peek?.trail ?? [];
    const crumb = trail[index];
    if (crumb === undefined) return;
    this.#peek?.code?.clearHighlights();
    this.#unwatch(this.#lookups);
    this.#lookups = nextTicket();
    this.#stopGoing();
    crumb.code.refreshHighlights();
    this.#peek = { ...crumb, trail: trail.slice(0, index) };
    this.peekFocus = "take";
  }

  /** Closes the Definition peek, and hands the diff its focus back, or the file view's code while the view
   * shows (#457). A Go to definition that still looks the word up goes nowhere. */
  closePeek() {
    this.#dropPeek();
    if (this.#fileView === undefined) this.#host.diffWantsFocus = true;
    else this.#host.viewWantsFocus = true;
  }

  /** Drops the Definition peek, and what Go to definition says. A lookup that still waits is cancelled, so
   * ty stops working on it, and so is one that has answered: the core may watch clangd's index for it, and
   * ask clangd again once the index is built (#680). */
  #dropPeek() {
    this.#peek?.code?.clearHighlights();
    if (this.going || this.#peek !== undefined) void commands.cancelDefinitions(this.#lookups);
    this.#peek = undefined;
    this.#news = undefined;
    this.peekFocus = undefined;
    this.#lookups = nextTicket();
    this.#stopGoing();
  }

  /** Takes away what Go to definition says, as a lookup it waits for goes nowhere. */
  #stopGoing() {
    this.going = false;
    this.say(undefined);
  }

  /** Switches the active file view, clearing highlights and any pending pick on what is left
   * (#839, #1238). */
  #setFileView(next: FileView | undefined) {
    if (this.#fileView !== next) {
      this.#fileView?.code.clearHighlights();
      this.#fileView?.code.cancelPendingPick();
    }
    if (next !== undefined) this.#host.diffPick.clearPendingPick();
    this.#fileView = next;
  }

  /** The commits the diff on show runs between, for `HitCode` highlight checks (#839). */
  ends(): DiffEnds | undefined {
    const view = this.#host.view;
    return view?.state === "ready" ? { base: view.base, head: view.head } : undefined;
  }

  /** Builds `HitCode` tied to the PR's current diff ends so file views and peeks can highlight symbols. */
  hitCode(hit: Hit, index: number): HitCode {
    return new HitCode(this.#host.repository, hit, index, () => this.ends());
  }
}
