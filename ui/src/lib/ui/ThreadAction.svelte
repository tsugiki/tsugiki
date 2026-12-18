<!-- The Resolve or Unresolve action on a review thread (#399): hidden on a Read-only Repository or when
     GitHub allows neither action, disabled Offline, and reporting a refusal or an answer Tsugiki still has
     to check. A thread that may not change keeps its last confirmed resolution until the core saves GitHub's
     answer. -->
<script module lang="ts">
  import { SvelteSet } from "svelte/reactivity";

  // The thread actions another mounted view is sending, so a remount while read-back waits stays disabled
  // (#399).
  const sending = new SvelteSet<string>();
</script>

<script lang="ts">
  import { pointsBackIn } from "$lib/state/answer";
  import { setThreadResolution, type ThreadAction as Action } from "$lib/state/item-write";
  import type { RepositoryState } from "$lib/state/repository-state.svelte";
  import WriteAlert from "./WriteAlert.svelte";

  type Status =
    | { kind: "ready" | "sending" | "checking" | "done" }
    | { kind: "refused"; message: string; resetsAt: string | null }
    | { kind: "uncertain"; message: string };

  let {
    repository,
    number,
    thread,
    action,
    repositoryState,
  }: {
    repository?: string | undefined;
    number?: number | undefined;
    thread: string;
    action: Action | null;
    repositoryState?: RepositoryState | undefined;
  } = $props();

  const readOnly = $derived((repositoryState?.read_only.length ?? 0) > 0);
  const shown = $derived(action !== null && repository !== undefined && number !== undefined && !readOnly);
  const offline = $derived(repositoryState?.connection === "offline");
  const label = $derived(action === "resolve" ? "Resolve" : "Unresolve");
  const once = $derived(action === "resolve" ? "resolve it" : "unresolve it");
  let status = $state<Status>({ kind: "ready" });
  const key = $derived(`${String(repository)}#${String(number)}:${thread}:${String(action)}`);
  const busy = $derived(sending.has(key));
  const view = $derived(busy && status.kind === "ready" ? { kind: "checking" as const } : status);

  $effect(() => {
    // A store refresh brings a new action for the thread, so the control starts ready again.
    void thread;
    void action;
    status = { kind: "ready" };
  });

  async function send() {
    if (
      action === null ||
      repository === undefined ||
      number === undefined ||
      readOnly ||
      offline ||
      (status.kind !== "ready" && status.kind !== "refused")
    ) {
      return;
    }
    const chosen = action;
    const sentKey = key;
    sending.add(sentKey);
    status = { kind: "sending" };
    const sent = status;
    try {
      const result = await setThreadResolution({ repository, number, thread, action: chosen }, () => {
        if (status === sent) status = { kind: "checking" };
      });
      if (status !== sent && status.kind !== "checking") return;
      if (result.status === "ok") {
        status = { kind: "done" };
        return;
      }
      const { error } = result;
      status =
        !("kind" in error) || error.kind === "write_outcome_unknown"
          ? { kind: "uncertain", message: error.message }
          : { kind: "refused", message: error.message, resetsAt: pointsBackIn(error) };
    } finally {
      sending.delete(sentKey);
    }
  }
</script>

{#if shown}
  <span class="thread-action">
    {#if view.kind === "sending"}
      <span role="status">{action === "resolve" ? "Resolve…" : "Unresolve…"}</span>
    {:else if view.kind === "checking"}
      <span role="status">
        GitHub may have {action === "resolve" ? "resolved this thread" : "marked this thread unresolved"}.
        Checking its state when GitHub is reachable.
      </span>
    {:else if view.kind === "done"}
      <span role="status">{action === "resolve" ? "Resolved." : "Unresolved."}</span>
    {:else}
      {#if view.kind === "refused" || view.kind === "uncertain"}
        <WriteAlert status={view} />
      {/if}
      {#if view.kind === "ready" || view.kind === "refused"}
        <button
          type="button"
          disabled={offline}
          title={offline ? `Offline · ${once} once the connection is back` : undefined}
          onclick={() => void send()}>{label}</button
        >
      {/if}
    {/if}
  </span>
{/if}

<style>
  .thread-action {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-weight: normal;
    text-decoration: none;
  }
</style>
