// The submitted comment edit composer at the comment's place, with its text when editing began
// (#1327). Its Unsent text lives on the PR view that owns this Files state (#1347); this owns
// which edit is open and whether saving it is still safe against the diff on show.
import type {
  DiffThread_Serialize as DiffThread,
  PrFiles_Serialize as PrFiles,
  SavedUnsent,
} from "$lib/data/bindings";
import { hasText, normalizedDraft } from "./unsent-text";

/** A diff the tab shows, from its merge base to its head. */
type ReadyFiles = Extract<PrFiles, { state: "ready" }>;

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

/** The slice of the Files tab the submitted edit composer reads and moves: the diff on show, the
 * signed-in user, and the tab's own moves. */
export interface SubmittedEditComposerHost {
  /** The diff on show, or why it isn't there yet. */
  readonly view: PrFiles | null | undefined;
  /** The review threads, in the order the tab shows them. */
  readonly threads: DiffThread[];
  /** The signed-in user, whose own submitted comments carry Edit (#1327). */
  readonly viewer: string | null;
  /** Whether thread `thread`, by its place among the threads, shows only its first line. */
  folded(thread: number): boolean;
  /** Whether file `file` shows only its header, before the submitted edit's guard. */
  collapsedRaw(file: number): boolean;
  /** The page on show while the tab shows one file at a time. */
  readonly shown: { kind: string; file?: number } | undefined;
  /** Moves to thread `id`, open, showing its file. */
  reveal(id: string): void;
  /** The thread a reveal still waiting for the diff would move to, when it is the edit's. */
  revealingThread(): string | undefined;
  /** Forgets a reveal still waiting for the diff for `id`. */
  forgetReveal(id: string): void;
  /** Closes every other composer, keeping its Unsent text. */
  closeOthers(): void;
}

/** The placement `pageOf` names for a thread: its indent among the pages. */
type ThreadPage = { kind: "file"; file: number } | { kind: "gone" } | { kind: "news" };

/** The open submitted edit composer, delegating its Unsent text to the owner. */
export class SubmittedEditComposer {
  /** The submitted comment whose edit composer is open, with its text when editing began (#1327). */
  editSubmitted = $state<EditSubmitted>();

  readonly #host: SubmittedEditComposerHost;
  readonly #owner: SubmittedEditOwner;

  constructor(host: SubmittedEditComposerHost, owner: SubmittedEditOwner) {
    this.#host = host;
    this.#owner = owner;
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
      this.#host.viewer !== null &&
      comment.author !== null &&
      comment.author.toLowerCase() === this.#host.viewer.toLowerCase()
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
    this.forgetEditReveal();
    this.#host.closeOthers();
    this.editSubmitted = { comment, original, ...(where === undefined ? {} : { where }) };
    // The composer renders inside its thread, so the thread must be on show. Reveal it only when
    // it is not already there — a folded thread, a collapsed file or another page — as a move from
    // the Conversation does; an edit opened where it shows leaves the reading place alone (#1348).
    // Before the diff comes, the reveal waits and moves once it does, unless the edit closes first.
    const holding = this.holdingThread();
    if (holding !== undefined && !this.editThreadShown(holding)) this.#host.reveal(holding);
  }

  /** Closes the submitted edit composer, keeping its Unsent text. */
  closeSubmittedEdit() {
    this.forgetEditReveal();
    this.editSubmitted = undefined;
  }

  /** Drops a reveal still waiting for the diff when it was for the edit now closing or giving way
   * to another composer, so the tab does not jump after the edit is gone (#1348). */
  forgetEditReveal() {
    const holding = this.holdingThread();
    if (holding !== undefined && this.#host.revealingThread() === holding) {
      this.#host.forgetReveal(holding);
    }
  }

  /** The thread holding the open submitted edit, when one is known: the thread it opened in, or
   * the one holding its comment among the loaded threads. */
  holdingThread(): string | undefined {
    return (
      this.editSubmitted?.where?.thread ??
      this.#host.threads.find((thread) => this.submittedEditThread(thread))?.id
    );
  }

  /** Whether thread `id` is on show to render in: its file open and, one file at a time, its page
   * the one shown. The file test reads past the edit's collapse guard (#1348): a file the guard
   * merely holds open is not durably open, so opening the edit still reveals it to record the
   * open. Before the diff comes, or for a thread the tab doesn't show, it is not on show. */
  editThreadShown(id: string): boolean {
    const view = this.#host.view;
    if (view?.state !== "ready" || view.threads.kind === "held_back") return false;
    const thread = this.#host.threads.find((shown) => shown.id === id);
    if (thread === undefined) return false;
    const page = pageOfThread(thread, view.files);
    if (page.kind === "file" && this.#host.collapsedRaw(page.file)) return false;
    const shown = this.#host.shown;
    return shown === undefined || sameThreadPage(shown, page);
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
    const shown = this.#host.threads.some(
      (thread, at) =>
        !this.#host.folded(at) && this.submittedEditThread(thread) && this.editThreadShown(thread.id),
    );
    return shown ? undefined : edit;
  }

  /** Saving submitted `comment`'s edit from `original` is unsafe once GitHub's comment is gone, is no
   * longer submitted, or holds another body; undefined while it is still submitted with that text
   * (#1327). Before the Files view loads, the PR view's Conversation content says the same, so an edit
   * opened there checks against it too. */
  submittedEditProblem(comment: string, original: string): string | undefined {
    const fromPr = this.#owner.submittedEditProblem(comment, original);
    if (fromPr !== undefined) return fromPr;
    const view = this.#host.view;
    if (view?.state !== "ready" || view.threads.kind === "held_back") return undefined;
    const held = this.#host.threads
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
    return this.#owner.submittedEditUnsent(comment);
  }

  /** Hands the saved state a submitted-edit composer handed over to the PR view that owns it
   * (#1327, #1347). The owner guards it against the merged state it answers with. */
  noteSubmittedUnsent(comment: string, saved: SavedUnsent) {
    this.#owner.noteSubmittedEditUnsent(comment, saved);
  }

  /** Whether any comment the owner holds has Unsent text. The owner's enumeration alone: each ready
   * read feeds its submitted edits to the owner as it lands, so the owner already names every
   * comment this tab's read named (#1347). */
  anyText(): boolean {
    return this.#owner.submittedEditComments().some((comment) => hasText(this.unsentSubmitted(comment)));
  }
}

/** The page `thread` shows on one file at a time: its file's, or the last for one on no file in the diff. */
function pageOfThread(thread: DiffThread, files: readonly { row: number }[]): ThreadPage {
  const at = thread.at;
  if (at.kind === "gone") return { kind: "gone" };
  const file = at.kind === "row" ? files.findLastIndex((one) => one.row < at.row) : at.file;
  return { kind: "file", file };
}

/** Whether a page on show is the page `page`. */
function sameThreadPage(shown: { kind: string; file?: number }, page: ThreadPage): boolean {
  if (shown.kind !== page.kind) return false;
  return page.kind !== "file" || shown.file === page.file;
}

/** The ready view type, for a host that names the read `anyText` judges. */
export type { ReadyFiles as SubmittedReadyFiles };
