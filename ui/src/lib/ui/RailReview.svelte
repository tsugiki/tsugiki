<!-- The rail's Review tab (#413): the drafts of the user's Pending review, each with its place and first
     words. A click on a draft shows it in the Files tab, on its file first one file at a time. An empty
     Pending review says so, and a closed or merged PR carries the composer's note. -->
<script lang="ts">
  import { closedPrNote } from "$lib/state/pr-notes";
  import type { PrViewState } from "$lib/state/pr-view.svelte";
  import { threadPlace } from "./thread-place";

  let { pr }: { pr: PrViewState } = $props();

  const view = $derived(pr.view);
  const review = $derived(view?.pending_review ?? null);
  const note = $derived(view ? closedPrNote(view.state) : undefined);
</script>

<div class="rail-tab">
  {#if note !== undefined}
    <p class="rail-note">{note}</p>
  {/if}
  {#if review === null}
    <p class="rail-note">You have no Pending review on this PR.</p>
  {:else if review.drafts.length === 0}
    <p class="rail-note" aria-live="polite">Your Pending review is empty</p>
  {:else}
    <ul class="drafts" aria-label="Drafts">
      {#each review.drafts as draft, at (`${draft.thread}:${String(at)}`)}
        <li>
          <button
            type="button"
            class="draft"
            title={draft.words === "" ? threadPlace(draft.path, draft.subject) : draft.words}
            onclick={() => {
              pr.openThread(draft.thread);
            }}
          >
            <span class="where">{threadPlace(draft.path, draft.subject)}</span>
            {#if draft.words !== ""}<span class="words">{draft.words}</span>{/if}
          </button>
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .drafts {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .draft {
    all: unset;
    display: flex;
    flex-direction: column;
    gap: 1px;
    box-sizing: border-box;
    width: 100%;
    padding: 5px 8px;
    cursor: pointer;
    border-bottom: 1px solid color-mix(in srgb, currentColor 12%, transparent);
  }

  .draft:hover {
    background: color-mix(in srgb, currentColor 6%, transparent);
  }

  .draft:focus-visible {
    outline: 1px solid var(--focus-border);
    outline-offset: -1px;
  }

  .where,
  .words {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .where {
    font-size: 12px;
  }

  .words {
    font-size: 12px;
    color: var(--fg-muted);
  }
</style>
