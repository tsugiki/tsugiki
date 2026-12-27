// The Svelte and keyboard handling shared by comment composer components: follow saved Unsent text, settle an
// accepted send, flush on unmount (#404), and send or cancel from the keyboard.
import { untrack } from "svelte";
import type { SavedUnsent } from "./item-write";
import type { UnsentDraft } from "./unsent-draft.svelte";

/** Keeps `draft` following the saved state `unsent` gives and settles an accepted send. Returns the cleanup
 * for the component's `onDestroy`. */
export function useUnsentDraft(draft: UnsentDraft, unsent: () => SavedUnsent | null | undefined): () => void {
  $effect(() => {
    draft.follow(unsent());
  });

  $effect(() => {
    const entry = draft.accepted;
    if (entry === undefined) return;
    untrack(() => draft.settleAccepted(entry));
  });

  return () => draft.destroy();
}

/** The keydown handler the comment composers share: Ctrl or Cmd+Enter sends, Escape cancels. `commentNow`,
 * when the composer can send a comment now (#419), takes Shift+Ctrl or Cmd+Enter before the plain send. */
export function composerKeydown(handlers: {
  send: () => void;
  cancel: () => void;
  commentNow?: (() => void) | undefined;
}): (event: KeyboardEvent) => void {
  return (event) => {
    if (event.key === "Enter" && event.shiftKey && (event.ctrlKey || event.metaKey) && handlers.commentNow) {
      event.preventDefault();
      handlers.commentNow();
    } else if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      handlers.send();
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      handlers.cancel();
    }
  };
}
