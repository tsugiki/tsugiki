// The draft edit composer at a draft card's place, filled with the draft's raw Markdown (#417).
import type {
  DiffThread_Serialize as DiffThread,
  PrFiles_Serialize as PrFiles,
  SavedUnsent,
} from "$lib/data/bindings";
import { UnsentPlaces } from "./unsent-places.svelte";
import { hasText, normalizedDraft } from "./unsent-text";

/** A diff the tab shows, from its merge base to its head. */
type ReadyFiles = Extract<PrFiles, { state: "ready" }>;

/** The slice of the Files tab the draft edit composer reads: the diff on show and whether a thread
 * folds. */
export interface DraftEditComposerHost {
  /** The diff on show, or why it isn't there yet. */
  readonly view: PrFiles | null | undefined;
  /** The review threads, in the order the tab shows them. */
  readonly threads: DiffThread[];
  /** Whether thread `thread`, by its place among the threads, shows only its first line. */
  folded(thread: number): boolean;
}

/** The open draft edit composer and its Unsent text. */
export class DraftEditComposer {
  /** The draft comment whose edit composer is open, with its text when editing began (#417). */
  editDraft = $state<{
    draft: string;
    original: string;
    where?: { thread: string; at: number };
  }>();
  /** Unsent text for draft edits as the composers last saved it, before a read brings it (#417). */
  readonly #places = new UnsentPlaces();

  readonly #host: DraftEditComposerHost;

  constructor(host: DraftEditComposerHost) {
    this.#host = host;
  }

  /** The saved state of the edit of draft `draft`, as the view last read or a composer last saved it. */
  unsentEdit(draft: string): SavedUnsent | undefined {
    return this.#editSavedAt(draft);
  }

  /** The saved state of the edit of draft `draft`, with a newer read winning over what a composer saved
   * before it. */
  #editSavedAt(draft: string): SavedUnsent | undefined {
    const view = this.#host.view;
    const remote = view?.state === "ready" ? this.#remote(draft, view) : undefined;
    return this.#places.at(draft, remote);
  }

  /** The read's saved state of the edit of `draft`. */
  #remote(draft: string, view: ReadyFiles): SavedUnsent | undefined {
    return view.unsent_edits.find((entry) => entry.draft === draft)?.saved;
  }

  /** Retires notes a ready read from `before` to `next` left outranked by dropping their entries
   * (#1425). */
  retireDropped(before: ReadyFiles, next: ReadyFiles): void {
    this.#places.retireDropped(
      (draft) => this.#remote(draft, before),
      (draft) => this.#remote(draft, next),
    );
  }

  /** Whether any read or noted draft edit holds Unsent text. */
  anyText(view: ReadyFiles | undefined): boolean {
    const keys = this.#places.allKeys(view?.unsent_edits.map((entry) => entry.draft) ?? []);
    return this.#places.anyText(keys, (draft) => this.#editSavedAt(draft));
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
    const shown = this.#host.threads.some(
      (thread, at) =>
        !this.#host.folded(at) &&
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
    const view = this.#host.view;
    if (view?.state !== "ready" || view.threads.kind === "held_back") return undefined;
    const comment = this.#host.threads
      .flatMap((thread) => thread.comments)
      .find((one) => one.draft === draft);
    if (comment === undefined || comment.submission !== "pending") {
      return "This draft is no longer in your Pending review. Your edit is kept; reopen the PR to see your drafts.";
    }
    if (normalizedDraft(comment.body) !== normalizedDraft(original)) {
      return "This draft has changed on GitHub since you opened it. Your edit is kept; reopen the PR to see the change.";
    }
    return undefined;
  }

  /** Keeps the saved state an edit composer handed over before a read brings it back in the view.
   * A note older than the merged state this reader answers with is dropped (#1372). */
  noteEditUnsent(draft: string, saved: SavedUnsent) {
    this.#places.note(draft, saved, this.unsentEdit(draft));
  }
}
