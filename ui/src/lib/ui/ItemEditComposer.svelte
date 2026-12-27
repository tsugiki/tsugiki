<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import { commentSize } from "$lib/state/comment-size";
  import { composerView } from "$lib/state/composer-view";
  import { composerKeydown, useUnsentDraft } from "$lib/state/draft-lifecycle.svelte";
  import { updateItem, type SavedUnsent } from "$lib/state/item-write";
  import type { RepositoryState } from "$lib/state/repository-state.svelte";
  import { UnsentDraft } from "$lib/state/unsent-draft.svelte";
  import { normalizedDraft } from "$lib/state/unsent-text";
  import CommentForm from "./CommentForm.svelte";

  // Editing an item's title and description (#1328): one send carries both, so this composer holds both
  // drafts. The field beside the mode's own stays editable in the same form. `reason` names a title or
  // description that changed on GitHub since the edit began, and keeps the text editable.
  let {
    repository,
    number,
    kind,
    mode,
    currentTitle,
    currentBody,
    originalTitle,
    originalBody,
    repositoryState,
    unsentTitle = null,
    unsentBody = null,
    onunsentTitle,
    onunsentBody,
    onclose,
  }: {
    repository: string;
    number: number;
    kind: "issue" | "pull_request";
    mode: "title" | "body";
    /** The item's title as last read, which says whether GitHub still holds `originalTitle`. */
    currentTitle: string;
    /** The item's description as last read, which says whether GitHub still holds `originalBody`. */
    currentBody: string;
    /** The title when the edit began. */
    originalTitle: string;
    /** The description when the edit began. */
    originalBody: string;
    repositoryState?: RepositoryState | undefined;
    unsentTitle?: SavedUnsent | null | undefined;
    unsentBody?: SavedUnsent | null | undefined;
    onunsentTitle?: (saved: SavedUnsent) => void;
    onunsentBody?: (saved: SavedUnsent) => void;
    onclose: () => void;
  } = $props();

  const titleId = untrack(() => `item_title:${repository.toLowerCase()}#${String(number)}`);
  const bodyId = untrack(() => `item_body:${repository.toLowerCase()}#${String(number)}`);
  const titleDraft = new UnsentDraft(
    titleId,
    untrack(() => ({ repository, kind: "item_title" as const, number })),
    untrack(() => unsentTitle),
    (saved) => onunsentTitle?.(saved),
    untrack(() => originalTitle),
  );
  const bodyDraft = new UnsentDraft(
    bodyId,
    untrack(() => ({ repository, kind: "item_body" as const, number })),
    untrack(() => unsentBody),
    (saved) => onunsentBody?.(saved),
    untrack(() => originalBody),
  );
  const titleView = $derived(composerView(titleDraft, repositoryState, repository));
  const bodyView = $derived(composerView(bodyDraft, repositoryState, repository));
  const formDraft = mode === "title" ? titleDraft : bodyDraft;
  const otherDraft = mode === "title" ? bodyDraft : titleDraft;
  const formView = $derived(mode === "title" ? titleView : bodyView);
  const otherView = $derived(mode === "title" ? bodyView : titleView);

  const changed = $derived(
    normalizedDraft(currentTitle) !== normalizedDraft(originalTitle)
      ? "This item's title has changed on GitHub since you opened it. Your edit is kept; reopen the item to see the change."
      : normalizedDraft(currentBody) !== normalizedDraft(originalBody)
        ? "This item's description has changed on GitHub since you opened it. Your edit is kept; reopen the item to see the change."
        : undefined,
  );
  const emptyTitle = $derived(titleDraft.body.trim() === "");
  const size = $derived(commentSize(bodyDraft.body));
  const bodyTooLong = $derived(size.kind === "over");
  const reason = $derived(
    changed ??
      (emptyTitle
        ? "Write a title before saving."
        : bodyTooLong && mode === "title" && size.kind === "over"
          ? size.message
          : undefined),
  );
  const allowed = $derived(
    !formView.locked &&
      !otherView.locked &&
      !formView.readOnly &&
      !formView.offline &&
      !bodyTooLong &&
      !emptyTitle &&
      reason === undefined,
  );

  onDestroy(useUnsentDraft(titleDraft, () => unsentTitle));
  onDestroy(useUnsentDraft(bodyDraft, () => unsentBody));

  async function send() {
    if (!allowed) return;
    if (titleDraft.revision === 0) titleDraft.revision = 1;
    if (bodyDraft.revision === 0) bodyDraft.revision = 1;
    await Promise.all([titleDraft.flushSave(), bodyDraft.flushSave()]);
    const data = await formDraft.send(true, (_submitted, _revision, onChecking) =>
      updateItem(
        {
          repository,
          number,
          original_title: originalTitle,
          original_body: originalBody,
          title: titleDraft.body,
          body: bodyDraft.body,
          title_revision: titleDraft.revision,
          body_revision: bodyDraft.revision,
        },
        onChecking,
      ),
    );
    if (data !== null) onclose();
  }

  function cancel() {
    if (titleDraft.status.kind === "sending" || titleDraft.status.kind === "checking") return;
    if (bodyDraft.status.kind === "sending" || bodyDraft.status.kind === "checking") return;
    void Promise.all([titleDraft.flushSave(), bodyDraft.flushSave()]);
    onclose();
  }

  const keydown = composerKeydown({ send: () => void send(), cancel });

  function editedOther(value: string) {
    otherDraft.body = value;
    otherDraft.edited();
  }

  function cleared() {
    void otherDraft.clear();
    onclose();
  }
</script>

{#if mode === "title"}
  <CommentForm
    draft={titleDraft}
    {repository}
    {kind}
    {number}
    {repositoryState}
    ariaLabel="Edit title"
    label="Title"
    focus
    singleLine
    forceShow={bodyDraft.body !== ""}
    copyText={titleDraft.body}
    {keydown}
    uncertainStatus
    actionLabel="Save"
    {reason}
    submitDisabled={!allowed}
    onsend={() => void send()}
    oncancel={cancel}
    oncleared={cleared}
  >
    <label>
      <span>Description</span>
      <textarea
        value={bodyDraft.body}
        rows={4}
        readonly={formView.locked || bodyView.locked || bodyView.readOnly}
        oninput={(event) => {
          if (formView.locked || bodyView.locked || bodyView.readOnly) {
            event.currentTarget.value = bodyDraft.body;
            return;
          }
          editedOther(event.currentTarget.value);
        }}
        onblur={() => void bodyDraft.flushSave()}></textarea>
    </label>
  </CommentForm>
{:else}
  <CommentForm
    draft={bodyDraft}
    {repository}
    {kind}
    {number}
    {repositoryState}
    ariaLabel="Edit description"
    label="Description"
    focus
    forceShow={titleDraft.body !== ""}
    copyText={bodyDraft.body}
    {keydown}
    uncertainStatus
    actionLabel="Save"
    {reason}
    submitDisabled={!allowed}
    onsend={() => void send()}
    oncancel={cancel}
    oncleared={cleared}
  >
    <label>
      <span>Title</span>
      <input
        type="text"
        value={titleDraft.body}
        readonly={formView.locked || titleView.locked || titleView.readOnly}
        oninput={(event) => {
          if (formView.locked || titleView.locked || titleView.readOnly) {
            event.currentTarget.value = titleDraft.body;
            return;
          }
          editedOther(event.currentTarget.value);
        }}
        onblur={() => void titleDraft.flushSave()}
      />
    </label>
  </CommentForm>
{/if}
