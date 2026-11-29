<script lang="ts">
  import { pointsBackIn } from "$lib/state/answer";
  import { postComment } from "$lib/state/conversation";
  import { stampOf } from "./time";

  let { repository, number }: { repository: string; number: number } = $props();
  type Status =
    | { kind: "ready" | "sending" }
    | { kind: "refused"; message: string; resetsAt: string | null }
    | { kind: "uncertain"; message: string };

  let body = $state("");
  let status = $state<Status>({ kind: "ready" });
  const locked = $derived(status.kind === "sending" || status.kind === "uncertain");
  const cannotSend = $derived(locked || body.trim() === "");

  async function send(event: SubmitEvent) {
    event.preventDefault();
    if (cannotSend) return;
    status = { kind: "sending" };
    const answer = await postComment(repository, number, body);
    if (answer.status === "ok") {
      body = "";
      status = { kind: "ready" };
      return;
    }
    const { error } = answer;
    status =
      !("kind" in error) || error.kind === "write_outcome_unknown"
        ? { kind: "uncertain", message: error.message }
        : { kind: "refused", message: error.message, resetsAt: pointsBackIn(error) };
  }
</script>

<form onsubmit={send}>
  <label>
    Comment
    <textarea
      bind:value={body}
      rows="4"
      readonly={locked}
      oninput={() => {
        if (status.kind === "refused") status = { kind: "ready" };
      }}></textarea>
  </label>
  <div class="actions">
    {#if status.kind === "sending"}
      <span role="status">Sending…</span>
    {:else if status.kind === "refused" || status.kind === "uncertain"}
      <span role="alert">
        <span>{status.message}</span>
        {#if status.kind === "refused" && status.resetsAt}
          Try again after <time datetime={status.resetsAt}>{stampOf(status.resetsAt)}</time>.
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
