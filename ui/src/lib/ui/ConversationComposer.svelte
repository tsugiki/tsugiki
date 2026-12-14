<script module lang="ts">
  import { SvelteMap } from "svelte/reactivity";

  type Status =
    | { kind: "ready" | "sending" | "checking" }
    | { kind: "refused"; message: string; resetsAt: string | null }
    | { kind: "uncertain"; message: string };

  type Draft = { body: string; status: Status };
  // Keep the draft if a send fails after the user leaves the Conversation.
  const drafts = new SvelteMap<string, Draft>();
</script>

<script lang="ts">
  import { untrack } from "svelte";
  import { pointsBackIn } from "$lib/state/answer";
  import { postComment } from "$lib/state/item-write";
  import type { RepositoryState } from "$lib/state/repository-state.svelte";
  import CloseItem from "./CloseItem.svelte";
  import { stampOf } from "./time";

  let {
    repository,
    number,
    kind,
    open,
    repositoryState,
  }: {
    repository: string;
    number: number;
    kind: "issue" | "pull_request";
    open: boolean;
    repositoryState?: RepositoryState | undefined;
  } = $props();
  const item = untrack(() => `${repository.toLowerCase()}#${String(number)}`);
  const empty = $state<Draft>({ body: "", status: { kind: "ready" } });
  const draft = drafts.get(item) ?? empty;
  const locked = $derived(
    draft.status.kind === "sending" || draft.status.kind === "checking" || draft.status.kind === "uncertain",
  );
  const cannotSend = $derived(locked || draft.body.trim() === "");

  function send(event: SubmitEvent) {
    event.preventDefault();
    void post();
  }

  async function post(): Promise<string | null> {
    if (cannotSend) return null;
    draft.status = { kind: "sending" };
    const sent = draft.status;
    drafts.set(item, draft);
    const answer = await postComment(repository, number, draft.body, () => {
      if (draft.status === sent) draft.status = { kind: "checking" };
    });
    if (answer.status === "ok") {
      draft.body = "";
      draft.status = { kind: "ready" };
      drafts.delete(item);
      return answer.data;
    }
    const { error } = answer;
    draft.status =
      !("kind" in error) || error.kind === "write_outcome_unknown"
        ? { kind: "uncertain", message: error.message }
        : { kind: "refused", message: error.message, resetsAt: pointsBackIn(error) };
    return null;
  }
</script>

<form onsubmit={send}>
  <label>
    Comment
    <textarea
      bind:value={draft.body}
      rows="4"
      readonly={locked}
      oninput={() => {
        if (draft.status.kind === "refused") {
          draft.status = { kind: "ready" };
          drafts.delete(item);
        }
      }}></textarea>
  </label>
  <div class="actions">
    {#if draft.status.kind === "sending"}
      <span role="status">Sending…</span>
    {:else if draft.status.kind === "checking"}
      <span role="status">May have been sent · checking when the connection is back</span>
    {:else if draft.status.kind === "refused" || draft.status.kind === "uncertain"}
      <span role="alert">
        <span>{draft.status.message}</span>
        {#if draft.status.kind === "refused" && draft.status.resetsAt}
          Try again after <time datetime={draft.status.resetsAt}>{stampOf(draft.status.resetsAt)}</time>.
        {/if}
      </span>
    {/if}
    <button type="submit" disabled={cannotSend}>Send</button>
  </div>
</form>

<CloseItem {repository} {number} {kind} {open} {repositoryState} comment={{ disabled: cannotSend, post }} />

<style>
  form {
    margin-block: 18px;
  }

  label {
    display: grid;
    gap: 6px;
  }

  textarea {
    font: inherit;
    padding: 6px 8px;
    resize: vertical;
  }

  .actions {
    display: flex;
    align-items: baseline;
    gap: 12px;
    margin-top: 8px;
  }

  .actions span {
    overflow-wrap: anywhere;
  }

  button {
    margin-inline-start: auto;
  }
</style>
