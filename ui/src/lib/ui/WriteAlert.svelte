<script lang="ts">
  import WriteRefusal from "./WriteRefusal.svelte";

  type AlertStatus =
    { kind: "refused"; message: string; resetsAt: string | null } | { kind: "uncertain"; message: string };

  // A refused or uncertain write with its message for assistive technology.
  let { status }: { status: AlertStatus } = $props();
</script>

<span role="alert"
  ><WriteRefusal
    message={status.message}
    resetsAt={status.kind === "refused" ? status.resetsAt : null}
  /></span
>
