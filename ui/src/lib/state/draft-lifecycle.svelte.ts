// The Svelte lifecycle shared by comment composer components: follow saved Unsent text, settle an accepted
// send, and flush on unmount (#404).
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
