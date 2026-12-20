<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import { composerView } from "$lib/state/composer-view";
  import { useUnsentDraft } from "$lib/state/draft-lifecycle.svelte";
  import {
    postComment,
    type CloseAction,
    type SavedCommentClose,
    type SavedUnsent,
  } from "$lib/state/item-write";
  import type { RepositoryState } from "$lib/state/repository-state.svelte";
  import { UnsentDraft } from "$lib/state/unsent-draft.svelte";
  import CloseItem from "./CloseItem.svelte";
  import CommentForm from "./CommentForm.svelte";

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
  const draft = new UnsentDraft(
    item,
    untrack(() => ({ repository, kind: "conversation" as const, number })),
    untrack(() => unsent),
    (saved) => onunsent?.(saved),
  );
  const cannotSend = $derived(composerView(draft, repositoryState, repository).cannotSend);

  onDestroy(useUnsentDraft(draft, () => unsent));

  async function post(close?: CloseAction): Promise<string | null> {
    return draft.send(!cannotSend, (body, revision, onChecking) =>
      close === undefined
        ? postComment(repository, number, body, revision, onChecking)
        : postComment(repository, number, body, revision, onChecking, close),
    );
  }
</script>

<CommentForm
  {draft}
  {repository}
  {kind}
  {number}
  {repositoryState}
  actionLabel="Send"
  onsend={() => void post()}
/>

<CloseItem
  {repository}
  {number}
  {kind}
  {open}
  {repositoryState}
  {pendingClose}
  comment={{ disabled: cannotSend, post }}
/>
