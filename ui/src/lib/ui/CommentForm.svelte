<!-- The shared form of a comment composer: the box, byte counter, status notes, send and Read-only actions.
     The Conversation composer, the new-line composer (#404) and the Submit form (#415) all render it. -->
<script lang="ts">
  import { onMount, untrack, type Snippet } from "svelte";
  import { copyText, openOnGitHub } from "$lib/state/browser";
  import { composerView } from "$lib/state/composer-view";
  import type { RepositoryState } from "$lib/state/repository-state.svelte";
  import type { UnsentDraft } from "$lib/state/unsent-draft.svelte";
  import WriteAlert from "./WriteAlert.svelte";

  let {
    draft,
    repository,
    kind,
    number,
    repositoryState,
    formClass = "",
    ariaLabel,
    place,
    focus = false,
    keydown,
    note,
    uncertainStatus = false,
    uncertainAsChecking = false,
    offlineStatus = true,
    label = "Comment",
    rows = 4,
    singleLine = false,
    forceShow = false,
    copyText: copyOverride,
    submitDisabled,
    showDiscard = false,
    reason,
    actionLabel,
    secondActionLabel,
    pendingHint,
    onsend,
    onsecond,
    oncancel,
    oncleared,
    onfocus,
    children,
  }: {
    draft: UnsentDraft;
    repository: string;
    kind: "issue" | "pull_request";
    number: number;
    repositoryState?: RepositoryState | undefined;
    formClass?: string;
    ariaLabel?: string;
    place?: string | undefined;
    focus?: boolean;
    keydown?: (event: KeyboardEvent) => void;
    note?: string | undefined;
    uncertainStatus?: boolean;
    uncertainAsChecking?: boolean;
    offlineStatus?: boolean;
    label?: string;
    rows?: number;
    /** Renders the draft in a one-line input instead of a textarea, for a title (#1328). */
    singleLine?: boolean;
    /** Shows the form under Read-only even with no text of its own, for a companion field that holds
     * the saved text (#1328). */
    forceShow?: boolean;
    /** The text Copy and open on GitHub copies, in place of this draft's. */
    copyText?: string | undefined;
    submitDisabled?: boolean | undefined;
    /** A Discard beside Save, for an edit the composer refuses to send (#1327). */
    showDiscard?: boolean | undefined;
    reason?: string | undefined;
    actionLabel: string;
    /** A second send beside the first (#419), shown only outside the Read-only fallback. */
    secondActionLabel?: string | undefined;
    pendingHint?: string | undefined;
    onsend: () => void;
    onsecond?: (() => void) | undefined;
    oncancel?: (() => void) | undefined;
    oncleared?: (() => void) | undefined;
    /** The box took focus: a stranded composer claims itself for placement (#1331). */
    onfocus?: (() => void) | undefined;
    children?: Snippet | undefined;
  } = $props();

  const uid = $props.id();
  const counterId = `${uid}-size`;
  // A composer belongs to one item, so the item the Read-only fallback opens on GitHub stays fixed.
  const target = untrack(() => ({ kind, number }));
  let box = $state<HTMLTextAreaElement | HTMLInputElement>();
  let copying = $state(false);
  let fallbackProblem = $state<string>();

  const view = $derived(composerView(draft, repositoryState, repository));

  function edited(value: string) {
    draft.body = value;
    draft.edited();
  }

  async function clearDraft() {
    fallbackProblem = undefined;
    await draft.clear();
    oncleared?.();
  }

  async function copyAndOpen() {
    copying = true;
    fallbackProblem = undefined;
    const copyError = await copyText(copyOverride ?? draft.body);
    if (copyError !== undefined) {
      fallbackProblem = copyError;
      copying = false;
      return;
    }
    const openError = await openOnGitHub(repository, target);
    if (openError !== undefined) {
      fallbackProblem = openError;
      copying = false;
      return;
    }
    copying = false;
    await clearDraft();
  }

  function submit(event: SubmitEvent) {
    event.preventDefault();
    onsend();
  }

  $effect(() => {
    if (view.readOnly && draft.body === "" && !forceShow) untrack(() => oncleared?.());
  });

  onMount(() => {
    if (focus) box?.focus();
  });
</script>

<svelte:window
  onblur={() => void draft.flushSave()}
  onpagehide={() => void draft.flushSave()}
  onbeforeunload={() => void draft.flushSave()}
/>

{#if view.showComposer || forceShow}
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
  <form class={formClass} aria-label={ariaLabel} onsubmit={submit} onkeydown={(event) => keydown?.(event)}>
    {#if note !== undefined}
      <p class="note">{note}</p>
    {/if}
    {#if place !== undefined}
      <p class="place">{place}</p>
    {/if}
    <label>
      <span>{label}</span>
      {#if singleLine}
        <input
          bind:this={box}
          type="text"
          value={draft.body}
          readonly={view.locked || view.readOnly}
          onfocus={() => onfocus?.()}
          oninput={(event) => {
            if (view.locked || view.readOnly) {
              event.currentTarget.value = draft.body;
              return;
            }
            edited(event.currentTarget.value);
          }}
          onblur={() => void draft.flushSave()}
        />
      {:else}
        <textarea
          bind:this={box}
          value={draft.body}
          {rows}
          readonly={view.locked || view.readOnly}
          aria-invalid={view.tooLong}
          aria-describedby={view.size.kind === "under" ? undefined : counterId}
          onfocus={() => onfocus?.()}
          oninput={(event) => {
            if (view.locked || view.readOnly) {
              event.currentTarget.value = draft.body;
              return;
            }
            edited(event.currentTarget.value);
          }}
          onblur={() => void draft.flushSave()}></textarea>
      {/if}
    </label>
    {@render children?.()}
    <div class="actions">
      <div class="notes">
        {#if view.status.kind === "sending"}
          <span role="status">Sending…</span>
        {:else if view.status.kind === "checking" || (uncertainAsChecking && view.status.kind === "uncertain")}
          <span role="status">May have been sent · checking when the connection is back</span>
        {:else if uncertainStatus && view.status.kind === "uncertain" && !view.readOnly}
          <span role="status">May have been sent · check the PR on GitHub</span>
        {:else}
          {#if view.readOnly}
            <span>{view.readOnlyReason}</span>
          {/if}
          {#if view.readOnly && fallbackProblem !== undefined}
            <span role="alert">{fallbackProblem}</span>
          {:else if view.status.kind === "refused" || view.status.kind === "uncertain"}
            <WriteAlert status={view.status} />
          {/if}
          {#if offlineStatus && !view.readOnly && view.offline}
            <span role="status">Offline · send it once the connection is back</span>
          {/if}
        {/if}
        {#if reason !== undefined}
          <p class="why">{reason}</p>
        {/if}
        {#if view.size.kind === "over"}
          <span id={counterId} class="size-error" role="alert">{view.size.message}</span>
        {:else if view.size.kind === "near"}
          <span id={counterId} class="size-count">{view.size.counter}</span>
        {/if}
      </div>
      {#if view.readOnly}
        {#if view.showReadOnlyFallback}
          <div class="buttons">
            <button type="button" disabled={copying} onclick={() => void copyAndOpen()}>
              Copy and open on GitHub
            </button>
            <button type="button" disabled={copying} onclick={() => void clearDraft()}> Discard </button>
          </div>
        {/if}
      {:else}
        <button type="submit" disabled={submitDisabled ?? view.cannotSend}>{actionLabel}</button>
        {#if secondActionLabel !== undefined}
          <button type="button" disabled={submitDisabled ?? view.cannotSend} onclick={() => onsecond?.()}
            >{secondActionLabel}</button
          >
        {/if}
        {#if pendingHint !== undefined}
          <span class="aside">{pendingHint}</span>
        {/if}
        {#if showDiscard || (uncertainStatus && view.status.kind === "uncertain")}
          <button type="button" onclick={() => void clearDraft()}>Discard</button>
        {/if}
        {#if oncancel !== undefined}
          <button type="button" disabled={view.busy} onclick={() => oncancel?.()}>Cancel</button>
        {/if}
      {/if}
    </div>
  </form>
{/if}

<style>
  form {
    margin-block: 18px;
  }

  .composer {
    display: grid;
    /* The column can shrink below the textarea's own width, so a narrow side-by-side column holds it
       (#406). */
    grid-template-columns: minmax(0, 1fr);
    gap: 6px;
    margin: 6px 12px 6px 96px;
    padding: 8px 10px;
    font-size: 13px;
    border: 1px solid var(--accent);
    border-radius: 6px;
    background: var(--bg);
  }

  .submit {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin-block: 0;
    font-size: 12px;
  }

  .submit label {
    gap: 4px;
  }

  .submit textarea {
    padding: 4px 6px;
  }

  .submit .actions {
    margin-top: 0;
  }

  .note {
    margin: 0;
    color: var(--fg-muted);
  }

  .place {
    margin: 0;
    font-size: 12px;
    color: var(--fg-muted);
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
    flex-wrap: wrap;
    align-items: baseline;
    gap: 12px;
    margin-top: 8px;
  }

  .composer .actions {
    gap: 8px;
    margin-top: 2px;
  }

  .notes {
    display: grid;
    gap: 4px;
    flex: 1;
    min-width: 0;
  }

  .notes span,
  .why {
    overflow-wrap: anywhere;
  }

  .why {
    margin: 0;
    color: var(--fg-muted);
  }

  .actions > button {
    margin-inline-start: auto;
  }

  .composer .actions > button {
    margin-inline-start: 0;
  }

  .aside {
    color: var(--fg-muted);
  }

  .buttons {
    display: flex;
    gap: 8px;
    margin-inline-start: auto;
  }

  .composer .buttons {
    margin-inline-start: 0;
  }
</style>
