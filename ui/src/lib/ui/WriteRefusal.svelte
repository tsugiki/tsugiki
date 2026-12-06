<script lang="ts">
  import { stampOf } from "./time";

  let { message, resetsAt = null }: { message: string; resetsAt?: string | null | undefined } = $props();
</script>

<span>{message}</span>
{#if resetsAt}
  Try again after <time datetime={resetsAt}>{stampOf(resetsAt)}</time>.
{/if}
