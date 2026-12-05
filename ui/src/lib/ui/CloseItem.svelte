<script module lang="ts">
  import { SvelteMap } from "svelte/reactivity";

  type Status =
    | { kind: "ready" | "sending" | "checking" | "closed" }
    | { kind: "refused" | "uncertain"; message: string; resetsAt: string | null };

  const pending = new SvelteMap<string, { status: Status }>();
</script>

<script lang="ts">
  import { untrack } from "svelte";
  import { commands, type CloseAction } from "$lib/data/bindings";
  import { Channel } from "$lib/data/channel";
  import { ask, pointsBackIn } from "$lib/state/answer";
  import type { RepositoryState } from "$lib/state/repository-state.svelte";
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
  const local = $state<{ status: Status }>({ status: { kind: "ready" } });
  const attempt = pending.get(item) ?? local;
  let expanded = $state(false);
  let reason = $state<"completed" | "not_planned" | "duplicate">("completed");
  let target = $state("");
  const readOnly = $derived((repositoryState?.read_only.length ?? 0) > 0);
  const offline = $derived(repositoryState?.connection === "offline");
  const label = $derived(kind === "issue" ? "Close issue" : "Close pull request");
  const status = $derived(attempt.status);
  const locked = $derived(status.kind !== "ready" && status.kind !== "refused");
  $effect(() => {
    if (!open && status.kind === "closed") {
      attempt.status = { kind: "ready" };
      expanded = false;
    }
  });
  const action = $derived.by((): CloseAction | null => {
    if (kind === "pull_request") return { kind };
    if (reason !== "duplicate") return { kind: reason };
    const match = /^(?:([a-z\d-]{1,39}\/[\w.-]{1,100}))?#([1-9]\d*)$/i.exec(target.trim());
    if (match === null) return null;
    const canonical = { repository: match[1] ?? repository, number: Number(match[2]) };
    if (canonical.number > 2147483647 || /\/(?:\.|\.\.|[\w.-]*\.git)$/.test(canonical.repository))
      return null;
    return { kind: "duplicate", ...canonical };
  });
  const self = $derived(
    action?.kind === "duplicate" &&
      action.number === number &&
      action.repository.toLowerCase() === repository.toLowerCase(),
  );

  async function close(event: SubmitEvent) {
    event.preventDefault();
    if (!expanded || !open || readOnly || offline || locked || self || action === null || pending.has(item))
      return;
    attempt.status = { kind: "sending" };
    pending.set(item, attempt);
    const result = await ask(() => {
      const checking = new Channel<boolean>();
      checking.onmessage = () => {
        if (attempt.status.kind === "sending") attempt.status = { kind: "checking" };
      };
      return commands.closeOnGithub({ repository, number, action }, checking);
    });
    if (result.status === "ok") {
      attempt.status = { kind: "closed" };
    } else {
      const { error } = result;
      attempt.status = {
        kind: !("kind" in error) || error.kind === "write_outcome_unknown" ? "uncertain" : "refused",
        message: error.message,
        resetsAt: pointsBackIn(error),
      };
    }
    if (attempt.status.kind !== "uncertain") pending.delete(item);
  }
</script>

{#if status.kind === "sending"}
  <p role="status">Closing…</p>
{:else if status.kind === "checking"}
  <p role="status">GitHub may have closed this item. Checking its state when GitHub is reachable.</p>
{:else if status.kind === "refused" || status.kind === "uncertain"}
  <p role="alert">
    <span>{status.message}</span>
    {#if status.kind === "refused" && status.resetsAt}
      Try again after <time datetime={status.resetsAt}>{stampOf(status.resetsAt)}</time>.
    {/if}
  </p>
{/if}

{#if open && !readOnly && !locked}
  {#if expanded}
    <form onsubmit={close}>
      {#if kind === "issue"}
        <label>
          Close reason
          <select bind:value={reason}>
            <option value="completed">Completed</option>
            <option value="not_planned">Not planned</option>
            <option value="duplicate">Duplicate</option>
          </select>
        </label>
        {#if reason === "duplicate"}
          <label>
            Canonical issue
            <input
              bind:value={target}
              placeholder="owner/repo#123 or #123"
              aria-invalid={self || (target.trim() !== "" && action === null)}
            />
          </label>
          {#if self}
            <p>An Issue can't be a duplicate of itself.</p>
          {:else if action?.kind === "duplicate"}
            <p>Close as a duplicate of <strong>{`${action.repository}#${String(action.number)}`}</strong>?</p>
          {:else if target.trim() !== ""}
            <p>Enter an Issue as owner/repo#123 or #123.</p>
          {/if}
        {/if}
      {:else}
        <p>Close this pull request without merging it?</p>
      {/if}
      {#if offline}
        <p>Offline · close the item once the connection is back</p>
      {/if}
      <div class="actions">
        <button
          type="button"
          onclick={() => {
            expanded = false;
          }}>Cancel</button
        >
        <button type="submit" disabled={offline || self || action === null}>{label}</button>
      </div>
    </form>
  {:else}
    <button
      type="button"
      onclick={() => {
        expanded = true;
      }}>{label}</button
    >
  {/if}
{/if}

<style>
  form {
    display: grid;
    justify-items: start;
    gap: 8px;
    margin-block: 8px;
  }

  label,
  .actions {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }

  form p {
    margin: 0;
  }
</style>
