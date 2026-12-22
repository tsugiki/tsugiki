<script lang="ts">
  import { onDestroy, setContext, tick } from "svelte";
  import {
    ActionNotice,
    authorWords,
    didWords,
    itemName,
    undoneWords,
  } from "$lib/state/action-notice.svelte";
  import type { GitHubItem } from "$lib/state/browser";
  import {
    lineOf,
    samePlace,
    type CodeLocation,
    type HistoryMove,
    type HistoryPlace,
  } from "$lib/state/file-view.svelte";
  import { hud } from "$lib/state/hud.svelte";
  import { type IssueView, IssueViewState } from "$lib/state/issue-view.svelte";
  import { UnstoredViewState } from "$lib/state/unstored-view.svelte";
  import { LinkOpener } from "$lib/state/link-opener.svelte";
  import {
    DETAIL_LEAST,
    LIST_LEAST,
    type ListOrder,
    PanesState,
    SIDEBAR_FOLD,
    SIDEBAR_ICONS,
    SIDEBAR_LEAST,
    SIDEBAR_MOST,
    SIDEBAR_WIDTH,
  } from "$lib/state/panes.svelte";
  import { type PeekLayout, ROW } from "$lib/state/peek";
  import { DiffViewChoice, type FilesMode, type PrFilesState } from "$lib/state/pr-files.svelte";
  import { type PrView, PrViewState } from "$lib/state/pr-view.svelte";
  import type { ChangedFiles } from "$lib/state/quick-open.svelte";
  import type { RepositoryState } from "$lib/state/repository-state.svelte";
  import type { TextSearchState } from "$lib/state/text-search.svelte";
  import { RAIL_ORDER, RAIL_TABS, railCommandTitle, type RailTabId } from "$lib/state/rail.svelte";
  import { Visits } from "$lib/state/visits.svelte";
  import { SvelteMap } from "svelte/reactivity";
  import {
    byMutedAuthor,
    isMuted,
    sameStop,
    WorkbenchState,
    type ActionHistoryEntry,
    type Hiding,
    type ItemKey,
    type Landing,
    type BackportRow,
    type ListedItem,
    type MuteAuthor,
    type Pin,
    type Seen,
    type Stop,
    type SidebarView,
    type WorkbenchRow,
  } from "$lib/state/workbench.svelte";
  import { keepOnScreen, SCROLL_STEP, scrollerIn } from "./focus";
  import ActionPanel from "./ActionPanel.svelte";
  import HistoryBar from "./HistoryBar.svelte";
  import IssueDetail from "./IssueDetail.svelte";
  import type { ScreenKeys, View } from "./KeyList.svelte";
  import { type Action, actionOn, type Row } from "$lib/state/keymap.svelte";
  import {
    actionLabel,
    currentOs,
    keptByTextBox,
    keyName,
    keyTarget,
    type KeyTarget,
    type Pane,
    worksInTextBox,
  } from "./keys";
  import { issueIcon, prIcon, type Octicon } from "./octicons";
  import type { PaletteAction, PaletteName } from "./Palette.svelte";
  import PaneEdge from "./PaneEdge.svelte";
  import PersonLink from "./PersonLink.svelte";
  import PopupMenu, { type MenuClose, type MenuEntry } from "./PopupMenu.svelte";
  import PrDetail from "./PrDetail.svelte";
  import Sidebar from "./Sidebar.svelte";
  import SidebarIcons from "./SidebarIcons.svelte";
  import StateIcon from "./StateIcon.svelte";
  import UnstoredDetail from "./UnstoredDetail.svelte";
  import {
    MERGE_CONFLICTS,
    actionTimeTip,
    actionWords,
    ago,
    ageTip,
    detailWords,
    hasMergeConflicts,
    headline,
    offersMarkSeen,
    preview,
    summary,
    treeCount,
    updatedTip,
  } from "./workbench-row";
  import { minuteClock } from "./clock.svelte";

  /** The separator between two names in a row's people, with the space Svelte trims at a block's edge. */
  const NAME_SEPARATOR = ", ";
  /** The view of every PR's diff, unified or side by side, which `Ctrl+Alt+U` switches. */
  const diffView = new DiffViewChoice();
  /** How the user laid out the panes, which stays the same from one Repository to the next. */
  const panes = new PanesState();
  void panes.load();
  const EMPTY = {
    whole: "Nothing here yet. The first sync lists what waits on you as it finds it.",
    filter:
      "Nothing in this Filter yet. If a sync has run, check its query in settings.toml: GitHub finds nothing for a search it can't read.",
    review_requests: "Nobody has asked you for a review.",
    stale_reviews: "No Review of yours is stale.",
    archived: "Nothing archived. E archives the item under the cursor.",
    action_history: "No triage actions recorded for this Repository yet.",
    inbox: "Nothing open here yet. The first sync lists the open Issues and PRs as it finds them.",
    /** Names the key that pins as the user bound it, or none while it has none (#489). The words hold too
     * when each pin is Muted, which the view leaves out. */
    get pinned() {
      const key = actionLabel("pin", currentOs());
      return key === null
        ? "No Pinned issue to show. ☆ on an Issue's row in another list pins it."
        : `No Pinned issue to show. ${key} pins the Issue under the cursor in another list, and so does ☆ on its row.`;
    },
  };

  let {
    name,
    onpick,
    onsettings,
    onsavefilter,
    keysActive = true,
    diffFiles = "all",
    diffPeek = "inline",
    repositoryState,
    statusBarHeight = 0,
  }: {
    name: string;
    /** Opens the Repository picker, from the Repository's name atop the Sidebar. */
    onpick: () => void;
    /** Opens the Settings dialog, from ⚙ atop the Sidebar. */
    onsettings: () => void;
    /** Opens the Save as Filter dialog for the Inbox's search, with its name and query (#471). */
    onsavefilter: (draft: { name: string; query: string }) => void;
    keysActive?: boolean;
    /** Whether each PR's Files tab opens on all its files or one at a time, as `[diff] files` says. */
    diffFiles?: FilesMode;
    /** The place each Definition peek opens in, as `[diff] peek` says at the time. */
    diffPeek?: PeekLayout;
    /** The Repository's state, which its Issue and PR views say atop while it is Read-only (#398). */
    repositoryState?: RepositoryState | undefined;
    /** The height the status bar draws at, which the action panel sits above (#1072). */
    statusBarHeight?: number;
  } = $props();

  /** What the last action on an item did, which the action panel says (#1072). */
  const notice = new ActionNotice();
  setContext(ActionNotice, (repository: string) => (repository === name ? notice : undefined));
  /** The action ID the current action panel notice was shown for, if undoable (#1071). */
  let noticeActionId = $state<number>();
  /** Monotonic sequence of triage and Undo actions so a late Undo reload never overwrites a newer action
   * (#1071). */
  let actionSeq = 0;
  /** Undo entry ID currently in flight, so a repeat press for the same entry is ignored (#1071). */
  let undoingId: number | undefined;

  // A window can stay open between syncs, so "3h ago" moves on by itself.
  const clock = minuteClock();

  // Another Repository has its own Workbench, so a new name starts a new state and stops the last one.
  const workbench = $derived(
    new WorkbenchState(name, { landed: cursorLanded, order: () => panes.order, changing: listChanging }),
  );
  /** The committed Undo entry ID matching the current action panel notice, if any (#1071). */
  const panelUndoId = $derived(
    noticeActionId !== undefined &&
      workbench.undoAvailable !== null &&
      workbench.undoAvailable.action_id === noticeActionId
      ? workbench.undoAvailable.id
      : undefined,
  );
  let rowMenu = $state<{ stop: Stop; view: SidebarView; x: number; y: number }>();
  const QUICK_OPEN_RECENT_LIMIT = 20;
  type DetailVisit = { place: HistoryPlace; issueScroll?: IssueViewState["scroll"] };
  /** The Issues, PRs and file views the Detail pane has shown, which Alt+← and Alt+→ go back and forward
   * through. Each Repository has its own. */
  const visits = $derived.by(() => {
    void name;
    return new Visits<DetailVisit>((one, other) => samePlace(one.place, other.place), {
      key: ({ place }) => lineOf(place).number,
      limit: QUICK_OPEN_RECENT_LIMIT + 1,
    });
  });
  $effect(() => {
    // By the time this cleans up, `workbench` is already the next Repository's.
    const opened = workbench;
    void opened.load();
    return () => {
      opened.stop();
      swap(undefined);
      links.forget();
      rowMenu = undefined;
      markProblem = undefined;
      undoProblem = undefined;
      noticeActionId = undefined;
      undoingId = undefined;
      notice.draftProblem = undefined;
      actionSeq += 1;
      notice.clear();
    };
  });

  // The first Workbench drawn ends the start-up the performance HUD times. Effects run once the rows are in
  // the page.
  $effect(() => {
    if (workbench.items !== undefined) void hud.markUsable();
  });

  /** The Issue or the PR in the Detail pane. */
  let detail = $state<IssueViewState | PrViewState>();
  /** The view of the Issue the PR on show came from, hidden until the user goes back to it (#191). */
  let kept: IssueViewState | undefined;
  /** The fetch of an Issue or a PR the database lacks, which the Detail pane shows while nothing else is
   * on show there, until the item it found opens (#981). */
  let unstored = $state<UnstoredViewState>();
  /** The room the action panel needs at the end of a list that fills the window, which the list leaves while
   * the panel shows and no Detail pane sits beside it (#1072). */
  let panelClearance = $state(0);
  /** Whether the list fills the window beside the action panel, so the panel would sit over its rows: no
   * Detail pane shows, and the panel says something. */
  const panelReserved = $derived(notice.text !== undefined && detail === undefined && unstored === undefined);
  /** The view the Detail pane took the focus for while the list shows, which then takes it as it would with
   * the list hidden: the view of the item after the one the user finished with (#982), or the one F6 moved
   * the focus to. It keeps that until the focus goes elsewhere in the page, so the palette or another app in
   * front hands it back. */
  let focusedView = $state<IssueViewState | PrViewState | UnstoredViewState>();
  const links = new LinkOpener();
  /** The reason the last Mark Seen or Mark Unseen didn't reach the core. */
  let markProblem = $state<string>();
  /** Why Undo couldn't run or was refused, if it was (#1071). */
  let undoProblem = $state<string>();
  let list = $state<HTMLElement>();
  let home = $state<HTMLElement>();

  /** Reads the Inbox's next older page once the list is scrolled to within a screen of its end (#822). */
  function readOlderNearEnd() {
    if (workbench.olderToRead && list && list.scrollTop + 2 * list.clientHeight >= list.scrollHeight) {
      void workbench.readOlder();
    }
  }
  /** Asks the core to fill the Inbox's placeholders that the list shows, and only those (#466): one the user
   * never scrolls to costs no request. */
  function fillPlaceholdersNearScreen() {
    if (workbench.shown.kind !== "inbox" || !list) return;
    const view = list.getBoundingClientRect();
    const numbers: number[] = [];
    for (const placeholder of list.querySelectorAll<HTMLElement>("[data-placeholder]")) {
      const box = placeholder.getBoundingClientRect();
      if (box.bottom > view.top && box.top < view.bottom) {
        numbers.push(Number(placeholder.dataset.placeholder));
      }
    }
    if (numbers.length > 0) void workbench.fillPlaceholders(numbers);
  }
  /** Fills the placeholders the list shows once the browser draws the frame a scroll asked for, so a fling
   * over a long list runs the scan once a frame (#466). */
  let placeholderFrame: number | undefined;
  function fillPlaceholdersWhenDrawn() {
    if (placeholderFrame !== undefined) return;
    placeholderFrame = requestAnimationFrame(() => {
      placeholderFrame = undefined;
      fillPlaceholdersNearScreen();
    });
  }
  onDestroy(() => {
    if (placeholderFrame !== undefined) cancelAnimationFrame(placeholderFrame);
  });
  /** A scroll of the list reads the older page near its end, and fills the placeholders on screen (#466). */
  function onListScroll() {
    readOlderNearEnd();
    fillPlaceholdersWhenDrawn();
  }
  // A page too short to fill the list leaves nothing to scroll, so each new page and the list's return check
  // again.
  $effect(() => {
    void workbench.items;
    void workbench.actionHistory;
    readOlderNearEnd();
    fillPlaceholdersNearScreen();
  });

  /** Whether the window holds the system's focus, which no CSS can ask. The panes read which of them holds
   * it with `:focus-within` (#602). */
  let windowFocused = $state(document.hasFocus());

  /** The title of each Issue and PR the Detail pane has shown, for the history's arrows and lists. Each
   * Repository has its own, as its numbers name other items. */
  const titles = $derived.by(() => {
    void name;
    return new SvelteMap<number, string>();
  });
  $effect(() => {
    const shown = detail?.view;
    if (shown) titles.set(shown.number, shown.title);
  });
  /** Item `number`'s headline, from its view once that has arrived, or else from its line in the list, or its
   * number alone when the list doesn't have it. */
  const headlineOf = (number: number) => {
    const title = titles.get(number) ?? workbench.titleOf(number);
    return title === undefined ? `#${String(number)}` : headline({ number, title });
  };
  /** Quick open's recent items come from the Detail pane's history. A file view counts as its PR. */
  export function recentItems(): { stop: Stop; title: string }[] {
    const shown = detail?.number;
    return visits
      .recent()
      .map(({ place }) => lineOf(place))
      .filter((stop) => stop.number !== shown)
      .slice(0, QUICK_OPEN_RECENT_LIMIT)
      .map((stop) => ({ stop, title: headlineOf(stop.number) }));
  }

  /** A place's name in the history's lists: its item's headline, after the path for a file view or diff
   * jump stop. */
  const placeName = ({ place }: DetailVisit) =>
    place.kind === "file"
      ? `${place.view.place.path} · ${headlineOf(place.line.number)}`
      : place.kind === "diff"
        ? `${place.spot.path}:${String(place.spot.line)} · ${headlineOf(place.line.number)}`
        : headlineOf(place.number);
  /** How many items back the history's lists go, newest first. */
  const RECENT = 12;

  /** Saves the active PR code stop's live caret and scroll position onto the current history visit before
   * navigating away (#1236). */
  function saveCurrentVisit() {
    const current = visits.current;
    if (current !== undefined && detail instanceof PrViewState) detail.files.snapshotPlace(current.place);
  }

  /** Goes `steps` places through the history, back for a negative number, as Alt+← and Alt+→ do. With
   * nothing open once the user finished with the last item of the list, the history is still at that item,
   * so a step back opens it again (#982). */
  function goThrough(steps: number) {
    saveCurrentVisit();
    const visit = visits.go(detail === undefined && steps < 0 ? steps + 1 : steps);
    if (visit) showVisit(visit, "through");
  }

  /** Turns a code location inside PR `line`'s Files tab into a Detail history place (#1236). */
  const codePlace = (line: Stop, at: CodeLocation): HistoryPlace =>
    at.kind === "file"
      ? { kind: "file", line, view: at.view, spot: at.spot }
      : { kind: "diff", line, spot: at.spot };

  /** Records each file view opened or closed and each successful Go to definition jump over PR `line`'s
   * Files tab in this Repository's history (#456, #1236). */
  function historyMoved(line: Stop) {
    const history = visits;
    return (move: HistoryMove) => {
      if (move.kind === "file") {
        saveCurrentVisit();
        history.visit({ place: move.view ? { kind: "file", line, view: move.view } : line });
        return;
      }
      const fromPlace = codePlace(line, move.from);
      const toPlace = codePlace(line, move.to);
      history.replaceCurrent({ place: fromPlace });
      history.visit({ place: toPlace });
    };
  }

  /** Shows `place` on `pr`'s Files tab: a file view, a diff jump stop, or the PR with no file view. */
  function showCodeVisit(pr: PrViewState, place: HistoryPlace) {
    if (place.kind === "file") {
      pr.tab = "files";
      pr.files.showFileView(place.view, place.spot);
    } else if (place.kind === "diff") {
      pr.tab = "files";
      pr.files.restoreDiff(place.spot);
    } else {
      pr.files.showFileView(undefined);
    }
  }

  /** The mouse's back and forward buttons go through the history, unless a dialog takes the keys. WebView2
   * would leave the page on them, so both presses are cancelled, and the release acts, as the engine does. */
  function mouseButton(e: MouseEvent) {
    if (e.button !== 3 && e.button !== 4) return;
    e.preventDefault();
    if (e.type === "mouseup" && keysActive) goThrough(e.button === 3 ? -1 : 1);
  }

  function open(place: HistoryPlace, how: "open" | "back" | "pick" = "open") {
    saveCurrentVisit();
    if (
      place.kind === "pull_request" &&
      detail instanceof PrViewState &&
      sameStop(detail.line, place) &&
      detail.files.fileView === undefined
    ) {
      workbench.moveTo(place);
      if (how === "open") detail.switchTab();
      else focusCursor();
      return;
    }
    const visit = visits.visit({ place });
    if (place.kind === "issue") {
      const resumed = how === "back" && kept?.number === place.number ? kept : undefined;
      visit.issueScroll = { top: resumed?.scroll.top ?? 0 };
    }
    showVisit(visit, how);
  }

  /**
   * Shows the Issue or PR on line `stop` in the Detail pane. The PR already on show switches tabs instead,
   * and the Issue already on show reads GitHub again. Going `"back"` to the Issue the PR on show came
   * from, or through history to that Issue, resumes its hidden view. Both move the focus with the
   * cursor, so the row the user left doesn't look selected too, and Enter doesn't open it again. A pick
   * from the history's list can land on the item on show, which then only takes the cursor.
   *
   * The PR on show switches its tab as Enter or a click on its row opens it, and the focus stays where it
   * was: the press came from the Issue list, which keeps its keys (#1075).
   *
   * The history can go through to a file view or a diff jump stop too (#456, #1236): it shows its PR on the
   * Files tab, restores the view, caret and scroll position, puts focus back in its code, and keeps the
   * cursor on the PR's row. Any other place shows its PR with no file view, and so does a click on the row
   * of the PR on show, which the history records as the PR's line when it closes a file view.
   *
   * A `"pick"` from quick open opens as a click does, except that the cursor takes the focus, as the palette
   * has just handed it back, and the PR on show stays on its tab.
   */
  function showVisit({ place, issueScroll }: DetailVisit, how: "open" | "back" | "through" | "pick") {
    const stop = lineOf(place);
    const restoresCode = place.kind === "file" || place.kind === "diff";
    workbench.moveTo(stop);
    if (how !== "open" && !restoresCode) focusCursor();
    if (stop.kind === "pull_request" && detail instanceof PrViewState && sameStop(detail.line, stop)) {
      if (how === "open") detail.switchTab();
      showCodeVisit(detail, place);
      return;
    }
    if (issueScroll && kept?.number === stop.number) {
      const resumed = kept;
      resumed.scroll = issueScroll;
      swap(resumed);
      if (how === "back" || how === "through") {
        resumed.show();
        return;
      }
    }
    const onShow =
      stop.kind === "issue" && detail instanceof IssueViewState && detail.number === stop.number
        ? detail
        : undefined;
    if (onShow && issueScroll) onShow.scroll = issueScroll;
    if (how === "through" && onShow) return;
    hud.itemOpened(stop.kind, stop.number);
    if (onShow) {
      // Opening leaves a view that was hidden nothing to catch up on when it shows.
      void onShow.open();
      onShow.show();
      return;
    }
    const next =
      stop.kind === "issue"
        ? new IssueViewState(name, stop.number)
        : new PrViewState(
            name,
            stop.number,
            stop.issue,
            panes,
            diffView,
            diffFiles,
            historyMoved(stop),
            () => diffPeek,
          );
    if (next instanceof IssueViewState && issueScroll) next.scroll = issueScroll;
    swap(next);
    void next.load();
    if (next instanceof PrViewState) showCodeVisit(next, place);
  }

  /** Opens the Issue or PR targeted by an Action history entry in the Detail pane (#1172). */
  function openHistoryItem(entry: Extract<ActionHistoryEntry, { target: "item" }>) {
    if (entry.title !== null) titles.set(entry.key.number, entry.title);
    open({ number: entry.key.number, kind: entry.key.kind, issue: undefined });
  }

  /** Saves the Inbox's search as a Filter named `name` that searches `query`, and answers the core's reason
   * when it refuses one (#471). The page's dialog calls it, and closes once it answers nothing. */
  export function saveFilter(name: string, query: string): Promise<string | undefined> {
    return workbench.saveFilter(name, query);
  }

  /** Opens the Issue or PR `number` that quick open found (#557), on its line in the list if the list has
   * one, and moves the focus with the cursor, as going back does. An item the view on show leaves out has
   * no line to take the focus, which stays where it was, as when the history goes to such an item. */
  export function openFound(kind: Stop["kind"], number: number): void {
    // The PR on show keeps the line it opened from, so the pick finds it on show.
    const onShow = detail instanceof PrViewState && detail.number === number ? detail.line : undefined;
    open(onShow ?? workbench.stopFor(number, kind), "pick");
  }

  /** Fetches Issue or PR `number`, which the database lacks, as quick open's fetch row asks (#981). The
   * Detail pane shows `owner/repo #N` loading in place of what it showed, then opens the item as quick
   * open opens a stored one, whichever kind the number turned out to be, or says why nothing came. */
  export function fetchUnstored(number: number): void {
    swap(undefined);
    const view = new UnstoredViewState(name, number);
    unstored = view;
    // As a pick does: the pane takes the focus while the list is hidden, and the cursor's row otherwise.
    focusCursor();
    void view.load((kind) => {
      // The answer can come long after the pick, as it waits for the sync's step under way. It takes the
      // focus as a pick does only from the list (a row or the list itself), the Detail pane or nowhere, and
      // leaves it anywhere else the user went meanwhile, such as a text box or the Sidebar.
      const focused = document.activeElement;
      const pick = inDetailPane(focused) || followsCursor(focused);
      open(workbench.stopFor(number, kind), pick ? "pick" : "open");
    });
  }

  /** Opens Issue or PR `number` on GitHub in the browser, as quick open offers while offline (#981). GitHub
   * sends an Issue's address on to the PR that has the number. */
  export function openNumberOnGitHub(number: number): void {
    void links.openOnGitHub(name, { kind: "issue", number });
  }

  /** The files the PR on show changes, which quick open finds (#558), or nothing while no PR shows. Once
   * another view takes the Detail pane, that PR has no files to list, read or open. */
  export function changedFiles(): ChangedFiles | undefined {
    if (!(detail instanceof PrViewState)) return undefined;
    const pr = detail;
    return {
      load: () => {
        if (detail === pr) pr.loadFiles();
      },
      paths: () => (detail === pr ? pr.files.paths : []),
      open: (path) => {
        if (detail === pr) pr.openFile(path);
      },
    };
  }

  /** Puts `next` in the Detail pane. The Issue view a PR in its tree came from stays, hidden, while that PR
   * is on show, and every other view stops. A view that couldn't read its Issue stops too, so going back
   * opens the Issue afresh. */
  function swap(next: IssueViewState | PrViewState | undefined) {
    unstored?.stop();
    unstored = undefined;
    const from = next instanceof PrViewState ? next.issue : undefined;
    const keep = [detail, kept].find(
      (view): view is IssueViewState =>
        view instanceof IssueViewState && view.number === from && view.error === undefined,
    );
    for (const view of [detail, kept]) {
      if (view !== undefined && view !== keep && view !== next) view.stop();
    }
    keep?.hide();
    kept = keep;
    detail = next;
    if (focusedView !== next) focusedView = undefined;
  }

  /** Leaves the PR view for the Issue the user opened it from, with the focus on the Issue's row. */
  function back(issue: number) {
    open({ number: issue, kind: "issue", issue: undefined }, "back");
  }

  /** The Issue or PR in the Detail pane, the number it fetches, or else the line under the cursor while the
   * list shows it. */
  function currentOnGitHub(): GitHubItem | undefined {
    // GitHub sends an Issue's address on to the PR that has the number.
    if (unstored) return { kind: "issue", number: unstored.number };
    const stop = detailLine() ?? (panes.hidden("list") ? undefined : workbench.underCursor);
    return stop && { kind: stop.kind, number: stop.number };
  }

  /** Ctrl+B: hides the Sidebar, or brings it back at its width, in full or as icons as it was. */
  function toggleSidebarByKey() {
    void reshapeSidebar(() => panes.toggle("sidebar"));
  }

  /** Shows the Sidebar as icons or in full, from «, the command palette, or the strip of icons (#587). */
  function showSidebar(icons: boolean) {
    void reshapeSidebar(() => panes.showSidebar(icons));
  }

  /** Changes how the Sidebar shows with `change`. Focus on a control of the Sidebar that goes, as « goes with
   * the full Sidebar, moves to the cursor's row, so it doesn't fall out of the window. */
  async function reshapeSidebar(change: () => Promise<void>) {
    const focused = document.activeElement;
    void change();
    await tick();
    if (focused?.isConnected === false) focusCursor();
  }

  /** The item Mark Seen and Mark Unseen act on: the item on show, or the line `stop` of the list. The key
   * of its Archived item lets Mark Seen keep that item Archived (#490). */
  type Marked = {
    stop: Stop | undefined;
    number: number;
    kind: "issue" | "pull_request";
    seen: Seen;
    archived?: ItemKey | undefined;
  };

  /** The item the Detail pane shows, once its view has arrived, unless it is Muted, which takes no mark
   * (#492). */
  function detailMarked(): Marked | undefined {
    const view = detail?.view;
    if (!view || detailMuted()) return undefined;
    const stop = detailLine();
    const issue = detail instanceof IssueViewState ? detail.view : undefined;
    const pr = detail instanceof PrViewState ? detail.view : undefined;
    const archived = issue ? issueArchived(issue) : pr?.hidden === "archived" ? pr.holding.key : undefined;
    return {
      stop,
      number: view.number,
      kind: detail instanceof IssueViewState ? "issue" : "pull_request",
      seen: view.seen,
      archived,
    };
  }

  /** The key of the Issue `view` shows, while it's Archived. */
  function issueArchived(view: IssueView): ItemKey | undefined {
    return view.hidden === "archived" ? { kind: "issue", number: view.number } : undefined;
  }

  /** Whether the Detail pane's item is Muted, on its own (#492) or as a Muted author's (#494): the Issue on
   * show, or the item that holds the PR on show, as its view knows listed or not. Until the view arrives, the
   * list says. */
  function detailMuted(): boolean {
    if (detail?.view) return isMuted(detail.view.hidden);
    const line = detailLine();
    return line !== undefined && workbench.mutedHolding(line);
  }

  /** Whether the Detail pane's item is a Muted author's (#494), as `detailMuted` finds it. */
  function detailByMutedAuthor(): boolean {
    if (detail?.view) return detail.view.hidden === "muted_author";
    const line = detailLine();
    return line !== undefined && workbench.hiddenHolding(line, "muted_author") !== undefined;
  }

  /** The pane a press on `target` went to, as `keyTarget` asks. A press that reaches no control, on the
   * page's body, goes to the list. */
  export function paneOf(target: EventTarget | null): Pane {
    if (inDetailPane(target)) return "detail";
    const inList =
      target === document.body || (target instanceof HTMLElement && target.closest(".list") !== null);
    return inList ? "list" : null;
  }

  /** Whether a press `at` goes to the Detail pane: the pane holds the focus, or the list is hidden. ↑ ↓,
   * PgDn, PgUp, Home and End then scroll it, and `Q` marks its item. */
  const forDetail = (at: KeyTarget) => panes.hidden("list") || at.pane === "detail";

  /** The item `Q` and `Shift+Q` act on for a press `at`: the Detail pane's item while it holds the focus or
   * the list is hidden, and otherwise the line under the cursor, unless the item is Muted (#492). */
  function keyMarked(at: KeyTarget): Marked | undefined {
    if (forDetail(at)) return detailMarked();
    const stop = workbench.underCursor;
    const seen = stop && !workbench.mutedHolding(stop) && workbench.seenOf(stop);
    return stop && seen
      ? {
          stop,
          number: stop.number,
          kind: stop.kind,
          seen,
          archived: workbench.hiddenHolding(stop, "archived"),
        }
      : undefined;
  }

  /** Says what went wrong with a mark that `marking` makes, unless the window has left the Repository it
   * was made in by the time it's done, and gives it back. Once queued, says what `words` did in the action
   * panel (#1072). Undo availability itself comes from the core after the store commits (#1071). */
  async function sayMarkProblem(
    words: string,
    marking: (opened: WorkbenchState) => Promise<string | undefined>,
    options?: { undo?: boolean },
  ) {
    actionSeq += 1;
    const opened = workbench;
    const running = marking(opened);
    const actionId = options?.undo ? WorkbenchState.lastActionId : undefined;
    const problem = await running;
    if (workbench === opened) {
      markProblem = problem;
      undoProblem = undefined;
      // A refused action says why in the alert alone; the panel keeps no stale word of the last one (#1072).
      if (problem === undefined) {
        noticeActionId = actionId;
        notice.show(words, { undo: actionId !== undefined });
      } else {
        noticeActionId = undefined;
        notice.clear();
      }
    }
    return problem;
  }

  /** Mark Seen on `marked`, as the window drew it, which moves the cursor on from the selected item as
   * `WorkbenchState.markSeen` says (#1052). */
  async function markSeen(marked: Marked | undefined) {
    if (marked) {
      const words = didWords({ kind: marked.kind, number: marked.number }, "marked seen");
      await sayMarkProblem(words, (opened) =>
        opened.markSeen(marked.stop, marked.seen.mark, marked.archived),
      );
    }
  }

  /**
   * Follows the cursor once the core's answer to the user's action finished the selected item and moved the
   * cursor on, as `landing` says (#1052). The Detail pane opens the line the cursor moved to, as `Enter`
   * does, or shows nothing open once the cursor left the list, whatever it showed before, unless it already
   * shows the line the cursor moved to. Focus in the Detail pane stays there, in the item it opens, or goes
   * to the cursor's row when the pane goes with nothing open.
   *
   * Focus on a row of the list, or on none, goes with the cursor, and once the cursor left the list it
   * stays on the list, which takes the keys while nothing holds the focus. Focus anywhere else, such as in a
   * text box or on the list's header, stays put. The list scrolls as little as it takes to bring the
   * cursor's row back on the screen, as `keepOnScreen` says.
   */
  function cursorLanded({ was, to }: Landing) {
    const focused = document.activeElement;
    const left = rowOf(was);
    const keep = left && keepOnScreen(left.box, left.scroller);
    const follows = followsCursor(focused);
    const inDetail = inDetailPane(focused);
    // Opening the row already on show would toggle a PR's tab or read the Issue again.
    const showing = detailLine();
    if (!(to && showing && sameStop(showing, to))) {
      if (to) open(to);
      else swap(undefined);
    }
    if (inDetail) focusDetail();
    void tick().then(() => {
      const moved = cursorRow();
      if (moved && keep) keep(moved.box);
      if (!follows) return;
      if (moved) moved.line.focus({ preventScroll: true });
      else if (focused instanceof HTMLElement && focused !== document.body) focused.blur();
    });
  }

  /** Gives the focus to the Detail pane once it shows the view it's about to, or to the cursor's row when
   * it shows nothing. While the list shows, the pane takes it as it does with the list hidden, until the
   * focus goes elsewhere in the page. */
  function focusDetail() {
    void tick().then(async () => {
      const pane = detailPane();
      if (!pane) {
        focusCursor();
        return;
      }
      // Only once the view the pane left has gone, as the control that goes with it drops the focus.
      focusedView = detail ?? unstored;
      await tick();
      const diff = shownFiles() ? pane.querySelector<HTMLElement>("[data-diff-code]") : null;
      (diff ?? pane).focus({ preventScroll: true });
    });
  }

  /** Gives the focus to the new tab's content once a tab switch has drawn it: the diff or the file view of
   * the Files tab, or the Conversation beside the rail, and else the pane, which scrolls the Conversation
   * without it, so the keys keep acting on the pane (#1075). */
  function focusTabContent() {
    void tick().then(() => {
      const scroller = scrollerIn(detailPane());
      if (scroller) scroller.focus({ preventScroll: true });
      else focusDetail();
    });
  }

  /** Focus that goes to the page outside the Detail pane, as to a row or the Sidebar, ends the focus the
   * pane took for the item it opened. Focus that leaves the page, for the palette, a dialog or another app,
   * comes back to the pane. */
  function focusMoved(e: FocusEvent) {
    if (focusedView && !inDetailPane(e.target)) {
      focusedView = undefined;
    }
  }

  /** Focus that falls to the page's body while the window keeps the system's focus, as on a click in blank
   * space or when the focused control goes, ends it too. Another app in front takes the window's focus. */
  function focusDropped(e: FocusEvent) {
    if (focusedView && e.relatedTarget === null && document.hasFocus()) focusedView = undefined;
  }

  /**
   * Before a change in the view on show: what follows the row under the cursor once the change is drawn
   * (#796). A row that held the focus gets it back, as moving a focused element in the page drops its
   * focus. A change that takes the row off the screen scrolls the list to bring it back, as `keepOnScreen`
   * says (#1052). The layout is read only then. A change that takes the row out of the list leaves the
   * cursor on none, and the focus that row held falls to the page, so the list keeps the keys.
   */
  function listChanging(): () => void {
    const row = cursorRow();
    if (!row) return () => {};
    const focused = document.activeElement === row.line;
    const keep = keepOnScreen(row.box, row.scroller);
    return () =>
      void tick().then(() => {
        const moved = cursorRow();
        if (!moved) return;
        keep(moved.box);
        if (focused) moved.line.focus({ preventScroll: true });
      });
  }

  /** The row under the cursor, while the list shows it, as `rowOf` finds it. */
  const cursorRow = () => rowOf(workbench.cursor);

  /** The row of line `stop`, while the list shows it: the button that names its line, the box around that,
   * and the list that scrolls it. */
  function rowOf(stop: Stop | undefined) {
    if (!stop || !list) return undefined;
    const name = lineName(stop);
    const line = list.querySelector<HTMLElement>(`[data-item="${name}"]`);
    const box = list.querySelector<HTMLElement>(`[data-row="${name}"]`);
    return line && box ? { stop, line, box, scroller: list } : undefined;
  }

  /** Mark Unseen on `marked`. It unarchives the Archived item that holds it, which comes back Marked unseen
   * (#491). */
  async function markUnseen(marked: Marked | undefined) {
    if (marked) {
      const words = didWords({ kind: marked.kind, number: marked.number }, "marked unseen");
      await sayMarkProblem(words, (opened) => opened.markUnseen(marked.number, marked.archived));
    }
  }

  /** Mark Seen or Mark Unseen on the item on show, whichever its header's button offers. */
  function markByButton() {
    const marked = detailMarked();
    if (marked && offersMarkSeen(marked.seen)) void markSeen(marked);
    else void markUnseen(marked);
  }

  /** What Archive and Mute act on in the Detail pane: the Issue on show, or the item that holds the PR on
   * show. A loaded PR view knows its item even while the list shows another view. */
  function detailHiding(): Hiding | undefined {
    if (detail instanceof IssueViewState) {
      const view = detail.view;
      return view ? { key: { kind: "issue", number: view.number }, mark: view.seen.mark } : undefined;
    }
    if (detail?.view) return detail.view.holding;
    const line = detailLine();
    return line && workbench.hidingBy(line);
  }

  /** What `E` and `M` act on for a press `at`: the Detail pane's item while it holds the focus or the list is
   * hidden, as for `Q`, and otherwise the item that holds the line under the cursor. With whether that item
   * is Muted (#492), and whether a Muted author's (#494). */
  function keyHiding(at: KeyTarget): (Hiding & { muted: boolean; byAuthor: boolean }) | undefined {
    if (forDetail(at)) {
      const hiding = detailHiding();
      return hiding && { ...hiding, muted: detailMuted(), byAuthor: detailByMutedAuthor() };
    }
    return rowHiding(workbench.underCursor);
  }

  function rowHiding(stop: Stop | undefined) {
    if (!stop) return undefined;
    const hiding = workbench.hidingBy(stop);
    const byAuthor = workbench.hiddenHolding(stop, "muted_author") !== undefined;
    return hiding && { ...hiding, muted: workbench.mutedHolding(stop), byAuthor };
  }

  /** What `E` does for a press `at`: on a row of the Archived view it unarchives the item that holds the row
   * (#491), on a Muted item nothing (#492), and otherwise it archives what `keyHiding` names. */
  function keyArchive(at: KeyTarget): (() => void) | undefined {
    const stop = forDetail(at) ? undefined : workbench.underCursor;
    if (stop && workbench.shown.kind === "archived") {
      const key = workbench.hidingBy(stop)?.key;
      return key && (() => void unarchive(key));
    }
    const hiding = keyHiding(at);
    return hiding && !hiding.muted ? () => void archive(hiding) : undefined;
  }

  /** What `M` does for a press `at`: it unmutes a Muted item, and mutes any other, the item `keyHiding`
   * names (#492). On a Muted author's item it does nothing, as Unmute author is the way back (#494). */
  function keyMute(at: KeyTarget): (() => void) | undefined {
    return muteRun(keyHiding(at));
  }

  function muteRun(hiding: ReturnType<typeof rowHiding>): (() => void) | undefined {
    if (!hiding || hiding.byAuthor) return undefined;
    return hiding.muted ? () => void unmute(hiding.key) : () => void mute(hiding);
  }

  /** What Mute author offers for a press `at` (#494): for the author of the Detail pane's Issue or PR while
   * it holds the focus or the list is hidden, as for `M`, and otherwise for the author of the line under
   * the cursor, a PR's author on a PR's line. With the line, if the list holds it. */
  function muteAuthorAt(at: KeyTarget): { offered: MuteAuthor; stop: Stop | undefined } | undefined {
    if (forDetail(at)) {
      const offered = detail?.view?.mute_author;
      return offered && { offered, stop: detailLine() };
    }
    const stop = workbench.underCursor;
    const offered = stop && workbench.muteAuthorOf(stop);
    return offered && { offered, stop };
  }

  /** What Mute author does for a press `at`: it mutes the author `muteAuthorAt` finds, or unmutes a Muted
   * author, and does nothing on the user's own items. */
  function keyMuteAuthor(at: KeyTarget): (() => void) | undefined {
    const found = muteAuthorAt(at);
    return found && muteAuthorRun(found.offered, found.stop);
  }

  /** What Mute author does with what `offered` offers, of the author of line `stop`: nothing when off. */
  function muteAuthorRun(offered: MuteAuthor, stop: Stop | undefined): (() => void) | undefined {
    if (offered.kind === "off") return undefined;
    const { login } = offered;
    return offered.kind === "mute"
      ? () => void sayMarkProblem(authorWords(login, "muted"), (opened) => opened.muteAuthor(login, stop))
      : () => void sayMarkProblem(authorWords(login, "unmuted"), (opened) => opened.unmuteAuthor(login));
  }

  /** The Issue the Detail pane shows, or the Issue `PrViewState.holdingIssue` names for the PR on show.
   * Before the view arrives, the Issue that holds its line in the list (#488). Nothing on a Standalone PR. */
  function detailPin(): Pin | undefined {
    const line = detailLine();
    const listed = line && workbench.pinOf(line);
    if (detail instanceof IssueViewState) {
      const view = detail.view;
      return view ? { number: view.number, pinned: view.pinned } : listed;
    }
    const holding = detail instanceof PrViewState ? detail.holdingIssue : undefined;
    return holding ?? listed;
  }

  /** What `Ctrl+K P` does for a press `at` (#488): it pins the Issue that holds the line under the cursor,
   * or the Detail pane's Issue while that holds the focus or the list is hidden, as for `E`, or unpins a
   * Pinned issue. Nothing where no Issue is, as on a Standalone PR. */
  function keyPin(at: KeyTarget): (() => void) | undefined {
    const stop = forDetail(at) ? undefined : workbench.underCursor;
    const pin = forDetail(at) ? detailPin() : stop && workbench.pinOf(stop);
    return pin && (() => void togglePin(pin));
  }

  function rowEntries(stop: Stop): MenuEntry[] {
    const hiding = rowHiding(stop);
    if (!hiding) return [];
    const archived = workbench.hiddenHolding(stop, "archived") !== undefined;
    const author = workbench.muteAuthorOf(stop);
    const pin = stop.kind === "issue" ? workbench.pinOf(stop) : undefined;
    const entries: MenuEntry[] = [
      {
        label: archived ? "Unarchive" : "Archive",
        run: hiding.muted ? undefined : () => void (archived ? unarchive(hiding.key) : archive(hiding)),
      },
      { label: hiding.muted ? "Unmute" : "Mute", run: muteRun(hiding) },
      {
        label: author?.kind === "unmute" ? "Unmute author" : "Mute author",
        run: author && muteAuthorRun(author, stop),
      },
    ];
    if (pin) entries.push({ label: pin.pinned ? "Unpin" : "Pin", run: () => void togglePin(pin) });
    return entries;
  }

  function showRowMenu(stop: Stop, x: number, y: number) {
    workbench.moveTo(stop);
    rowMenu = { stop, view: workbench.selected, x, y };
  }

  function rowContext(e: MouseEvent, stop: Stop) {
    if (keysActive) {
      e.preventDefault();
      showRowMenu(stop, e.clientX, e.clientY);
    }
  }

  function closeRowMenu(reason: MenuClose) {
    const stop = rowMenu?.stop;
    rowMenu = undefined;
    if (reason !== "focus-away") rowOf(stop)?.line.focus({ preventScroll: true });
  }

  $effect(() => {
    if (
      rowMenu &&
      (!keysActive ||
        panes.hidden("list") ||
        rowMenu.view !== workbench.selected ||
        !sameStop(workbench.underCursor, rowMenu.stop))
    ) {
      rowMenu = undefined;
    }
  });

  /** Pins the Issue `pin` names, or unpins it if the user pinned it, which moves the cursor on from the
   * selected item where the pin or unpin takes it out of the view on show (#1052). */
  async function togglePin({ number, pinned }: Pin) {
    const words = didWords({ kind: "issue", number }, pinned ? "unpinned" : "pinned");
    await sayMarkProblem(words, (opened) => (pinned ? opened.unpin(number) : opened.pin(number)));
  }

  /** Archive on `archived`, which moves the cursor on from the selected item (#1052). */
  async function archive(archived: Hiding) {
    await sayMarkProblem(didWords(archived.key, "archived"), (opened) => opened.archive(archived), {
      undo: true,
    });
  }

  /** Mute on `muted`, which moves the cursor on from the selected item (#1052). */
  async function mute(muted: Hiding) {
    await sayMarkProblem(didWords(muted.key, "muted"), (opened) => opened.mute(muted), {
      undo: true,
    });
  }

  /** Undoes the last successful Archive or Mute in this Repository (#1071). */
  async function undo(id: number | undefined, expectedId?: number) {
    if (id === undoingId) return;
    undoingId = id;
    const opened = workbench;
    const seq = ++actionSeq;
    const outcome = await opened.undo(expectedId);
    if (undoingId === id) undoingId = undefined;
    if (workbench !== opened || seq !== actionSeq) return;
    noticeActionId = undefined;
    if (outcome.kind === "failed") {
      undoProblem = `Tsugiki couldn't undo: ${outcome.message}`;
      notice.clear();
      return;
    }
    if (outcome.kind === "refused") {
      undoProblem = outcome.reason;
      notice.clear();
      return;
    }
    if (outcome.kind === "nothing") {
      notice.clear();
      return;
    }
    markProblem = undefined;
    undoProblem = undefined;
    notice.show(undoneWords(outcome.key, outcome.action));
    if (followsCursor(document.activeElement)) {
      focusCursor();
    }
  }

  /** Unmutes the item `key` names. */
  async function unmute(key: ItemKey) {
    await sayMarkProblem(didWords(key, "unmuted"), (opened) => opened.unmute(key));
  }

  /** Unarchives the item `key` names, which moves the cursor on from the selected item in the Archived view
   * (#1052). */
  async function unarchive(key: ItemKey) {
    await sayMarkProblem(didWords(key, "unarchived"), (opened) => opened.unarchive(key));
  }

  /** The Issue view's Archive button: Archive on the Issue `view` shows, or Unarchive on an Archived one. */
  function archiveByButton(view: IssueView) {
    const key = { kind: "issue" as const, number: view.number };
    if (view.hidden === "archived") void unarchive(key);
    else void archive({ key, mark: view.seen.mark });
  }

  /** The Issue view's Mute button: Mute on the Issue `view` shows, or Unmute on a Muted one (#492). */
  function muteByButton(view: IssueView) {
    const key = { kind: "issue" as const, number: view.number };
    if (view.hidden === "muted") void unmute(key);
    else void mute({ key, mark: view.seen.mark });
  }

  /** The Issue view's Mute author button: Mute author on the author of the Issue `view` shows, or Unmute
   * author on a Muted author (#494). */
  function muteAuthorByButton(view: IssueView) {
    muteAuthorRun(view.mute_author, { number: view.number, kind: "issue", issue: undefined })?.();
  }

  /** The line a PR view's holding item has in a list, which an action that finishes it moves the cursor
   * from (#1077). The view shows the buttons only where no Issue's tree holds the PR, so the item is a PR. */
  const stopOf = (key: ItemKey): Stop => ({
    number: key.number,
    kind: "pull_request",
    issue: undefined,
  });

  /** The PR view's Archive button: Archive on the item that holds the PR on show, as its keys act, or
   * Unarchive on an Archived one (#1077). The view names the item, so the click works while the list shows
   * another view. */
  function archivePrByButton(view: PrView) {
    if (view.hidden === "archived") void unarchive(view.holding.key);
    else void archive(view.holding);
  }

  /** The PR view's Mute button: Mute on the item that holds the PR on show, as its keys act, or Unmute on a
   * Muted one (#1077). */
  function mutePrByButton(view: PrView) {
    if (view.hidden === "muted") void unmute(view.holding.key);
    else void mute(view.holding);
  }

  /** The PR view's Mute author button: Mute author on the author of the PR on show, or Unmute author on a
   * Muted author (#1077). */
  function muteAuthorPrByButton(view: PrView) {
    muteAuthorRun(view.mute_author, stopOf(view.holding.key))?.();
  }

  /** The line of the list the Detail pane shows, if it shows one. */
  function detailLine(): Stop | undefined {
    if (detail instanceof IssueViewState) return { number: detail.number, kind: "issue", issue: undefined };
    return detail?.line;
  }

  /** Ctrl+Alt+B: hides the list, with the focus going to the Detail pane, or brings it back at its width.
   * The cursor and the focus then go to the row of what the Detail pane shows, or else stay on the
   * cursor's row. */
  async function toggleListByKey() {
    void panes.toggle("list");
    await tick();
    if (!panes.hidden("list")) cursorToDetail();
    focusCursor();
  }

  /** Moves the cursor to the row of what the Detail pane shows, if the list has that row. */
  function cursorToDetail() {
    const line = detailLine();
    if (line && workbench.lists(line)) workbench.moveTo(line);
  }

  /** "Reset Layout": both panes on show at their default widths. A list it brings back takes the cursor and
   * the focus as on `Ctrl+Alt+B`. */
  async function resetLayout() {
    const listHidden = panes.hidden("list");
    void panes.resetLayout();
    if (!listHidden) return;
    await tick();
    cursorToDetail();
    focusCursor();
  }

  /** `Ctrl+K Z`: hides the Sidebar and the list, with the focus going to the Detail pane, or brings back the
   * ones it hid. A list it brings back takes the cursor and the focus as on `Ctrl+Alt+B`, and the Sidebar
   * alone leaves the focus in the Detail pane. Focus already in the Detail pane stays where it is while the
   * list stays hidden. */
  async function toggleDetailOnly() {
    void panes.toggleDetailOnly();
    await tick();
    // A list on show has just come back, as the press hides it whenever it shows.
    if (!panes.hidden("list")) cursorToDetail();
    if (!panes.hidden("list") || detailPane()?.contains(document.activeElement) !== true) focusCursor();
  }

  /** Runs `action` at the end of its chord, press `e`, as its key of one press would, as `[keys]` can give
   * any action a chord or a key of one press (#549). */
  export function runChord(action: Action, e: KeyboardEvent): void {
    runKey(null, action, e);
  }

  /** Whether the Detail pane shows a PR's view, with the tabs the rail sits beside. The key and the palette
   * command wait for it, as the PR view's button does by coming with the tabs. */
  const showsPr = () => shownPr() !== undefined;

  /** The PR view on show, while it shows the tabs the rail sits beside. */
  const shownPr = () => (detail instanceof PrViewState && detail.view ? detail : undefined);

  /** A rail tab's key or palette command, as `Ctrl+K F` is Files': opens the rail beside the tabs of the PR
   * on show on `tab`, or closes it while it shows `tab` (#603, #727). The rail hands on the focus it holds as
   * it goes. The key and the palette offer it only while `showsPr` says so. */
  function toggleRail(tab: RailTabId) {
    panes.railState.toggle(tab);
  }

  /** `Ctrl+Shift+F` or "View: Search in the Rail", which open the rail on Search in `view`, with the focus in
   * its box, as in VS Code (#686). The box takes the text selected on one line, or else the word picked in
   * the Files tab on show. With Search on show it takes only a selection, and the rail stays open, so the
   * query the user typed stays unless they selected other text. Text the box holds already runs no query
   * again, which keeps the folds and the cursor. */
  function searchInRail(view: PrViewState) {
    const rail = panes.railState;
    const seed = seedText(view.search, rail.open && rail.tab === "search");
    if (seed !== undefined && !view.search.holds(seed)) view.search.seed(seed);
    view.search.wantsFocus = true;
    panes.railState.pick("search");
  }

  /** The text selected on one line, or else, unless `selectionOnly`, the word picked in the file view or
   * the diff of the Files tab on show, as `Ctrl+Shift+F` puts it in `search`'s box. While the box has the
   * focus, the selection is the box's own text, which goes nowhere. */
  function seedText(search: TextSearchState, selectionOnly: boolean): string | undefined {
    const selected = search.boxFocused ? "" : (window.getSelection()?.toString() ?? "");
    if (selected !== "" && !selected.includes("\n")) return selected;
    if (selectionOnly) return undefined;
    const tab = filesTab();
    return (tab?.fileView ? tab.fileView.code.pick : tab?.picked)?.word;
  }

  /** The Files tab of the PR on show, while it shows its diff. The file view covers the diff, so the diff's
   * keys and commands wait until Back (#453). */
  function shownFiles(): PrFilesState | undefined {
    const files = filesTab();
    return files?.fileView === undefined ? files : undefined;
  }

  /** The Files tab of the PR on show, while that tab shows, with or without the file view over it. */
  function filesTab(): PrFilesState | undefined {
    return detail instanceof PrViewState && detail.tab === "files" ? detail.files : undefined;
  }

  /**
   * The palette's own name for each of the screen's actions that has one (#555): a title that changes with
   * what the action does, with an id so the palette's history keeps one place for both titles, or the title
   * the palette gave the command before the key table. Undefined leaves the action out of the palette where
   * its key would still run: Unfold Unchanged Files waits for files unchanged since a Stale review to be
   * folded (#387). Each other action goes by the key table's title. Each takes the press `at` the palette
   * opened on.
   */
  const PALETTE_NAMES: Partial<Record<Action, (at: KeyTarget) => PaletteName | undefined>> = {
    toggle_sidebar: () => ({
      title: panes.hidden("sidebar") ? "Show Sidebar" : "Hide Sidebar",
      id: "toggle_sidebar",
    }),
    toggle_issue_list: () => ({
      title: panes.hidden("list") ? "Show Issue List" : "Hide Issue List",
      id: "toggle_issue_list",
    }),
    toggle_detail_only: () => ({
      title: panes.detailOnly ? "Show the Panes" : "Show Only the Detail Pane",
      id: "toggle_detail_only",
    }),
    ...Object.fromEntries(
      RAIL_ORDER.map((id): [Action, () => PaletteName] => [
        RAIL_TABS[id].action,
        () => ({ title: railCommandTitle(id) }),
      ]),
    ),
    toggle_files_mode: () => ({
      title: shownFiles()?.mode === "one" ? "View: All Files" : "View: One File at a Time",
      id: "toggle_files_mode",
    }),
    unfold_unchanged: () => {
      const files = shownFiles();
      return files !== undefined && files.foldedUnchanged > 0
        ? { title: "View: Unfold Unchanged Files" }
        : undefined;
    },
    mute_author: (at) => ({
      title: muteAuthorAt(at)?.offered.kind === "unmute" ? "Unmute Author" : "Mute Author",
      id: "mute_author",
    }),
  };

  /**
   * The palette's row for `action`, whose title in the key table is `title`, for a press `at`, where the
   * focus was as the palette opened (#555). Undefined where the action isn't the screen's, or can't run
   * there. The row runs what the key runs, once the palette has handed the focus back, so the focus goes
   * where the key would put it. The palette types nothing, so a row runs where a text box would keep the key.
   */
  export function paletteRow(
    { action, title }: Pick<Row, "action" | "title">,
    at: KeyTarget,
  ): PaletteAction | undefined {
    const run = SCREEN_ACTIONS[action]?.(at);
    if (run === undefined) return undefined;
    const named = PALETTE_NAMES[action];
    const name = named ? named(at) : { title };
    return name && { ...name, action, run: () => run(false) };
  }

  /** Whether the view selected keeps its own order, and so has no switch of order: the Inbox, the latest
   * update first, Archived, the last archived first, and Action history, newest first. */
  const ownOrder = () =>
    workbench.selected.kind === "inbox" ||
    workbench.selected.kind === "archived" ||
    workbench.selected.kind === "action_history";

  /** Whether the list greys the row of `row`: in the Inbox, each row a Muted author wrote that it shows
   * (#825). */
  const greyed = (row: { mute_author: MuteAuthor }) => workbench.shown.kind === "inbox" && byMutedAuthor(row);

  /** The commands this screen adds to the palette that run no action, which follow the actions. */
  export function paletteCommands(): PaletteAction[] {
    const sort: PaletteAction[] = ownOrder()
      ? []
      : [
          panes.order === "attention"
            ? { title: "Sort by Last Update", id: "sort_list", run: () => void sortBy("last_update") }
            : { title: "Sort by Attention", id: "sort_list", run: () => void sortBy("attention") },
        ];
    return [
      ...sort,
      { title: "View: Inbox", run: () => showView({ kind: "inbox" }) },
      { title: "View: Stale Reviews", run: () => showView({ kind: "stale_reviews" }) },
      { title: "View: Archived", run: () => showView({ kind: "archived" }) },
      { title: "View: Action History", run: () => showView({ kind: "action_history" }) },
      { title: "View: Pinned Issues", run: () => showView({ kind: "pinned" }) },
      // Each shape but the one on show, so a hidden Sidebar offers both.
      ...(panes.hidden("sidebar") || !panes.sidebarIcons
        ? [{ title: "View: Sidebar as Icons", run: () => showSidebar(true) }]
        : []),
      ...(panes.hidden("sidebar") || panes.sidebarIcons
        ? [{ title: "View: Full Sidebar", run: () => showSidebar(false) }]
        : []),
    ];
  }

  /** A click on an icon of the strip: shows `view` in the list, as a click on its line in the full Sidebar
   * does, and brings back the full Sidebar at its width, with one save for both. */
  function showViewInFull(view: SidebarView) {
    void workbench.select(view);
    void reshapeSidebar(() => panes.showFullSidebarAndList());
  }

  /** Shows `view` in the list, as a click on its line in the Sidebar does. */
  function showView(view: SidebarView) {
    void workbench.select(view);
    void panes.show("list");
  }

  /** Opens the Inbox on the typed search for `login`, from a click on their name anywhere on the screen
   * (#472), and shows the list once it holds the search. A name the core can't spell leaves the panes as they
   * were, with the page's error saying why. */
  function openPerson(login: string) {
    void workbench.openPerson(login).then((opened) => {
      if (opened) void panes.show("list");
    });
  }

  /** The names the list's switch gives each order. */
  const ORDERS: Record<ListOrder, string> = { attention: "By attention ⇅", last_update: "By last update ⇅" };

  /** Orders the list by `order`: the core reads it in the order `machine.toml` keeps, so the list asks again
   * once that's saved. */
  async function sortBy(order: ListOrder) {
    await panes.setOrder(order);
    await workbench.reorder();
  }

  /** Names a line for the page, which can list a PR under two Issues. */
  const lineName = (stop: Stop | undefined) => `${String(stop?.issue ?? "")}#${String(stop?.number)}`;

  function moveCursor(step: 1 | -1) {
    workbench.moveCursor(step);
    focusCursor();
  }

  /** Whether a press `at` went to the list, or to no control at all, while the list shows. */
  const inList = (at: KeyTarget) => !panes.hidden("list") && at.pane === "list";

  /** → unfolds the Issue under the cursor, and ← folds it. ← on a PR in an Issue's tree moves the cursor to
   * the Issue, as in VS Code's trees (#593). A PR outside any Issue has nothing to fold. */
  function foldByKey(action: "unfold" | "fold") {
    const line = workbench.underCursor;
    if (line?.kind === "issue") {
      if (action === "unfold") workbench.unfold(line.number);
      else workbench.fold(line.number);
    } else if (line?.issue !== undefined && action === "fold") {
      workbench.moveTo({ number: line.issue, kind: "issue", issue: undefined });
      focusCursor();
    }
  }

  /** What an action runs, told whether a held key repeats it: the palette's run never does. */
  type Run = (held: boolean) => void;

  /** One of the screen's actions: what a press `at` runs, or undefined where the action can't run. The keys
   * and the palette run what it gives, and the `?` list asks it, so none of them can disagree. */
  type ScreenAction = (at: KeyTarget) => Run | undefined;

  /** Switches the tabs of the PR view on show, while one shows. The focus stays in the Issue list when it was
   * there, which keeps its keys, and follows the tab when it was in the Detail pane, the rail inside it too
   * (#1075). */
  const tabSwitch: ScreenAction = () => {
    const view = detail instanceof PrViewState ? detail : undefined;
    return (
      view &&
      (() => {
        const follows = focusInDetail();
        view.switchTab();
        if (follows) focusTabContent();
      })
    );
  };

  /** Runs `step` on the Files tab's diff while it shows. The file view covers the diff, so the diff's keys
   * wait until Back (#453). */
  const onDiff =
    (step: (files: PrFilesState) => void): ScreenAction =>
    () => {
      const files = shownFiles();
      return (
        files &&
        (() => {
          step(files);
        })
      );
    };

  /** Scrolls the diff by `step` lines while the diff's code region holds the focus, which takes the focus
   * for the diff's scroll keys (#1240, #1258). The file view covers the diff, so they wait until Back. */
  const onDiffCode =
    (step: 1 | -1): ScreenAction =>
    (at) =>
      at.diffCode && shownFiles()
        ? () => {
            scrollDetail(step);
          }
        : undefined;

  /** Runs `step` on the Files tab, with or without the file view over it, which looks up the word picked
   * in it (#457). A held key would ask the language server again and again. */
  const onTab =
    (step: (tab: PrFilesState) => Promise<void>): ScreenAction =>
    () => {
      const tab = filesTab();
      return (
        tab &&
        ((held) => {
          if (!held) void step(tab);
        })
      );
    };

  /** Marks the item `Q` and `Shift+Q` act on, while there is one, as `keyMarked` says. It reads the item as
   * it runs, so a sync that lands while the palette is open marks what the window shows by then. A held key
   * would ask the core again and again. */
  const marking =
    (mark: (marked: Marked | undefined) => Promise<void>): ScreenAction =>
    (at) =>
      keyMarked(at) &&
      ((held) => {
        if (!held) void mark(keyMarked(at));
      });

  /** The run of a key that calls `run`, if there is one, once: a held key doesn't call it again. */
  const once = (run: (() => void) | undefined): Run | undefined =>
    run &&
    ((held) => {
      if (!held) run();
    });

  /** → and ← in the list. Elsewhere the bare arrows are a pane edge's, or scroll a diff or a code block
   * sideways. */
  const folding =
    (action: "unfold" | "fold"): ScreenAction =>
    (at) =>
      inList(at)
        ? () => {
            foldByKey(action);
          }
        : undefined;

  /** The screen's actions, each with what its key runs and when. Those that run in a text box are in
   * `worksInTextBox`. A held key on Ctrl+B or Ctrl+Alt+B would flicker the pane and save the file each
   * time. */
  const SCREEN_ACTIONS: Partial<Record<Action, ScreenAction>> = {
    toggle_sidebar: () => (held) => {
      if (!held) toggleSidebarByKey();
    },
    open_on_github: () => {
      const current = currentOnGitHub();
      return current && (() => void links.openOnGitHub(name, current));
    },
    toggle_diff_view: onDiff(() => diffView.toggle()),
    find_in_diff: onDiff((files) => files.openSearch()),
    toggle_detail_only: () => () => void toggleDetailOnly(),
    toggle_files_mode: onDiff((files) => files.toggleMode()),
    unfold_unchanged: onDiff((files) => files.unfoldUnchanged()),
    toggle_viewed: onDiff((files) => files.toggleViewedAtTop(repositoryState)),
    // Each rail tab's key, as Ctrl+K F is Files', while a PR shows (#727).
    ...Object.fromEntries(
      RAIL_ORDER.map((id): [Action, ScreenAction] => [
        RAIL_TABS[id].action,
        () =>
          showsPr()
            ? () => {
                toggleRail(id);
              }
            : undefined,
      ]),
    ),
    // Search's key opens the rail on Search and focuses its box, and doesn't close the rail (#686).
    search_in_rail: () => {
      const view = shownPr();
      return (
        view &&
        (() => {
          searchInRail(view);
        })
      );
    },
    mark_seen: marking(markSeen),
    mark_unseen: marking(markUnseen),
    archive: (at) => once(keyArchive(at)),
    mute: (at) => once(keyMute(at)),
    // It has no key unless `[keys]` gives it one (#494).
    mute_author: (at) => once(keyMuteAuthor(at)),
    undo: () => {
      const id = workbench.undoAvailable?.id;
      return id !== undefined ? once(() => void undo(id)) : undefined;
    },
    pin: (at) => once(keyPin(at)),
    toggle_issue_list: () => (held) => {
      if (!held) void toggleListByKey();
    },
    next_pane: () => () => movePaneFocus(1),
    previous_pane: () => () => movePaneFocus(-1),
    unfold: folding("unfold"),
    fold: folding("fold"),
    next_tab: tabSwitch,
    previous_tab: tabSwitch,
    next_file: onDiff((files) => files.nextFile(1)),
    previous_file: onDiff((files) => files.nextFile(-1)),
    scroll_diff_up: onDiffCode(-1),
    scroll_diff_down: onDiffCode(1),
    next_thread: onDiff((files) => files.nextThread(1)),
    previous_thread: onDiff((files) => files.nextThread(-1)),
    next_change: onDiff((files) => files.nextChange(1)),
    previous_change: onDiff((files) => files.nextChange(-1)),
    peek_definition: onTab((tab) => tab.peekDefinition()),
    go_to_definition: onTab((tab) => tab.goToDefinition()),
    go_back: () => () => {
      goThrough(-1);
    },
    go_forward: () => () => {
      goThrough(1);
    },
    // It has no key unless `[keys]` gives it one.
    reset_layout: () => () => void resetLayout(),
  };

  /** What `action`'s key runs for a press `at`, or undefined where it can't run, or isn't the screen's. */
  function runnable(action: Action, at: KeyTarget): Run | undefined {
    const screenAction = SCREEN_ACTIONS[action];
    if (screenAction === undefined || (at.textBox && !worksInTextBox(action))) return;
    return screenAction(at);
  }

  /** Whether `action` is one of the screen's own, as Go Back is, which runs through the screen's history. */
  export function owns(action: Action): boolean {
    return action in SCREEN_ACTIONS;
  }

  /** Which keys of the screen work for a press `at`, for the `?` list: the list's while the press goes to
   * the list, as `inList` says, and the diff's while the Files tab shows. Of the screen's actions, those
   * that would run; the page decides on its own. */
  export function keysHere(at: KeyTarget): ScreenKeys {
    const views: View[] = [];
    if (inList(at)) views.push("issue_list");
    if (filesTab()) views.push("diff");
    return {
      views,
      works: (action) => !(action in SCREEN_ACTIONS) || runnable(action, at) !== undefined,
    };
  }

  /** Focuses the row under the cursor, so it scrolls into view, and Enter presses its button. While the list
   * is hidden the Detail pane takes the focus. Either waits for the page to update: the Detail pane to show
   * what it's about to, or the row to be drawn under an Issue that has only now unfolded. */
  function focusCursor() {
    void tick().then(() => {
      if (panes.hidden("list")) detailPane()?.focus();
      else list?.querySelector<HTMLElement>(`[data-item="${lineName(workbench.cursor)}"]`)?.focus();
    });
  }

  const detailPane = () => home?.querySelector<HTMLElement>('[data-pane="detail"]');

  /** The Sidebar's nav, in either of its shapes: the full Sidebar or its strip of icons. */
  const sidebarPane = () => home?.querySelector<HTMLElement>('nav[aria-label="Sidebar"]');

  /** A pane F6 stops on, in the order it moves through them. */
  type PaneStop = "sidebar" | "list" | "detail";

  /** The panes F6 moves through, in order: the Sidebar, the Issue list, and the Detail pane while it has an
   * item open. A pane that doesn't show is skipped, and so is the Detail pane with nothing open. */
  function paneStops(): PaneStop[] {
    const stops: PaneStop[] = [];
    if (!panes.hidden("sidebar")) stops.push("sidebar");
    if (!panes.hidden("list")) stops.push("list");
    if (detail !== undefined || unstored !== undefined) stops.push("detail");
    return stops;
  }

  /** The pane holding the focus, or nothing while the focus is elsewhere, such as on the page. */
  function focusedPane(): PaneStop | undefined {
    const active = document.activeElement;
    if (inDetailPane(active)) return "detail";
    if (active instanceof Node && list?.contains(active) === true) return "list";
    if (active instanceof Node && sidebarPane()?.contains(active) === true) return "sidebar";
    return undefined;
  }

  /** The index in `stops` where F6 starts when no pane holds the focus: the Issue list, or the Detail pane
   * when the list is hidden, and the Sidebar once those are hidden too. */
  function paneStart(stops: PaneStop[]): number {
    const listAt = stops.indexOf("list");
    if (listAt !== -1) return listAt;
    const detailAt = stops.indexOf("detail");
    return detailAt === -1 ? 0 : detailAt;
  }

  /** F6 moves the focus to the next pane on show, and Shift+F6 to the previous one, round from either end.
   * From no pane, F6 starts where `paneStart` says, and Shift+F6 starts one pane before it. The focus lands
   * on the Sidebar's entry for the view on show, the list's row under the cursor, or the Detail pane itself,
   * as a click in it does. */
  function movePaneFocus(step: 1 | -1) {
    const stops = paneStops();
    if (stops.length === 0) return;
    const current = focusedPane();
    const at = current === undefined ? -1 : stops.indexOf(current);
    const to =
      at === -1
        ? step === 1
          ? paneStart(stops)
          : (paneStart(stops) - 1 + stops.length) % stops.length
        : (at + step + stops.length) % stops.length;
    // As far as TypeScript knows, the pane at `to` may be past the end, and a check for that would leave a
    // branch no test reaches, which the coverage gate fails. So this looks for the pane at `to` among them.
    stops.forEach((pane, index) => {
      if (index !== to) return;
      if (pane === "sidebar") {
        sidebarPane()?.querySelector<HTMLElement>('[aria-current="true"]')?.focus();
      } else if (pane === "list") {
        focusList();
      } else {
        focusDetail();
      }
    });
  }

  /** Gives the list the focus, on the row under the cursor, which scrolls into view, or on the list itself
   * when it has no row. */
  function focusList() {
    void tick().then(() => {
      const row = cursorRow();
      if (row) row.line.focus();
      else list?.focus({ preventScroll: true });
    });
  }

  /** Whether `target`, such as the focused element, is in the Detail pane. */
  function inDetailPane(target: EventTarget | null): boolean {
    return target instanceof Node && detailPane()?.contains(target) === true;
  }

  /** Whether the focus is in the Detail pane, the rail inside it too: a tab switch taken there then moves
   * the focus to the new tab's content, and one taken in the Issue list leaves it there (#1075). */
  const focusInDetail = () => inDetailPane(document.activeElement);

  /** Whether `focused` is a row of the list, the list itself, which holds the focus whenever nothing else in
   * the list does, or the page's body, which holds it once nothing else does. The focus then follows the
   * cursor. */
  function followsCursor(focused: Element | null): boolean {
    const onRow =
      focused instanceof HTMLElement && focused.matches("[data-item]") && list?.contains(focused) === true;
    return onRow || focused === list || focused === document.body;
  }

  /** Scrolls the Detail pane by a line, or the diff on a PR's Files tab, or the file view over it, or the
   * Conversation beside the rail, each of which scrolls by itself. */
  function scrollDetail(step: 1 | -1) {
    const pane = detailPane();
    const scroller = scrollerIn(pane) ?? pane;
    scroller?.scrollBy({ top: step * SCROLL_STEP });
  }

  /** Pages the region PgDn and PgUp move by a screen, less a row, so a line stays in view to read on from. */
  function pageDetail(step: 1 | -1) {
    const region = pagedRegion();
    region?.scrollBy({ top: step * Math.max(0, region.clientHeight - ROW) });
  }

  /** Goes to the start or the end of the region PgDn and PgUp move, as Home and End do. */
  function scrollDetailTo(where: "start" | "end") {
    const region = pagedRegion();
    region?.scrollBy({
      top:
        where === "start" ? -region.scrollTop : region.scrollHeight - region.clientHeight - region.scrollTop,
    });
  }

  /** The region PgDn, PgUp, Home and End move: the one that holds the focus when it scrolls, as the
   * Definition peek's code or a long enough list of its hits does, and else the one the tab's keys scroll
   * (#1075). A focused region with nothing to scroll, such as a short hits list, leaves the keys their
   * tab's content. */
  function pagedRegion(): HTMLElement | null | undefined {
    const focused = document.activeElement;
    if (
      focused instanceof HTMLElement &&
      focused.hasAttribute("data-scrolls") &&
      focused.scrollHeight > focused.clientHeight
    ) {
      return focused;
    }
    const pane = detailPane();
    return scrollerIn(pane) ?? pane;
  }

  /**
   * The list's keys and the PR view's. A dialog on top keeps them, and a text box or a focused control
   * keeps its own. The window's guard has already stopped the browser for Ctrl+B, Ctrl+Shift+G, Ctrl+Alt+U
   * and Ctrl+F, which work in a text box too unless `[keys]` gives them a key that types there, and for
   * Ctrl+Alt+B outside one, as AltGr sends it to type.
   * ↑ and ↓ go where the focus line shows (#602): they scroll the Detail pane while it holds the focus or
   * the list is hidden, and move the list's cursor otherwise. PgDn, PgUp, Home and End scroll the pane's
   * content the same way, and the list keeps its own keys wherever it holds the focus (#1075). With the
   * list hidden, Enter has no row to open.
   */
  function onkeydown(e: KeyboardEvent) {
    if (!keysActive) return;
    if (
      (e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey)) &&
      !e.altKey &&
      !e.ctrlKey &&
      !e.metaKey
    ) {
      const at = keyTarget(e.target, paneOf);
      const row = !at.textBox && inList(at) && cursorRow();
      if (row) {
        e.preventDefault();
        if (!e.repeat) {
          const { left, bottom } = row.box.getBoundingClientRect();
          showRowMenu(row.stop, left, bottom);
        }
        return;
      }
    }
    const key = keyName(e, currentOs());
    runKey(key, actionOn(key), e);
  }

  /** Runs what press `e` asks: the press `key`, null for a chord's, and its `action`. */
  function runKey(key: string | null, action: Action | undefined, e: KeyboardEvent) {
    const files = shownFiles();
    const tab = filesTab();
    // A key that types does so in a text box, whatever its action: `[keys]` may give Hide or Show the Sidebar
    // a plain key.
    if (key !== null && keptByTextBox(key, e.target)) return;
    const at = keyTarget(e.target, paneOf);
    // An action's key comes before the keys below only because none of them can be one: the core refuses a
    // line of `[keys]` that puts an action on Enter, Esc, ↑ or ↓ without Ctrl or Alt. Were it to allow
    // `go_back = "escape"`, Escape would stop closing the peek, the search and the file view. A key that runs
    // an action does nothing else: the bare ← and → that fold the list don't scroll it sideways too, and the
    // guard or the chord's wait has already stopped the browser for the rest.
    const run = action && runnable(action, at);
    if (run) {
      e.preventDefault();
      run(e.repeat);
    } else if (at.textBox) {
      return;
    } else if (key === "enter" && e.repeat) {
      // Each opening asks GitHub, and a held key isn't more than one.
      e.preventDefault();
    } else if ((key === "arrowdown" || key === "arrowup") && forDetail(at)) {
      e.preventDefault();
      scrollDetail(key === "arrowdown" ? 1 : -1);
    } else if (key === "pagedown" && forDetail(at)) {
      e.preventDefault();
      pageDetail(1);
    } else if (key === "pageup" && forDetail(at)) {
      e.preventDefault();
      pageDetail(-1);
    } else if ((key === "home" || key === "end") && forDetail(at)) {
      e.preventDefault();
      scrollDetailTo(key === "home" ? "start" : "end");
    } else if ((key === "arrowdown" || key === "arrowup") && workbench.shown.kind !== "action_history") {
      e.preventDefault();
      moveCursor(key === "arrowdown" ? 1 : -1);
    } else if (
      key === "enter" &&
      (e.target === document.body || e.target === list) &&
      workbench.underCursor &&
      !panes.hidden("list")
    ) {
      e.preventDefault();
      open(workbench.underCursor);
    } else if (key === "escape" && (tab?.peek || tab?.going)) {
      // Escape closes the Definition peek first, or stops Go to definition, then the search, as in VS Code.
      // The search box keeps its own Escape, which closes the search. The peek can be in the file view, which
      // the next Escape closes (#457).
      e.preventDefault();
      tab.closePeek();
    } else if (key === "escape" && files?.searching) {
      e.preventDefault();
      files.closeSearch();
    } else if (key === "escape" && tab?.fileView) {
      // The file view goes back to the diff under it, and the next Escape goes on to the Issue (#456).
      e.preventDefault();
      tab.closeFileView();
    } else if (key === "escape" && detail instanceof PrViewState && detail.returnIssue !== undefined) {
      // A PR opened from a row of its own has nothing under it, so it stays on show.
      e.preventDefault();
      back(detail.returnIssue);
    } else if (key === "escape" && at.pane === "detail" && !panes.hidden("list")) {
      // Nothing on top: the focus goes back to the list, on the row of the item on show.
      e.preventDefault();
      cursorToDetail();
      focusList();
    }
  }

  // Joins a PR's facts. Svelte drops the spaces at the ends of an element's text, so it comes from here.
  const DOT = " · ";
