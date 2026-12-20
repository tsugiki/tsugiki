<!-- The new review thread composer under a line of the diff (#404). It saves Unsent text for the PR and line
     target, starts or joins the Pending review, and keeps the text when a write is refused or its outcome is
     unknown. -->
<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import type { PrState } from "$lib/state/workbench.svelte";
  import { composerView } from "$lib/state/composer-view";
  import { useUnsentDraft } from "$lib/state/draft-lifecycle.svelte";
  import { postReviewThread } from "$lib/state/item-write";
  import { newThreadKey, type NewThreadTarget, type PrFilesState } from "$lib/state/pr-files.svelte";
  import type { RepositoryState } from "$lib/state/repository-state.svelte";
  import { UnsentDraft } from "$lib/state/unsent-draft.svelte";
  import CommentForm from "./CommentForm.svelte";

  let {
    diff,
    target,
    repositoryState,
    state: prState = "OPEN",
    onclose,
  }: {
    diff: PrFilesState;
    target: NewThreadTarget;
    repositoryState?: RepositoryState | undefined;
    state?: PrState;
    onclose: () => void;
  } = $props();

  const id = untrack(
    () => `thread:${diff.repository.toLowerCase()}#${String(diff.number)}:${newThreadKey(target)}`,
  );
  const key = untrack(() => ({
    repository: diff.repository,
    kind: "new_thread" as const,
    number: diff.number,
    target,
  }));
  const draft = new UnsentDraft(
    id,
    key,
    untrack(() => diff.unsentFor(target)),
    (saved) => diff.noteLineUnsent(target, saved),
  );
  const view = $derived(composerView(draft, repositoryState, diff.repository));
  const actionLabel = $derived(
    draft.status.kind === "refused" ? "Try again" : diff.pendingReview ? "Add to review" : "Start a review",
  );
  const closedNote = $derived(
    prState === "MERGED"
      ? "This PR is merged. GitHub still takes comments, though the author may no longer look."
      : prState === "CLOSED"
        ? "This PR is closed. GitHub still takes comments, though the author may no longer look."
        : undefined,
  );

  let alive = true;
  const stopDraft = useUnsentDraft(draft, () => diff.unsentFor(target));
  onDestroy(() => {
    alive = false;
    stopDraft();
  });

  async function send() {
    const data = await draft.send(!view.cannotSend, (body, revision, onChecking) =>
      postReviewThread(
        { repository: diff.repository, number: diff.number, target, body, revision },
        onChecking,
      ),
    );
    if (data !== null && alive) onclose();
  }

  function cancel() {
    if (draft.status.kind === "sending" || draft.status.kind === "checking") return;
    void draft.flushSave();
    onclose();
  }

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
</script>

<CommentForm
  {draft}
  repository={diff.repository}
  kind="pull_request"
  number={diff.number}
  {repositoryState}
  formClass="composer"
  ariaLabel="New review comment"
  focus
  {keydown}
  note={closedNote}
  uncertainStatus
  {actionLabel}
  pendingHint={diff.pendingReview ? "joins your Pending review" : undefined}
  onsend={() => void send()}
  oncancel={cancel}
  oncleared={onclose}
/>
