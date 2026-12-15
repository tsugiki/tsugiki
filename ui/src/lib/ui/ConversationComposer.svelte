<script module lang="ts">
  import { SvelteMap } from "svelte/reactivity";

  type Status =
    | { kind: "ready" | "sending" | "checking" }
    | { kind: "refused"; message: string; resetsAt: string | null }
    | { kind: "uncertain"; message: string };

  type SendState =
    | { kind: "sending"; body: string; revision: number }
    | { kind: "checking"; body: string; revision: number }
    | { kind: "accepted"; revision: number }
    | { kind: "refused"; message: string; resetsAt: string | null; revision: number }
    | { kind: "uncertain"; message: string; body: string; revision: number };

  const DEBOUNCE_MS = 500;
  // Tracks live send requests in flight and session-only refusal messages; SQLite owns the Unsent text.
  const activeSends = new SvelteMap<string, SendState>();
</script>

<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import { pointsBackIn } from "$lib/state/answer";
  import { copyText, openOnGitHub } from "$lib/state/browser";
  import { commentSize } from "$lib/state/comment-size";
  import {
    postComment,
    saveUnsentText,
    type CloseAction,
    type SavedCommentClose,
    type SavedUnsent,
  } from "$lib/state/item-write";
  import { readOnlyWords, type RepositoryState } from "$lib/state/repository-state.svelte";
  import CloseItem from "./CloseItem.svelte";
  import WriteRefusal from "./WriteRefusal.svelte";

  let {
    repository,
    number,
    kind,
    open,
    repositoryState,
    unsent = null,
    pendingClose = null,
    onunsent,
  }: {
    repository: string;
    number: number;
    kind: "issue" | "pull_request";
    open: boolean;
    repositoryState?: RepositoryState | undefined;
    unsent?: SavedUnsent | null | undefined;
    pendingClose?: SavedCommentClose | null | undefined;
    onunsent?: (saved: SavedUnsent) => void;
  } = $props();

  const item = untrack(() => `${repository.toLowerCase()}#${String(number)}`);
  const id = $props.id();
  const counterId = `${id}-size`;
  const initialLive = activeSends.get(item);
  const initialUnsent = untrack(() => unsent);
  let revision = $state(Math.max(initialUnsent?.revision ?? 0, initialLive?.revision ?? 0));
  let body = $state(
    initialLive &&
      (initialLive.kind === "sending" || initialLive.kind === "checking" || initialLive.kind === "uncertain")
      ? initialLive.body
      : initialLive?.kind === "accepted"
        ? ""
        : initialUnsent && initialUnsent.state.kind !== "empty"
          ? initialUnsent.state.body
          : "",
  );
  let destroyed = false;
  let dirty = false;
  let pendingTimer: ReturnType<typeof setTimeout> | undefined;
  let inFlightSave: Promise<void> = Promise.resolve();
  let copying = $state(false);
  let fallbackProblem = $state<string>();

  const live = $derived.by(() => {
    const entry = activeSends.get(item);
    return entry !== undefined && entry.revision >= revision ? entry : undefined;
  });

  const status = $derived.by((): Status => {
    const entry = live;
    if (entry !== undefined && entry.kind !== "accepted") {
      if (entry.kind === "sending" || entry.kind === "checking") return { kind: entry.kind };
      if (entry.kind === "uncertain") return { kind: "uncertain", message: entry.message };
      return { kind: "refused", message: entry.message, resetsAt: entry.resetsAt };
    }
    if (unsent != null && unsent.revision === revision) {
      if (unsent.state.kind === "checking") return { kind: "checking" };
      if (unsent.state.kind === "draft" && unsent.state.not_sent) {
        return { kind: "refused", message: "Not sent", resetsAt: null };
      }
    }
    return { kind: "ready" };
  });

  const readOnlyReason = $derived(readOnlyWords(repositoryState, repository));
  const readOnly = $derived(readOnlyReason !== null);
  const offline = $derived(repositoryState?.connection === "offline");
  const locked = $derived(
    status.kind === "sending" || status.kind === "checking" || status.kind === "uncertain",
  );
  const size = $derived(commentSize(body));
  const tooLong = $derived(size.kind === "over");
  const cannotSend = $derived(locked || readOnly || offline || tooLong || body.trim() === "");
  const showComposer = $derived(!readOnly || body !== "");
  const showReadOnlyFallback = $derived(readOnly && status.kind !== "sending" && status.kind !== "checking");

  $effect(() => {
    const entry = activeSends.get(item);
    if (entry?.kind !== "accepted") return;
    untrack(() => {
      if (entry.revision > revision) {
        clearTimer();
        dirty = false;
        body = "";
        revision = entry.revision;
        onunsent?.({ revision: entry.revision, state: { kind: "empty" } });
      }
      activeSends.delete(item);
    });
  });

  $effect(() => {
    const incoming = unsent;
    if (incoming == null) return;
    untrack(() => {
      // Ignore delayed reads from older revisions so newer edits and clears stay intact.
      if (incoming.revision <= revision) return;
      clearTimer();
      dirty = false;
      revision = incoming.revision;
      body = incoming.state.kind === "empty" ? "" : incoming.state.body;
      const entry = activeSends.get(item);
      if (entry !== undefined && entry.revision < incoming.revision) {
        activeSends.delete(item);
      }
    });
  });

  function clearTimer() {
    if (pendingTimer !== undefined) {
      clearTimeout(pendingTimer);
      pendingTimer = undefined;
    }
  }

  function flushSave(): Promise<void> {
    clearTimer();
    if (!dirty) return inFlightSave;
    dirty = false;
    const saveRevision = revision;
    const saveBody = body === "" ? null : body;
    const run = saveUnsentText({ repository, kind: "conversation", number }, saveBody, saveRevision).then(
      () => {},
    );
    inFlightSave = run;
    return run;
  }

  function edited() {
    revision += 1;
    dirty = true;
    if (activeSends.get(item)?.kind === "refused") {
      activeSends.delete(item);
    }
    onunsent?.({
      revision,
      state: body === "" ? { kind: "empty" } : { kind: "draft", body, not_sent: false },
    });
    clearTimer();
    pendingTimer = setTimeout(() => {
      pendingTimer = undefined;
      void flushSave();
    }, DEBOUNCE_MS);
  }

  onDestroy(() => {
    destroyed = true;
    void flushSave();
  });

  function send(event: SubmitEvent) {
    event.preventDefault();
    void post();
  }

  function clearDraft(): Promise<void> {
    clearTimer();
    fallbackProblem = undefined;
    activeSends.delete(item);
    revision += 1;
    body = "";
    dirty = true;
    onunsent?.({ revision, state: { kind: "empty" } });
    return flushSave();
  }

  async function copyAndOpen() {
    copying = true;
    fallbackProblem = undefined;
    const copyError = await copyText(body);
    if (copyError !== undefined) {
      fallbackProblem = copyError;
      copying = false;
      return;
    }
    const openError = await openOnGitHub(repository, { kind, number });
    if (openError !== undefined) {
      fallbackProblem = openError;
      copying = false;
      return;
    }
    copying = false;
    await clearDraft();
  }

  async function post(close?: CloseAction): Promise<string | null> {
    if (cannotSend) return null;
    const submittedBody = body;
    const submittedRevision = revision;
    const sent: SendState = { kind: "sending", body: submittedBody, revision: submittedRevision };
    activeSends.set(item, sent);
    await flushSave();
    const onChecking = () => {
      if (activeSends.get(item) === sent) {
        activeSends.set(item, { kind: "checking", body: submittedBody, revision: submittedRevision });
      }
    };
    const answer = await (close === undefined
      ? postComment(repository, number, submittedBody, submittedRevision, onChecking)
      : postComment(repository, number, submittedBody, submittedRevision, onChecking, close));
    if (answer.status === "ok") {
      const clearedRevision = submittedRevision + 1;
      if (activeSends.get(item)?.revision !== submittedRevision) return answer.data;
      if (destroyed) {
        activeSends.set(item, { kind: "accepted", revision: clearedRevision });
        return answer.data;
      }
      activeSends.delete(item);
      clearTimer();
      dirty = false;
      body = "";
      revision = clearedRevision;
      onunsent?.({ revision: clearedRevision, state: { kind: "empty" } });
      return answer.data;
    }
    const { error } = answer;
    const failed: SendState =
      !("kind" in error) || error.kind === "write_outcome_unknown"
        ? { kind: "uncertain", message: error.message, body: submittedBody, revision: submittedRevision }
        : {
            kind: "refused",
            message: error.message,
            resetsAt: pointsBackIn(error),
            revision: submittedRevision,
          };
    if (activeSends.get(item)?.revision === submittedRevision) {
      activeSends.set(item, failed);
    }
    return null;
  }
