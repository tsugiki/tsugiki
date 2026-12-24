<!-- The Submit form at the rail's foot (#415): the summary as Unsent text, the choice of Approve, Request
     changes or Comment, and Submit through #402's command. -->
<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import { composerView } from "$lib/state/composer-view";
  import { counted } from "$lib/state/counted";
  import { useUnsentDraft } from "$lib/state/draft-lifecycle.svelte";
  import { discardReview, submitReview, type UnsentKey } from "$lib/state/item-write";
  import type { PrViewState } from "$lib/state/pr-view.svelte";
  import type { RepositoryState } from "$lib/state/repository-state.svelte";
  import {
    choiceBlockedByOwn,
    OWN_PR_REASON,
    SUBMIT_CHOICES,
    type SubmitChoice,
    submitBlocker,
    UNREAD_PENDING_REASON,
  } from "$lib/state/submit-review";
  import { UnsentDraft } from "$lib/state/unsent-draft.svelte";
  import CommentForm from "./CommentForm.svelte";

  let {
    pr,
    repository,
    repositoryState,
  }: {
    pr: PrViewState;
    repository: string;
    repositoryState?: RepositoryState | undefined;
  } = $props();

  const uid = $props.id();

  const view = $derived(pr.view);
  const review = $derived(view?.pending_review ?? null);
  const own = $derived(view?.own ?? false);
  let choice = $state<SubmitChoice>("comment");
  let confirming = $state<{ review: string; drafts: number } | null>(null);
  let discarding = $state(false);
  let checking = $state(false);
  let discardProblem = $state<string | null>(null);

  const id = untrack(() => `submit:${repository.toLowerCase()}#${String(pr.number)}`);
  const key = untrack<UnsentKey>(() => ({ repository, kind: "submit_summary", number: pr.number }));
  const draft = new UnsentDraft(
    id,
    key,
    untrack(() => pr.submitUnsent),
    (saved) => pr.noteSubmitUnsent(saved),
  );
  onDestroy(useUnsentDraft(draft, () => pr.submitUnsent));

  const composer = $derived(composerView(draft, repositoryState, repository));
  const offline = $derived(composer.offline);
  const locked = $derived(composer.locked);
  const busy = $derived(composer.busy);
  const size = $derived(composer.size);
  const hasSummary = $derived(draft.body.trim() !== "");
  const hasDrafts = $derived((review?.drafts.length ?? 0) > 0);
  // No view or no read Conversation yet is unread, not none: Tsugiki doesn't know GitHub reports no
  // Pending review until a read says so (#1308).
  const pending = $derived(
    view == null || view.content == null
      ? "unread"
      : review === null
        ? "none"
        : review.id === null
          ? "unread"
          : "ready",
  );
  const selected = $derived(own ? "comment" : choice);
  const reason = $derived(submitBlocker({ choice: selected, own, offline, pending, hasSummary, hasDrafts }));
  const canDiscard = $derived(
    review !== null && review.id !== null && !offline && !locked && !discarding && !composer.readOnly,
  );
  const cannotSubmit = $derived(discarding || locked || size.kind === "over" || reason !== undefined);
  const shownReason = $derived(busy || discarding ? undefined : reason);

  function keydown(event: KeyboardEvent) {
    if (!(event.target instanceof HTMLTextAreaElement)) return;
    if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      void send();
    }
  }

  async function send() {
    const reviewId = review?.id;
    // A Pending review the view knows but cannot name keeps Submit off (#1308); with none shown, the
    // Submit creates and submits a new Review instead.
    if ((review !== null && reviewId == null) || cannotSubmit) return;
    const target =
      reviewId == null ? { kind: "new" as const } : { kind: "pending" as const, review: reviewId };
    const sentChoice = selected;
    const answer = await draft.send(!cannotSubmit, (body, revision, onChecking) => {
      const text = body.trim() === "" ? null : body;
      return submitReview(
        {
          repository,
          number: pr.number,
          target,
          event: { kind: sentChoice },
          body: text,
          revision: text === null ? null : revision,
        },
        onChecking,
      );
    });
    if (answer !== null) choice = "comment";
  }

  function askDiscard(id: string, drafts: number) {
    discardProblem = null;
    confirming = { review: id, drafts };
  }

  async function discard(review: string) {
    confirming = null;
    discarding = true;
    checking = false;
    discardProblem = null;
    const answer = await discardReview({ repository, number: pr.number, review }, () => {
      checking = true;
    });
    discarding = false;
    checking = false;
    if (answer.status === "error") discardProblem = answer.error.message;
  }
</script>

<CommentForm
  {draft}
  {repository}
  kind="pull_request"
  number={pr.number}
  {repositoryState}
  formClass="submit"
  ariaLabel="Submit your review"
  label="Summary"
  rows={3}
  submitDisabled={cannotSubmit}
  uncertainAsChecking
  offlineStatus={false}
  {keydown}
  reason={shownReason}
  actionLabel="Submit review"
  onsend={() => void send()}
>
  <fieldset class="choices">
    <legend>Review</legend>
    {#each SUBMIT_CHOICES as { choice: option, label } (option)}
      {@const off = choiceBlockedByOwn(own, option)}
      <label class:off class:selected={selected === option} title={off ? OWN_PR_REASON : undefined}>
        <input
          type="radio"
          name={`${uid}-choice`}
          value={option}
          checked={selected === option}
          disabled={discarding || locked || off}
          onchange={() => {
            choice = option;
          }}
        />
        <span>{label}</span>
      </label>
    {/each}
  </fieldset>
  {#if own}
    <p class="own">{OWN_PR_REASON}</p>
  {/if}
  {#if review !== null && !composer.readOnly}
    {@const pendingId = review.id}
    <div class="discard">
      {#if confirming !== null}
        {@const target = confirming}
        <p>
          Discard this Pending review{target.drafts > 0
            ? ` and its ${counted(target.drafts, "draft", "drafts")}`
            : ""}? GitHub keeps no copy.
        </p>
        <button
          type="button"
          onclick={() => {
            confirming = null;
          }}>Cancel</button
        >
        <button type="button" disabled={offline} onclick={() => void discard(target.review)}>Discard</button>
      {:else if pendingId === null}
        <button type="button" disabled title={UNREAD_PENDING_REASON}>Discard review</button>
      {:else}
        <button
          type="button"
          disabled={!canDiscard}
          onclick={() => askDiscard(pendingId, review.drafts.length)}>Discard review</button
        >
      {/if}
      {#if discarding}
        <p role="status">{checking ? "Checking with GitHub…" : "Discarding…"}</p>
      {/if}
      {#if discardProblem !== null}
        <p role="alert">{discardProblem}</p>
      {/if}
    </div>
  {/if}
</CommentForm>

<style>
  .choices {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 10px;
    margin: 0;
    padding: 0;
    border: 0;
  }

  .choices legend {
    margin-bottom: 2px;
    padding: 0;
    color: var(--fg-muted);
  }

  .choices label {
    display: flex;
    gap: 4px;
    align-items: baseline;
    cursor: pointer;
  }

  .choices label.off {
    opacity: 0.5;
    cursor: not-allowed;
  }

  .choices input {
    margin: 0;
  }

  .own {
    margin: 0;
    color: var(--fg-muted);
    overflow-wrap: anywhere;
  }

  .discard {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 10px;
  }

  .discard p {
    margin: 0;
    overflow-wrap: anywhere;
  }
</style>
