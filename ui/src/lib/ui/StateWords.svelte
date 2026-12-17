<!--
  A PR's state words, joined by a muted "·" (#600): a Review request in the accent colour, CI that failed and
  a Stale review in the danger colour, and CI that passed in the open state's green. A Stale review's hover
  lists the files changed since the Review. The dots are text, so the line reads the same to a screen reader
  and to a copy.
-->
<script lang="ts">
  import type { WorkbenchRow } from "$lib/state/workbench.svelte";
  import { prStateWords, type StateWord } from "./workbench-row";

  let {
    row,
    ci,
  }: {
    row: WorkbenchRow;
    /** The PR header's CI summary button, in place of the overall CI word (#1256). */
    ci?: { word: StateWord; expanded: boolean; onclick: () => void } | undefined;
  } = $props();

  const stateWords = $derived(prStateWords(row, ci?.word));

  // Svelte drops the spaces at the ends of an element's text, so the dot comes from here.
  const DOT = " · ";
</script>

<span class="words"
  >{#each stateWords as { words, tone, hover, role, ci: isCi }, index (words)}{#if index > 0}<span class="dot"
        >{DOT}</span
      >{/if}{#if isCi && ci}<button
        type="button"
        class={`ci-summary ${tone}`}
        aria-expanded={ci.expanded}
        onclick={ci.onclick}>{words}</button
      >{:else}<span class={tone} title={hover} {role} aria-label={role ? words : undefined}>{words}</span
      >{/if}{/each}</span
>

<style>
  /* A narrow pane wraps the line between words, and never inside one. */
  .words {
    font-size: 11.5px;
  }

  .words > span {
    white-space: nowrap;
  }

  .dot {
    color: var(--fg-muted);
  }

  .ci-summary {
    all: unset;
    cursor: pointer;
    white-space: nowrap;
    font-size: 11.5px;
  }

  .request {
    font-weight: 600;
    color: var(--accent);
  }

  .bad {
    color: var(--danger);
  }

  .good {
    color: var(--state-open);
  }

  .ci-summary:hover {
    text-decoration: underline;
  }

  .ci-summary:focus-visible {
    outline: 1px solid var(--focus-border);
    outline-offset: 1px;
  }
</style>
