// The PR on show in the Detail pane, on its Conversation or its Files tab, and the rail's Search of its
// code.
import {
  commands,
  type Check_Serialize,
  type CheckOutcome,
  type HoldingIssue,
  type PrChecks_Serialize,
  type PrView_Serialize,
  type PullRequestContent_Serialize,
  type ReviewState as ReviewStateData,
  type Review_Serialize,
  type SavedUnsent,
  type ThreadLine_Serialize,
} from "$lib/data/bindings";
import { DetailState, retirePlace } from "./detail-view.svelte";
import { FileTreeState } from "./file-tree.svelte";
import type { HistoryMove } from "./file-view.svelte";
import { hud } from "./hud.svelte";
import type { PanesState } from "./panes.svelte";
import type { PeekLayout } from "./peek";
import { DiffViewChoice, PrFilesState, type FilesMode } from "./pr-files.svelte";
import { type Match, TextSearchState } from "./text-search.svelte";
import { hasText } from "./unsent-text";
import type { Stop } from "./workbench.svelte";

export type PrView = PrView_Serialize;
export type Check = Check_Serialize;
export type { CheckOutcome };
export type PrChecks = PrChecks_Serialize;
/** A PR's description, recent comments and Reviews. */
export type PullRequestContent = PullRequestContent_Serialize;
export type Review = Review_Serialize;
export type ReviewState = ReviewStateData;
export type ThreadLine = ThreadLine_Serialize;
/** The user's Pending review on the PR, with its drafts (#413). */
export type PendingReview = NonNullable<PrView["pending_review"]>;
/** A draft comment in the user's Pending review (#413). */
export type PendingDraft = PendingReview["drafts"][number];
/** The line or whole file a thread sits on. */
export type Subject = ThreadLine["subject"];
export type PrTab = "conversation" | "files";

export class PrViewState extends DetailState<PrView> {
  /** The Issue the user opened this PR from. Esc and its `gh-N` link go back to `returnIssue`, which may be
   * another Issue its view names. */
  readonly issue: number | undefined;
  /** Its Files tab, which reads the diff the first time it shows. Opening the PR has already handed a head
   * the mirror lacks to the mirror. */
  readonly files: PrFilesState;
  /** The rail's Search, whose query and toggles stay while the view lasts (#686). */
  readonly search: TextSearchState;
  /** The rail's tree of the changed files, whose folds and filter stay while the view lasts (#604). */
  readonly tree: FileTreeState;
  /** A PR opens on its Conversation. */
  #tab = $state<PrTab>("conversation");
  #filesLoaded = false;
  /** The Submit summary's saved state as the form last handed it over (#415). */
  #submitSaved = $state<SavedUnsent>();

  /** `panes` is the layout of the panes the Repository's page read, which holds the Definition peek's
   * height, `choice` the view of the diff, which the page keeps from PR to PR, `mode` whether the Files
   * tab opens on all the files or one at a time, as the settings say, and `historyMoved` hears of each file
   * view opened or closed and each successful Go to definition jump, for the Detail pane's history (#456,
   * #1236), and `peekLayout` what `[diff] peek` says as each Definition peek opens (#459). */
  constructor(
    repository: string,
    number: number,
    issue: number | undefined,
    panes: PanesState,
    choice: DiffViewChoice = new DiffViewChoice(),
    mode: FilesMode = "all",
    historyMoved?: (move: HistoryMove) => void,
    peekLayout?: () => PeekLayout,
  ) {
    super(repository, number, "pull_request", {
      open: (repository, number) => commands.openPullRequest(repository, number),
      read: (repository, number) => commands.pullRequest(repository, number),
    });
    this.issue = issue;
    this.files = new PrFilesState(
      repository,
      number,
      panes,
      this,
      hud,
      choice,
      mode,
      historyMoved,
      peekLayout,
    );
    this.search = new TextSearchState(repository, () => this.files.ask());
    this.tree = new FileTreeState(this.files);
  }

  /** Hands the Files tab the user's Review, which marks and collapses its files while it's a Stale review
   * (#387). */
  protected override heard(view: PrView | null) {
    this.files.followReview(view?.your_review);
    this.files.viewer = view?.viewer ?? null;
  }

  get tab(): PrTab {
    return this.#tab;
  }

  set tab(tab: PrTab) {
    this.#tab = tab;
    if (tab === "files") this.loadFiles();
    else this.files.cancelPendingPick();
  }

