<!-- The title's Edit button and its composer (#1328): shown while the viewer may edit the item, or
     saved edit text can reopen it on a Read-only Repository. `canEdit` says which; on such a
     Repository with nothing saved, it offers GitHub itself instead. -->
<script lang="ts">
  import { openOnGitHub } from "$lib/state/browser";
  import type { ItemEditSession } from "$lib/state/item-edit-session.svelte";
  import type { RepositoryState } from "$lib/state/repository-state.svelte";
  import type { SavedUnsent } from "$lib/state/item-write";
  import ItemEditComposer from "./ItemEditComposer.svelte";

  let {
    repository,
    number,
    kind,
    canEdit,
    canOpenGitHub = false,
    itemEdit,
    currentTitle,
    currentBody,
    repositoryState,
    unsentTitle,
    unsentBody,
    onunsentTitle,
    onunsentBody,
    onopen,
    onclose,
  }: {
    repository: string;
    number: number;
    kind: "issue" | "pull_request";
    /** Whether the title's Edit shows. */
    canEdit: boolean;
    /** Whether, on a Read-only Repository with nothing saved, the title offers GitHub instead. */
    canOpenGitHub?: boolean | undefined;
    /** The pane's item-edit state: which composer is open, and the texts it began with. */
    itemEdit: ItemEditSession;
    /** The title and description as last read. */
    currentTitle: string;
    currentBody: string;
    repositoryState?: RepositoryState | undefined;
    unsentTitle: SavedUnsent | null;
    unsentBody: SavedUnsent | null;
    onunsentTitle: (saved: SavedUnsent) => void;
    onunsentBody: (saved: SavedUnsent) => void;
    onopen: () => void;
    onclose: () => void;
  } = $props();
</script>

{#if itemEdit.editing !== "title" && canEdit}
  <button type="button" class="link edit-title" onclick={onopen}>Edit</button>
{:else if itemEdit.editing !== "title" && canOpenGitHub}
  <button
    type="button"
    class="link edit-title"
    onclick={() => void openOnGitHub(repository, { kind, number })}>Open on GitHub to edit</button
  >
{/if}
{#if itemEdit.editing === "title" && itemEdit.titleOriginal !== undefined && itemEdit.bodyOriginal !== undefined}
  <ItemEditComposer
    {repository}
    {number}
    {kind}
    mode="title"
    {currentTitle}
    {currentBody}
    originalTitle={itemEdit.titleOriginal}
    originalBody={itemEdit.bodyOriginal}
    {repositoryState}
    {unsentTitle}
    {unsentBody}
    {onunsentTitle}
    {onunsentBody}
    {onclose}
  />
{/if}
