<!-- The review comment composer under a line of the diff (#404), under a review thread (#409) or at a draft
     comment's place (#417). It saves Unsent text keyed by its target, starts or joins the Pending review,
     and keeps the text when a write is refused or its outcome is unknown. -->
<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import type { PrState } from "$lib/state/workbench.svelte";
  import { composerView } from "$lib/state/composer-view";
  import { useUnsentDraft } from "$lib/state/draft-lifecycle.svelte";
  import {
    postReviewThread,
    replyToReviewThread,
    updateReviewComment,
    type SavedUnsent,
    type SendMode,
    type UnsentKey,
  } from "$lib/state/item-write";
  import { closedPrNote } from "$lib/state/pr-notes";
  import { newThreadKey, type NewThreadTarget, type PrFilesState } from "$lib/state/pr-files.svelte";
  import type { RepositoryState } from "$lib/state/repository-state.svelte";
  import { UnsentDraft } from "$lib/state/unsent-draft.svelte";
  import CommentForm from "./CommentForm.svelte";
  import { rangeLabel } from "./line-range";

  /** The new review thread target, the thread a reply goes in (#409), or the draft comment an edit changes
   * (#417). */
  type Target =
    NewThreadTarget | { kind: "reply"; thread: string } | { kind: "edit"; draft: string; original: string };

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
  const original = untrack(() => (initial.kind === "edit" ? initial.original : ""));
  const id = untrack(() =>
    initial.kind === "reply"
      ? `reply:${diff.repository.toLowerCase()}#${String(diff.number)}:${initial.thread}`
      : initial.kind === "edit"
        ? `edit:${diff.repository.toLowerCase()}#${String(diff.number)}:${initial.draft}`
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
      : initial.kind === "edit"
        ? {
            repository: diff.repository,
            kind: "draft_edit",
            draft: initial.draft,
          }
        : {
            repository: diff.repository,
            kind: "new_thread",
            number: diff.number,
            target: initial,
          },
  );
  const saved = () =>
    target.kind === "reply"
      ? diff.unsentReply(target.thread)
      : target.kind === "edit"
        ? diff.unsentEdit(target.draft)
        : diff.unsentFor(target);
  const keep = (state: SavedUnsent) => {
    if (target.kind === "reply") diff.noteReplyUnsent(target.thread, state);
    else if (target.kind === "edit") diff.noteEditUnsent(target.draft, state);
    else diff.noteLineUnsent(target, state);
  };
  const draft = new UnsentDraft(id, key, untrack(saved), keep, original);
  const view = $derived(composerView(draft, repositoryState, diff.repository));
  const problem = $derived(target.kind === "edit" ? diff.editProblem(target.draft, original) : undefined);
  const actionLabel = $derived(
    draft.status.kind === "refused"
      ? "Try again"
      : target.kind === "edit"
        ? "Save"
        : diff.pendingReview
          ? "Add to review"
          : "Start a review",
  );
  // Comment now shows only when the cached read says there is no Pending review (#419): a whole-file
  // thread has no such path, and an edit edits a draft in one. Offline disables it as it disables the
  // first action, through the shared composer view.
  const commentNow = $derived(target.kind !== "edit" && target.kind !== "file" && diff.pendingKnownNone);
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

  async function send(mode: SendMode = { kind: "pending_review" }) {
    // Pending review is the core's default, so only Comment now names its mode.
    const chosen = mode.kind === "comment_now" ? { mode } : {};
    const data = await draft.send(!view.cannotSend && problem === undefined, (body, revision, onChecking) =>
      target.kind === "reply"
        ? replyToReviewThread(
            {
              repository: diff.repository,
              number: diff.number,
              thread: target.thread,
              body,
              revision,
              ...chosen,
            },
            onChecking,
          )
        : target.kind === "edit"
          ? updateReviewComment(
              {
                repository: diff.repository,
                number: diff.number,
                draft: target.draft,
                original_body: original,
                body,
                revision,
              },
              onChecking,
            )
          : postReviewThread(
              { repository: diff.repository, number: diff.number, target, body, revision, ...chosen },
              onChecking,
            ),
    );
    if (data !== null && alive) onclose();
  }

  function sendCommentNow() {
    if (!commentNow) return;
    void send({ kind: "comment_now" });
  }

  function cancel() {
    if (draft.status.kind === "sending" || draft.status.kind === "checking") return;
    void draft.flushSave();
    onclose();
  }

  function keydown(event: KeyboardEvent) {
    if (event.key === "Enter" && event.shiftKey && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      sendCommentNow();
    } else if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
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
  ariaLabel={target.kind === "reply"
    ? "Reply to review comment"
    : target.kind === "edit"
      ? "Edit draft comment"
      : "New review comment"}
  {place}
  focus
  {keydown}
  note={closedNote}
  uncertainStatus
  {actionLabel}
  reason={problem}
  submitDisabled={problem === undefined ? undefined : true}
  pendingHint={target.kind === "edit"
    ? undefined
    : diff.pendingReview
      ? "joins your Pending review"
      : undefined}
  onsend={() => void send()}
  secondActionLabel={commentNow ? "Comment now" : undefined}
  onsecond={sendCommentNow}
  oncancel={cancel}
  oncleared={onclose}
/>
