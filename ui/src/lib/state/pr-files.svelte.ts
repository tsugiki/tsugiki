// A PR's Files tab: its diff from the Repository's mirror, or why it isn't there yet. The rows stay in the
// core, and this asks for them in chunks near what the tab shows (ADR 0001), with the spans that highlight
// them (#178). A chunk's rows wait a moment for their spans, so a jump into a file the core has parsed shows
// it highlighted at once (#180). The user can collapse any file to its header, and Generated files start
// collapsed. A collapsed file's rows aren't asked for until the user opens it (#181, #581). The user can
// expand the lines a gap between hunks leaves out, which the core reads from the file at the PR's head
// (#182), and switch between the unified and side-by-side views (#183).
// Review threads sit under their lines, and a resolved one starts folded to a line (#184). A thread on a
// whole file or an Outdated one sits at the top of its file, a thread on a line no hunk shows opens the lines
// around it, and those on files no longer in the diff come after the last file (#185). A fetch of the PR's
// head that fails, or that the mirror stops fetching because GitHub has no ref for it at that commit, says
// why until the tab asks again, which hands the head to the mirror once more (#233, #213). Hearing that
// doesn't make the tab ask, so a ref GitHub leaves where it is starts no loop of fetches. The tab shows all
// the files one under the other, or one file at a time, as `[diff] files` opens every PR and the user
// switches the PR on show (#605). While the user's Review is a Stale review, each file says whether it
// changed since, and those it left unchanged start collapsed too (#387). A file GitHub marks as Viewed
// starts collapsed, and shows its Viewed state in its header (#582). A click or a double-click picks a word
// on a line of code, for Go to definition (#437).
import { untrack } from "svelte";
import { SvelteMap, SvelteSet } from "svelte/reactivity";
import { Channel } from "$lib/data/channel";
import {
  commands,
  events,
  type Answer,
  type Cloning,
  type CodeRow,
  type DiffEnd,
  type DiffFile_Serialize,
  type DiffRow_Serialize,
  type DiffThread_Serialize,
  type FileChange,
  type Found,
  type Gap,
  type HeadLine,
  type Highlight,
  type Hit,
  type LineInDiff,
  type LinkTo,
  type MirrorState_Serialize as MirrorState,
  type RepositoryMirror_Serialize as RepositoryMirror,
  type Rest,
  type NewsBlock,
  type NewsEntry_Serialize,
  type NewsPiece,
  type NewThreadStart,
  type NewThreadTarget_Serialize as NewThreadTarget,
  type PrFiles_Serialize,
  type SavedUnsent,
  type Side as ReviewSide,
  type Span,
  type Unfetched,
  type Viewed,
  type ViewedAction,
  type Waiting,
  type YourReview,
} from "$lib/data/bindings";
import {
  DiffLayout,
  type DiffView,
  type HiddenLines,
  type LaidThread,
  type Lines,
  type Shown,
  type ThreadAnchor,
  withUnder,
} from "./diff-layout";
import { type DiffEnds, diffKey } from "./diff-ends";
import { FilePages, samePage, type FilesMode, type Page } from "./file-pages";
import { hasText, needsPlacement, normalizedDraft } from "./unsent-text";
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
import { HighlightState } from "./highlights.svelte";
import { type Answer as CommandAnswer, ask } from "./answer";
import { hud, type Jump, type JumpTimer } from "./hud.svelte";
import { moveUnsentText, setFileViewed } from "./item-write";
import type { PanesState } from "./panes.svelte";
import {
  noDefinitionMs,
  noDefinitionWords,
  PEEK_ID,
  peekPlaces,
  withPeek,
  type Crumb,
  type IndexNews,
  type Peek,
  type PeekLayout,
} from "./peek";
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
import { waitForSpans } from "./spans-wait";
import type { RepositoryState } from "./repository-state.svelte";

/** The PR view that owns submitted-edit Unsent text for a Files tab and answers reads of it
 * (#1327, #1347): the one owner. Required at construction, so no Files state can run ownerless and
 * silently drop a submitted edit's text. Production's owner is the PR view itself; tests that drive
 * the tab alone pass a real DetailState. */
export type SubmittedEditOwner = {
  noteSubmittedEditUnsent: (comment: string, saved: SavedUnsent) => void;
  submittedEditUnsent: (comment: string) => SavedUnsent | undefined;
  submittedEditComments: () => string[];
  submittedEditProblem: (comment: string, original: string) => string | undefined;
};

export type PrFiles = PrFiles_Serialize;
export type DiffFile = DiffFile_Serialize;
export type DiffRow = DiffRow_Serialize;
export type NewsEntry = NewsEntry_Serialize;
export type DiffThread = DiffThread_Serialize;
/** A diff the tab shows, from its merge base to its head. */
type Ready = Extract<PrFiles, { state: "ready" }>;
/** A new review thread's target on a line or range. */
type LineTarget = Extract<NewThreadTarget, { kind: "line" }>;
/** What takes places under a line of the diff, as the layout lays it: a review thread, with its place among
 * the threads, or the Definition peek. */
export type LaidBlock = LaidThread & {
  block:
    | { kind: "thread"; thread: DiffThread; index: number }
    | { kind: "peek"; peek: Peek }
    | { kind: "composer"; target: NewThreadTarget }
    | { kind: "stranded"; target: NewThreadTarget };
};
/** The new review thread composer's id among the blocks under the diff's rows, distinct from GitHub's thread
 * ids. */
export const COMPOSER_ID = "new thread composer";
/** The id of the stranded composer for target key `key` among the blocks under the diff's rows (#420). */
export const strandedId = (key: string) => `stranded composer:${key}`;
/** The places the new thread composer guesses it takes before the tab measures it. */
export const COMPOSER_ROWS = 12;
export type { NewThreadStart, NewThreadTarget, ReviewSide, SavedUnsent };
export type {
  Cloning,
  CodeRow,
  DiffView,
  FileChange,
  FilesMode,
  Page,
  Gap,
  HeadLine,
  HiddenLines,
  Highlight,
  LinkTo,
  NewsBlock,
  NewsPiece,
  Shown,
  Span,
  Unfetched,
};

/** Rows asked for at a time: about 25 screens, as the diff prototype found best. */
export const CHUNK = 512;

/** Lines a click shows above or below a gap, as on GitHub. */
export const EXPAND = 20;

/** Lines that show on either side of a line no hunk shows, under which a thread sits, as on GitHub. */
export const AROUND = 3;

/** A draft's body with GitHub's line endings and trailing spaces, as the core compares them (#417), following
 * the shared cases in `testing/markdown-normalization.json`. The one copy lives in `unsent-text`. */
export { normalizedDraft } from "./unsent-text";

/** The rows of code an Outdated thread shows before the user asks for its whole hunk. */
export const CODE_ROWS = 4;

/** The tab's guess at an open thread's places before it measures the thread: its header, the code it was
 * written against, and a line of who wrote each comment and two of its words. */
const guessPlaces = (thread: DiffThread) => {
  const code = "code" in thread.at && thread.at.code !== null ? CODE_ROWS + 1 : 0;
  return 1 + code + 3 * thread.comments.length;
};

/** The line past any file's last, to ask for a file to its end. */
const END = 2 ** 32 - 1;

/** The newest lookup's ticket (#440). The core matches a cancel to its lookup by ticket, so no two lookups
 * share one while the window is open, whichever PR they are in. */
let lastTicket = 0;
const nextTicket = () => (lastTicket += 1);

/** The window-wide sequence of accepted diffs, shared across Files views (#785). The core discards a
 * publication that arrives after a newer one and starts the sequence again when the window loads. */
let lastAcceptedDiff = 0;
const nextAcceptedDiff = () => (lastAcceptedDiff += 1);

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

/** Where Go to definition lands: the diff's row that shows the hit's line, or its line at the head where
 * no hunk shows it (#445), and the side the hit is at. */
type Landing = { at: LineInDiff; side: DiffEnd };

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

/** Where Go to definition goes: a line of the diff, the file view of a file the PR doesn't change, or
 * another line of the file view it went from (#457). */
type Goal =
  | { kind: "diff"; landing: Landing; path: string; line: number; column: number; text: string }
  | { kind: "file"; view: FileView; line: number; column: number }
  | { kind: "line"; view: FileView; line: number; column: number };

/** A lookup's question: the peek that shows its answer, before it has one, and the word's place as the core
 * takes it: the file's path at the peek's side, the line and the word's column. */
type Asked = { peek: Omit<Peek, "lookup" | "layout">; path: string; line: number; column: number };

/** Which page the tab is at with all the files: the page a move went to, with the place the tab landed on
 * once it says so and whether that is as far as the tab scrolls, while the user leaves the top there, even
 * for a short file near the end whose header can't reach the top; or else the page at the top, as the user
 * scrolled it. */
type TabAt = { kind: "landed"; page: Page; place: number | undefined; end: boolean } | { kind: "scrolled" };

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

/** The time a notice over the diff stays, unless the notice says otherwise. */
export const NOTICE_MS = 4000;

export { SPANS_WAIT } from "./spans-wait";

/** How a file's change stands against the user's Stale review (#387): changed since, changed only in
 * whitespace, or the same as when the user reviewed it. */
export type SinceReview = "changed" | "whitespace_only" | "unchanged";

/** The view the Files tab shows diffs in. A Repository's page keeps one for all its PRs, so the view stays
 * as the user moves from PR to PR. */
export class DiffViewChoice {
  view = $state<DiffView>("unified");

  /** Switches to the other view. */
  toggle() {
    this.view = this.view === "unified" ? "side-by-side" : "unified";
  }
}

