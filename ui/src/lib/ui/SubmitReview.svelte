<!-- The Submit form at the rail's foot (#415): the summary as Unsent text, the choice of Approve, Request
     changes or Comment, and Submit through #402's command. -->
<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import { composerView } from "$lib/state/composer-view";
  import { useUnsentDraft } from "$lib/state/draft-lifecycle.svelte";
  import { submitReview, type UnsentKey } from "$lib/state/item-write";
  import type { PrViewState } from "$lib/state/pr-view.svelte";
  import type { RepositoryState } from "$lib/state/repository-state.svelte";
  import {
    choiceBlockedByOwn,
    OWN_PR_REASON,
    SUBMIT_CHOICES,
    type SubmitChoice,
    submitBlocker,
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
  const pending = $derived(review === null ? "none" : review.id === null ? "unread" : "ready");
  const selected = $derived(own ? "comment" : choice);
  const reason = $derived(submitBlocker({ choice: selected, own, offline, pending, hasSummary, hasDrafts }));
  const cannotSubmit = $derived(locked || size.kind === "over" || reason !== undefined);
  const shownReason = $derived(busy ? undefined : reason);

  function keydown(event: KeyboardEvent) {
    if (!(event.target instanceof HTMLTextAreaElement)) return;
    if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      void send();
    }
  }

  async function send() {
    const reviewId = review?.id;
    if (reviewId == null || cannotSubmit) return;
    const sentChoice = selected;
    const answer = await draft.send(!cannotSubmit, (body, revision, onChecking) => {
      const text = body.trim() === "" ? null : body;
      return submitReview(
        {
          repository,
          number: pr.number,
          review: reviewId,
          event: { kind: sentChoice },
          body: text,
          revision: text === null ? null : revision,
        },
        onChecking,
      );
    });
    if (answer !== null) choice = "comment";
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
          disabled={locked || off}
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
</style>
