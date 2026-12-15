<script module lang="ts">
  import { SvelteMap } from "svelte/reactivity";

  type Status =
    | { kind: "ready" | "posting" | "sending" | "checking" }
    | { kind: "closed"; observed: boolean }
    | { kind: "refused"; message: string; resetsAt: string | null; action: CloseAction }
    | { kind: "uncertain"; message: string };

  const pending = new SvelteMap<string, { status: Status }>();
</script>

<script lang="ts">
  import { untrack } from "svelte";
  import { pointsBackIn } from "$lib/state/answer";
  import { closeItem, type CloseAction, type SavedCommentClose } from "$lib/state/item-write";
  import type { RepositoryState } from "$lib/state/repository-state.svelte";
  import WriteRefusal from "./WriteRefusal.svelte";

  let {
    repository,
    number,
    kind,
    open,
    repositoryState,
    pendingClose = null,
    comment,
  }: {
    repository: string;
    number: number;
    kind: "issue" | "pull_request";
    open: boolean;
    repositoryState?: RepositoryState | undefined;
    pendingClose?: SavedCommentClose | null | undefined;
    comment?: { disabled: boolean; post: (close: CloseAction) => Promise<string | null> };
  } = $props();

  const item = untrack(() => `${repository.toLowerCase()}#${String(number)}`);
  const withComment = untrack(() => comment !== undefined);
  const combinedKey = `${item}:comment`;
  const key = withComment ? combinedKey : item;
  const otherKey = withComment ? item : combinedKey;
  const local = $state<{ status: Status }>({ status: { kind: "ready" } });
  const attempt = pending.get(key) ?? local;
  let expanded = $state(false);
  let reason = $state<"completed" | "not_planned" | "duplicate">("completed");
  let target = $state("");
  const readOnly = $derived((repositoryState?.read_only.length ?? 0) > 0);
  const offline = $derived(repositoryState?.connection === "offline");
  const label = $derived(
    withComment ? "Comment and close" : kind === "issue" ? "Close issue" : "Close pull request",
  );
  const persisted = $derived.by((): Status | undefined => {
    if (!withComment || pendingClose == null) return undefined;
    if (pendingClose.kind === "closing") return { kind: "sending" };
    if (pendingClose.kind === "checking") return { kind: "checking" };
    return {
      kind: "refused",
      message: pendingClose.message,
      resetsAt: pendingClose.resets_at,
      action: pendingClose.action,
    };
  });
  const status = $derived(attempt.status.kind === "ready" ? (persisted ?? attempt.status) : attempt.status);
  const other = $derived(pending.get(otherKey)?.status);
  const persistedOther = $derived(
    !withComment && (pendingClose?.kind === "closing" || pendingClose?.kind === "checking"),
  );
  const otherClosing = $derived(
    persistedOther ||
      (other !== undefined && other.kind !== "refused" && !(other.kind === "closed" && other.observed)),
  );
  const unavailable = $derived(!open || readOnly || otherClosing);
  const canChoose = $derived(status.kind === "ready" || (!withComment && status.kind === "refused"));
  $effect(() => {
    if (attempt.status.kind === "uncertain" && (!open || persisted?.kind === "refused")) {
      attempt.status = { kind: "ready" };
      pending.delete(key);
      return;
    }
    if (status.kind !== "closed") return;
    if (withComment ? open && status.observed : !open) {
      attempt.status = { kind: "ready" };
      pending.delete(key);
      expanded = false;
    } else if (!open && !status.observed) {
      status.observed = true;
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
    if (
      !expanded ||
      unavailable ||
      offline ||
      !canChoose ||
      self ||
      action === null ||
      comment?.disabled ||
      pending.has(key)
    )
      return;
    const selected = action;
    let submittedAt: string | null = null;
    if (comment) {
      attempt.status = { kind: "posting" };
      pending.set(key, attempt);
      submittedAt = await comment.post(selected);
      if (submittedAt === null) {
        attempt.status = { kind: "ready" };
        pending.delete(key);
        return;
      }
    }
    await sendClose(selected, submittedAt);
  }

  async function sendClose(action: CloseAction, submittedAt: string | null = null) {
    attempt.status = { kind: "sending" };
    const sent = attempt.status;
    pending.set(key, attempt);
    const input =
      submittedAt === null
        ? { repository, number, action }
        : { repository, number, action, submitted_at: submittedAt };
    const result = await closeItem(input, () => {
      if (attempt.status === sent) attempt.status = { kind: "checking" };
    });
    if (result.status === "ok") {
      attempt.status = { kind: "closed", observed: false };
    } else {
      const { error } = result;
      attempt.status =
        !("kind" in error) || error.kind === "write_outcome_unknown"
          ? { kind: "uncertain", message: error.message }
          : { kind: "refused", message: error.message, resetsAt: pointsBackIn(error), action };
    }
    if (!withComment && attempt.status.kind !== "uncertain") pending.delete(key);
  }

  function retryClose(event: SubmitEvent) {
    event.preventDefault();
    if (unavailable || offline || status.kind !== "refused") return;
    void sendClose(status.action);
  }
</script>

{#if status.kind === "sending"}
  <p role="status">{withComment ? "Comment posted. Closing…" : "Closing…"}</p>
{:else if status.kind === "checking"}
  <p role="status">
    {withComment ? "Comment posted. " : ""}GitHub may have closed this item. Checking its state when GitHub is
    reachable.
  </p>
{:else if status.kind === "refused" || status.kind === "uncertain"}
  <p role="alert">
    {#if withComment}
      {status.kind === "refused" ? "Comment posted. Close failed." : "Comment posted. Close unconfirmed."}
    {/if}
    <WriteRefusal message={status.message} resetsAt={status.kind === "refused" ? status.resetsAt : null} />
  </p>
{:else if status.kind === "closed" && withComment}
  <p role="status">Comment posted. {kind === "issue" ? "Issue closed." : "Pull request closed."}</p>
{/if}

{#if !unavailable && withComment && status.kind === "refused"}
  <form onsubmit={retryClose}>
    <button type="submit" disabled={offline}>Retry close</button>
  </form>
{:else if !unavailable && canChoose}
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
        <button type="submit" disabled={offline || self || action === null || comment?.disabled}
          >{label}</button
        >
      </div>
    </form>
  {:else}
    <button
      type="button"
      disabled={withComment && (offline || comment?.disabled)}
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
