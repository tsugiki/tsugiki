<!-- The review comment composer under a line of the diff (#404) or under a review thread (#409). It saves
     Unsent text keyed by its target, starts or joins the Pending review, and keeps the text when a write is
     refused or its outcome is unknown. -->
<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import type { PrState } from "$lib/state/workbench.svelte";
  import { composerView } from "$lib/state/composer-view";
  import { useUnsentDraft } from "$lib/state/draft-lifecycle.svelte";
  import {
    postReviewThread,
    replyToReviewThread,
    type SavedUnsent,
    type UnsentKey,
  } from "$lib/state/item-write";
  import { closedPrNote } from "$lib/state/pr-notes";
  import { newThreadKey, type NewThreadTarget, type PrFilesState } from "$lib/state/pr-files.svelte";
  import type { RepositoryState } from "$lib/state/repository-state.svelte";
  import { UnsentDraft } from "$lib/state/unsent-draft.svelte";
  import CommentForm from "./CommentForm.svelte";
  import { rangeLabel } from "./line-range";

  /** The new review thread target, or the thread a reply goes in (#409). */
  type Target = NewThreadTarget | { kind: "reply"; thread: string };

  let {
    diff,
    target,
    repositoryState,
    state: prState = "OPEN",
    onclose,
  }: {
    diff: PrFilesState;
    target: Target;
    repositoryState?: RepositoryState | undefined;
    state?: PrState;
    onclose: () => void;
  } = $props();

  const initial = untrack(() => target);
  const id = untrack(() =>
    initial.kind === "reply"
      ? `reply:${diff.repository.toLowerCase()}#${String(diff.number)}:${initial.thread}`
      : `thread:${diff.repository.toLowerCase()}#${String(diff.number)}:${newThreadKey(initial)}`,
  );
  const key = untrack<UnsentKey>(() =>
    initial.kind === "reply"
      ? {
          repository: diff.repository,
          kind: "reply",
          number: diff.number,
          thread: initial.thread,
        }
      : {
          repository: diff.repository,
          kind: "new_thread",
          number: diff.number,
          target: initial,
        },
  );
  const saved = () => (target.kind === "reply" ? diff.unsentReply(target.thread) : diff.unsentFor(target));
  const keep = (state: SavedUnsent) => {
    if (target.kind === "reply") diff.noteReplyUnsent(target.thread, state);
    else diff.noteLineUnsent(target, state);
  };
  const draft = new UnsentDraft(id, key, untrack(saved), keep);
  const view = $derived(composerView(draft, repositoryState, diff.repository));
  const actionLabel = $derived(
    draft.status.kind === "refused" ? "Try again" : diff.pendingReview ? "Add to review" : "Start a review",
  );
  const closedNote = $derived(closedPrNote(prState));
  const place = $derived(
    target.kind === "line" && target.start
      ? rangeLabel(target.start, { side: target.side, line: target.line })
      : undefined,
  );

  let alive = true;
  const stopDraft = useUnsentDraft(draft, saved);
  onDestroy(() => {
    alive = false;
    stopDraft();
  });

  async function send() {
    const data = await draft.send(!view.cannotSend, (body, revision, onChecking) =>
      target.kind === "reply"
        ? replyToReviewThread(
            { repository: diff.repository, number: diff.number, thread: target.thread, body, revision },
            onChecking,
          )
        : postReviewThread(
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
  ariaLabel={target.kind === "reply" ? "Reply to review comment" : "New review comment"}
  {place}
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