  /** Reads the Files tab's diff, unless it has been read: the rail's Search asks for it on either tab, as
   * each query names the ends of the diff on show (#686). */
  loadFiles() {
    if (this.#filesLoaded) return;
    this.#filesLoaded = true;
    void this.files.load();
  }

  override stop() {
    super.stop();
    this.files.stop();
    this.search.stop();
  }

  /** Opens `match`, which the rail's Search found, in the Files tab: at its line in the diff, or in the file
   * view of a file the PR doesn't change (#686). */
  async openMatch(match: Match) {
    this.tab = "files";
    await this.files.openMatch(match.path, match.line, match.ends);
  }

  /** Opens the file at `path`, which quick open found, in the Files tab, from its top (#558). */
  openFile(path: string) {
    this.tab = "files";
    this.files.openPath(path);
  }

  /** Goes to the file at `file` among the diff's files in the Files tab, from its top, as a click on it in
   * the rail's tree does (#604). */
  goToFile(file: number) {
    this.tab = "files";
    this.files.goToFile(file);
  }

  /** The line of the list the user opened this PR from. A PR that fixes two Issues has a line under each. */
  get line(): Stop {
    return { number: this.number, kind: "pull_request", issue: this.issue };
  }

  /** The Issue whose tree holds the PR, as its view names it: the one the user opened it from, or else the
   * first (#1077). Nothing before the view arrives, for a Standalone PR, or when the Issue it was opened from
   * no longer holds it. */
  get holdingIssue(): HoldingIssue | undefined {
    const issues = this.view?.issues ?? [];
    return issues.find((issue) => issue.number === this.issue) ?? issues[0];
  }

  /** The number of the Issue `holdingIssue` names, which Esc and the crumb go back to. Before the view
   * arrives, the one the user opened the PR from. */
  get returnIssue(): number | undefined {
    return this.view === null || this.view === undefined ? this.issue : this.holdingIssue?.number;
  }

  /** Opens review thread `id` in the Files tab, unfolded (#184). */
  openThread(id: string) {
    this.tab = "files";
    this.files.reveal(id);
  }

  /** Opens the Files tab at the first file changed since the user's Stale review, as the banner's Review
   * changes button does (#387). */
  reviewChanges() {
    this.tab = "files";
    this.files.showChanges();
  }

  /** The saved state of the Submit summary, as the view last read or the form last saved it (#415). */
  get submitUnsent(): SavedUnsent | undefined {
    const local = this.#submitSaved;
    const remote = this.view?.unsent_submit ?? undefined;
    if (local === undefined) return remote;
    if (remote === undefined || local.revision >= remote.revision) return local;
    return remote;
  }

  /** Keeps the saved state the Submit form handed over before a read brings it back in the view (#415).
   * The guard compares against the merged state this reader answers with — note and read alike — so
   * a note older than either never replaces the newer one (#1398). A read that drops the entry that
   * outranked the note retires the note with it, so it does not resurface (#1410). */
  noteSubmitUnsent(saved: SavedUnsent) {
    const held = this.submitUnsent;
    if (held !== undefined && saved.revision < held.revision) return;
    if (this.retiredPlace(saved.revision)) return;
    this.#submitSaved = saved;
    this.clearOwnRetired();
  }

  /** Retires the Submit summary note when a read drops the entry that outranked it (#1410), as the
   * Detail view retires posted-edit, title and body notes: the same rule, at the PR's own place. */
  protected override retiredRead(before: PrView | null, next: PrView | null | undefined) {
    const dropped = retirePlace(this.#submitSaved, before?.unsent_submit, next?.unsent_submit);
    if (dropped.retired) {
      this.#submitSaved = undefined;
      this.retireOwnPlace(dropped.outranked);
    }
  }

  /** Whether the PR holds Unsent text in a composer of either of its tabs or in the Submit form (#413,
   * #415, #417). */
  get hasUnsentText(): boolean {
    const view = this.view;
    return (
      hasText(view?.unsent) ||
      (view?.unsent_threads.some((entry) => hasText(entry.saved)) ?? false) ||
      (view?.unsent_replies.some((entry) => hasText(entry.saved)) ?? false) ||
      (view?.unsent_edits.some((entry) => hasText(entry.saved)) ?? false) ||
      this.hasPostedEditText ||
      this.hasSubmittedEditText ||
      this.hasItemEditText ||
      hasText(this.submitUnsent) ||
      this.files.hasUnsentText
    );
  }

  /** Moves to the other tab. With two tabs, the next one and the one before are the same. */
  switchTab() {
    this.tab = this.tab === "conversation" ? "files" : "conversation";
  }
}
