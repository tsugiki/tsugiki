// The reply composer under an expanded review thread, with its Unsent text keyed by the thread (#409).
import type { PrFiles_Serialize as PrFiles, SavedUnsent } from "$lib/data/bindings";
import { UnsentPlaces } from "./unsent-places.svelte";
import { hasText } from "./unsent-text";

/** A diff the tab shows, from its merge base to its head. */
type ReadyFiles = Extract<PrFiles, { state: "ready" }>;

/** The slice of the Files tab the reply composer reads: the diff on show. */
export interface ReplyComposerHost {
  /** The diff on show, or why it isn't there yet. */
  readonly view: PrFiles | null | undefined;
}

/** The open reply composer and its Unsent text. */
export class ReplyComposer {
  /** The review thread whose reply composer is open, if any (#409). */
  replyThread = $state<string>();
  /** Unsent text for review thread replies as the composers last saved it, before a read brings it (#409). */
  readonly #places = new UnsentPlaces();

  readonly #host: ReplyComposerHost;

  constructor(host: ReplyComposerHost) {
    this.#host = host;
  }

  /** The saved state of the reply in review thread `thread`, as the view last read or a composer last saved
   * it. */
  unsentReply(thread: string): SavedUnsent | undefined {
    return this.#replySavedAt(thread);
  }

  /** The saved state of the reply in review thread `thread`, with a newer read winning over what a composer
   * saved before it. */
  #replySavedAt(thread: string): SavedUnsent | undefined {
    const view = this.#host.view;
    const remote = view?.state === "ready" ? this.#remote(thread, view) : undefined;
    return this.#places.at(thread, remote);
  }

  /** The read's saved state of the reply in `thread`. */
  #remote(thread: string, view: ReadyFiles): SavedUnsent | undefined {
    return view.unsent_replies.find((entry) => entry.thread === thread)?.saved;
  }

  /** Retires notes a ready read from `before` to `next` left outranked by dropping their entries
   * (#1425). */
  retireDropped(before: ReadyFiles, next: ReadyFiles): void {
    this.#places.retireDropped(
      (thread) => this.#remote(thread, before),
      (thread) => this.#remote(thread, next),
    );
  }

  /** Whether any read or noted reply holds Unsent text. */
  anyText(view: ReadyFiles | undefined): boolean {
    const keys = this.#places.allKeys(view?.unsent_replies.map((entry) => entry.thread) ?? []);
    return this.#places.anyText(keys, (thread) => this.#replySavedAt(thread));
  }

  /** Whether the thread offers Reply: a writable Repository or saved Unsent text for its reply. */
  canOpenReply(thread: string, readOnly: boolean): boolean {
    return !readOnly || hasText(this.unsentReply(thread));
  }

  /** Opens the reply composer under review thread `thread`, unless it is already open there. */
  openReply(thread: string, readOnly = false) {
    if (!this.canOpenReply(thread, readOnly)) return;
    if (this.replyThread !== thread) {
      this.replyThread = thread;
    }
  }

  /** Closes the reply composer under the diff's threads, keeping its Unsent text. */
  closeReply() {
    this.replyThread = undefined;
  }

  /** Keeps the saved state a reply composer handed over before a read brings it back in the view.
   * A note older than the merged state this reader answers with is dropped (#1372). */
  noteReplyUnsent(thread: string, saved: SavedUnsent) {
    this.#places.note(thread, saved, this.unsentReply(thread));
  }
}