</script>

<svelte:window
  onblur={() => void flushSave()}
  onpagehide={() => void flushSave()}
  onbeforeunload={() => void flushSave()}
/>

{#if showComposer}
  <form onsubmit={send}>
    <label>
      Comment
      <textarea
        value={body}
        rows="4"
        readonly={locked || readOnly}
        aria-invalid={tooLong}
        aria-describedby={size.kind === "under" ? undefined : counterId}
        oninput={(event) => {
          if (locked || readOnly) {
            event.currentTarget.value = body;
            return;
          }
          body = event.currentTarget.value;
          edited();
        }}
        onblur={() => void flushSave()}></textarea>
    </label>
    <div class="actions">
      <div class="notes">
        {#if status.kind === "sending"}
          <span role="status">Sending…</span>
        {:else if status.kind === "checking"}
          <span role="status">May have been sent · checking when the connection is back</span>
        {:else}
          {#if readOnly}
            <span>{readOnlyReason}</span>
          {/if}
          {#if readOnly && fallbackProblem !== undefined}
            <span role="alert">{fallbackProblem}</span>
          {:else if status.kind === "refused" || status.kind === "uncertain"}
            <span role="alert">
              <WriteRefusal
                message={status.message}
                resetsAt={status.kind === "refused" ? status.resetsAt : null}
              />
            </span>
          {/if}
          {#if !readOnly && offline}
            <span role="status">Offline · send it once the connection is back</span>
          {/if}
        {/if}
        {#if size.kind === "over"}
          <span id={counterId} class="size-error" role="alert">{size.message}</span>
        {:else if size.kind === "near"}
          <span id={counterId} class="size-count">{size.counter}</span>
        {/if}
      </div>
      {#if showReadOnlyFallback}
        <div class="buttons">
          <button type="button" disabled={copying} onclick={() => void copyAndOpen()}>
            Copy and open on GitHub
          </button>
          <button type="button" disabled={copying} onclick={() => void clearDraft()}>Discard</button>
        </div>
      {:else if !readOnly}
        <button type="submit" disabled={cannotSend}>Send</button>
      {/if}
    </div>
  </form>
{/if}

<CloseItem
  {repository}
  {number}
  {kind}
  {open}
  {repositoryState}
  {pendingClose}
  comment={{ disabled: cannotSend, post }}
/>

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

  textarea[aria-invalid="true"] {
    outline: 1px solid var(--danger);
  }

  .size-count {
    color: var(--fg-muted);
    font-variant-numeric: tabular-nums;
  }

  .size-error {
    color: var(--danger);
    font-variant-numeric: tabular-nums;
  }

  .actions {
    display: flex;
    align-items: baseline;
    gap: 12px;
    margin-top: 8px;
  }

  .notes {
    display: grid;
    gap: 4px;
    flex: 1;
    min-width: 0;
  }

  .actions span {
    overflow-wrap: anywhere;
  }

  .buttons {
    display: flex;
    gap: 8px;
    margin-inline-start: auto;
  }

  .actions > button {
    margin-inline-start: auto;
  }
</style>
