<!-- A file's or PR's added and deleted lines, as `+12 −3`, or `binary` for a binary file. Both the diff
     header and the Files rail draw it the same way, and each count has a label a screen reader can read. -->
<script lang="ts">
  import { counted, grouped } from "$lib/state/counted";
  import type { FileChange } from "$lib/state/pr-files.svelte";

  let { change }: { change: FileChange } = $props();

  /** `count` additions or deletions, each count labelled for a screen reader. */
  const label = (count: number, one: string) => counted(count, one, `${one}s`);
</script>

{#if change.kind === "binary"}
  <span class="changes binary" title="Binary file">binary</span>
{:else}
  <span class="changes">
    <span
      class="added"
      role="img"
      aria-label={label(change.added, "addition")}
      title={label(change.added, "addition")}>+{grouped(change.added)}</span
    >
    <span
      class="removed"
      role="img"
      aria-label={label(change.removed, "deletion")}
      title={label(change.removed, "deletion")}>−{grouped(change.removed)}</span
    >
  </span>
{/if}

<style>
  .changes {
    display: inline-flex;
    align-items: baseline;
    gap: 4px;
    font-weight: normal;
    color: var(--fg-muted);
    white-space: nowrap;
  }
</style>