export class PrFilesState {
  /** Undefined until the core answers, and null if Tsugiki doesn't hold this PR. */
  view = $state<PrFiles | null>();
  error = $state<string>();
  /** The mirror's clone under way, which a Repository's first diff waits for. */
  cloning = $state<Cloning | null>(null);
  /** The state of the Repository's mirror the core last told of, which says when its clone waits for the
   * network (#390). Undefined while the core has told of none. */
  mirror = $state<MirrorState>();
  /** Whether the mirrors' worker holds back git while GitHub can't be reached, so the PR's commits wait for
   * the network (#390). */
  held = $state(false);
  /** The reason the mirror stopped fetching the PR's head without bringing it, kept until the tab asks
   * again. */
  unfetched = $state<Unfetched>();
  /** Whether the tab shows all the files or one at a time, which the user switches until the PR closes. */
  mode = $state<FilesMode>("all");
  /** The panes' layout, which holds the Definition peek's height (#458). */
  readonly panes: PanesState;
  /** The peek while it shows under a line of the diff. One in the file view takes no place in the diff under
   * it, and its steps don't lay the diff out again (#457). Nor does a split one, which shows below the diff
   * (#459). */
  #diffPeek = $derived.by(() => this.peekOn(undefined, "inline"));
  /** The pages of the diff when it shows one file at a time: the NEWS entries, each file, and the threads
   * on files no longer in the diff. */
  pages = $derived.by(() => {
    const view = this.view;
    const ready = view?.state === "ready";
    return new FilePages({
      paths: ready ? view.files.map((file) => file.path) : [],
      news: ready && view.news.length > 0,
      gone: this.threads.some((thread) => thread.at.kind === "gone"),
    });
  });
  /** The rows that show, and where: a collapsed file shows only its header, and a gap the user expanded
   * shows the lines it left out. One file at a time, only the page on show. */
  layout = $derived.by(() => {
    const view = this.view;
    const ready = view?.state === "ready";
    const files = ready ? view.files : [];
    let threads: LaidBlock[] = this.threads.map((thread, index) => ({
      at: anchor(thread, files),
      places: this.#places(thread, index),
      id: thread.id,
      block: { kind: "thread", thread, index },
    }));
    const composer = this.composer;
    // An inline composer for a stranded target gives way to the stranded composer above its file
    // (#1333); `openLine`/`dragLines` do not open one, and `#settleComposer` closes one opened
    // before the stranding, so this guard only keeps a stale one from showing.
    if (ready && composer !== undefined && !this.#strandedAt(composer.target)) {
      threads = withUnder(threads, {
        at: { kind: "row", row: composer.row },
        places: this.#measured.get(this.#key(COMPOSER_ID)) ?? COMPOSER_ROWS,
        id: COMPOSER_ID,
        block: { kind: "composer", target: composer.target },
      });
    }
    if (ready) {
      // A stranded draft's composer sits above its file's threads, at the file's header row (#420).
      for (const entry of this.stranded) {
        if (entry.file === undefined) continue;
        const file = view.files[entry.file] as DiffFile;
        const id = strandedId(newThreadKey(entry.target));
        threads = withUnder(threads, {
          at: { kind: "row", row: file.row },
          places: this.#measured.get(this.#key(id)) ?? COMPOSER_ROWS,
          id,
          block: { kind: "stranded", target: entry.target },
        });
      }
    }
    const peek = this.#diffPeek;
    return new DiffLayout(
      ready ? view.rows : 0,
      files,
      (file) => this.collapsed(file),
      { gap: (file) => this.#held.get(file) ?? [], rest: (file, rest) => this.#after(file, rest) },
      this.#choice.view,
      peek === undefined
        ? threads
        : withPeek(threads, {
            at: peek.at,
            places: peekPlaces(peek, this.panes.peekRows),
            id: PEEK_ID,
            block: { kind: "peek", peek },
          }),
      this.#diff(view) ?? "",
      this.shown,
    );
  });
  /** The thread, the diff's row, a line at the head of a file that a gap or the file's end left out, the
   * top of the page, an exact scroll position, or a layout place to bring into view (#1240), until the diff
   * has scrolled there. Each move is a new one, so a move back to the same place scrolls again. */
  jump = $state<
    | { id: string }
    | { row: number }
    | { file: number; line: number }
    | { page: Page }
    | { scrollTop: number }
    | { reveal: number }
  >();
  /** Whether a peek opened that the diff hasn't yet scrolled into view, until the diff takes it (#458). Each
   * open is a new one, even on the same line, and a diff drawn again later doesn't scroll to it again. A
   * split peek takes the code's room below it, so the code keeps the line it opened under in view (#459). */
  peekOpened = $state(false);
  /** Whether the search in the diff shows, which Ctrl+F opens (#186). */
  searching = $state(false);
  /** The text the user searches the diff for. */
  query = $state("");
  /** The new review thread composer open under a line of the diff, if any (#404). */
  composer = $state<{ row: number; target: NewThreadTarget }>();
  /** The last commentable gutter line clicked or dragged from, which Shift+click extends (#407). */
  #anchor: { row: number; target: LineTarget } | undefined;
  /** The review thread whose reply composer is open, if any (#409). */
  replyThread = $state<string>();
  /** The draft comment whose edit composer is open, with its text when editing began (#417). */
  editDraft = $state<{
    draft: string;
    original: string;
    where?: { thread: string; at: number };
  }>();
  /** The submitted comment whose edit composer is open, with its text when editing began (#1327). */
  editSubmitted = $state<EditSubmitted>();
  /** The signed-in user, whose own submitted comments carry Edit (#1327). Set from the PR view. */
  viewer = $state<string | null>(null);
  /** Whether Ctrl+F has asked the search box for focus, until the box takes it. */
  searchWantsFocus = $state(false);
  /** Whether the search has closed and handed the diff its focus back, until the diff takes it. */
  diffWantsFocus = $state(false);
  /** Whether the file view's code should take the focus, until it does: the peek in it closed, or Go to
   * definition from the peek landed on another line of it (#457). */
  viewWantsFocus = $state(false);
  /** The line Go to definition landed on, at the side of the diff its hit is at, which the diff marks for
   * a moment (#444): a row, or a line a gap opened to show (#445). Each landing is a new one, so the mark
   * shows again on the same line. */
  marked = $state.raw<Landing>();
  /** Whether Go to definition looks a word up, or Open in the peek finds its hit's row, which Escape
   * stops. */
  going = $state(false);
  /** Where the peek should take the focus, once the diff draws it: "take" for its list, or the peek itself
   * while it has none, as Go to definition opened it with several hits for the user to pick from (#446), or
   * a lookup from inside the peek runs (#447). "keep" for its list once that lookup answers, if the peek
   * still holds the focus: a focus the user moved elsewhere in the meantime stays where it is. */
  peekFocus = $state<"take" | "keep">();
  /** A line over the diff while Go to definition looks a word up, or for a moment once it found nothing. */
  notice = $state<string>();
  /** Why the core couldn't search, which the search box says. */
  searchProblem = $state<string>();
  /** How many characters the longest expanded line has, so the tab makes room for it as for the diff's. */
  columns = $state(0);
  readonly #repository: string;
  readonly #number: number;
  readonly #jumps: JumpTimer;
  readonly #choice: DiffViewChoice;
  /** How many times the core has told of the mirror states, so an answer can tell it is older than one. */
  #statesHeard = 0;
  /** The rows the core has sent, by chunk, for the diff `view` shows. */
  #chunks = new SvelteMap<number, DiffRow[]>();
  /** The spans of each row, by chunk, which come after its rows. */
  #spans = new SvelteMap<number, Span[][]>();
  /** Whether the user collapsed or opened each file they toggled, by its place among the files, which wins
   * over how the file starts. */
  #chosen = new SvelteMap<number, boolean>();
  /** Viewed marks the user changed, by path, shown while GitHub answers and until a newer core answer
   * comes. A refusal removes the mark again. */
  #viewedMarks = new SvelteMap<string, Viewed>();
  /** Files whose Viewed change is being sent, by path. */
  #viewedSending = new SvelteSet<string>();
  /** For each accepted Viewed change by path, the question number the tab had asked when it was accepted,
   * so a core answer to an older question doesn't replace the mark. */
  #viewedAccepted = new SvelteMap<string, number>();
  /** The diff's change count, so an answer to a change for an older diff doesn't touch this one's Viewed
   * marks. */
  #epoch = 0;
  /** What the check found changed since the user's Review, while the PR view says it's a Stale review the
   * check could run on: the head it read, and the paths it named, each with whether only in whitespace. The
   * map is made anew with each verdict, so it needn't be reactive itself. */
  #since = $state.raw<{ head: string; files: ReadonlyMap<string, boolean> }>();
  /** The verdict `#since` holds, as text, so a read of the PR view with the same verdict changes nothing. */
  #sinceKey = "";
  /** Whether the tab shows the first file changed since the user's Review once the diff comes. */
  #showingChanges = false;
  /** The lines expanded gaps show, by `file:line` at the head, once the core sends them. A gap shows the
   * lines held, so a click that fails shows nothing, and two that overlap ask for the same lines. */
  #lines = new SvelteMap<string, HeadLine>();
  /** The runs of lines held, by the file's place, in order, which the layout shows where gaps and the ends
   * of files leave them out. */
  #held = new SvelteMap<number, Lines[]>();
  /** How many lines each file has at the head, by its place, once an answer stopped short at its end. */
  #lengths = new SvelteMap<number, number>();
  /** The threads the user folded or opened, against how each starts: open, or folded once resolved. */
  #flipped = new SvelteSet<string>();
  /** Unsent text for new review threads as the composers last saved it, before a read of the PR brings it. */
  #lineSaved = new SvelteMap<string, SavedUnsent>();
  /** Unsent text for review thread replies as the composers last saved it, before a read brings it (#409). */
  #replySaved = new SvelteMap<string, SavedUnsent>();
  /** Unsent text for draft edits as the composers last saved it, before a read brings it (#417). */
  #editSaved = new SvelteMap<string, SavedUnsent>();
  /** Unsent text for submitted comment edits lives on the PR view that owns this Files state
   * (#1327, #1347): no second map here. Each read of the diff hands its submitted edits to that
   * owner, and notes and reads delegate there. Bare, as in tests that drive the tab alone, a stub
   * owner stands in. */
  /** The places of each open thread the tab has measured, by its id and the view it was drawn in: a thread
   * side by side is as wide as its column, so it wraps and takes more places than in the unified view. */
  #measured = new SvelteMap<string, number>();
  /** Unsent new-thread text whose lines changed in a newer push, waiting for the user to place it again
   * (#420): each saved target flagged as needing placement, with its text, and the file it sits in when
   * the current diff still has that file. */
  get stranded(): { target: NewThreadTarget; saved: SavedUnsent; file: number | undefined }[] {
    if (this.view?.state !== "ready") return [];
    const view = this.view;
    const keys = new SvelteSet<string>();
    for (const entry of view.unsent) keys.add(newThreadKey(entry.target));
    for (const key of this.#lineSaved.keys()) keys.add(key);
    const found: { target: NewThreadTarget; saved: SavedUnsent; file: number | undefined }[] = [];
    for (const key of keys) {
      if (this.#dismissedStranded.has(key)) continue;
      const saved = this.#savedAt(key);
      if (!needsPlacement(saved)) continue;
      const target = this.targetOfStranded(key, view);
      if (target === undefined) continue;
      const index = view.files.findIndex((file) => file.path === target.path);
      found.push({ target, saved: saved as SavedUnsent, file: index === -1 ? undefined : index });
    }
    return found;
  }

  /** The target key `key` names, from the read or from a local stranding (#420). */
  targetOfStranded(key: string, view: Ready): NewThreadTarget | undefined {
    return (
      view.unsent.find((entry) => newThreadKey(entry.target) === key)?.target ?? this.#strandedLocal.get(key)
    );
  }

  /** New-thread targets a composer stranded locally, by their key (#420). */
  #strandedLocal = new SvelteMap<string, NewThreadTarget>();
  /** Refusals of stranded placements, by source target key (#420, #1334). An entry lives while its
   * target stays stranded. Paths that stop stranding it are dismissal, a local stranding, a saved
   * state that is no longer stranded, and a read that drops the mark. Each deletes the entry, so a
   * later stranding under the same key starts with none. */
  #placementProblem = new SvelteMap<string, string>();

  /** The refusal of `target`'s placement, when placing its stranded text was refused (#420, #1334).
   * `undefined` means the composer is no new-thread one and so holds no placement refusal. */
  placementProblem(target: NewThreadTarget | undefined): string | undefined {
    return target === undefined ? undefined : this.#placementProblem.get(newThreadKey(target));
  }
  /** The flush each open stranded composer's registered, by its target's key, so a click on a line
   * number can save that composer's latest edit before the Store moves its text (#420). */
  #flushStranded = new SvelteMap<string, () => Promise<void>>();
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
  #ownClaim = new SvelteMap<string, number>();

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

  /** Whether a placement of stranded text is already in flight (#420). */
  #placing = false;

  /** The thread to move to once the diff comes, as one opened from the Conversation before it did. */
  #revealing: string | undefined;
  /** The thread the tab last moved to, which F8 goes on from. */
  #current: string | undefined;
  /** The place among the threads F8 goes on from once a move to a page has dropped the thread it was on:
   * half a place before the page's first thread. */
  #threadFrom: number | undefined;
  /** The row of the change the tab last moved to, which F7 goes on from. */
  #change: number | undefined;
  /** The page the user last moved to, which the tab shows one file at a time. */
  #page = $state<Page>();
  /** The place at the top of the tab, below 0 inside the NEWS entries, once the tab has said where it is. */
  #top = $state<number>();
  /** Which page the tab is at with all the files, which the next and the previous file, the switch to one
   * file at a time and the rail's tree go on from. */
  #tabAt = $state.raw<TabAt>({ kind: "scrolled" });
  /** How many times the file on screen has changed, by its path. */
  #screenChanges = $state(0);
  /** The path of the file on screen as `#screenChanges` last counted it. */
  #screenPath: string | undefined;
  /** What the search found in the diff `view` shows, and the files of that diff. The matches are many and
   * don't change, so they aren't deeply reactive. */
  #found = $state.raw<{ found: Found; files: DiffFile[] }>();
  /** Which match the tab is on: none when the search found nothing. */
  #at = $state<number>();
  /** The row of the match the tab last moved to, which a new query moves on from. */
  #matchRow: number | undefined;
  /** The matches in each row, by the row, with each one's place among the matches. */
  #byRow = $derived.by(() => {
    // Made anew whenever the matches change, so it needn't be reactive itself.
    // eslint-disable-next-line svelte/prefer-svelte-reactivity
    const byRow = new Map<number, { start: number; end: number; index: number }[]>();
    this.#found?.found.matches.forEach(({ row, start, end }, index) => {
      const matches = byRow.get(row) ?? [];
      matches.push({ start, end, index });
      byRow.set(row, matches);
    });
    return byRow;
  });
  #lastSearch = 0;
  /** The word the user picked in the diff `view` shows. */
  #pick = $state.raw<Pick>();
  /** The keyboard caret in the diff `view` shows, kept between words and across short lines (#1240). */
  #caret = $state.raw<Caret>();
  /** A keyboard caret move waiting on an unread chunk (#1240). */
  #pendingMove: PendingMove | undefined;
  /** Other occurrences of the word picked in the diff, from the language server (#839). */
  #highlights = new HighlightState<{ file: number; side: Side }>();
  /** The Definition peek, while it shows. */
  #peek = $state.raw<Peek>();
  /** The place `[diff] peek` names now, which each new peek asks for (#459). */
  readonly #peekSetting: () => PeekLayout;
  /** The file view over the tab, while it shows (#453). */
  #fileView = $state.raw<FileView>();
  /** Tells the Detail pane's history when a file view opens or closes, or Go to definition jumps (#456,
   * #1236). */
  readonly #historyMoved: (move: HistoryMove) => void;
  /** Reads the mounted diff scroller's live `scrollTop` (#1236). */
  #readDiffScroll: (() => number) | undefined;
  /** The last known `scrollTop` of the diff scroller (#1236). */
  #diffScrollTop = 0;
  /** A diff caret waiting for its row's chunk to arrive (#1236, #1238). */
  #pendingPick: { at: { kind: "row"; row: number }; side: DiffEnd; offset: number } | undefined;
  /** A diff history stop waiting for the diff to load before it can be restored (#1236). */
  #restoring: DiffSpot | undefined;
  /** Monotonic sequence for async diff history restores so a newer move cancels an earlier one (#1236). */
  #restoreSeq = 0;
  /** The ticket of the newest lookup, so only its answer shows. Closing the peek takes a new one, which no
   * lookup answers to. */
  #lookups = 0;
  /** The core's latest news of the index of the server that answered the newest lookup, kept until a peek
   * shows the answer (#680). */
  #news: { lookup: number; news: IndexNews } | undefined;
  #noticeTimer: ReturnType<typeof setTimeout> | undefined;
  /** The chunks asked for. Nothing draws from it, and the effect that asks shouldn't rerun on it. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity
  #asked = new Set<number>();
  /** The count of asks for each chunk's spans, so the answer to an older ask doesn't paint over a newer
   * one's. Nothing draws from it either. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity
  #spanAsks = new Map<number, number>();
  #lastQuestion = 0;
  #stopListening: (() => void)[] = [];
  #stopped = false;

  /** `panes` is the layout of the panes the Repository's page read, which the peek's height is saved in, so
   * a drag never saves the default widths over the user's. `historyMoved` hears of each file view opened or
   * closed and each successful Go to definition jump, for the Detail pane's history (#456, #1236).
   * `peekLayout` says what `[diff] peek` says at the time a peek opens (#459). */
  /** The PR view that owns submitted-edit Unsent text and answers reads of it (#1327, #1347): the
   * one owner, required at construction so no path runs ownerless. */
  readonly onPrView: SubmittedEditOwner;

  constructor(
    repository: string,
    number: number,
    panes: PanesState,
    owner: SubmittedEditOwner,
    jumps: JumpTimer = hud,
    choice: DiffViewChoice = new DiffViewChoice(),
    mode: FilesMode = "all",
    historyMoved: (move: HistoryMove) => void = () => {},
    peekLayout: () => PeekLayout = () => "inline",
  ) {
    this.#repository = repository;
    this.#number = number;
    this.panes = panes;
    this.onPrView = owner;
    this.#jumps = jumps;
    this.#choice = choice;
    this.mode = mode;
    this.#historyMoved = historyMoved;
    this.#peekSetting = peekLayout;
  }

  /** Takes the user's Review of the PR as the PR view read it (#387). A new verdict can open files the
   * last one collapsed, and the core gave the chunks the tab holds no spans for their rows, so it asks again
   * for the spans of each. */
  followReview(review: YourReview | undefined) {
    const stale = review?.kind === "stale_review" ? review : undefined;
    const key = stale === undefined ? "" : JSON.stringify([stale.head, stale.files]);
    if (key === this.#sinceKey) return;
    this.#sinceKey = key;
    this.#since = stale && {
      head: stale.head,
      // eslint-disable-next-line svelte/prefer-svelte-reactivity
      files: new Map(stale.files.map((file) => [file.path, file.whitespace_only])),
    };
    const view = this.view;
    if (view?.state !== "ready") return;
    for (const chunk of this.#asked) void this.#respan(view, chunk);
  }

  /** The PR's number, which the file view's header names. */
  get number(): number {
    return this.#number;
  }

  /** The Repository the PR is in. */
  get repository(): string {
    return this.#repository;
  }

  /** Whether the tab shows the diff unified or side by side. */
  get shownAs(): DiffView {
    return this.#choice.view;
  }

  /** Listens first, so it hears the head arrive or the clone end while it asks. */
  async load() {
    try {
      let heardCloning = false;
      let heardHeld = false;
      const mine = (repository: string, items: number[]) =>
        repository === this.#repository && items.includes(this.#number);
      const listening = await Promise.all([
        events.headsFetched.listen(({ payload }) => {
          if (mine(payload.repository, payload.items)) void this.ask();
        }),
        events.headsFetchFailed.listen(({ payload }) => {
          if (mine(payload.repository, payload.items)) this.unfetched = payload.why;
        }),
        // The core keeps why the read of the Conversation that names the PR's head failed. A tab asks it when
        // it finds the head, says why the read before failed, or has no answer yet, as its question may have
        // queued the read. A failure for all of GitHub leaves the tab waiting, and asking would queue the
        // read again.
        events.readFailed.listen(({ payload }) => {
          const view = this.view;
          const waits =
            view === undefined ||
            view?.state === "finding_head" ||
            (view?.state === "unread" && view.why !== payload.why);
          const own = payload.why !== "waits_on_github";
          if (own && waits && mine(payload.repository, [payload.number])) void this.ask();
        }),
        // A sync that moves the PR's head changes its diff.
        events.changed.listen(({ payload }) => {
          if (mine(payload.repository, payload.items)) void this.ask();
        }),
        events.cloningChanged.listen(({ payload }) => {
          this.cloning = payload;
          heardCloning = true;
          if (payload === null) void this.ask();
        }),
        events.mirrorStatesChanged.listen(({ payload }) => {
          this.mirror = this.#mine(payload);
          this.#statesHeard += 1;
          this.#followMirror();
        }),
        events.mirrorsHeldChanged.listen(({ payload }) => {
          heardHeld = true;
          this.#heardHeld(payload);
        }),
      ]);
      this.#stopListening = listening;
      if (this.#stopped) {
        this.stop();
        return;
      }
      const statesHeard = this.#statesHeard;
      const [cloning, states, held] = await Promise.all([
        commands.cloning(),
        commands.mirrorStates(),
        commands.mirrorsHeld(),
      ]);
      // An event that arrived while asking is newer than these answers.
      if (!heardCloning) this.cloning = cloning;
      if (statesHeard === this.#statesHeard) this.mirror = this.#mine(states);
      if (!heardHeld) this.held = held;
      await this.ask();
    } catch (e) {
      this.error = String(e);
    }
  }

  /** Stops hearing the core, as the PR leaves the Detail pane. A lookup still under way goes nowhere, so its
   * answer opens or closes no file view the history would record for a PR not on show (#457). */
  stop() {
    this.#stopped = true;
    this.cancelPendingPick();
    this.#highlights.clear();
    this.#fileView?.code.clearHighlights();
    this.#dropPeek();
    clearTimeout(this.#noticeTimer);
    for (const stop of this.#stopListening) stop();
    this.#stopListening = [];
  }

  /** Asks the core what the tab shows now. A new head brings new rows, as does a new merge base: a PR
   * moved to another Target branch keeps its head, and its diff can list other files in the places the tab
   * holds. The core hands a head the mirror lacks to the mirror again as it answers, so this is also how
   * the user tries again after a fetch failed. */
  async ask() {
    // The core hands the head to the mirror again, so a failure heard before is of a fetch that's over. One
    // the mirror sent before this can land after it, and shows until the next answer or failure.
    this.unfetched = undefined;
    this.#lastQuestion += 1;
    const question = this.#lastQuestion;
    const statesHeard = this.#statesHeard;
    const answer = await this.#safely(() => commands.pullRequestFiles(this.#repository, this.#number));
    // A newer question reads newer facts, so this drops an older answer that arrives late.
    if (question !== this.#lastQuestion || answer === undefined) return;
    const anew = this.#diff(answer) !== this.#diff(this.view);
    const pagesBefore = this.pages;
    if (anew) {
      this.#chunks.clear();
      this.#spans.clear();
      this.#asked.clear();
      this.#chosen.clear();
      this.#viewedMarks.clear();
      this.#viewedAccepted.clear();
      this.#epoch += 1;
      this.#lines.clear();
      this.#held.clear();
      this.#lengths.clear();
      this.columns = 0;
      this.#change = undefined;
      this.#threadFrom = undefined;
      // The matches name rows of the diff before.
      this.#found = undefined;
      this.#at = undefined;
      this.#matchRow = undefined;
      // So do the pick, its caret, its occurrences, the peek under its line and the line Go to definition
      // marked.
      this.#pick = undefined;
      this.#caret = undefined;
      this.#pendingPick = undefined;
      this.#pendingMove = undefined;
      this.#highlights.clear();
      this.#fileView?.code.clearHighlights();
      this.#diffScrollTop = 0;
      this.#dropPeek();
      this.marked = undefined;
      this.composer = undefined;
      this.#anchor = undefined;
      this.replyThread = undefined;
      // The page a move went to has its place among the pages before.
      this.#tabAt = { kind: "scrolled" };
    }
    // The threads the tab showed with the same diff, whose lines it has opened.
    const before = anew ? [] : this.threads;
    this.view = answer;
    // The PR view owns submitted-edit Unsent text (#1347): hand this read's edits to it, so its
    // reader answers the same merged state the Files helpers answer from.
    if (answer?.state === "ready") {
      for (const entry of answer.unsent_submitted_edits)
        this.onPrView.noteSubmittedEditUnsent(entry.comment, entry.saved);
    }
    // Judge the landed answer itself, not the merged local-plus-view state (#1334): on a ready answer,
    // a place the answer holds absent, as a draft or empty is no longer waiting, so its stored refusal
    // goes. A non-ready answer says nothing about any place and deletes none.
    if (answer?.state === "ready") {
      for (const key of [...this.#placementProblem.keys()]) {
        const saved = answer.unsent.find((one) => newThreadKey(one.target) === key)?.saved;
        if (!needsPlacement(saved)) this.#placementProblem.delete(key);
      }
    }
    // A read can strand the open composer's target (#1333): settle it as the read lands.
    this.#settleComposer();
    await this.#accept(answer);
    this.#reconcileViewed(question, answer);
    // The newer diff shows the same file, wherever it lists it.
    if (anew && this.#page !== undefined) this.#page = this.pages.carried(this.#page, pagesBefore);
    this.#noteScreen();
    // A thread on a line no hunk shows opens the lines around it, once.
    for (const thread of this.threads) {
      if (thread.at.kind !== "outside" || before.some((shown) => shown.id === thread.id)) continue;
      void this.#openAround(thread.at.file, thread.at.head_line);
    }
    if (this.#restoring !== undefined && answer?.state === "ready") this.restoreDiff(this.#restoring);
    if (this.#revealing !== undefined && answer?.state === "ready") this.reveal(this.#revealing);
    if (this.#showingChanges && answer?.state === "ready") this.showChanges();
    // The rows of a new diff hold other matches, and the tab stays where the user is.
    if (anew && this.query !== "") void this.#search(this.query, false);
    // Mirror states told of while the core answered can be newer than the answer.
    if (statesHeard !== this.#statesHeard) this.#followMirror();
  }

  /** Tells the core which diff the window accepted on screen, so the Lookup checkout and language servers
   * follow it instead of a read that finished later (#785). A view the user left publishes nothing. The
   * read waits for the core to take the diff, so a search's reread sees the checkout moved. */
  async #accept(answer: PrFiles | null | undefined): Promise<void> {
    if (this.#stopped || answer?.state !== "ready") return;
    await Promise.resolve(
      commands.acceptDiff({
        repository: this.#repository,
        sequence: nextAcceptedDiff(),
        base: answer.base,
        head: answer.head,
        files: answer.files.map((file) => file.path),
      }),
    ).catch(() => undefined);
  }

  /** Asks again when the mirror states the core last told of disagree with the tab's clone: the user
   * answered where the mirror gets its objects, or the clone came to wait for that answer. */
  #followMirror() {
    const view = this.view?.state;
    const asks = this.mirror?.state === "asking";
    if ((view === "asking" || view === "cloning") && asks !== (view === "asking")) {
      void this.ask();
    }
  }

  /** The state of the Repository's mirror among `states`. The core matches names in any case. */
  #mine(states: RepositoryMirror[]): MirrorState | undefined {
    const name = this.#repository.toLowerCase();
    return states.find((one) => one.repository.toLowerCase() === name)?.state;
  }

  /** Keeps whether the worker holds back git. Back online, a tab that waits for the PR's commits asks
   * again, as Try again does, so a fetch that failed for want of the network goes on without a click. */
  #heardHeld(held: boolean) {
    const back = this.held && !held;
    this.held = held;
    if (back && (this.view?.state === "fetching" || this.heldBack !== undefined)) void this.ask();
  }

  /** The review threads, in the order the tab shows them. */
  get threads(): DiffThread[] {
    const view = this.view;
    return view?.state === "ready" && view.threads.kind === "shown" ? view.threads.threads : [];
  }

  /** Whether the viewer's Pending review is open, from the cached review's drafts, including those begun on
   * github.com. */
  get pendingReview(): boolean {
    const view = this.view;
    if (view?.state === "ready" && view.pending_review) return true;
    return this.threads.some((thread) => thread.comments.some((comment) => comment.submission === "pending"));
  }

  /** Whether the cached read says the viewer has no Pending review (#419). Nothing until a ready view
   * names none: an unread Files view doesn't know, as the Submit form's unread Pending review doesn't. */
  get pendingKnownNone(): boolean {
    const view = this.view;
    return view?.state === "ready" && !view.pending_review && !this.pendingReview;
  }

  /** Whether any new-thread, reply or draft-edit composer of the Files tab holds Unsent text (#413, #409,
   * #417). */
  get hasUnsentText(): boolean {
    const view = this.view;
    const ready = view?.state === "ready" ? view : undefined;
    const keys = [
      ...(ready?.unsent.map((entry) => newThreadKey(entry.target)) ?? []),
      ...this.#lineSaved.keys(),
    ];
    const replies = [
      ...(ready?.unsent_replies.map((entry) => entry.thread) ?? []),
      ...this.#replySaved.keys(),
    ];
    const edits = [...(ready?.unsent_edits.map((entry) => entry.draft) ?? []), ...this.#editSaved.keys()];
    return (
      keys.some((key) => hasText(this.#savedAt(key))) ||
      replies.some((thread) => hasText(this.#replySavedAt(thread))) ||
      edits.some((draft) => hasText(this.#editSavedAt(draft))) ||
      // The owner's enumeration alone: each ready read feeds its submitted edits to the owner
      // as it lands, so the owner already names every comment this tab's read named (#1347).
      this.onPrView.submittedEditComments().some((comment) => hasText(this.unsentSubmitted(comment)))
    );
  }

  /** The target of a new review thread on line row `row`, or nothing when the row takes no comment. Expanded
   * lines take none. Side by side, `picked` is the half the number was clicked in: a removed line's number
   * sits on the left and an added line's on the right, and a context line counts as RIGHT from either side;
   * unified, the row's kind decides, as a removed line is LEFT and the rest RIGHT. */
  lineTarget(row: number, picked?: Column): LineTarget | undefined {
    const view = this.view;
    if (view?.state !== "ready") return undefined;
    const diffRow = this.row(row);
    let side: ReviewSide;
    let line: number;
    switch (diffRow?.kind) {
      case "added":
        side = "RIGHT";
        line = diffRow.new;
        break;
      case "removed":
        side = "LEFT";
        line = diffRow.old;
        break;
      case "context":
        side = "RIGHT";
        line = diffRow.new;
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
      const kind = this.row(row)?.kind;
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
    const at = this.layout.at(place);
    const index =
      at.kind === "pair" ? (side === "LEFT" ? at.removed : at.added) : at.kind === "row" ? at.row : null;
    if (index === null) return undefined;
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
    if (this.shownAs === "side-by-side") {
      if (anchor.target.side !== target.side) return undefined;
      const side = anchor.target.side;
      const fromPlace = this.layout.placeOfRow(anchor.row) as number;
      const toPlace = this.layout.placeOfRow(row) as number;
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
    if (this.shownAs === "side-by-side") {
      const fromPlace = this.layout.placeOfRow(from) as number;
      const toPlace = this.layout.placeOfRow(to) as number;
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
      const kind = this.row(row)?.kind;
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
   * there (#420) while stranded text waits, or a writable Repository or Unsent text already saved there. */
  canOpenLine(row: number, readOnly: boolean): boolean {
    const target = this.lineTarget(row);
    return target !== undefined && (!readOnly || hasText(this.unsentFor(target)) || this.stranded.length > 0);
  }

  /** Strands the Unsent text at `target` locally (#420): the core's changed-lines refusal marked it in the
   * Store, and this keeps the tab showing it waiting for placement until a read brings the mark back. */
  strandLocally(target: NewThreadTarget, saved: SavedUnsent) {
    const key = newThreadKey(target);
    this.#strandedLocal.set(key, target);
    this.#placementProblem.delete(key);
    this.noteLineUnsent(target, saved);
    this.closeComposer();
  }

  /** Hides the stranded composer for `target` in this tab, keeping its Unsent text (#420). A read that
   * still carries the mark brings it back, as a restart does. Its placement refusal clears with it
   * (#1334). */
  dismissStranded(target: NewThreadTarget) {
    const key = newThreadKey(target);
    this.#dismissedStranded.add(key);
    this.#placementProblem.delete(key);
  }

  /** Stranded targets dismissed in this tab (#420). */
  #dismissedStranded = new SvelteSet<string>();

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
      const current = this.unsentFor(entry.target) as SavedUnsent;
      // Cleared (or started checking) text has nothing to place: the stranded composer gives way.
      if (current.state.kind !== "draft" && current.state.kind !== "stranded") return;
      // The flush was overtaken: dismissed, or edited past the saved state the flush started from.
      // Send no move then; the next click places the text as it now stands. A flush that saved an
      // edit lands at the composer's current revision, the pass case here.
      if (this.#dismissedStranded.has(key) || current.revision !== before) return;
      const { revision } = current;
      const { body } = current.state;
      const answer = await moveUnsentText(
        { repository: this.repository, kind: "new_thread", number: this.number, target: entry.target },
        { repository: this.repository, kind: "new_thread", number: this.number, target: destination },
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
      this.noteLineUnsent(entry.target, { revision: revision + 1, state: { kind: "empty" } });
      this.noteLineUnsent(destination, {
        revision: landed,
        state: { kind: "draft", body, not_sent: false },
      });
      if (!dismissed) {
        this.#anchor = undefined;
        this.#showComposer(row, destination);
      }
    } finally {
      this.#placing = false;
    }
  }

  /** Shows the composer under row `row` for `target`, unless it is already open there, or the target is
   * stranded (#1333). The stranded composer above the file is the one place for that text. */
  #showComposer(row: number, target: NewThreadTarget) {
    if (this.#strandedAt(target)) return;
    if (this.composer?.row === row && sameTarget(this.composer.target, target)) return;
    this.#measured.delete(this.#key(COMPOSER_ID));
    this.replyThread = undefined;
    this.editDraft = undefined;
    this.#forgetEditReveal();
    this.editSubmitted = undefined;
    this.composer = { row, target };
  }

  /** Whether `target` is stranded, waiting for placement (#1333). Its composer above the file is the
   * only one for that text, so no inline composer opens for the same target. */
  #strandedAt(target: NewThreadTarget): boolean {
    return this.stranded.some((entry) => sameTarget(entry.target, target));
  }

  /** Whether either end line of `target` is a stranded single-line target (#1333). The test runs
   * against the stranded entries' own targets, so a range that starts or ends on a stranded draft's
   * line is refused, as a click on that line is. */
  #touchesStranded(target: NewThreadTarget): boolean {
    if (this.#strandedAt(target)) return true;
    if (target.kind !== "line" || target.start === null) return false;
    const startsHere: NewThreadTarget = {
      kind: "line",
      path: target.path,
      side: target.start.side,
      line: target.start.line,
      start: null,
      head: target.head,
    };
    const endsHere: NewThreadTarget = {
      kind: "line",
      path: target.path,
      side: target.side,
      line: target.line,
      start: null,
      head: target.head,
    };
    return this.#strandedAt(startsHere) || this.#strandedAt(endsHere);
  }

  /** The stranded entry a line click places (#1331): the composer from `#editingStranded`, the one
   * the user used last, when one waits; otherwise the single waiting entry, which is also the only
   * choice in a Read-only Repository, whose composers take no edit and claim only on mount.
   * Clicking the claimed entry's own line places nothing, as it did before #1331: the text already
   * sits at that anchor, and the stranded composer above the file is the one place for that text
   * (#1333). With several waiting and none claimed, the click places nothing. */
  #toPlace(target: NewThreadTarget, readOnly = false) {
    const entries = this.stranded;
    const editingKey = this.#editingStranded?.key;
    const editing =
      editingKey === undefined
        ? undefined
        : entries.find((entry) => newThreadKey(entry.target) === editingKey);
    if (editing !== undefined) {
      return sameTarget(editing.target, target) ? undefined : editing;
    }
    if (readOnly) {
      return entries.find((entry) => !sameTarget(entry.target, target));
    }
    if (entries.length !== 1) return undefined;
    // Length one gives the entry; the assertion answers the type checker, which indexes unchecked.
    const only = entries[0]!;
    return sameTarget(only.target, target) ? undefined : only;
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
      const entry = this.#toPlace(target, readOnly);
      if (entry !== undefined) {
        void this.placeStranded(entry, target, row);
        return;
      }
    }
    let chosen: NewThreadTarget = target;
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
    if (this.#touchesStranded(chosen)) {
      this.#anchor = { row, target };
      return;
    }
    if (nextAnchor !== undefined) this.#anchor = nextAnchor;
    this.#showComposer(at, chosen);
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
      const entry = this.#toPlace(start, readOnly);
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
    if (this.#touchesStranded(dragged.target)) {
      this.#anchor = { row: from, target: start };
      return;
    }
    this.#anchor = { row: from, target: start };
    this.#showComposer(dragged.row, dragged.target);
  }

  /** Closes the composer under the diff's rows, keeping its Unsent text. */
  closeComposer() {
    this.#measured.delete(this.#key(COMPOSER_ID));
    this.composer = undefined;
  }

  /** The saved state of new review thread `target`, as the view last read or a composer last saved it. */
  unsentFor(target: NewThreadTarget): SavedUnsent | undefined {
    return this.#savedAt(newThreadKey(target));
  }

  /** The saved state of the new review thread whose key is `key`, as the view last read or a composer last
   * saved it. A newer read wins over what a composer saved before it. */
  #savedAt(key: string): SavedUnsent | undefined {
    const local = this.#lineSaved.get(key);
    const view = this.view;
    const remote =
      view?.state === "ready"
        ? view.unsent.find((entry) => newThreadKey(entry.target) === key)?.saved
        : undefined;
    if (local === undefined) return remote;
    if (remote === undefined || local.revision >= remote.revision) return local;
    return remote;
  }

  /** Keeps the saved state a composer handed over before a read brings it back in the view. A note
   * that is itself no longer stranded text ends that place's wait, so its stored refusal goes with
   * it (#1334). No answer reaches this site, so it judges the note it wrote; `ask` judges the landed
   * answer. */
  noteLineUnsent(target: NewThreadTarget, saved: SavedUnsent) {
    const key = newThreadKey(target);
    this.#lineSaved.set(key, saved);
    if (!needsPlacement(saved)) this.#placementProblem.delete(key);
    // A note can strand the open composer's own target (#1333): settle it here, where the saved
    // state changes, so no hidden composer later resurrects beside the stranded one.
    this.#settleComposer();
  }

  /** Closes the inline composer when its target is stranded (#1333). The stranded composer above
   * the file is the one place for that text; a composer left set would disagree with the tab and
   * could reappear when the stranded entry leaves. */
  #settleComposer() {
    if (this.composer !== undefined && this.#strandedAt(this.composer.target)) this.closeComposer();
  }

  /** Stranded drafts on files the current diff no longer has, which the tab shows above the diff (#420). */
  get orphanStranded(): { target: NewThreadTarget; saved: SavedUnsent }[] {
    return this.stranded.filter((entry) => entry.file === undefined);
  }

  /** Whether the thread offers Reply: a writable Repository or saved Unsent text for its reply. */
  canOpenReply(thread: string, readOnly: boolean): boolean {
    return !readOnly || hasText(this.unsentReply(thread));
  }

  /** Opens the reply composer under review thread `thread`, unless it is already open there. */
  openReply(thread: string, readOnly = false) {
    if (!this.canOpenReply(thread, readOnly)) return;
    if (this.replyThread !== thread) {
      this.closeComposer();
      this.editDraft = undefined;
      this.#forgetEditReveal();
      this.editSubmitted = undefined;
      this.replyThread = thread;
    }
  }

  /** Closes the reply composer under the diff's threads, keeping its Unsent text. */
  closeReply() {
    this.replyThread = undefined;
  }

  /** The saved state of the reply in review thread `thread`, as the view last read or a composer last saved
   * it. */
  unsentReply(thread: string): SavedUnsent | undefined {
    return this.#replySavedAt(thread);
  }

  /** The saved state of the reply in review thread `thread`, with a newer read winning over what a composer
   * saved before it. */
  #replySavedAt(thread: string): SavedUnsent | undefined {
    const local = this.#replySaved.get(thread);
    const view = this.view;
    const remote =
      view?.state === "ready"
        ? view.unsent_replies.find((entry) => entry.thread === thread)?.saved
        : undefined;
    if (local === undefined) return remote;
    if (remote === undefined || local.revision >= remote.revision) return local;
    return remote;
  }

  /** Keeps the saved state a reply composer handed over before a read brings it back in the view. */
  noteReplyUnsent(thread: string, saved: SavedUnsent) {
    this.#replySaved.set(thread, saved);
  }

  /** Whether draft `draft` offers Edit: a writable Repository or saved Unsent text for its edit (#417). */
  canOpenEdit(draft: string, readOnly: boolean): boolean {
    return !readOnly || hasText(this.unsentEdit(draft));
  }

  /** Opens the edit composer at draft `draft`'s place, with the text `original` captured as the edit began
   * (#417). `where` is the thread and comment index the draft showed at, which keeps the composer in place
   * when a refresh drops the draft from Pending. */
  openEdit(draft: string, original: string, readOnly = false, where?: { thread: string; at: number }) {
    if (!this.canOpenEdit(draft, readOnly)) return;
    if (this.editDraft?.draft === draft) return;
    this.closeComposer();
    this.replyThread = undefined;
    this.#forgetEditReveal();
    this.editSubmitted = undefined;
    this.editDraft = { draft, original, ...(where === undefined ? {} : { where }) };
  }

  /** Closes the edit composer, keeping its Unsent text. */
  closeEdit() {
    this.editDraft = undefined;
  }

  /** The open draft edit when no shown thread holds its place, so the tab renders it itself (#417). */
  get orphanEdit(): { draft: string; original: string } | undefined {
    const edit = this.editDraft;
    if (edit === undefined) return undefined;
    const shown = this.threads.some(
      (thread, at) =>
        !this.folded(at) &&
        (thread.id === edit.where?.thread ||
          thread.comments.some(
            (comment) => comment.submission === "pending" && comment.draft === edit.draft,
          )),
    );
    return shown ? undefined : edit;
  }

  /** Saving draft `draft`'s edit from `original` is unsafe once GitHub's draft is gone, is no longer
   * Pending, or holds another body; undefined while it is still Pending with that text (#417). */
  editProblem(draft: string, original: string): string | undefined {
    const view = this.view;
    if (view?.state !== "ready" || view.threads.kind === "held_back") return undefined;
    const comment = this.threads.flatMap((thread) => thread.comments).find((one) => one.draft === draft);
    if (comment === undefined || comment.submission !== "pending") {
      return "This draft is no longer in your Pending review. Your edit is kept; reopen the PR to see your drafts.";
    }
    if (normalizedDraft(comment.body) !== normalizedDraft(original)) {
      return "This draft has changed on GitHub since you opened it. Your edit is kept; reopen the PR to see the change.";
    }
    return undefined;
  }

  /** The saved state of the edit of draft `draft`, as the view last read or a composer last saved it. */
  unsentEdit(draft: string): SavedUnsent | undefined {
    return this.#editSavedAt(draft);
  }

  /** The saved state of the edit of draft `draft`, with a newer read winning over what a composer saved
   * before it. */
  #editSavedAt(draft: string): SavedUnsent | undefined {
    const local = this.#editSaved.get(draft);
    const view = this.view;
    const remote =
      view?.state === "ready" ? view.unsent_edits.find((entry) => entry.draft === draft)?.saved : undefined;
    if (local === undefined) return remote;
    if (remote === undefined || local.revision >= remote.revision) return local;
    return remote;
  }

  /** Keeps the saved state an edit composer handed over before a read brings it back in the view. */
  noteEditUnsent(draft: string, saved: SavedUnsent) {
    this.#editSaved.set(draft, saved);
  }

  /** Whether submitted `comment` offers Edit: a writable Repository or saved Unsent text for its edit
   * (#1327). */
  canOpenSubmittedEdit(comment: string, readOnly: boolean): boolean {
    return !readOnly || hasText(this.unsentSubmitted(comment));
  }

  /** Whether `comment` is the viewer's own submitted comment, which carries Edit (#1327). */
  isOwnSubmitted(comment: { author: string | null; submission: string }): boolean {
    return (
      comment.submission === "submitted" &&
      this.viewer !== null &&
      comment.author !== null &&
      comment.author.toLowerCase() === this.viewer.toLowerCase()
    );
  }

  /** Opens the edit composer at submitted comment `comment`'s place, with the text `original` captured
   * as the edit began (#1327). `where` is the thread and comment index the comment showed at, which
   * keeps the composer in place when a refresh drops the comment from the thread. */
  openSubmittedEdit(
    comment: string,
    original: string,
    readOnly = false,
    where?: { thread: string; at?: number },
  ) {
    if (!this.canOpenSubmittedEdit(comment, readOnly)) return;
    if (this.editSubmitted?.comment === comment) return;
    this.#forgetEditReveal();
    this.closeComposer();
    this.replyThread = undefined;
    this.editDraft = undefined;
    this.editSubmitted = { comment, original, ...(where === undefined ? {} : { where }) };
    // The composer renders inside its thread, so the thread must be on show. Reveal it only when
    // it is not already there — a folded thread, a collapsed file or another page — as a move from
    // the Conversation does; an edit opened where it shows leaves the reading place alone (#1348).
    // Before the diff comes, the reveal waits and moves once it does, unless the edit closes first.
    const holding = this.#holdingThread();
    if (holding !== undefined && !this.#editThreadShown(holding)) this.reveal(holding);
  }

  /** Closes the submitted edit composer, keeping its Unsent text. */
  closeSubmittedEdit() {
    this.#forgetEditReveal();
    this.editSubmitted = undefined;
  }

  /** The thread holding the open submitted edit, when one is known: the thread it opened in, or
   * the one holding its comment among the loaded threads. */
  #holdingThread(): string | undefined {
    return (
      this.editSubmitted?.where?.thread ?? this.threads.find((thread) => this.submittedEditThread(thread))?.id
    );
  }

  /** Drops a reveal still waiting for the diff when it was for the edit now closing or giving way
   * to another composer, so the tab does not jump after the edit is gone (#1348). */
  #forgetEditReveal() {
    const holding = this.#holdingThread();
    if (holding !== undefined && this.#revealing === holding) this.#revealing = undefined;
  }

  /** Whether thread `id` is on show to render in: its file open and, one file at a time, its page
   * the one shown. The file test reads past the edit's collapse guard (#1348): a file the guard
   * merely holds open is not durably open, so opening the edit still reveals it to record the
   * open. Before the diff comes, or for a thread the tab doesn't show, it is not on show. */
  #editThreadShown(id: string): boolean {
    const view = this.view;
    if (view?.state !== "ready" || view.threads.kind === "held_back") return false;
    const thread = this.threads.find((shown) => shown.id === id);
    if (thread === undefined) return false;
    const page = pageOf(thread, view.files);
    if (page.kind === "file" && this.#collapsedRaw(page.file)) return false;
    const shown = this.shown;
    return shown === undefined || samePage(shown, page);
  }

  /** Whether `comment`, at `at` in the thread being drawn, shows the open submitted edit (#1327),
   * as `submittedEditAt` decides it, so the fold rule and the rendering in ReviewThread agree
   * about the same edit. */
  editingSubmitted(comment: DiffThread["comments"][number], thread: string, at: number): boolean {
    return submittedEditAt(this.editSubmitted, comment, thread, at);
  }

  /** Whether `thread` holds the open submitted edit, as `submittedEditHolds` decides it (#1327). */
  submittedEditThread(thread: DiffThread): boolean {
    return submittedEditHolds(this.editSubmitted, thread);
  }

  /** The open submitted edit when no shown thread holds its place, so the tab renders it itself
   * (#1327): the holding thread folded away is impossible while the edit holds it open, but its
   * file collapsed under it is refused and its page may not be the one on show (#1348). */
  get orphanSubmittedEdit(): { comment: string; original: string } | undefined {
    const edit = this.editSubmitted;
    if (edit === undefined) return undefined;
    const shown = this.threads.some(
      (thread, at) =>
        !this.folded(at) && this.submittedEditThread(thread) && this.#editThreadShown(thread.id),
    );
    return shown ? undefined : edit;
  }

  /** Saving submitted `comment`'s edit from `original` is unsafe once GitHub's comment is gone, is no
   * longer submitted, or holds another body; undefined while it is still submitted with that text
   * (#1327). Before the Files view loads, the PR view's Conversation content says the same, so an edit
   * opened there checks against it too. */
  submittedEditProblem(comment: string, original: string): string | undefined {
    const fromPr = this.onPrView.submittedEditProblem(comment, original);
    if (fromPr !== undefined) return fromPr;
    const view = this.view;
    if (view?.state !== "ready" || view.threads.kind === "held_back") return undefined;
    const held = this.threads
      .flatMap((thread) => thread.comments)
      .find((one) => one.submission === "submitted" && one.posted === comment);
    if (held === undefined) {
      return "This comment is no longer in the PR. Your edit is kept; reopen the PR to see it.";
    }
    if (normalizedDraft(held.body) !== normalizedDraft(original)) {
      return "This comment has changed on GitHub since you opened it. Your edit is kept; reopen the PR to see the change.";
    }
    return undefined;
  }

  /** The saved state of the edit of submitted comment `comment`, as the PR view that owns this
   * Files state holds it (#1327, #1347). The one reader: the Files helpers, the composer seed and
   * the Conversation badge all answer from the owner, whose state each Files read feeds. */
  unsentSubmitted(comment: string): SavedUnsent | undefined {
    return this.onPrView.submittedEditUnsent(comment);
  }

  /** Hands the saved state a submitted-edit composer handed over to the PR view that owns it
   * (#1327, #1347). The owner guards it against the merged state it answers with. */
  noteSubmittedUnsent(comment: string, saved: SavedUnsent) {
    this.onPrView.noteSubmittedEditUnsent(comment, saved);
  }

  /** The PR's newer head the mirror is fetching, and how many threads wait for its diff, while the tab
   * shows the diff before. */
  get heldBack(): { newer: string; count: number } | undefined {
    const view = this.view;
    if (view?.state !== "ready" || view.threads.kind !== "held_back") return undefined;
    const { newer, count } = view.threads;
    return { newer, count };
  }

  /** Whether the PR's commits wait for the network: the worker holds back git, and no fetch stopped for a
   * reason the network doesn't explain, such as GitHub having no ref for the PR. A failed git counts as the
   * network's, as offline it most likely is. */
  get waitsForNetwork(): boolean {
    return this.held && (this.unfetched === undefined || this.unfetched.kind === "git");
  }

  /** Whether thread `thread`, by its place among the threads, shows only its first line. A thread
   * holding the open submitted edit never folds (#1348): the composer renders inside it, so folding
   * would hide the edit the user is making. */
  folded(thread: number): boolean {
    const shown = this.threads[thread];
    if (shown === undefined || this.submittedEditThread(shown)) return false;
    return (shown.resolution === "resolved") !== this.#flipped.has(shown.id);
  }

  /** Folds thread `thread`, by its place among the threads, or opens it. A thread holding the open
   * submitted edit does not toggle (#1348): its chevron stays put while the edit is open, and no
   * flip is recorded to take effect when it closes. */
  toggleThread(thread: number) {
    const shown = this.threads[thread];
    if (shown === undefined || this.submittedEditThread(shown)) return;
    if (!this.#flipped.delete(shown.id)) this.#flipped.add(shown.id);
  }

  /** Notes that open thread `id`, as the view on show draws it, takes `places` places. */
  measured(id: string, places: number) {
    const key = this.#key(id);
    if (this.#measured.get(key) !== places) this.#measured.set(key, places);
  }

  /** The places thread `thread`, at `at` among the threads, takes in the view on show: one when folded. */
  #places(thread: DiffThread, at: number): number {
    return this.folded(at) ? 1 : (this.#measured.get(this.#key(thread.id)) ?? guessPlaces(thread));
  }

  /** The key an open thread `id`'s measurement goes under, in the view on show, which lays it out at a
   * height of its own. */
  #key(id: string): string {
    return `${this.shownAs}:${id}`;
  }

  /** Moves to thread `id`, open, and opens the collapsed file it is in, showing that file's page one file at
   * a time. Before the diff comes, or while the older diff of a moved head holds the threads back, it moves
   * there once the threads come. A thread the tab doesn't show stays where it is. */
  reveal(id: string) {
    const view = this.view;
    // The latest move wins over one that waits for the diff.
    this.#showingChanges = false;
    if (view?.state !== "ready" || view.threads.kind === "held_back") {
      this.#revealing = id;
      return;
    }
    this.#revealing = undefined;
    const thread = this.threads.findIndex((shown) => shown.id === id);
    const shown = this.threads[thread];
    if (shown === undefined) return;
    if (this.folded(thread)) this.toggleThread(thread);
    const page = pageOf(shown, view.files);
    // Open the file durably, past the submitted edit's collapse guard (#1348): recording the open
    // choice and refetching its spans here, rather than through toggle(), keeps the file open —
    // highlighted — after the edit closes.
    if (page.kind === "file" && this.#collapsedRaw(page.file)) {
      this.#chosen.set(page.file, false);
      this.#opened(view, [page.file]);
    }
    this.#turnTo(page);
    this.#current = id;
    this.#threadFrom = undefined;
    this.#pendingPick = undefined;
    this.#pendingMove = undefined;
    this.jump = { id };
  }

  /** Moves to the next unresolved thread after the one the tab last moved to, or by `step` -1 to the one
   * before, round from the end to the start. Without one, or once a new diff dropped it, it starts from the
   * page the tab last moved to, or else from the end it moves away from. */
  nextThread(step: 1 | -1) {
    const threads = this.threads;
    const open = threads.flatMap((thread, at) => (thread.resolution === "open" ? [at] : []));
    const current = threads.findIndex((thread) => thread.id === this.#current);
    const from = current !== -1 ? current : (this.#threadFrom ?? (step === 1 ? -1 : threads.length));
    const next = cycle(open, from, step);
    const id = next === undefined ? undefined : threads[next]?.id;
    if (id !== undefined) this.reveal(id);
  }

  /** Moves to the change after the one the tab last moved to, or by `step` -1 to the one before, round from
   * the end to the start, and opens the file it is in if that is collapsed. Without one, it starts from the
   * end it moves away from. */
  nextChange(step: 1 | -1) {
    const view = this.view;
    if (view?.state !== "ready") return;
    const rows = view.files.flatMap((file) => file.pairs.map((pair) => pair.row));
    const row = cycle(rows, this.#change ?? (step === 1 ? -1 : Infinity), step);
    if (row === undefined) return;
    this.#change = row;
    this.#moveTo(view.files, row);
  }

  /** Notes that place `place` is at the top of the tab, below 0 inside the NEWS entries, with `end` whether
   * the tab is scrolled as far as it goes, as the user scrolls, or as `landing`, where a move to a page
   * scrolled the tab. The tab stays at the page a move went to while the top stays where it landed, or
   * while the tab stays at its end if it landed there, as a short file near the end does, whatever the
   * layout changes at the top. A row that keeps its place as a layout changes above it moves the top, so
   * a move that landed short of the end leaves the tab at the page at the top, its header there. */
  scrolled(place: number, { end = false, landing = false } = {}) {
    this.#top = place;
    const at = this.#tabAt;
    if (at.kind === "landed" && landing) this.#tabAt = { ...at, place, end };
    else if (at.kind === "landed" && at.place !== undefined && at.place !== place && !(at.end && end))
      this.#tabAt = { kind: "scrolled" };
    this.#noteScreen();
  }

  /** The page on show while the tab shows one file at a time: the one the user last moved to, or the first
   * once the diff doesn't have that one. */
  get shown(): Page | undefined {
    if (this.mode === "all") return undefined;
    const page = this.#page;
    return page !== undefined && this.pages.has(page) ? page : this.pages.first;
  }

  /** The page on show, or with all the files, the page the tab is at, the first before the tab has said
   * where it is. */
  #atTop(): Page | undefined {
    return (this.mode === "one" ? this.shown : this.#allAt()) ?? this.pages.first;
  }

  /** With all the files, the page the tab is at: the one a move went to while the top stays where it
   * landed, or else the page at the top. Nothing before the tab has said where it is. */
  #allAt(): Page | undefined {
    const at = this.#tabAt;
    if (at.kind === "landed") return at.page;
    const top = this.#top;
    if (top === undefined) return undefined;
    return top < 0 ? { kind: "news" } : this.layout.pageAt(top);
  }

  /** Switches between all the files and one at a time. The page the tab is at becomes the one on show, and
   * the tab keeps the place as it switches back. */
  toggleMode() {
    if (this.mode === "one") {
      this.mode = "all";
    } else {
      this.#page = this.#atTop();
      this.mode = "one";
    }
    this.#noteScreen();
  }

  /** Switches to `mode` as `toggleMode` does, keeping the place, or does nothing while it is on show. */
  showMode(mode: FilesMode) {
    if (mode !== this.mode) this.toggleMode();
  }

  /** Goes to the next file, or by `step` -1 to the one before, from the page on show or at the top: one
   * file at a time it shows that file, and with all the files it scrolls to its header. The NEWS entries
   * come first and the threads on files no longer in the diff last, and it stops at either end. */
  nextFile(step: 1 | -1) {
    const from = this.#atTop();
    const to = from === undefined ? undefined : this.pages.step(from, step);
    if (to !== undefined) this.#show(to);
  }

  /** The paths of the files the diff changes, in its order, once it is ready. Undefined until the core first
   * answers, or fails to, and none for any answer but a diff. */
  get paths(): string[] | undefined {
    const view = this.view;
    if (view === undefined) return this.error === undefined ? undefined : [];
    return view?.state === "ready" ? view.files.map((file) => file.path) : [];
  }

  /** Goes to the file at `file` among the diff's files. */
  showFile(file: number) {
    this.#show({ kind: "file", file });
  }

  /** The file on screen, by its place among the diff's files, which the rail's tree marks (#604): the one
   * on show one file at a time, or else the page the tab is at. Nothing while the NEWS entries or the
   * threads on files no longer in the diff are there, nor before the tab has said where it is. */
  get onScreen(): number | undefined {
    const page = this.mode === "one" ? this.shown : this.#allAt();
    return page?.kind === "file" ? page.file : undefined;
  }

  /** How many times the file on screen has changed, by its path, as a move, a scroll, a switch between all
   * the files and one at a time, or a newer diff changed it. The rail's tree holds its cursor while this
   * stays as it was. */
  get screenChanges(): number {
    return this.#screenChanges;
  }

  /** Goes to the file at `file` among the diff's files from its top, as a click on it in the rail's tree
   * does (#604): one file at a time it shows that file, and with all the files it scrolls to its header,
   * opening the file if it is collapsed. The file view over the tab closes, as Back does, and its peek with
   * it, so the tab shows the file. */
  goToFile(file: number) {
    if (this.#fileView !== undefined) this.closeFileView();
    this.#dropPeek();
    if (this.collapsed(file)) this.toggle(file);
    this.showFile(file);
  }

  /** Opens the file at `path` from its top, as quick open does (#558): one file at a time it shows that
   * file, and with all the files it scrolls to its header, opening the file if it is collapsed. The file
   * view over the tab closes, as Back does, and its peek with it, whether the file opens or not, so the tab
   * shows what it holds. A path the diff on show doesn't change, as after a sync moved the PR's head, is
   * said over the diff for a moment. With no diff on show, as while a newer head is fetched, the tab says
   * why itself. */
  openPath(path: string) {
    if (this.#fileView !== undefined) this.closeFileView();
    this.#dropPeek();
    const view = this.view;
    if (view?.state !== "ready") return;
    const file = view.files.findIndex((shown) => shown.path === path);
    if (file === -1) {
      this.#say(`The diff on show doesn't change ${path}.`, NOTICE_MS);
      return;
    }
    this.goToFile(file);
    this.diffWantsFocus = true;
  }

  /** Goes to the file at `path`, as a NEWS entry does, if the diff changes it. */
  showPath(path: string) {
    const page = this.pages.ofPath(path);
    if (page !== undefined) this.#show(page);
  }

  /** Shows `page` from its top, and F7 and F8 go on from there, as the tab is at that page. */
  #show(page: Page) {
    const view = this.view;
    if (view?.state !== "ready" || !this.pages.has(page)) return;
    this.#turnTo(page, { kind: "landed", page, place: undefined, end: false });
    this.#change = page.kind === "file" ? view.files[page.file]?.row : undefined;
    const first = this.threads.findIndex((thread) => rank(pageOf(thread, view.files)) >= rank(page));
    this.#current = undefined;
    this.#threadFrom = (first === -1 ? this.threads.length : first) - 0.5;
    this.#pendingPick = undefined;
    this.#pendingMove = undefined;
    this.jump = { page };
  }

  /** Shows the search, or gives its box focus again. */
  openSearch() {
    this.searching = true;
    this.searchWantsFocus = true;
  }

  /** Hides the search, forgets its text and its matches, and hands the diff its focus back. */
  closeSearch() {
    this.searching = false;
    this.query = "";
    this.#found = undefined;
    this.#at = undefined;
    this.#matchRow = undefined;
    this.searchProblem = undefined;
    this.#lastSearch += 1;
    this.diffWantsFocus = true;
  }

  /** Searches every row of the diff for `query`, whatever the case, through the core, which holds the rows
   * the tab doesn't, as the user types. It moves to the match it was on, or else the first after it. */
  find(query: string): Promise<void> {
    return this.#search(query, true);
  }

  /** Searches for `query`, and moves to the match it lands on when `move` says so. */
  async #search(query: string, move: boolean) {
    this.query = query;
    this.#lastSearch += 1;
    const asked = this.#lastSearch;
    const view = this.view;
    if (query === "" || view?.state !== "ready") {
      this.#found = undefined;
      this.#at = undefined;
      return;
    }
    const { head, base } = view;
    const search = { repository: this.#repository, number: this.#number, head, base, query };
    // The search's own problem shows in its box, and leaves the tab's error to the diff.
    const answer = await ask(commands.pullRequestFind(search));
    // A newer query, or a closed search, drops an older answer that arrives late.
    if (asked !== this.#lastSearch) return;
    if (answer.status === "error") {
      this.searchProblem = answer.error.message;
      this.#found = undefined;
      this.#at = undefined;
      return;
    }
    const found = answer.data;
    this.searchProblem = undefined;
    const after = found.matches.findIndex((match) => match.row >= (this.#matchRow ?? 0));
    this.#found = { found, files: view.files };
    this.#at = found.matches.length === 0 ? undefined : Math.max(0, after);
    if (move) this.#moveToMatch();
  }

  /** How many matches the search found, more when the core stopped counting, and which the tab is on. */
  get search(): { at: number | undefined; count: number; more: boolean } | undefined {
    const found = this.#found?.found;
    return found && { at: this.#at, count: found.matches.length, more: found.more };
  }

  /** Where the search found its text in the diff's row `row`, and which is the match the tab is on. */
  foundIn(row: number): { start: number; end: number; current: boolean }[] {
    const at = this.#at;
    return (this.#byRow.get(row) ?? []).map(({ start, end, index }) => ({
      start,
      end,
      current: index === at,
    }));
  }

  /** Moves to the next match, or by `step` -1 to the one before, round from the end to the start. */
  nextMatch(step: 1 | -1) {
    const count = this.#found?.found.matches.length;
    if (count === undefined || this.#at === undefined) return;
    this.#at = (this.#at + step + count) % count;
    this.#moveToMatch();
  }

  #moveToMatch() {
    const found = this.#found;
    const match = this.#at === undefined ? undefined : found?.found.matches[this.#at];
    if (found === undefined || match === undefined) return;
    this.#matchRow = match.row;
    this.#moveTo(found.files, match.row);
  }

  /** Scrolls to the diff's row `row`, and opens the file among `files` it is in if that is collapsed. */
  #moveTo(files: DiffFile[], row: number) {
    this.#pendingPick = undefined;
    this.#pendingMove = undefined;
    this.#openFile(fileOf(files, row));
    this.jump = { row };
  }

  /** Scrolls to line `line` at the head of file `file`, which a gap or the file's end shows, and opens the
   * file if it is collapsed. */
  #moveToLine(file: number, line: number) {
    this.#pendingPick = undefined;
    this.#pendingMove = undefined;
    this.#openFile(file);
    this.jump = { file, line };
  }

  /** Opens file `file` if it is collapsed, and turns to its page. */
  #openFile(file: number) {
    if (this.collapsed(file)) this.toggle(file);
    this.#turnTo({ kind: "file", file });
  }

  /** Makes `page` the one shown one file at a time. The same page as before leaves the layout as it is,
   * so a move within the file doesn't lay out the whole file again. */
  #turnTo(page: Page, at: TabAt = { kind: "scrolled" }) {
    if (!samePage(this.#page, page)) this.#page = page;
    // A move to a thread, a change or a match lands in the page, not at it, so the top says where the tab
    // is. A move to the page itself says so in `at`.
    this.#tabAt = at;
    this.#noteScreen();
  }

  /** Counts a change of the file on screen, by its path, after a move, a scroll, a switch or a newer diff.
   * It reads nothing for the effect it runs in, as the tab's report of a scroll does. */
  #noteScreen() {
    untrack(() => {
      const file = this.onScreen;
      const view = this.view;
      const path = file === undefined || view?.state !== "ready" ? undefined : view.files[file]?.path;
      if (path === this.#screenPath) return;
      this.#screenPath = path;
      this.#screenChanges += 1;
    });
  }

  /** Whether the file at `file` among the diff's files shows only its header: a Generated file starts so, and
   * so does one GitHub marks as Viewed, and one unchanged since the user's Stale review (#387, #582). A file
   * Changed since viewed starts open unless Generated. The rest start open, and the user's toggle sets either
   * until the PR opens again. */
  collapsed(file: number): boolean {
    // A file holding the open submitted edit never collapses (#1348): the composer renders inside
    // its thread there, so collapsing would take the thread out of the layout and hide the edit.
    return !this.#holdsEditFile(file) && this.#collapsedRaw(file);
  }

  /** Whether file `file` shows only its header, before the submitted edit's guard above: what a
   * move to the file reads to open it durably (#1348). */
  #collapsedRaw(file: number): boolean {
    const view = this.view;
    const shown = view?.state === "ready" ? view.files[file] : undefined;
    if (shown === undefined) return false;
    const chosen = this.#chosen.get(file);
    if (chosen !== undefined) return chosen;
    if (shown.generated) return true;
    const viewed = this.viewedOf(file);
    if (viewed === "viewed") return true;
    if (viewed === "changed_since_viewed") return false;
    return this.sinceReview(file) === "unchanged";
  }

  /** GitHub's Viewed state of the file at `file` among the diff's files, when the stored snapshot matches
   * the diff's head (#582). A change the user made shows at once, until GitHub's answer or a newer
   * core answer says otherwise. Nothing while Tsugiki has no complete snapshot for that head. */
  viewedOf(file: number): Viewed | undefined {
    const view = this.view;
    if (view?.state !== "ready" || this.heldBack !== undefined) return undefined;
    const shown = view.files[file];
    if (shown === undefined) return undefined;
    return this.#viewedMarks.get(shown.path) ?? view.viewed?.[file] ?? undefined;
  }

  /** The file holding the open submitted edit's thread, derived once from the edit and the threads
   * (#1348): `collapsed()` reads it on every file, so it compares against this instead of
   * rescanning the threads and their comments. Nothing while no edit is open, before the diff
   * comes, or when the thread is on no file of the diff. */
  #editFile = $derived.by((): number | undefined => {
    const view = this.view;
    if (view?.state !== "ready" || this.editSubmitted === undefined) return undefined;
    const thread = this.threads.find((one) => this.submittedEditThread(one));
    if (thread === undefined) return undefined;
    const page = pageOf(thread, view.files);
    return page.kind === "file" ? page.file : undefined;
  });

  /** Whether file `file` holds the thread the open submitted edit renders in (#1348). */
  #holdsEditFile(file: number): boolean {
    return this.#editFile === file;
  }

  /** Whether a Viewed change for file `file` is being sent. */
  viewedPending(file: number): boolean {
    const view = this.view;
    const path = view?.state === "ready" ? view.files[file]?.path : undefined;
    return path !== undefined && this.#viewedSending.has(path);
  }

  /** Changes the Viewed mark of the file at `file` among the diff's files. Ticking collapses the file at
   * once, and if its header sat above the viewport, scrolls it to the top. Unticking opens it. A refusal
   * takes the mark back and opens the file. */
  toggleViewed(file: number, repositoryState?: RepositoryState) {
    const view = this.view;
    if (
      view?.state !== "ready" ||
      this.heldBack !== undefined ||
      (repositoryState?.read_only.length ?? 0) > 0 ||
      repositoryState?.connection === "offline"
    )
      return;
    const shown = view.files[file];
    const viewed = this.viewedOf(file);
    if (shown === undefined || viewed === undefined || this.#viewedSending.has(shown.path)) return;
    const action: ViewedAction = viewed === "viewed" ? "unmark" : "mark";
    const mark: Viewed = action === "mark" ? "viewed" : "unviewed";
    const epoch = this.#epoch;
    this.#viewedMarks.set(shown.path, mark);
    this.#viewedAccepted.delete(shown.path);
    this.#viewedSending.add(shown.path);
    if (action === "mark") this.#collapseViewed(view, file);
    else this.#openViewed(view, file);
    void this.#sendViewed(shown.path, action, epoch);
  }

  /** Changes the Viewed mark of the file at the top of the Files tab's viewport, when there is one. */
  toggleViewedAtTop(repositoryState?: RepositoryState) {
    const file = this.onScreen;
    if (file !== undefined) this.toggleViewed(file, repositoryState);
  }

  async #sendViewed(path: string, action: ViewedAction, epoch: number) {
    const answer = await setFileViewed(
      { repository: this.#repository, number: this.#number, path, action },
      () => {},
    );
    this.#viewedSending.delete(path);
    if (answer.status === "ok") {
      if (this.#epoch === epoch) this.#viewedAccepted.set(path, this.#lastQuestion);
      return;
    }
    if (this.#epoch !== epoch) return;
    this.#viewedMarks.delete(path);
    this.#viewedAccepted.delete(path);
    const view = this.view;
    if (view?.state !== "ready") return;
    const file = view.files.findIndex((shown) => shown.path === path);
    if (file !== -1) this.#openViewed(view, file);
  }

  /** Collapses the file at `file` at once for its new Viewed mark, scrolling it to the top when its header
   * sat above the viewport, so the next file comes into view. */
  #collapseViewed(view: Ready, file: number) {
    // The collapse is recorded either way (#1348): a file holding the open submitted edit stays
    // open while the edit is open, then folds on its recorded choice when the edit closes.
    this.#chosen.set(file, true);
    if (this.#holdsEditFile(file)) return;
    const header = this.layout.headerOf({ kind: "file", file });
    const top = this.#top;
    this.#pendingMove = undefined;
    if (this.#pendingPick !== undefined && fileOf(view.files, this.#pendingPick.at.row) === file) {
      this.#pendingPick = undefined;
    }
    if (header !== undefined && top !== undefined && header < top) {
      this.jump = { page: { kind: "file", file } };
    }
  }

  /** Opens the file at `file`, asking again for the spans of the chunks it has. */
  #openViewed(view: Ready, file: number) {
    this.#chosen.set(file, false);
    this.#opened(view, [file]);
  }

  /** Drops optimistic Viewed marks once a core answer to a newer question than the one accepted them
   * arrives, so the core's stored state shows. */
  #reconcileViewed(question: number, answer: PrFiles | null | undefined) {
    if (answer?.state !== "ready") return;
    for (const path of [...this.#viewedMarks.keys()]) {
      const accepted = this.#viewedAccepted.get(path);
      if (accepted !== undefined && question > accepted) {
        this.#viewedMarks.delete(path);
        this.#viewedAccepted.delete(path);
      }
    }
  }

  /** How many files of the diff GitHub marks as Viewed, of how many there are, when the stored snapshot
   * matches the diff's head (#582). Counts every file, Generated files included. */
  get viewedSummary(): { viewed: number; total: number } | undefined {
    const view = this.view;
    if (
      view?.state !== "ready" ||
      this.heldBack !== undefined ||
      view.viewed === null ||
      view.viewed === undefined
    )
      return undefined;
    const viewed = view.files.filter((_, file) => this.viewedOf(file) === "viewed").length;
    return { viewed, total: view.files.length };
  }

  /** Collapses the file at `file` to its header, or opens it. A file holding the open submitted
   * edit does not collapse (#1348), and no collapse is recorded to take effect when it closes. */
  toggle(file: number) {
    const view = this.view;
    if (view?.state !== "ready" || view.files[file] === undefined) return;
    if (this.#holdsEditFile(file)) return;
    const opening = this.collapsed(file);
    this.#pendingMove = undefined;
    this.#chosen.set(file, !opening);
    if (opening) this.#opened(view, [file]);
    else if (this.#pendingPick !== undefined && fileOf(view.files, this.#pendingPick.at.row) === file) {
      this.#pendingPick = undefined;
    }
  }

  /** How the file at `file` among the diff's files changed since the user's Review, by its path or its path
   * before a rename, while that Review is a Stale review whose check read the head the diff shows (#387).
   * Nothing otherwise: a verdict on another head, as while a newer head waits for its check, could call a
   * file unchanged that changed since. Nothing for a Generated file either, which the check leaves out. */
  sinceReview(file: number): SinceReview | undefined {
    const since = this.#since;
    const view = this.view;
    if (since === undefined || view?.state !== "ready" || since.head !== view.head) return undefined;
    const shown = view.files[file];
    if (shown === undefined || shown.generated) return undefined;
    const changed = since.files;
    const whitespace =
      changed.get(shown.path) ?? (shown.old_path === null ? undefined : changed.get(shown.old_path));
    if (whitespace === undefined) return "unchanged";
    return whitespace ? "whitespace_only" : "changed";
  }

  /** The places of the files unchanged since the user's Stale review that show only their header. */
  #foldedUnchanged(): number[] {
    const view = this.view;
    const files = view?.state === "ready" ? view.files : [];
    return files.flatMap((_, file) =>
      this.sinceReview(file) === "unchanged" && this.collapsed(file) ? [file] : [],
    );
  }

  /** How many files unchanged since the user's Stale review show only their header. */
  get foldedUnchanged(): number {
    return this.#foldedUnchanged().length;
  }

  /** Opens every file unchanged since the user's Stale review that shows only its header. */
  unfoldUnchanged() {
    const view = this.view;
    if (view?.state !== "ready") return;
    const folded = this.#foldedUnchanged();
    for (const file of folded) this.#chosen.set(file, false);
    this.#opened(view, folded);
  }

  /** Asks again for the spans of the chunks the tab holds that hold rows of the files that opened, `files`
   * by their places. The core gave those chunks no spans for a file's rows while it was collapsed.
   * It keeps the trees of the other files, so that costs little. */
  #opened(view: Ready, files: readonly number[]) {
    // A lookup for this call alone, which nothing draws from.
    // eslint-disable-next-line svelte/prefer-svelte-reactivity
    const opened = new Set(files);
    const ranges = view.files.flatMap((shown, file) =>
      opened.has(file) ? [{ start: shown.row, end: view.files[file + 1]?.row ?? view.rows }] : [],
    );
    for (const chunk of this.#asked) {
      const holds = ({ start, end }: { start: number; end: number }) =>
        chunk * CHUNK < end && start < (chunk + 1) * CHUNK;
      if (ranges.some(holds)) void this.#respan(view, chunk);
    }
  }

  /** Shows the first file changed since the user's Stale review from its top, opened, or the first page if
   * the diff has none of them. Before the diff comes, it does so once the diff comes. */
  showChanges() {
    const view = this.view;
    // The latest move wins over one that waits for the diff.
    this.#revealing = undefined;
    if (view?.state !== "ready") {
      this.#showingChanges = true;
      return;
    }
    this.#showingChanges = false;
    const file = view.files.findIndex((_, at) => {
      const since = this.sinceReview(at);
      return since === "changed" || since === "whitespace_only";
    });
    if (file === -1) {
      const first = this.pages.first;
      if (first !== undefined) this.#show(first);
      return;
    }
    if (this.collapsed(file)) this.toggle(file);
    this.#show({ kind: "file", file });
  }

  /** Asks for a chunk's spans again, and paints them if they come while it still belongs. */
  async #respan(diff: Ready, chunk: number) {
    const spans = await this.#fetchSpans(diff, chunk);
    if (spans !== undefined && this.#wanted(diff, chunk)) this.#spans.set(chunk, spans);
  }

  /** The word the user picked. A newer diff drops it, as its rows are other lines. */
  get picked(): Pick | undefined {
    return this.#pick;
  }

  /** The keyboard caret in the diff, even on punctuation, whitespace or an empty line (#1240). */
  get caret(): Caret | undefined {
    return this.#caret;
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

  /** Picks the word at offset `offset` of the line `at` shows in `column`, selected for a double-click, and
   * returns the pick. With no word there, or no line the core has sent, it drops the pick. A single-click
   * pick places the caret for the next keypress (#1240). */
  pickWord(at: PickedLine, column: Column, offset: number, selected: boolean): Pick | undefined {
    this.#pendingPick = undefined;
    this.#pendingMove = undefined;
    const before = this.#pick;
    const view = this.view;
    const line = view?.state === "ready" ? this.#pickable(view, at) : undefined;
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
    this.#fileView?.code.cancelPendingPick();
  }

  /** Moves the keyboard caret through displayed code lines, or places it at the start of the first visible
   * code line when there is no caret or visible pick (#1240). Returns `"scroll"` when neither exists and no
   * code line is visible in `visible`, so vertical arrows fall back to scrolling the viewport. */
  moveCaret(
    direction: "left" | "right" | "up" | "down",
    visible: { first: number; last: number },
  ): "moved" | "scroll" | "none" {
    const view = this.view;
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
      const place = this.layout.placeOf(caret.at);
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
      const place = this.layout.placeOf(pick.at);
      if (place !== undefined && place >= visible.first && place <= visible.last) {
        const line = this.#pickable(view, pick.at);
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
    const last = Math.min(this.layout.count - 1, visible.last);
    for (let place = first; place <= last; place++) {
      const check = this.#codeAt(view, place, "initial");
      if (check.kind === "code") {
        this.#setCaret(check.target, 0, 0);
        this.jump = { reveal: place };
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
    const line = this.#pickable(view, origin.at);
    if (line === undefined) {
      const row = (origin.at as { kind: "row"; row: number }).row;
      this.#pendingMove = { kind: "horizontal", step, chunk: Math.floor(row / CHUNK), origin };
      this.need(origin.place, origin.place);
      this.jump = { reveal: origin.place };
      return "moved";
    }
    const next = stepOffset(line.text, origin.offset, step);
    const preferred = columnOfOffset(line.text, next);
    this.#setCaret({ at: origin.at, column: origin.column, ...line }, next, preferred);
    this.jump = { reveal: origin.place };
    return "moved";
  }

  /** Moves the caret to the next displayed code line up or down, keeping `preferred` across short lines and
   * staying on `column` in split mode (#1240). */
  #moveVertical(view: Ready, fromPlace: number, column: Column, preferred: number, step: 1 | -1): "moved" {
    const count = this.layout.count;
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
        this.need(place, place);
        this.jump = { reveal: place };
        return "moved";
      }
      const offset = offsetAtColumn(check.target.text, preferred);
      this.#setCaret(check.target, offset, preferred);
      this.jump = { reveal: place };
      return "moved";
    }
    this.#pendingMove = undefined;
    this.jump = { reveal: fromPlace };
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
    if (this.shownAs === "unified") return null;
    if (stored !== null) return stored;
    return at.kind === "row" && this.row(at.row)?.kind === "removed" ? "left" : "right";
  }

  /** Inspects layout `place` for the keyboard caret on `column`, or `"initial"` for initial placement
   * (preferring the right side on two-sided rows) (#1240). */
  #codeAt(view: Ready, place: number, column: Column | "initial"): PlaceCheck {
    const shown = this.layout.at(place);
    if (shown.kind === "line") {
      const col: Column = this.shownAs === "side-by-side" ? (column === "initial" ? "right" : column) : null;
      return {
        kind: "code",
        target: {
          at: { kind: "line", file: shown.file, line: shown.new },
          column: col,
          text: this.line(shown.file, shown.new).text,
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
      if (this.layout.fileAt(shown.row) !== undefined || this.layout.gapAt(shown.row) !== undefined) {
        return { kind: "skip" };
      }
      const col: Column = this.shownAs === "side-by-side" ? (column === "initial" ? "right" : column) : null;
      return this.#rowTarget(view, shown.row, col);
    }
    return { kind: "skip" };
  }

  /** Inspects diff row `row` as a caret target on `column` (#1240). */
  #rowTarget(view: Ready, row: number, column: Column): PlaceCheck {
    const data = this.row(row);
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

  /** Switches the active file view, clearing highlights and any pending pick on what is left
   * (#839, #1238). */
  #setFileView(next: FileView | undefined) {
    if (this.#fileView !== next) {
      this.#fileView?.code.clearHighlights();
      this.#fileView?.code.cancelPendingPick();
    }
    if (next !== undefined) this.#pendingPick = undefined;
    this.#fileView = next;
  }

  /** Requests symbol occurrence highlights for the diff's current pick (#839). */
  #refreshHighlights() {
    const pick = this.#pick;
    const view = this.view;
    const file = pick !== undefined && view?.state === "ready" ? view.files[pick.file] : undefined;
    if (pick === undefined || view?.state !== "ready" || file === undefined) {
      this.#highlights.clear();
      return;
    }
    const key = diffKey(view);
    void this.#highlights.ask(
      {
        repository: this.#repository,
        base: view.base,
        head: view.head,
        path: pathOf(file, pick.side),
        side: pick.side,
        line: pick.line,
        column: pick.start,
      },
      { file: pick.file, side: pick.side },
      () => !this.#stopped && this.#diff(this.view) === key && samePickedWord(this.#pick, pick),
    );
  }

  /** Other occurrences of the picked symbol on the diff line `at` in `column`, with `old` as the base line
   * number of an expanded gap line (#839). */
  occurrencesIn(at: PickedLine, column: Column, old?: number): readonly Occurrence[] {
    const current = this.#highlights.current;
    const view = this.view;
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
    const row = this.row(at.row);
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

  /** The commits the diff on show runs between, for `HitCode` highlight checks (#839). */
  #ends(): DiffEnds | undefined {
    const view = this.view;
    return view?.state === "ready" ? { base: view.base, head: view.head } : undefined;
  }

  /** Builds `HitCode` tied to the PR's current diff ends so file views and peeks can highlight symbols. */
  #hitCode(hit: Hit, index: number): HitCode {
    return new HitCode(this.#repository, hit, index, () => this.#ends());
  }

  /** Picks the word at `offset` on `at` for `side`, or once its row's chunk arrives if it hasn't been read
   * yet (#1236, #1238). */
  #pickAt(at: PickedLine, side: DiffEnd, offset: number) {
    this.#pendingPick = undefined;
    if (at.kind === "row") {
      const row = this.row(at.row);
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
    return this.shownAs === "side-by-side" ? (side === "base" ? "left" : "right") : null;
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
      this.#say(`Searching for the definition of ${looking.symbol}…`);
    });
    if (looked === undefined) return;
    const { lookup, view } = looked;
    // What the core said of the server's index before the answer may name other places (#680).
    const peek = this.#withHeld(looked.peek, lookup);
    const hits = hitsOf(peek);
    if (hits?.length === 0) {
      this.going = false;
      this.#say(
        `No definition of ${peek.symbol} at ${peek.commit.slice(0, 7)}. ${noDefinitionWords(peek.path)}`,
        noDefinitionMs(peek.path),
      );
      this.#unwatch(lookup);
      return;
    }
    // It goes on while it finds the hit's row or opens the lines around it, so Escape still stops it.
    const only = hits?.length === 1 ? shownHit(peek) : undefined;
    const goal = only && (await this.#goal(only.hit, view, only.code, peek));
    if (lookup !== this.#lookups || this.#diff(this.view) !== this.#diff(view)) return;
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
    const view = this.view;
    const shown = shownHit(this.#peek);
    if (this.going || shown === undefined || !inRepository(shown.hit) || view?.state !== "ready") return;
    const lookup = this.#lookups;
    this.going = true;
    const goal = await this.#goal(shown.hit, view, shown.code, this.#peek);
    // Escape, a newer lookup or a newer diff stopped it.
    if (lookup !== this.#lookups) return;
    this.going = false;
    if (this.#peek?.code !== shown.code || this.#diff(this.view) !== this.#diff(view)) return;
    if (goal === undefined) {
      const { place, line } = shown.hit;
      this.#say(`No line of the diff shows ${place.path}:${String(line)}.`, NOTICE_MS);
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
    const view = this.view;
    if (view?.state !== "ready") return;
    if (diffKey(view) !== diffKey(ends)) {
      this.#say("The search ran on an older diff of the PR, and runs again on this one.", NOTICE_MS);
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
      this.viewWantsFocus = true;
      return;
    }
    const hit: RepositoryHit = { place, line, column: 0, text: "" };
    const goal = await this.#goal(hit, view, this.#hitCode(hit, 0), undefined);
    if (this.#diff(this.view) !== this.#diff(view)) return;
    if (goal === undefined) {
      this.#say(`No line of the diff shows ${path}:${String(line)}.`, NOTICE_MS);
    } else if (goal.kind === "diff") {
      if (this.#fileView !== undefined) this.closeFileView();
      this.#dropPeek();
      this.#land(goal.landing, view);
      this.diffWantsFocus = true;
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
      this.#pendingPick = undefined;
      goal.view.land(goal.line, goal.column);
      this.viewWantsFocus = true;
      to = { kind: "file", view: goal.view, spot: this.#fileSpot(goal.view, goal.line, goal.column) };
    } else {
      this.#setFileView(undefined);
      this.#land(goal.landing, view, { column: goal.column, text: goal.text });
      this.diffWantsFocus = true;
      const at = goal.landing.at;
      const file = at.kind === "row" ? fileOf(view.files, at.row) : at.file;
      const pickedLine: PickedLine =
        at.kind === "row"
          ? { kind: "row", row: at.row }
          : { kind: "line", file: at.file, line: at.head_line };
      const caret = this.#pick
        ? { kind: "pick" as const, pick: this.#pick }
        : this.#pendingPick !== undefined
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
          mode: this.mode,
        },
      };
    }
    if (from !== undefined) this.#historyMoved({ kind: "jump", from, to });
    else if (to.kind === "file") this.#historyMoved({ kind: "file", view: to.view });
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
    const pick = this.#pick;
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
        mode: this.mode,
      },
    };
  }

  /** Shows `landing`, a line of a file the diff `view` changes, as Go to definition or search does: scrolls
   * there, opening the file if it is collapsed, and marks the line for a moment (#445, #1236, #1238). With
   * `destination`, moves the caret to its word on the matching side; an expanded row shows head text, so a
   * base hit picks there only if `destination.text` matches that displayed text. */
  #land(landing: Landing, view: Ready, destination?: { column: number; text: string }) {
    const at = landing.at;
    if (at.kind === "row") this.#moveTo(view.files, at.row);
    else this.#moveToLine(at.file, at.head_line);
    if (destination !== undefined) {
      if (at.kind === "row") {
        this.#pickAt({ kind: "row", row: at.row }, landing.side, destination.column);
      } else {
        const line: PickedLine = { kind: "line", file: at.file, line: at.head_line };
        const held = this.#lines.get(`${String(at.file)}:${String(at.head_line)}`);
        const verified =
          landing.side === "head" ||
          (destination.text !== "" && held !== undefined && held.text === destination.text);
        if (verified) this.#pickAt(line, landing.side, destination.column);
        else this.dropPick();
      }
    }
    this.marked = landing;
  }

  /** The file view, while it shows over the tab (#453). */
  get fileView(): FileView | undefined {
    return this.#fileView;
  }

  /** Opens `view` over the tab, as search or a test does, which the history records (#456). The peek closes,
   * as it shows on what the view covers or on another view. */
  openFileView(view: FileView) {
    this.#dropPeek();
    this.#historyMoved({ kind: "file", view });
    this.#setFileView(view);
  }

  /** Closes the file view, as Back and Esc do, which the history records (#456), and hands the diff under
   * it its focus back, scrolled where the user left it. A diff still on its way takes no focus when it
   * comes, as the user may have moved on by then. A peek in the view closes with it (#457). */
  closeFileView() {
    this.#dropPeek();
    this.#historyMoved({ kind: "file", view: undefined });
    this.#pendingPick = undefined;
    this.#setFileView(undefined);
    this.diffWantsFocus = this.view?.state === "ready";
  }

  /** Shows `view` over the tab, or the diff with none, as `Alt+←` and `Alt+→` go through the Detail
   * pane's history (#456, #1236), which records nothing. With `spot`, restores that visit's line, caret,
   * scroll position and code focus. A view whose file couldn't be read reads it again. A move to another
   * view, another stop, or the diff closes the peek, which showed on the one left (#457). */
  showFileView(view: FileView | undefined, spot?: FileSpot) {
    this.#restoring = undefined;
    this.#restoreSeq += 1;
    this.#pendingPick = undefined;
    view?.code.retry();
    if (view !== this.#fileView || spot !== undefined) this.#dropPeek();
    this.#setFileView(view);
    if (view !== undefined && spot !== undefined) {
      view.restore(spot);
      this.viewWantsFocus = true;
    }
  }

  /** Restores a saved diff stop from the Detail pane's history without adding a visit or running another
   * lookup (#1236). Waits for the diff to load if the PR reopened. */
  restoreDiff(spot: DiffSpot) {
    this.#dropPeek();
    this.#setFileView(undefined);
    this.#pendingPick = undefined;
    const seq = ++this.#restoreSeq;
    const view = this.view;
    if (view?.state !== "ready") {
      this.#restoring = spot;
      return;
    }
    this.#restoring = undefined;
    if (diffKey(view) !== spot.diff) {
      this.diffWantsFocus = true;
      return;
    }
    if (spot.at.kind === "line" && !this.#lines.has(`${String(spot.at.file)}:${String(spot.at.line)}`)) {
      void this.#openAround(spot.at.file, spot.at.line).then(() => {
        if (seq === this.#restoreSeq && this.view?.state === "ready" && diffKey(this.view) === spot.diff) {
          this.#applyDiffSpot(spot);
        }
      });
      return;
    }
    this.#applyDiffSpot(spot);
  }

  #applyDiffSpot(spot: DiffSpot) {
    this.#openFile(spot.file);
    if (spot.caret?.kind === "pick") {
      this.#pendingPick = undefined;
      this.#pendingMove = undefined;
      const pick = spot.caret.pick;
      this.#pick = pick;
      const line = this.#pickable(this.view as Ready, pick.at);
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
    } else if (spot.caret?.kind === "column") {
      this.#pickAt(spot.at, spot.side, spot.caret.column);
    } else {
      this.dropPick();
    }
    if (spot.scrollTop !== undefined && spot.mode === this.mode) {
      this.jump = { scrollTop: spot.scrollTop };
    } else if (spot.at.kind === "row") {
      this.jump = { row: spot.at.row };
    } else {
      this.jump = { file: spot.at.file, line: spot.at.line };
    }
    this.diffWantsFocus = true;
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
    if (place.kind !== "diff" || this.#fileView !== undefined || this.view?.state !== "ready") return;
    if (diffKey(this.view) !== place.spot.diff) return;
    place.spot.scrollTop = this.diffScrollTop;
    place.spot.mode = this.mode;
    const pick = this.#pick;
    if (pick !== undefined) {
      place.spot.caret = { kind: "pick", pick };
      place.spot.at = pick.at;
      place.spot.side = pick.side;
      place.spot.line = pick.line;
      place.spot.file = pick.file;
      place.spot.path = pathOf(this.view.files[pick.file] as DiffFile, pick.side);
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
      repository: this.#repository,
      number: this.#number,
      head: view.head,
      base: view.base,
      path: place.path,
      side: place.side,
      line: hit.line,
    };
    const row = await commands.pullRequestRow(line).catch(() => undefined);
    if (row?.status !== "ok" || row.data === null) return undefined;
    const at = row.data;
    if (at.kind === "hidden" && !(await this.#openAround(at.file, at.head_line))) return undefined;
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
  #say(words: string | undefined, forMs?: number) {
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
    const pick = this.#pick;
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
      this.#say(`The PR has moved on from ${commit}, so Tsugiki can't go to definitions from it.`, NOTICE_MS);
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
    layout: PeekLayout = this.#peekSetting(),
    asking: (view: Ready) => Asked | undefined = (view) =>
      this.#fileView ? this.#askedInView(this.#fileView, view) : this.#askedInDiff(view),
  ): Promise<{ peek: Peek; lookup: number; view: Ready } | undefined> {
    const view = this.view;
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
      repository: this.#repository,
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
      ...(hit && { code: this.#hitCode(hit, 0) }),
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
    const code = kept ?? (hit && this.#hitCode(hit, 0));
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
    this.#peek = { ...peek, code: this.#hitCode(hit, index) };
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
      this.#say("Tsugiki can't go to definitions from a file outside the Repository yet.", NOTICE_MS);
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
    if (this.#fileView === undefined) this.diffWantsFocus = true;
    else this.viewWantsFocus = true;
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
    this.#say(undefined);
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
  #pickable(
    view: Ready,
    at: PickedLine,
  ): { text: string; file: number; side: Side; line: number } | undefined {
    if (at.kind === "line") {
      const held = this.#lines.get(`${String(at.file)}:${String(at.line)}`);
      return held && { text: held.text, file: at.file, side: "head", line: at.line };
    }
    const row = this.row(at.row);
    const file = fileOf(view.files, at.row);
    if (row?.kind === "removed") return { text: row.text, file, side: "base", line: row.old };
    if (row?.kind === "added" || row?.kind === "context")
      return { text: row.text, file, side: "head", line: row.new };
    return undefined;
  }

  /** Line `line` at the head of file `file`, which an expanded gap shows. The layout shows only lines the
   * core has sent, so one it hasn't is blank. */
  line(file: number, line: number): HeadLine {
    return this.#lines.get(`${String(file)}:${String(line)}`) ?? { text: "", spans: [] };
  }

  /** The lines that show after file `file`'s last hunk, from `rest` on, and whether the file ends with
   * them: once an answer stopped short at its end, and its last line is held. */
  #after(file: number, rest: Rest): { runs: readonly Lines[]; ended: boolean } {
    const runs = this.#held.get(file) ?? [];
    const length = this.#lengths.get(file);
    const ended =
      length !== undefined && runs.some((run) => run.from <= length && length < run.from + run.length);
    return { runs: runs.filter((run) => run.from + run.length > rest.new), ended };
  }

  /** Shows `EXPAND` more of the lines `hidden`, from its bottom up. */
  expandAbove(hidden: HiddenLines) {
    const end = hidden.new + hidden.lines;
    void this.#fetchLines(hidden.file, Math.max(hidden.new, end - EXPAND), end);
  }

  /** Shows `EXPAND` more of the lines `hidden`, from its top down. */
  expandBelow(hidden: HiddenLines) {
    void this.#fetchLines(hidden.file, hidden.new, Math.min(hidden.new + EXPAND, hidden.new + hidden.lines));
  }

  /** Shows every line of `hidden`. */
  expandGap(hidden: HiddenLines) {
    void this.#fetchLines(hidden.file, hidden.new, hidden.new + hidden.lines);
  }

  /** Shows `EXPAND` more lines after the last that shows after file `file`'s last hunk. Fewer than asked
   * for end the file, and the button goes. */
  async expandRest(file: number) {
    const view = this.view;
    const rest = view?.state === "ready" ? view.files[file]?.rest : undefined;
    if (rest === undefined || rest === null) return;
    const last = this.#after(file, rest).runs.at(-1);
    const start = last === undefined ? rest.new : last.from + last.length;
    await this.#fetchLines(file, start, start + EXPAND);
  }

  /** Shows the whole of file `file`: every gap, and the lines after its last hunk. */
  async expandFile(file: number) {
    await this.#fetchLines(file, 1, END);
  }

  /** Shows line `line` at the head of file `file`, which no hunk shows, with `AROUND` lines either side, as
   * for a thread there (#185) or a definition Go to definition lands on (#445). The buttons around them show
   * the rest. Gives whether the line is held then: not once the read failed, the file ends before it, or a
   * newer diff came meanwhile. */
  async #openAround(file: number, line: number): Promise<boolean> {
    await this.#fetchLines(file, Math.max(1, line - AROUND), line + AROUND + 1);
    return this.#lines.has(`${String(file)}:${String(line)}`);
  }

  /** Asks the core for lines `start` up to `end` of file `file` at the head, and keeps those that come
   * while the tab still shows the same diff. Fewer than asked for say where the file ends. */
  async #fetchLines(file: number, start: number, end: number) {
    const view = this.view;
    const held = (this.#held.get(file) ?? []).some(
      (run) => run.from <= start && end <= run.from + run.length,
    );
    if (view?.state !== "ready" || start >= end || held) return;
    const lines = await this.#safely(() =>
      commands.pullRequestLines({
        repository: this.#repository,
        number: this.#number,
        head: view.head,
        base: view.base,
        file,
        start,
        end,
      }),
    );
    if (lines === undefined || this.#diff(this.view) !== this.#diff(view)) return;
    lines.forEach((line, at) => this.#lines.set(`${String(file)}:${String(start + at)}`, line));
    if (lines.length > 0)
      this.#held.set(file, joined(this.#held.get(file) ?? [], { from: start, length: lines.length }));
    this.columns = lines.reduce((widest, line) => Math.max(widest, [...line.text].length), this.columns);
    if (start + lines.length < end) this.#lengths.set(file, start + lines.length - 1);
  }

  /** Row `index` of the diff, once the core has sent it. */
  row(index: number): DiffRow | undefined {
    return this.#chunks.get(Math.floor(index / CHUNK))?.[index % CHUNK];
  }

  /** The spans of row `index`, once the core has sent them. Until then the row shows plain. */
  spans(index: number): Span[] | undefined {
    return this.#spans.get(Math.floor(index / CHUNK))?.[index % CHUNK];
  }

  /** Asks for the chunks that hold the rows that show from `first` to `last`, and those that hold the next
   * `CHUNK` rows that show, unless asked before. It lets go of the chunks further away, so a long diff holds
   * only the rows near what shows. A chunk that holds some of those rows is a jump, which the HUD times.
   * Rows a collapsed file hides aren't asked for. */
  need(first: number, last: number) {
    const view = this.view;
    if (view?.state !== "ready") return;
    const layout = this.layout;
    const shownChunks = chunksOf(layout.pieces(first, last));
    const after = chunksOf(layout.pieces(last + 1, last + CHUNK)).filter(
      (chunk) => !shownChunks.includes(chunk),
    );
    const near = chunksOf(layout.pieces(first - CHUNK, last + 2 * CHUNK));
    for (const chunk of this.#asked) {
      if (near.includes(chunk)) continue;
      this.#asked.delete(chunk);
      this.#chunks.delete(chunk);
      this.#spans.delete(chunk);
    }
    // The chunks that hold rows that show, which the chunks after wait for, so that the core parses their
    // files first.
    const shown: Promise<void>[] = [];
    for (const chunk of shownChunks) {
      if (this.#asked.has(chunk)) continue;
      this.#asked.add(chunk);
      // One jump for the rows that show, timed by the first of their chunks.
      const jump: Jump | undefined = shown.length === 0 ? this.#jumps.jumped() : undefined;
      shown.push(this.#fetch(view, chunk, jump));
    }
    for (const chunk of after) {
      if (this.#asked.has(chunk)) continue;
      this.#asked.add(chunk);
      void Promise.all(shown).then(() => this.#fetch(view, chunk, undefined));
    }
  }

  /** Asks for a chunk's rows and spans together. The rows show once the spans come, or once they have
   * waited `SPANS_WAIT` since the ask, whichever is first. */
  async #fetch(diff: Ready, chunk: number, jump: Jump | undefined) {
    const spans = this.#fetchSpans(diff, chunk);
    const waited = waitForSpans(spans);
    const rows = await this.#safely(() => commands.pullRequestRows(this.#chunk(diff, chunk)));
    if (rows === undefined) {
      // A chunk of an older diff that fails leaves the newer diff's ask for the same chunk alone.
      if (this.#wanted(diff, chunk)) this.#asked.delete(chunk);
      return;
    }
    const early = await waited();
    if (!this.#wanted(diff, chunk)) return;
    if (early !== undefined) this.#spans.set(chunk, early);
    this.#chunks.set(chunk, rows);
    const pending = this.#pendingPick;
    if (pending !== undefined && Math.floor(pending.at.row / CHUNK) === chunk) {
      this.#pendingPick = undefined;
      const row = this.row(pending.at.row);
      if (row !== undefined && rowMatchesSide(row, pending.side)) {
        this.pickWord(pending.at, this.#columnFor(pending.side), pending.offset, false);
      }
    }
    this.#resumePendingMove(diff, chunk);
    jump?.rowsShown(early !== undefined);
    if (early !== undefined) return;
    const late = await spans;
    if (late === undefined || !this.#wanted(diff, chunk)) return;
    this.#spans.set(chunk, late);
    jump?.spansShown();
  }

  /** A chunk's spans, or nothing if they don't come. Its rows fail for the same causes, and say so. */
  async #fetchSpans(diff: Ready, chunk: number): Promise<Span[][] | undefined> {
    const ask = (this.#spanAsks.get(chunk) ?? 0) + 1;
    this.#spanAsks.set(chunk, ask);
    const answer = await commands
      .pullRequestSpans(
        this.#chunk(diff, chunk),
        // The files that show only their header, which the core gives no spans.
        diff.files.flatMap((_, file) => (this.collapsed(file) ? [file] : [])),
      )
      .catch(() => undefined);
    // A later ask named the files collapsed since, so its answer is the one to paint.
    if (this.#spanAsks.get(chunk) !== ask) return undefined;
    return answer?.status === "ok" ? answer.data : undefined;
  }

  /** A chunk of `diff`, which names the commits it runs between so the core reads it from those. */
  #chunk(diff: Ready, chunk: number) {
    return {
      repository: this.#repository,
      number: this.#number,
      head: diff.head,
      base: diff.base,
      start: chunk * CHUNK,
      end: (chunk + 1) * CHUNK,
    };
  }

  /** Whether what came for `chunk` of `diff` still belongs: what came for an older diff would land among
   * the newer one's, and a chunk let go of is far from what shows. */
  #wanted(diff: Ready, chunk: number): boolean {
    return this.#diff(this.view) === this.#diff(diff) && this.#asked.has(chunk);
  }

  /** The commits the diff `view` shows runs between, or nothing if it shows none. */
  #diff(view: PrFiles | null | undefined): string | undefined {
    return view?.state === "ready" ? diffKey(view) : undefined;
  }

  /** What a command answered, or undefined after saying why it failed. */
  async #safely<T>(asking: () => Promise<CommandAnswer<T>>): Promise<T | undefined> {
    const answer = await ask(asking);
    if (answer.status === "error") {
      this.error = answer.error.message;
      return undefined;
    }
    this.error = undefined;
    return answer.data;
  }
}

/** The item of `items` after `from`, or by `step` -1 the one before, round from the end to the start: the
 * thread F8 moves to, or the change F7 does. Nothing, for no items. */
function cycle(items: readonly number[], from: number, step: 1 | -1): number | undefined {
  return step === 1
    ? (items.find((at) => at > from) ?? items[0])
    : (items.findLast((at) => at < from) ?? items.at(-1));
}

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
function rowMatchesSide(row: DiffRow, side: DiffEnd): boolean {
  if (row.kind === "context") return true;
  return side === "base" ? row.kind === "removed" : row.kind === "added";
}

/** The path of `file` on `side`: its old path at the base for a rename, and its path otherwise. */
function pathOf(file: DiffFile, side: DiffEnd): string {
  return side === "base" ? (file.old_path ?? file.path) : file.path;
}

/** The place among `files` of the file a code row `row` of the diff is in. */
function fileOf(files: readonly DiffFile[], row: number): number {
  return files.findLastIndex((file) => file.row < row);
}

/** The submitted comment whose edit composer is open, with its text when editing began, and the
 * place it opened at when the Files tab opened it (#1327). */
export type EditSubmitted = {
  comment: string;
  original: string;
  where?: { thread: string; at?: number };
};

/** Whether `comment`, at `at` in thread `id`, is where the open submitted edit `edit` shows (#1327):
 * the comment whose node ID the edit names, or the place it opened at once a refresh drops it,
 * unless another submitted comment shifted into that place. */
export function submittedEditAt(
  edit: EditSubmitted | undefined,
  comment: DiffThread["comments"][number],
  id: string,
  at: number,
): boolean {
  if (edit === undefined) return false;
  if (comment.posted !== undefined && comment.posted !== null) return comment.posted === edit.comment;
  if (comment.submission !== "submitted") return false;
  // The place fallback only claims the comment the Files tab itself opened the edit at: an edit
  // opened elsewhere names its thread without an index, and that thread match carries it (#1348).
  return edit.where?.thread === id && edit.where.at !== undefined && edit.where.at === at;
}

/** Whether `thread` holds the open submitted edit `edit`: at the thread the edit opened in, or at
 * a comment `submittedEditAt` names. The one thread match, so the fold and file rules, the orphan
 * check and the rendering in ReviewThread agree about the same edit. */
export function submittedEditHolds(edit: EditSubmitted | undefined, thread: DiffThread): boolean {
  return (
    edit !== undefined &&
    (thread.id === edit.where?.thread ||
      thread.comments.some((comment, at) => submittedEditAt(edit, comment, thread.id, at)))
  );
}

/** A key for new review thread `target`, the same whichever fields its shape leaves out. */
export function newThreadKey(target: NewThreadTarget): string {
  return target.kind === "file"
    ? JSON.stringify(["file", target.path])
    : JSON.stringify([
        "line",
        target.path,
        target.side,
        target.line,
        target.start?.side ?? null,
        target.start?.line ?? null,
        target.head,
      ]);
}

/** Whether two new review thread targets name the same place. */
function sameTarget(one: NewThreadTarget, other: NewThreadTarget): boolean {
  return newThreadKey(one) === newThreadKey(other);
}

/** The page `thread` shows on one file at a time: its file's, or the last for one on no file in the diff. */
function pageOf(thread: DiffThread, files: readonly DiffFile[]): Page {
  const at = thread.at;
  if (at.kind === "gone") return { kind: "gone" };
  return { kind: "file", file: at.kind === "row" ? fileOf(files, at.row) : at.file };
}

/** The place `page` takes among the pages, for a comparison: the NEWS entries first and the threads on no
 * file last. */
function rank(page: Page): number {
  if (page.kind === "file") return page.file;
  return page.kind === "news" ? -1 : Infinity;
}

/** Where `thread` sits among the diff's `files`: under its row, under its file's header when it is on the
 * whole file or Outdated, under its line at the head when no hunk shows it, or after the last file. */
function anchor(thread: DiffThread, files: readonly DiffFile[]): ThreadAnchor {
  const at = thread.at;
  switch (at.kind) {
    case "row":
      return { kind: "row", row: at.row };
    case "file":
    case "outdated":
      // At the top, should a payload name a file the diff doesn't have.
      return { kind: "row", row: files[at.file]?.row ?? 0 };
    case "outside":
      return { kind: "line", file: at.file, line: at.head_line };
    case "gone":
      return { kind: "end" };
  }
}

/** `runs` with `added` among them, in order, as one with any it overlaps or follows on from. */
function joined(runs: readonly Lines[], added: Lines): Lines[] {
  const all = [...runs, added].sort((one, other) => one.from - other.from);
  const merged: Lines[] = [];
  for (const run of all) {
    const before = merged.at(-1);
    if (before !== undefined && before.from + before.length >= run.from)
      before.length = Math.max(before.length, run.from + run.length - before.from);
    else merged.push({ ...run });
  }
  return merged;
}

/** The chunks that hold the diff's rows `pieces` cover, in order. */
function chunksOf(pieces: [number, number][]): number[] {
  const chunks: number[] = [];
  for (const [start, end] of pieces) {
    for (let chunk = Math.floor(start / CHUNK); chunk <= Math.floor((end - 1) / CHUNK); chunk++) {
      // The pieces come in order, so a chunk two of them share comes twice in a row.
      if (chunks.at(-1) !== chunk) chunks.push(chunk);
    }
  }
  return chunks;
}
