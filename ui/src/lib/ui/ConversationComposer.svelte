<script module lang="ts">
  import { SvelteMap } from "svelte/reactivity";

  type Status =
    | { kind: "ready" | "sending" | "checking" }
    | { kind: "refused"; message: string; resetsAt: string | null }
    | { kind: "uncertain"; message: string };

  type Draft = { body: string; status: Status };
  // Issue and PR detail views are keyed by item and may be closed while a send is pending.
  const sending = new SvelteMap<string, Draft>();
</script>

<script lang="ts">
  import { untrack } from "svelte";
  import { pointsBackIn } from "$lib/state/answer";
  import { postComment } from "$lib/state/conversation";
  import { stampOf } from "./time";

  let { repository, number }: { repository: string; number: number } = $props();
  const item = untrack(() => `${repository.toLowerCase()}#${String(number)}`);
  const empty = $state<Draft>({ body: "", status: { kind: "ready" } });
  const draft = sending.get(item) ?? empty;
  const locked = $derived(
    draft.status.kind === "sending" || draft.status.kind === "checking" || draft.status.kind === "uncertain",
  );
  const cannotSend = $derived(locked || draft.body.trim() === "");

  async function send(event: SubmitEvent) {
    event.preventDefault();
    if (cannotSend) return;
    draft.status = { kind: "sending" };
    sending.set(item, draft);
    const answer = await postComment(repository, number, draft.body, () => {
      if (draft.status.kind === "sending") draft.status = { kind: "checking" };
    });
    sending.delete(item);
    if (answer.status === "ok") {
      draft.body = "";
      draft.status = { kind: "ready" };
      return;
    }
    const { error } = answer;
    draft.status =
      !("kind" in error) || error.kind === "write_outcome_unknown"
        ? { kind: "uncertain", message: error.message }
        : { kind: "refused", message: error.message, resetsAt: pointsBackIn(error) };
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
        if (draft.status.kind === "refused") draft.status = { kind: "ready" };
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
