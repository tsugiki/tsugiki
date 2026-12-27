<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import { composerView } from "$lib/state/composer-view";
  import { useUnsentDraft } from "$lib/state/draft-lifecycle.svelte";
  import type { SavedUnsent } from "$lib/state/item-write";
  import { updatePostedComment } from "$lib/state/item-write";
  import type { RepositoryState } from "$lib/state/repository-state.svelte";
  import { UnsentDraft } from "$lib/state/unsent-draft.svelte";
  import { normalizedDraft } from "$lib/state/pr-files.svelte";
  import CommentForm from "./CommentForm.svelte";

  // Editing one posted Conversation comment (#1327): its Unsent text is keyed by the comment's node ID,
  // and the comment's text when the edit began rides along, so a refresh that changed it on GitHub
  // refuses the save before transport. `reason` names that a changed comment, and keeps the text editable.
  let {
    repository,
    number,
    kind,
    comment,
    original,
    commentBody,
    repositoryState,
    unsent = null,
    onunsent,
    onclose,
  }: {
    repository: string;
    number: number;
    kind: "issue" | "pull_request";
    comment: string;
    /** The comment's text when the edit began. */
    original: string;
    /** The comment's text as last read, which says whether GitHub still holds `original`; undefined
     * while no shown entry holds the comment. */
    commentBody: string | undefined;
    repositoryState?: RepositoryState | undefined;
    unsent?: SavedUnsent | null | undefined;
    onunsent?: (comment: string, saved: SavedUnsent) => void;
    onclose: () => void;
  } = $props();

  const id = untrack(() => `posted_edit:${repository.toLowerCase()}#${String(number)}:${comment}`);
  const draft = new UnsentDraft(
    id,
    untrack(() => ({ repository, kind: "posted_edit" as const, comment })),
    untrack(() => unsent),
    (saved) => onunsent?.(comment, saved),
    untrack(() => original),
  );
  const view = $derived(composerView(draft, repositoryState, repository));
  // `commentBody` is undefined while no shown entry holds the comment, which reads as gone (#1327).
  const reason = $derived(
    commentBody === undefined
      ? "This comment is no longer in the Conversation. Your edit is kept; reopen the item to see it."
      : normalizedDraft(commentBody) !== normalizedDraft(original)
        ? "This comment has changed on GitHub since you opened it. Your edit is kept; reopen the item to see the change."
        : undefined,
  );
  onDestroy(useUnsentDraft(draft, () => unsent));

  function keydown(event: KeyboardEvent) {
    if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      void send();
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      cancel();
    }
  }

  async function send() {
    const data = await draft.send(!view.cannotSend && reason === undefined, (body, revision, onChecking) =>
      updatePostedComment(
        { repository, number, comment, original_body: original, body, revision },
        onChecking,
      ),
    );
    if (data !== null) onclose();
  }

  function cancel() {
    if (draft.status.kind === "sending" || draft.status.kind === "checking") return;
    void draft.flushSave();
    onclose();
  }
</script>

<CommentForm
  {draft}
  {repository}
  {kind}
  {number}
  {repositoryState}
  ariaLabel="Edit comment"
  label="Edit comment"
  focus
  {keydown}
  uncertainStatus
  actionLabel="Save"
  {reason}
  submitDisabled={reason !== undefined ? true : undefined}
  onsend={() => void send()}
  oncancel={cancel}
  oncleared={onclose}
  showDiscard={commentBody === undefined}
/>