</script>

<!-- An Issue's or a PR's number in the code font and its title, which name the button that opens it. One
     expression for each: Svelte compiles `{a} {b}` with `?? ""` branches that no test can reach. -->
{#snippet label(item: { number: number; title: string })}<code>{`#${String(item.number)}`}</code
  >{` ${item.title}`}{/snippet}

<!-- The icon and title open the same item. The button's `::after` extends its hit area over the row. -->
{#snippet line(
  stop: Stop,
  item: { number: number; title: string },
  attention: boolean,
  icon: Octicon | undefined,
)}
  {@const rowId = lineName(stop)}
  <button
    class="link title"
    data-item={rowId}
    aria-labelledby={`title-${rowId}`}
    aria-describedby={icon ? `state-${rowId}` : undefined}
    aria-current={sameStop(workbench.cursor, stop) ? "true" : undefined}
    aria-haspopup="menu"
    onclick={() => {
      open(stop);
    }}
  >
    {#if icon}
      <span class="state-icon" id={`state-${rowId}`}><StateIcon {icon} /></span>
    {/if}
    <span class="title-text" id={`title-${rowId}`}>
      {#if attention}
        <strong>{@render label(item)}</strong>
      {:else}
        {@render label(item)}
      {/if}
    </span>
  </button>
{/snippet}

<!-- A PR's or a Backport's row in an unfolded tree: its headline, and its facts under it. -->
{#snippet pullRequest(row: WorkbenchRow, issue: number | undefined)}
  {@const stop: Stop = { number: row.number, kind: "pull_request", issue }}
  <div
    class={["row", { greyed: greyed(row) }]}
    role="presentation"
    data-row={lineName(stop)}
    title={updatedTip(row)}
    oncontextmenu={(e) => rowContext(e, stop)}
  >
    <span class="headline">
      {@render line(stop, row, false, prIcon(row))}
    </span>
    <small class="facts">{@render facts(row)}</small>
  </div>
{/snippet}

<!-- A PR's facts, with a Stale review and merge conflicts in the danger colour, and the files changed since
     the Review in a Stale review's hover. -->
{#snippet facts(row: WorkbenchRow)}
  {#each detailWords(row) as { words, hover, role }, index (index)}{#if index > 0}{DOT}{/if}{#if hover}<span
        class="stale"
        title={hover}>{words}</span
      >{:else if role}<span class="conflicts" {role} aria-label={words}>{words}</span
      >{:else}{words}{/if}{/each}
{/snippet}

{#snippet backports(rows: BackportRow[], issue: number | undefined)}
  {#if rows.length > 0}
    <ul class="pull-requests">
      {#each rows as row (row.number)}
        <li>{@render pullRequest(row, issue)}</li>
      {/each}
    </ul>
  {/if}
{/snippet}

<!-- ★ on a Pinned issue's row, and ☆ on another Issue's while the pointer or the focus is on the row, which
     pin and unpin it (#488). It sits above the title's cover, so a click on it pins rather than opens. -->
{#snippet star(pin: Pin)}
  <button
    class={["pin", { pinned: pin.pinned }]}
    aria-label={`${pin.pinned ? "Unpin" : "Pin"} #${String(pin.number)}`}
    onclick={() => void togglePin(pin)}>{pin.pinned ? "★" : "☆"}</button
  >
{/snippet}

<!-- An item's three lines: the people, its headline with the size of its tree and its age, then why it Needs
     attention, or else a summary. -->
{#snippet listed(item: ListedItem)}
  {#if item.kind === "placeholder"}
    <!-- A result GitHub found that the cache lacks, which fills as the user scrolls to it (#465, #466). It
         takes its place in GitHub's order, and nothing acts on it yet. -->
    <li class="item placeholder" data-placeholder={String(item.number)}>
      <div class="row">
        <span class="people"></span>
        <span class="headline">
          <span class="fold"></span>
          <code>#{String(item.number)}</code>
          <span class="title">{item.item_kind === "pull_request" ? "PR" : "Issue"} not in the cache yet</span>
        </span>
      </div>
    </li>
  {:else}
    {@const unfolded = item.kind === "issue" && workbench.unfolded(item.number)}
    {@const inArchived = workbench.shown.kind === "archived"}
    {@const stop: Stop = {
    number: item.number,
    kind: item.kind === "issue" ? "issue" : "pull_request",
    issue: undefined,
  }}
    <li class={["item", { attention: item.attention !== null }]}>
      <div
        class={["row", { greyed: greyed(item) }]}
        role="presentation"
        data-row={lineName(stop)}
        oncontextmenu={(e) => rowContext(e, stop)}
      >
        <span class="people">
          {#if item.kind === "issue"}
            {#if item.people.length === 0}
              —
            {:else}
              {#each item.people as login, index (login)}{#if index > 0}{NAME_SEPARATOR}{/if}<PersonLink
                  {login}
                  onopen={openPerson}
                />{/each}
            {/if}
          {:else if item.author}
            <PersonLink login={item.author} onopen={openPerson} />
          {:else}
            deleted user
          {/if}
        </span>
        <span class="headline">
          {#if item.kind === "issue" && item.pull_requests.length > 0}
            <button
              class="fold"
              aria-label={`PRs of #${String(item.number)}`}
              aria-expanded={unfolded}
              onclick={() => {
                if (unfolded) workbench.fold(item.number);
                else workbench.unfold(item.number);
              }}>{unfolded ? "⌄" : "›"}</button
            >
          {:else}
            <!-- Keeps the icons and headlines of rows with nothing to fold in line with those that have. -->
            <span class="fold"></span>
          {/if}
          {@render line(
            stop,
            item,
            item.attention !== null,
            item.kind === "issue" ? issueIcon(item.state) : prIcon(item),
          )}
          {#if item.kind === "issue" && item.pull_requests.length > 0}
            <small class="count">{treeCount(item)}</small>
          {/if}
          <!-- Every row of the Archived view is Archived, so there it offers Unarchive instead (#491). -->
          {#if item.hidden === "archived" && !inArchived}
            <small class="archived">Archived</small>
          {:else if isMuted(item.hidden)}
            <small class="archived">Muted</small>
          {/if}
          <small class="age" title={ageTip(item)}>{ago(item.updated_at, clock.now)}</small>
          <!-- Only Issues take a pin (#488). -->
          {#if item.kind === "issue"}
            {@render star({ number: item.number, pinned: item.pinned })}
          {/if}
          {#if inArchived}
            <button
              class="link unarchive"
              onclick={() => {
                void unarchive(item.key);
              }}>Unarchive</button
            >
          {/if}
        </span>
        <small class="facts"
          >{#if item.attention}{preview(
              item.attention,
            )}{#if item.kind !== "issue" && hasMergeConflicts(item)}{DOT}<span
                class="conflicts"
                role="note"
                aria-label={MERGE_CONFLICTS}>{MERGE_CONFLICTS}</span
              >{/if}{:else if item.kind !== "issue"}{@render facts(item)}{:else}{summary(item)}{/if}</small
        >
      </div>
      {#if unfolded}
        <ul class="pull-requests">
          {#each item.pull_requests as entry (entry.number)}
            <li>
              {@render pullRequest(entry, item.number)}
              {#if entry.kind === "pr"}
                {@render backports(entry.backports, item.number)}
              {/if}
            </li>
          {/each}
        </ul>
      {:else if item.kind === "standalone_pr"}
        {@render backports(item.backports, undefined)}
      {/if}
    </li>
  {/if}
{/snippet}

{#snippet problems()}
  {#if workbench.error}
    <!-- One expression: Svelte compiles `{a} {b}` with `?? ""` branches that no test can reach. -->
    <p role="alert">{`Tsugiki can't read this Workbench: ${workbench.error}`}</p>
  {/if}
  {#if links.problem}
    <p role="alert">{links.problem}</p>
  {/if}
  {#if markProblem}
    <p role="alert">{`Tsugiki couldn't mark this item: ${markProblem}`}</p>
  {/if}
  {#if notice.draftProblem}
    {#if notice.draftProblem.body !== undefined}
      <div role="alert">
        {notice.draftProblem.message}
        <pre>{notice.draftProblem.body}</pre>
      </div>
    {:else}
      <p role="alert">{notice.draftProblem.message}</p>
    {/if}
  {/if}
  {#if undoProblem}
    <p role="alert">{undoProblem}</p>
  {/if}
  {#if workbench.switchProblem}
    <p role="alert">{`Tsugiki couldn't save the Filter's switch: ${workbench.switchProblem}`}</p>
  {/if}
  {#if workbench.showMutedProblem}
    <p role="alert">{`Tsugiki couldn't switch Show muted: ${workbench.showMutedProblem}`}</p>
  {/if}
  {#if workbench.olderError}
    <p role="alert">
      {workbench.shown.kind === "action_history"
        ? `Tsugiki can't read older Action history: ${workbench.olderError}`
        : `Tsugiki can't read the Inbox's older items: ${workbench.olderError}`}
    </p>
  {/if}
  {#if panes.problem}
    <p role="alert">{panes.problem}</p>
  {/if}
{/snippet}

<svelte:window
  {onkeydown}
  onmousedown={mouseButton}
  onmouseup={mouseButton}
  onfocus={() => (windowFocused = true)}
  onblur={() => (windowFocused = false)}
/>

<!-- The bar atop the Detail pane, over item `shown`. -->
{#snippet history(shown: number)}
  <HistoryBar
    back={visits.behind(RECENT).map(placeName)}
    forward={visits.ahead(RECENT).map(placeName)}
    current={headlineOf(shown)}
    ongo={goThrough}
  />
{/snippet}

<!-- The Sidebar shows the name. This heading names the Repository to a screen reader whatever panes show. -->
<h1 class="for-screen-readers">{name}</h1>
<!-- The list says what went wrong, and while it's hidden a row above the panes does. -->
{#if panes.hidden("list")}
  {@render problems()}
{/if}
<!-- With another app in front, no pane shows the focus: the next key goes to that app. -->
<div
  class={["home", { "window-focused": windowFocused }]}
  style:--sidebar-width={`${String(panes.sidebar ?? SIDEBAR_WIDTH)}px`}
  style:--list-width={panes.list === null ? undefined : `${String(panes.list)}px`}
  bind:this={home}
  onfocusin={focusMoved}
  onfocusout={focusDropped}
>
  {#if !panes.hidden("sidebar")}
    {#if panes.sidebarIcons}
      <SidebarIcons
        repository={name}
        onfull={() => {
          showSidebar(false);
        }}
        {onsettings}
        count={workbench.count}
        reviewRequests={workbench.reviewRequests}
        staleReviews={workbench.staleReviews}
        filters={workbench.filters}
        pinned={workbench.pinned}
        selected={workbench.selected}
        onselect={showViewInFull}
      />
    {:else}
      <Sidebar
        repository={name}
        {onpick}
        {onsettings}
        onicons={() => {
          showSidebar(true);
        }}
        count={workbench.count}
        reviewRequests={workbench.reviewRequests}
        staleReviews={workbench.staleReviews}
        filters={workbench.filters}
        pinned={workbench.pinned}
        selected={workbench.selected}
        onselect={showView}
      />
    {/if}
    <!-- One edge for both shapes, so a drag that folds the Sidebar to icons can go on to unfold it. -->
    <PaneEdge
      label="Sidebar width"
      sizes={{
        kind: "pane",
        value: panes.sidebar ?? SIDEBAR_WIDTH,
        nextLeast: panes.hidden("list") ? DETAIL_LEAST : LIST_LEAST + (detail ? DETAIL_LEAST : 0),
      }}
      least={SIDEBAR_LEAST}
      most={SIDEBAR_MOST}
      fold={{
        folded: panes.sidebarIcons,
        below: SIDEBAR_FOLD,
        strip: SIDEBAR_ICONS,
        onfold: (icons) => {
          panes.foldSidebar(icons);
        },
      }}
      onresize={(width) => (panes.sidebar = width)}
      ondone={() => void panes.save()}
      onreset={() => void panes.reset("sidebar")}
    />
  {/if}
  {#if !panes.hidden("list")}
    {@const isActionHistory = workbench.shown.kind === "action_history"}
    {@const searchProgress = workbench.selected.kind === "inbox" ? workbench.searchProgress : undefined}
    {@const noRows = isActionHistory
      ? workbench.actionHistory?.length === 0
      : workbench.items?.length === 0 && workbench.muted.length === 0}
    {@const emptySearch =
      !isActionHistory && noRows && workbench.selected.kind === "inbox" && workbench.search.trim() !== ""}
    <!-- The list keeps the width the user gave it beside the Detail pane, and fills the window without
         one. -->
    <section
      class={["list", { sized: panes.list !== null && detail !== undefined }]}
      style:margin-bottom={panelReserved ? `${String(panelClearance)}px` : undefined}
      aria-label="Issue list"
      data-pane="list"
      tabindex="-1"
      bind:this={list}
      onscroll={onListScroll}
    >
      <header class="view">
        <h2>{workbench.title}</h2>
        {#if workbench.selectedFilter}
          {@const filter = workbench.selectedFilter}
          <label class="switch" title="Its items go on the Workbench, and Tsugiki keeps them ready to open">
            <input
              type="checkbox"
              checked={workbench.onWorkbench(filter)}
              aria-busy={workbench.switching}
              onchange={(event) => void workbench.putOnWorkbench(filter.query, event.currentTarget.checked)}
            />On the Workbench</label
          >
        {/if}
        {#if workbench.selected.kind === "inbox"}
          {@const draft = workbench.searchDraft}
          <input
            class="search"
            type="search"
            aria-label="Search the Inbox"
            placeholder="Search, such as is:open label:bug"
            spellcheck="false"
            value={workbench.search}
            oninput={(event) => void workbench.setSearch(event.currentTarget.value)}
            onkeydown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault();
                void workbench.sendSearch();
              }
            }}
          />
          {#if draft}
            <button class="link" title="Save the search as a Filter" onclick={() => onsavefilter(draft)}
              >Save</button
            >
          {/if}
          <label class="switch" title="Lists the items of the authors you muted, greyed">
            <input
              type="checkbox"
              checked={workbench.showMuted === "on"}
              disabled={workbench.savingShowMuted}
              onchange={(event) => {
                const show = event.currentTarget.checked ? "on" : "off";
                // The box shows what the core holds, which the answer read after the save says.
                event.currentTarget.checked = workbench.showMuted === "on";
                void workbench.switchShowMuted(show);
              }}
            />Show muted</label
          >
        {/if}
        {#if !ownOrder()}
          <button
            class="link order"
            title="Change the order"
            onclick={() => void sortBy(panes.order === "attention" ? "last_update" : "attention")}
            >{ORDERS[panes.order]}</button
          >
        {/if}
      </header>
      {@render problems()}
      {#if searchProgress?.kind === "failed"}
        <p role="status">{searchProgress.message}</p>
      {:else if searchProgress?.kind === "asking" || (emptySearch && workbench.needsGitHub)}
        <p role="status">
          This search needs GitHub, so Tsugiki is asking it. Clearing the box brings the whole list back.
        </p>
      {:else if emptySearch}
        <p role="status">Nothing matches this search. Clearing the box brings the whole list back.</p>
      {/if}
      {#if noRows}
        {#if !emptySearch}
          <p>{EMPTY[workbench.selected.kind]}</p>
        {/if}
      {:else if isActionHistory && workbench.actionHistory}
        <ul class="lazy action-history" aria-label="Action history">
          {#each workbench.actionHistory as entry (entry.id)}
            <li class={["item", "history-item", { undone: entry.undone }]}>
              <div class="row">
                <span class="history-meta">
                  <span class="history-action">
                    <span>{actionWords(entry)}</span>
                    {#if entry.undone}
                      <small class="undone-badge">Undone</small>
                    {/if}
                  </span>
                  <small class="age" title={actionTimeTip(entry)}>{ago(entry.at, clock.now)}</small>
                </span>
                <span class="headline">
                  {#if entry.target === "item"}
                    <button
                      class="link title"
                      onclick={() => {
                        openHistoryItem(entry);
                      }}
                    >
                      <span class="title-text">
                        <code>{itemName(entry.key)}</code>{#if entry.title !== null}{` ${entry.title}`}{/if}
                      </span>
                    </button>
                  {:else}
                    <span class="history-author">
                      <PersonLink login={entry.author} onopen={openPerson} />
                    </span>
                  {/if}
                </span>
              </div>
            </li>
          {/each}
        </ul>
      {:else if workbench.items}
        <!-- The Inbox can hold every open item the cache does, so the browser draws only its rows on
             screen. -->
        <ul class={{ lazy: workbench.shown.kind === "inbox" }}>
          {#each workbench.items as item (item.number)}
            {@render listed(item)}
          {/each}
        </ul>
        <!-- A Filter's view folds the Muted items nobody asks the user about at its end (#824). -->
        {#if workbench.muted.length > 0}
          <button
            class="link muted-fold"
            aria-expanded={workbench.mutedShown}
            onclick={() => workbench.toggleMuted()}
            >{`${workbench.mutedShown ? "Hide" : "Show"} ${String(workbench.muted.length)} muted`}</button
          >
          {#if workbench.mutedShown}
            <ul aria-label="Muted items">
              {#each workbench.muted as item (item.number)}
                {@render listed(item)}
              {/each}
            </ul>
          {/if}
        {/if}
      {/if}
      {#if workbench.shown.kind === "inbox" && workbench.truncated}
        <!-- GitHub lists 1,000 results for one search, so a search past that says how many it reaches
             (#465). -->
        <p class="truncated" role="status">
          {`${workbench.truncated.shown.toLocaleString("en-US")} of ${workbench.truncated.total.toLocaleString("en-US")} shown. Narrow the search, or save it as a Filter.`}
        </p>
      {/if}
    </section>
    {#if rowMenu}
      {#key rowMenu}
        <PopupMenu
          x={rowMenu.x}
          y={rowMenu.y}
          label={`Actions for #${String(rowMenu.stop.number)}`}
          entries={rowEntries(rowMenu.stop)}
          onclose={closeRowMenu}
        />
      {/key}
    {/if}
    {#if detail || unstored}
      <PaneEdge
        label="Workbench width"
        sizes={{ kind: "pane", value: panes.list ?? undefined, nextLeast: DETAIL_LEAST }}
        least={LIST_LEAST}
        onresize={(width) => (panes.list = width)}
        ondone={() => void panes.save()}
        onreset={() => void panes.reset("list")}
      />
    {/if}
  {/if}
  {#if detail instanceof IssueViewState}
    {@const issue = detail}
    {#key issue}
      <IssueDetail
        repository={name}
        {repositoryState}
        {issue}
        now={clock.now}
        focusable={panes.hidden("list") || focusedView === issue}
        onmark={markByButton}
        onarchive={archiveByButton}
        onmute={muteByButton}
        onmuteauthor={muteAuthorByButton}
        onpin={(view) => void togglePin({ number: view.number, pinned: view.pinned })}
        onperson={openPerson}
        onopenpr={(number) => {
          open({ number, kind: "pull_request", issue: issue.number });
        }}
      >
        {#snippet header()}{@render history(issue.number)}{/snippet}
      </IssueDetail>
    {/key}
  {:else if detail}
    {@const pr = detail}
    {#key pr}
      <PrDetail
        repository={name}
        {repositoryState}
        {pr}
        {panes}
        now={clock.now}
        onback={back}
        onmark={markByButton}
        onarchive={archivePrByButton}
        onmute={mutePrByButton}
        onmuteauthor={muteAuthorPrByButton}
        onperson={openPerson}
        marks={!detailMuted()}
        focusable={panes.hidden("list") || focusedView === pr}
      >
        {#snippet header()}{@render history(pr.number)}{/snippet}
      </PrDetail>
    {/key}
  {:else if unstored}
    {#key unstored}
      <UnstoredDetail view={unstored} focusable={panes.hidden("list") || focusedView === unstored} />
    {/key}
  {:else if panes.hidden("list")}
    {@const key = actionLabel("toggle_issue_list", currentOs())}
    <section class="empty" aria-label="Detail pane" tabindex="-1" data-pane="detail">
      <p>
        Nothing open. <button class="link" onclick={() => void toggleListByKey()}
          >{#if key === null}Show the Issue list{:else}<kbd>{key}</kbd>{/if}</button
        >{key === null ? "" : " shows the Issue list."}
      </p>
    </section>
  {/if}
</div>

<!-- Says what the last action on an item did (#1072). It stays in the page while it says nothing, so a
     screen reader announces each change. -->
<ActionPanel
  {notice}
  {hud}
  {statusBarHeight}
  canUndo={panelUndoId !== undefined}
  onclearance={(room) => (panelClearance = room)}
  onundo={() => void undo(panelUndoId, panelUndoId)}
/>

<style>
  /* The panes take the window's height, and each scrolls by itself. The wheel stops at a pane's end, even
     when a short window lets the screen around the panes scroll too. */
  .home {
    display: flex;
    flex: 1;
    min-height: 0;
  }
  /* The Detail pane grows from nothing, so the list keeps its width and is the first to shrink. */
  .list {
    flex: 1;
    min-width: 280px;
    overflow-y: auto;
    overscroll-behavior: contain;
  }

  .list.sized {
    flex: 0 1 var(--list-width);
  }

  /* The Detail pane with nothing open, which shows only while the list is hidden. */
  .empty {
    flex: 1;
    min-width: 320px;
    overflow-y: auto;
    overscroll-behavior: contain;
  }

  /* The view's name, with the list's order at the far end, as the prototype has it. */
  .view {
    display: flex;
    align-items: baseline;
    gap: 8px;
    padding: 8px 10px;
    border-bottom: 1px solid var(--border);
  }

  .view h2 {
    flex: 1;
    margin: 4px 0;
    font-size: 13px;
  }

  /* A result a search found that the cache lacks, which takes its place until a fill reaches it as the user
     scrolls (#465, #466). */
  .item.placeholder {
    opacity: 0.6;
  }
  .item.placeholder .title {
    margin-left: 4px;
    font-size: 12px;
  }

  /* The line a search past GitHub's 1,000 results ends with (#465). */
  .truncated {
    margin: 0;
    padding: 8px 10px;
    border-top: 1px solid var(--border);
    opacity: 0.7;
    font-size: 12px;
  }

  /* The Inbox's search box, atop the list, which narrows it on the cache as the user types (#464). */
  .search {
    flex: 2;
    min-width: 120px;
    padding: 2px 6px;
    border: 1px solid var(--border);
    border-radius: 3px;
    background: var(--bg);
    color: var(--fg);
    font: inherit;
    font-size: 12px;
  }

  /* A switch of the view on show: a Filter's "On the Workbench", the Inbox's "Show muted". */
  .switch {
    display: flex;
    align-items: center;
    gap: 4px;
    white-space: nowrap;
  }

  .order {
    font-size: 12px;
    color: var(--fg-muted);
  }

  /* A row a Muted author wrote, which the Inbox shows (#825). */
  .greyed {
    opacity: 0.55;
  }

  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  /* An item reads like a message in a mail client: a line under each, and a bar on the left of one that
     Needs attention, as unread mail has. */
  .item {
    border-bottom: 1px solid var(--border);
    border-left: 3px solid transparent;
  }

  .item.attention {
    border-left-color: var(--accent);
  }

  /* An item off the screen isn't laid out or drawn, and holds the room it took when it last was: an item of
     three lines, until it has been. */
  .lazy > .item {
    content-visibility: auto;
    contain-intrinsic-size: auto 68px;
  }

  .row {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: 1px;
    padding: 7px 10px 7px 12px;
    font-size: 13px;
  }

  .row:hover {
    background: color-mix(in srgb, currentColor 8%, transparent);
  }

  /* The row under the cursor, on the inactive selection until the list holds the focus. */
  .row:has(.title[aria-current]) {
    background: var(--selection-inactive);
  }

  .people,
  .facts {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .attention > .row .people {
    font-weight: 600;
  }

  .headline {
    display: flex;
    align-items: baseline;
    gap: 6px;
  }

  /* The title takes what room the line has left, and an ellipsis cuts it. */
  .title {
    flex: 1;
    min-width: 0;
  }

  button.title {
    display: flex;
    align-items: baseline;
    gap: inherit;
  }

  .title-text,
  .placeholder .title {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .title::after {
    content: "";
    position: absolute;
    inset: 0;
  }

  /* Keep the state and Stale review tooltips above the title's cover. */
  .title > .state-icon,
  .stale {
    position: relative;
    z-index: 1;
  }

  .title > .state-icon {
    align-self: center;
  }

  .stale,
  .conflicts {
    color: var(--danger);
  }

  /* The row's tint shows the pointer, and an underline across every title it passes would be noise. */
  .title:hover:not(:focus-visible) {
    text-decoration: none;
  }

  .title code {
    font-size: 12px;
  }

  .attention > .row .title {
    color: var(--accent);
  }

  .count,
  .age,
  .archived,
  .facts {
    font-size: 12px;
    color: var(--fg-muted);
  }

  .attention > .row .age {
    color: var(--accent);
  }

  /* Unarchive on a row of the Archived view sits above the title's cover, so a click on it unarchives
     rather than opens. */
  .unarchive {
    position: relative;
    z-index: 1;
    flex: none;
    font-size: 12px;
  }

  .pin {
    all: unset;
    position: relative;
    z-index: 1;
    flex: none;
    width: 1em;
    text-align: center;
    color: var(--fg-muted);
    cursor: pointer;
  }

  .pin.pinned {
    color: var(--accent);
  }

  .row:not(:hover, :focus-within) .pin:not(.pinned) {
    opacity: 0;
  }

  .pin:focus-visible {
    outline: 1px solid var(--focus-border);
  }

  /* › and ⌄ before an Issue with PRs, which fold and unfold its tree as ← and → do. It sits above the
     title's cover, so a click on it folds rather than opens. */
  .fold {
    all: unset;
    position: relative;
    z-index: 1;
    flex: none;
    align-self: center;
    width: 1em;
    text-align: center;
    cursor: pointer;
  }

  button.fold:hover,
  button.fold:focus-visible {
    background: color-mix(in srgb, currentColor 12%, transparent);
  }

  /* A tree's rows sit under the item's headline, past its fold. */
  .pull-requests .row {
    padding-left: calc(12px + 1em + 6px);
  }

  .pull-requests .pull-requests .row {
    padding-left: calc(12px + 2 * (1em + 6px));
  }

  /* The focus shows as VS Code shows it (#602): a line along the top of the pane that holds it, and the
     row under the cursor in the active selection colour while that pane is the list. The line sticks to
     the top of the pane as it scrolls. Each pane keeps the line's room, so the line comes and goes without
     moving anything. */
  .home :global([data-pane])::before {
    content: "";
    position: sticky;
    top: 0;
    z-index: 2;
    display: block;
    flex: none;
    height: 2px;
  }

  /* The pane's focus shows as that line, as VS Code has it, so no ring goes round the whole pane. */
  .home :global([data-pane]:focus) {
    outline: none;
  }

  /* With the focus on no element, as at launch, the list takes the keys, so it shows the line too. */
  .home.window-focused :global([data-pane]:focus-within)::before,
  :global(html:not(:has(:focus))) .home.window-focused .list::before {
    background: var(--focus-border);
  }

  .window-focused .list:focus-within .row:has(.title[aria-current]),
  :global(html:not(:has(:focus))) .window-focused .row:has(.title[aria-current]) {
    background: var(--selection-active);
  }

  /* The empty view's words and the problems line up with the header. */
  .list > p {
    margin: 8px 10px;
  }

  /* The line the Muted items fold into, which lines up with the items' headlines. */
  .muted-fold {
    display: block;
    padding: 7px 10px 7px 15px;
    font-size: 12px;
    color: var(--fg-muted);
  }

  /* Action history entries: action and timestamp above the target Item or author (#1172). */
  .history-meta {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
    font-size: 12px;
    color: var(--fg-muted);
  }

  .history-action {
    display: flex;
    align-items: baseline;
    gap: 6px;
    font-weight: 600;
    color: var(--fg);
  }

  .history-item.undone .history-action {
    color: var(--fg-muted);
  }

  .undone-badge {
    font-size: 11px;
    font-weight: 400;
    color: var(--fg-muted);
  }

  .history-author {
    font-size: 13px;
  }

  /* Windows' contrast themes draw every border in their own colour, the clear ones too, and drop the
     tints. Only an item that Needs attention keeps its bar, and the cursor's row gets an outline. */
  @media (forced-colors: active) {
    .item {
      border-left-color: Canvas;
    }

    .item.attention {
      border-left-color: Highlight;
    }

    .row:has(.title[aria-current]) {
      outline: 2px solid Highlight;
      outline-offset: -2px;
    }
  }
</style>
