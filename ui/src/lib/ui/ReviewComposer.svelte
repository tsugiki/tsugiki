<!-- The review comment composer under a line of the diff (#404), under a review thread (#409) or at a draft
     comment's place (#417), or at a submitted comment's place (#1327). It saves Unsent text keyed by its
     target, starts or joins the Pending review, and keeps the text when a write is refused or its outcome
     is unknown. -->
<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import type { PrState } from "$lib/state/workbench.svelte";
  import { composerView } from "$lib/state/composer-view";
  import { composerKeydown, useUnsentDraft } from "$lib/state/draft-lifecycle.svelte";
  import {
    postReviewThread,
    replyToReviewThread,
    updateReviewComment,
    updateSubmittedComment,
    type SavedUnsent,
    type SendMode,
    type UnsentKey,
  } from "$lib/state/item-write";
  import { closedPrNote } from "$lib/state/pr-notes";
  import { newThreadKey, type NewThreadTarget, type PrFilesState } from "$lib/state/pr-files.svelte";
  import type { RepositoryState } from "$lib/state/repository-state.svelte";
  import { CHANGED_LINES, needsPlacement } from "$lib/state/unsent-text";
  import { UnsentDraft } from "$lib/state/unsent-draft.svelte";
  import CommentForm from "./CommentForm.svelte";
  import { rangeLabel, sign } from "./line-range";

  /** The new review thread target, the thread a reply goes in (#409), the draft comment an edit changes
   * (#417), or the submitted comment an edit changes (#1327). */
  type Target =
    | NewThreadTarget
    | { kind: "reply"; thread: string }
    | { kind: "edit"; draft: string; original: string }
    | { kind: "submitted_edit"; comment: string; original: string };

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
  // Only an edit target seeds its draft, with the comment's text as it began. A new thread or a reply
  // passes no seed, so its first edit takes revision 1 as every fresh composer does (#1346).
  const seed = untrack(() =>
    initial.kind === "edit" || initial.kind === "submitted_edit" ? initial.original : undefined,
  );
  const original = seed ?? "";
  const id = untrack(() =>
    initial.kind === "reply"
      ? `reply:${diff.repository.toLowerCase()}#${String(diff.number)}:${initial.thread}`
      : initial.kind === "edit"
        ? `edit:${diff.repository.toLowerCase()}#${String(diff.number)}:${initial.draft}`
        : initial.kind === "submitted_edit"
          ? `submitted_edit:${diff.repository.toLowerCase()}#${String(diff.number)}:${initial.comment}`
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
        : initial.kind === "submitted_edit"
          ? {
              repository: diff.repository,
              kind: "submitted_edit",
              comment: initial.comment,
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
        : target.kind === "submitted_edit"
          ? diff.unsentSubmitted(target.comment)
          : diff.unsentFor(target);
  const keep = (state: SavedUnsent) => {
    if (target.kind === "reply") diff.noteReplyUnsent(target.thread, state);
    else if (target.kind === "edit") diff.noteEditUnsent(target.draft, state);
    else if (target.kind === "submitted_edit") {
      diff.noteSubmittedUnsent(target.comment, state);
    } else {
      diff.noteLineUnsent(target, state);
      // This composer took an edit, so a line click places its stranded text (#1331).
      if (needsPlacement(state)) diff.noteStrandedEdit(target);
    }
  };
  const draft = new UnsentDraft(id, key, untrack(saved), keep, seed);
  const view = $derived(composerView(draft, repositoryState, diff.repository));
  const problem = $derived(
    target.kind === "edit"
      ? diff.editProblem(target.draft, original)
      : target.kind === "submitted_edit"
        ? diff.submittedEditProblem(target.comment, original)
        : undefined,
  );
  // Stranded text waits for a new place (#420): its lines changed in a newer push. It keeps its text and
  // its old anchor, names the former lines and commit struck through, and can't send until the user
  // places it again by clicking a line number. The mark rides the saved state the composer already reads,
  // so it survives reopening the tab and restarting.
  const current = $derived(target.kind === "line" || target.kind === "file" ? saved() : undefined);
  const stranded = $derived(needsPlacement(current));
  const actionLabel = $derived(
    draft.status.kind === "refused" && !stranded
      ? "Try again"
      : target.kind === "edit" || target.kind === "submitted_edit"
        ? "Save"
        : diff.pendingReview
          ? "Add to review"
          : "Start a review",
  );
  // Comment now shows only when the cached read says there is no Pending review (#419): a whole-file
  // thread has no such path, and an edit edits a draft in one. Offline disables it as it disables the
  // first action, through the shared composer view.
  const commentNow = $derived(
    target.kind !== "edit" &&
      target.kind !== "submitted_edit" &&
      target.kind !== "file" &&
      diff.pendingKnownNone,
  );
  const closedNote = $derived(closedPrNote(prState));
  const place = $derived(
    target.kind === "line" && target.start
      ? rangeLabel(target.start, { side: target.side, line: target.line })
      : undefined,
  );

  const struck = untrack(() =>
    initial.kind !== "line"
      ? ""
      : initial.start
        ? rangeLabel(initial.start, { side: initial.side, line: initial.line })
        : `${sign(initial.side)}${String(initial.line)}`,
  );
  const struckHead = untrack(() => (initial.kind === "line" ? initial.head.slice(0, 7) : ""));

  let alive = true;
  const stopDraft = useUnsentDraft(draft, saved);
  // The new-thread target this composer is for, when it is one (#420). Stranded text only ever sits
  // on one, so the flush below can register under it without re-narrowing the live target.
  const home = untrack(() => (initial.kind === "line" || initial.kind === "file" ? initial : undefined));
  // A click on a commentable line places this stranded text there (#420): register the flush that saves
  // the latest edit before the Store moves the text. Mounting claims this composer as the one a line
  // click places (#1331), so opening or reading it counts as using it, before any edit.
  $effect(() => {
    if (!stranded) return undefined;
    diff.noteStrandedEdit(home as NewThreadTarget);
    return diff.registerStrandedFlush(home as NewThreadTarget, () => draft.flushSave());
  });
  // A confirmed move can land on this composer's place while it stands open (#1384, #1401): settle
  // the draft onto the state the Store holds there, dropping any during-flight edit and its save.
  $effect(() => {
    if (home === undefined) return undefined;
    return diff.registerLandedSettle(home, (state) => draft.adoptLanded(state));
  });
  // A changed-lines refusal strands the text at once, without waiting for a read (#420): keep the text,
  // flag it locally, and give the inline composer up so the stranded one takes its place above the
  // file's threads. Other refusals keep the Try again they have today. It reads the live status through
  // the send itself rather than an effect, so it never chases the state stranding writes.
  function strandIfChanged(): void {
    if (target.kind === "reply" || target.kind === "edit" || target.kind === "submitted_edit") return;
    if (draft.status.kind !== "refused" || draft.status.message !== CHANGED_LINES) return;
    diff.strandLocally(target, {
      revision: draft.revision,
      state: { kind: "stranded", body: draft.body, not_sent: false },
    });
  }
  onDestroy(() => {
    alive = false;
    stopDraft();
  });

  async function send(mode: SendMode = { kind: "pending_review" }) {
    // Pending review is the core's default, so only Comment now names its mode.
    const chosen = mode.kind === "comment_now" ? { mode } : {};
    const data = await draft.send(
      !view.cannotSend && problem === undefined && !stranded,
      (body, revision, onChecking) =>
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
            : target.kind === "submitted_edit"
              ? updateSubmittedComment(
                  {
                    repository: diff.repository,
                    number: diff.number,
                    comment: target.comment,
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
    if (data === null && alive) strandIfChanged();
    if (data !== null && alive) onclose();
  }

  function sendCommentNow() {
    if (!commentNow) return;
    void send({ kind: "comment_now" });
  }

  function cancel() {
    if (draft.status.kind === "sending" || draft.status.kind === "checking") return;
    void draft.flushSave();
    // Cancelling a stranded composer hides it for this tab; its text stays saved (#420).
    if (stranded) diff.dismissStranded(target as NewThreadTarget);
    onclose();
  }

  const keydown = composerKeydown({ send: () => void send(), cancel, commentNow: sendCommentNow });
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
      : target.kind === "submitted_edit"
        ? "Edit comment"
        : "New review comment"}
  {place}
  focus
  {keydown}
  note={closedNote}
  uncertainStatus
  {actionLabel}
  reason={stranded
    ? "These lines changed in the newer push. Click a line number to place it again."
    : problem}
  submitDisabled={stranded || problem !== undefined ? true : undefined}
  showDiscard={problem !== undefined}
  pendingHint={target.kind === "edit" || target.kind === "submitted_edit"
    ? undefined
    : diff.pendingReview
      ? "joins your Pending review"
      : undefined}
  onsend={() => void send()}
  secondActionLabel={commentNow && !stranded ? "Comment now" : undefined}
  onsecond={sendCommentNow}
  oncancel={cancel}
  oncleared={onclose}
  onfocus={stranded ? () => diff.noteStrandedEdit(home as NewThreadTarget) : undefined}
>
  {#if stranded}
    <p class="former">
      <s>{struck}</s>
      <span>{"· " + struckHead}</span>
    </p>
    {@const refused = diff.placementProblem(home)}
    {#if refused !== undefined}
      <p class="why" role="alert">{refused}</p>
    {/if}
  {/if}
</CommentForm>

<style>
  .former {
    margin: 0;
    font-size: 12px;
    color: var(--fg-muted);
  }

  .why {
    margin: 0;
    color: var(--fg-muted);
    overflow-wrap: anywhere;
  }
</style>
