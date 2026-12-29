<script lang="ts">
  import { untrack } from "svelte";
  import { SvelteSet } from "svelte/reactivity";
  import { counted } from "$lib/state/counted";
  import { openOnGitHub } from "$lib/state/browser";
  import { hasText } from "$lib/state/unsent-text";
  import type { SavedUnsent } from "$lib/state/item-write";
  import type {
    CommitReference,
    HiddenReason,
    IssueComment,
    IssueContent,
    IssueEvent,
    Reference,
  } from "$lib/state/issue-view.svelte";
  import type { PullRequestContent, Review, ReviewState, ThreadLine } from "$lib/state/pr-view.svelte";
  import type { RepositoryState } from "$lib/state/repository-state.svelte";
  import { REASONS } from "./hidden";
  import { followLink, linkTitle } from "./link-tooltip";
  import ItemEditComposer from "./ItemEditComposer.svelte";
  import PersonLink from "./PersonLink.svelte";
  import PostedCommentComposer from "./PostedCommentComposer.svelte";
  import RenderedHtml from "./RenderedHtml.svelte";
  import ReviewComposer from "./ReviewComposer.svelte";
  import ThreadAction from "./ThreadAction.svelte";
  import { threadPlace } from "./thread-place";
  import { stampOf } from "./time";
  import { ago } from "./workbench-row";

  // An Issue's or a PR's description, then its recent comments and events and a PR's Reviews in time order
  // (#156, #1067). A thread's place opens the thread in Files, given `onthread` (#184). The viewer's own
  // posted comment carries Edit, and an own submitted comment in a Review's thread carries it too
  // (#1327).
  let {
    content,
    now,
    onlink,
    onthread,
    onperson = () => {},
    repository,
    number,
    repositoryState,
    viewer,
    kind,
    postedEditUnsent,
    submittedEditUnsent,
    notePostedEditUnsent,
    itemTitle,
    itemUnsentTitle,
    itemUnsentBody,
    noteItemTitleUnsent,
    noteItemBodyUnsent,
    itemEditing,
    itemOriginalTitle,
    itemOriginalBody,
    onOpenItemEdit,
    onCloseItemEdit,
    diff,
    prState = "OPEN",
  }: {
    content: IssueContent | PullRequestContent;
    now: Date;
    onlink: (address: string) => void;
    onthread?: (id: string) => void;
    /** Fills the Inbox's search box with the search for a clicked name (#472). */
    onperson?: (login: string) => void;
    repository?: string | undefined;
    number?: number | undefined;
    repositoryState?: RepositoryState | undefined;
    /** The signed-in user, whose own posted comments carry Edit (#1327). */
    viewer?: string | null | undefined;
    /** The item's kind, for the Read-only fallback's link (#1327). */
    kind?: "issue" | "pull_request" | undefined;
    /** The saved edit state of posted comment `comment`, as the view holds it (#1327). */
    postedEditUnsent?: ((comment: string) => SavedUnsent | undefined) | undefined;
    /** The saved edit state of submitted comment `comment`, as the view holds it (#1327). */
    submittedEditUnsent?: ((comment: string) => SavedUnsent | undefined) | undefined;
    /** Keeps the saved state a posted-edit composer handed over (#1327). Submitted edits ride on
     * `diff`, whose composer hands their text to the Files tab's state (#1327). */
    notePostedEditUnsent?: ((comment: string, saved: SavedUnsent) => void) | undefined;
    /** The item's title as last read, which an item edit captures and compares against (#1328). */
    itemTitle?: string | undefined;
    /** The saved title edit state, as the view holds it (#1328). */
    itemUnsentTitle?: SavedUnsent | null | undefined;
    /** The saved description edit state, as the view holds it (#1328). */
    itemUnsentBody?: SavedUnsent | null | undefined;
    /** Keeps the saved state a title-edit composer handed over (#1328). */
    noteItemTitleUnsent?: ((saved: SavedUnsent) => void) | undefined;
    /** Keeps the saved state a description-edit composer handed over (#1328). */
    noteItemBodyUnsent?: ((saved: SavedUnsent) => void) | undefined;
    /** The open edit composer, held by the detail pane so title and body share one (#1328). */
    itemEditing?: "title" | "body" | undefined;
    /** The title when the edit began, held by the detail pane so a later refresh refuses the save (#1328). */
    itemOriginalTitle?: string | undefined;
    /** The description when the edit began, held the same way. */
    itemOriginalBody?: string | undefined;
    onOpenItemEdit?: ((mode: "title" | "body") => void) | undefined;
    onCloseItemEdit?: (() => void) | undefined;
    /** The Files tab's state, whose submitted-edit composer this Conversation shares (#1327). */
    diff?: import("$lib/state/pr-files.svelte").PrFilesState | undefined;
    prState?: "OPEN" | "CLOSED" | "MERGED";
  } = $props();

  // `key` is unique on this screen. `id` names the comment or Review through a read that brings more, which
  // moves each one's place.
  type Entry =
    | { kind: "comment"; key: string; id: string; at: string; comment: IssueComment }
    | { kind: "review"; key: string; id: string; at: string; review: Review }
    | { kind: "event"; key: string; at: string; event: IssueEvent };

  const entries = $derived.by((): Entry[] => {
    const comments = content.comments.map((comment, position): Entry => ({
      kind: "comment",
      key: `c${String(position)}`,
      id: `comment ${comment.author ?? ""} ${comment.created_at}`,
      at: comment.created_at,
      comment,
    }));
    const reviews = ("reviews" in content ? content.reviews : []).map((review, position): Entry => ({
      kind: "review",
      key: `r${String(position)}`,
      id: `review ${review.author ?? ""} ${review.submitted_at}`,
      at: review.submitted_at,
      review,
    }));
    const events = content.events.map((event, position): Entry => ({
      kind: "event",
      key: `e${String(position)}`,
      at: event.created_at,
      event,
    }));
    return [...comments, ...reviews, ...events].sort(
      (one, other) => Date.parse(one.at) - Date.parse(other.at),
    );
  });
  const earlierReviews = $derived("earlier_reviews" in content ? content.earlier_reviews : 0);

  /** The hidden comments and Reviews the user opened, by their entry's `id`. */
  const opened = new SvelteSet<string>();
  const toggle = (id: string) => {
    if (!opened.delete(id)) opened.add(id);
  };

  /** The posted comment whose edit composer is open, with its text when editing began (#1327). */
  let editingPosted = $state<{ comment: string; original: string }>();
  const readOnly = $derived((repositoryState?.read_only.length ?? 0) > 0);
  /** Whether `author` is the signed-in user (#1327). */
  const own = (author: string | null) =>
    viewer != null && author !== null && author.toLowerCase() === viewer.toLowerCase();
  /** Opens this item on GitHub; its callers render only where `repository`, `number` and `kind` are
   * set, and pass the narrowed values (#1327). */
  function openGitHubItem(target: string, itemKind: "issue" | "pull_request", itemNumber: number) {
    void openOnGitHub(target, { kind: itemKind, number: itemNumber });
  }
  /** The submitted opening comment whose edit composer is open here, in a Review's thread (#1327).
   * Kept in step with `diff`'s open submitted edit, which is the same edit on the Files tab. */
  let editingSubmitted = $state<{ comment: string; original: string }>();
  /** Opens submitted `comment`'s edit here and on the Files tab, so the two panes share one open edit
   * (#1327). Opening it closes a posted edit open here, as the Files tab keeps one composer at a time.
   * `thread` is the thread the comment opens, carried so the Files tab finds its place even when the
   * comment is past the threads' loaded comments (#1348). */
  function openSubmittedEdit(
    files: import("$lib/state/pr-files.svelte").PrFilesState,
    comment: string,
    original: string,
    readOnly: boolean,
    thread?: string,
  ) {
    editingPosted = undefined;
    editingSubmitted = { comment, original };
    files.openSubmittedEdit(
      comment,
      original,
      readOnly,
      thread === undefined ? undefined : { thread, at: 0 },
    );
  }
  /** Closes the submitted edit opened here, and the Files tab's, which is the same edit (#1327). */
  function closeSubmittedEdit(files: import("$lib/state/pr-files.svelte").PrFilesState) {
    editingSubmitted = undefined;
    files.closeSubmittedEdit();
  }
  /** Opens posted `comment`'s edit here and closes the submitted edit, here and on the Files tab, so
   * the two panes share one open edit (#1327). */
  function openPostedEdit(comment: string, original: string) {
    editingSubmitted = undefined;
    diff?.closeSubmittedEdit();
    editingPosted = { comment, original };
  }

  // The description edit's originals come from the pane's session, captured when the edit first
  // opened (#1328), so a refresh between opening on the title and switching here still refuses the
  // save instead of quietly moving the target.
  /** Whether an item edit may open here: GitHub lets the user edit, or saved text remains under
   * Read-only (#1328). */
  const canEditItem = $derived(
    content.can_edit === true || (readOnly && (hasText(itemUnsentTitle) || hasText(itemUnsentBody))),
  );
  const hasItemText = $derived(hasText(itemUnsentTitle) || hasText(itemUnsentBody));

  /** The open posted edit when no shown entry holds its comment, so this renders it itself: a refresh
   * that drops the comment keeps the composer, with Save refused, instead of losing it (#1327). */
  const orphanPostedEdit = $derived.by(() => {
    const edit = editingPosted;
    if (edit === undefined) return undefined;
    const shown = entries.some((entry) => entry.kind === "comment" && entry.comment.node === edit.comment);
    return shown ? undefined : edit;
  });
  /** The open submitted edit here when no shown thread holds its comment, as the Files tab's orphan is
   * (#1327). */
  const orphanSubmittedEdit = $derived.by(() => {
    const edit = editingSubmitted;
    if (edit === undefined) return undefined;
    const shown = entries.some(
      (entry) =>
        entry.kind === "review" &&
        entry.review.threads.some((thread) => thread.opening_comment?.posted === edit.comment),
    );
    return shown ? undefined : edit;
  });
  /** Picks up the Files tab's open submitted edit when this pane mounts, since the tabs unmount each
   * other (#1327). A posted edit open here gives way to it, as one composer at a time holds (#1327).
   * Only the first sighting counts: after that the two panes stay in step through their own opens and
   * closes. Read untracked, so the effect does not re-run when this pane's own opens change. */
  let sawFilesEdit = false;
  $effect(() => {
    untrack(() => {
      const open = diff?.editSubmitted;
      if (open === undefined || sawFilesEdit) return;
      sawFilesEdit = true;
      editingPosted = undefined;
      editingSubmitted = { comment: open.comment, original: open.original };
    });
  });

  /** A count of what only GitHub holds yet, in words: "1 earlier comment is on GitHub." */
  const earlierWords = (count: number, one: string, many: string) =>
    `${counted(count, one, many)} ${count === 1 ? "is" : "are"} on GitHub.`;
  const earlierComments = (count: number) => earlierWords(count, "earlier comment", "earlier comments");
  const earlierEvents = (count: number) => earlierWords(count, "earlier event", "earlier events");

  const DID: Record<ReviewState, string> = {
    APPROVED: "approved",
    CHANGES_REQUESTED: "requested changes",
    COMMENTED: "reviewed",
    DISMISSED: "reviewed",
    PENDING: "has a pending Review",
  };
  /** What follows a Review's state chip: the commit it reviewed, whether it was dismissed, and when. */
  const reviewRest = (review: Review) => {
    const at = review.commit === null ? "" : ` at ${review.commit.slice(0, 7)}`;
    const dismissed = review.state === "DISMISSED" ? ", since dismissed" : "";
    return `${at}${dismissed} · ${ago(review.submitted_at, now)}`;
  };

  /** The file, and the line the thread is on, or began on once the code under it changed. */
  const place = ({ path, subject }: ThreadLine) => threadPlace(path, subject);
  const replies = (count: number) => counted(count, "reply", "replies");
</script>

<!-- eslint-disable svelte/no-navigation-without-resolve -- The links open in the system browser through
     followLink, and none moves the window. -->

{#snippet body(id: string, html: string, hidden: HiddenReason | null)}
  {#if hidden === null}
    <RenderedHtml {html} {onlink} />
  {:else}
    <button class="link fold" aria-expanded={opened.has(id)} onclick={() => toggle(id)}
      >{REASONS[hidden]}</button
    >
    {#if opened.has(id)}
      <RenderedHtml {html} {onlink} />
    {/if}
  {/if}
{/snippet}

<!-- A Review's author, its state as a chip, then the rest: the words read as one line, as before. -->
{#snippet reviewLine(review: Review)}<b
    >{#if review.author}<PersonLink login={review.author} onopen={onperson} />{:else}deleted user{/if}</b
  >
  <span class={["chip", review.state.toLowerCase()]}>{DID[review.state]}</span><span
    class="muted"
    title={stampOf(review.submitted_at)}>{reviewRest(review)}</span
  >{/snippet}

<!-- A PR or an Issue an event names, as the number that opens it and the title it has. -->
{#snippet reference({ repository, number, title, url }: Reference)}
  <a
    href={url}
    title={linkTitle(url)}
    onclick={(e) => followLink(e, onlink)}
    onauxclick={(e) => {
      // A middle click follows it too, as any link in a description does.
      if (e.button === 1) followLink(e, onlink);
    }}>{`${repository}#${String(number)}`}</a
  >{` ${title}`}
{/snippet}

<!-- A commit an event names: its short SHA, which opens it, then the first line of its message. -->
{#snippet commit({ sha, message, url }: CommitReference)}
  <a
    href={url}
    title={linkTitle(url)}
    onclick={(e) => followLink(e, onlink)}
    onauxclick={(e) => {
      if (e.button === 1) followLink(e, onlink);
    }}>{sha}</a
  >{` ${message}`}
{/snippet}

<!-- One event between the comments, in one line: who, what, and how long ago, with the date in its
     tooltip. A close says whether it was completed or not planned, a rename gives the title it had, a label
     event names the label, and an assignment the assignee (#1067). -->
{#snippet eventLine(event: IssueEvent)}
  <b>{event.actor ?? "deleted user"}</b>
  {#if event.kind === "cross-referenced"}
    mentioned this in {@render reference(event.reference)}
  {:else if event.kind === "referenced"}
    added a commit that references this: {@render commit(event.commit)}
  {:else if event.kind === "connected"}
    connected this to {@render reference(event.reference)}
  {:else if event.kind === "disconnected"}
    disconnected this from {@render reference(event.reference)}
  {:else if event.kind === "labeled"}
    <span>{`added the ${event.label} label`}</span>
  {:else if event.kind === "unlabeled"}
    <span>{`removed the ${event.label} label`}</span>
  {:else if event.kind === "assigned"}
    <span>{`assigned ${event.assignee ?? "deleted user"}`}</span>
  {:else if event.kind === "unassigned"}
    <span>{`unassigned ${event.assignee ?? "deleted user"}`}</span>
  {:else if event.kind === "closed"}
    {event.completed ? "closed this as completed" : "closed this as not planned"}
  {:else if event.kind === "reopened"}
    reopened this
  {:else}
    <span>{`renamed this from "${event.previous_title}"`}</span>
  {/if}
  <span class="muted" title={stampOf(event.created_at)}>{` · ${ago(event.created_at, now)}`}</span>
{/snippet}

<div class="conversation">
  {#if orphanPostedEdit !== undefined && repository !== undefined && number !== undefined && kind !== undefined}
    <div class="edit orphan" style="padding: 4px 12px">
      {#key orphanPostedEdit.comment}
        <PostedCommentComposer
          {repository}
          {number}
          {kind}
          comment={orphanPostedEdit.comment}
          original={orphanPostedEdit.original}
          commentBody={undefined}
          {repositoryState}
          unsent={postedEditUnsent?.(orphanPostedEdit.comment)}
          onunsent={(comment, saved) => notePostedEditUnsent?.(comment, saved)}
          onclose={() => {
            editingPosted = undefined;
          }}
        />
      {/key}
    </div>
  {/if}
  {#if orphanSubmittedEdit !== undefined && diff !== undefined}
    <div class="orphan-submitted">
      {#key orphanSubmittedEdit.comment}
        <ReviewComposer
          {diff}
          target={{
            kind: "submitted_edit" as const,
            comment: orphanSubmittedEdit.comment,
            original: orphanSubmittedEdit.original,
          }}
          {repositoryState}
          state={prState}
          onclose={() => closeSubmittedEdit(diff)}
        />
      {/key}
    </div>
  {/if}
  <h3>
    Description
    {#if itemEditing !== "body" && canEditItem && !readOnly}
      <button type="button" class="link edit-open" onclick={() => onOpenItemEdit?.("body")}>Edit</button>
    {:else if itemEditing !== "body" && readOnly && hasItemText}
      <button type="button" class="link edit-open" onclick={() => onOpenItemEdit?.("body")}>Edit</button>
    {:else if itemEditing !== "body" && readOnly && canEditItem}
      <button
        type="button"
        class="link edit-open"
        onclick={() =>
          repository !== undefined &&
          number !== undefined &&
          kind !== undefined &&
          openGitHubItem(repository, kind, number)}>Open on GitHub to edit</button
      >
    {/if}
  </h3>
  {#if itemEditing === "body" && itemOriginalTitle !== undefined && itemOriginalBody !== undefined && repository !== undefined && number !== undefined && kind !== undefined && itemTitle !== undefined}
    <ItemEditComposer
      {repository}
      {number}
      {kind}
      mode="body"
      currentTitle={itemTitle}
      currentBody={content.body}
      originalTitle={itemOriginalTitle}
      originalBody={itemOriginalBody}
      {repositoryState}
      unsentTitle={itemUnsentTitle ?? null}
      unsentBody={itemUnsentBody ?? null}
      onunsentTitle={(saved) => noteItemTitleUnsent?.(saved)}
      onunsentBody={(saved) => noteItemBodyUnsent?.(saved)}
      onclose={() => onCloseItemEdit?.()}
    />
  {:else}
    <div class="post">
      {#if content.body_html === ""}
        <p class="muted">No description.</p>
      {:else}
        <RenderedHtml html={content.body_html} {onlink} />
      {/if}
    </div>
  {/if}
  {#if content.earlier_comments > 0}
    <p class="by">{earlierComments(content.earlier_comments)}</p>
  {/if}
  {#if content.earlier_events > 0}
    <p class="by">{earlierEvents(content.earlier_events)}</p>
  {/if}
  {#if earlierReviews > 0}
    <!-- Some of them may only have replied in threads, which GitHub doesn't show as Reviews. -->
    <p class="by">Older Reviews are on GitHub.</p>
  {/if}
  {#each entries as entry (entry.key)}
    {#if entry.kind === "comment"}
      {@const editingHere =
        editingPosted !== undefined &&
        entry.comment.node !== null &&
        entry.comment.node !== undefined &&
        editingPosted.comment === entry.comment.node}
      <article>
        <header>
          <b
            >{#if entry.comment.author}<PersonLink
                login={entry.comment.author}
                onopen={onperson}
              />{:else}deleted user{/if}</b
          ><span class="muted" title={stampOf(entry.comment.created_at)}
            >{` · ${ago(entry.comment.created_at, now)}`}</span
          >
        </header>
        {#if editingHere && editingPosted !== undefined && repository !== undefined && number !== undefined && kind !== undefined && entry.comment.node != null}
          <div class="edit" style="padding: 4px 12px">
            <PostedCommentComposer
              {repository}
              {number}
              {kind}
              comment={entry.comment.node}
              original={editingPosted.original}
              commentBody={entry.comment.body}
              {repositoryState}
              unsent={postedEditUnsent?.(entry.comment.node)}
              onunsent={(comment, saved) => notePostedEditUnsent?.(comment, saved)}
              onclose={() => {
                editingPosted = undefined;
              }}
            />
          </div>
        {:else}
          <div class="body">{@render body(entry.id, entry.comment.body_html, entry.comment.hidden)}</div>
          {#if own(entry.comment.author) && entry.comment.node != null && repository !== undefined && number !== undefined && kind !== undefined}
            <div class="post-actions">
              {#if readOnly}
                {#if hasText(postedEditUnsent?.(entry.comment.node))}
                  <button
                    type="button"
                    class="link edit-open"
                    onclick={() => openPostedEdit(entry.comment.node as string, entry.comment.body)}
                    >Edit</button
                  >
                {/if}
                <button
                  type="button"
                  class="link edit-open"
                  onclick={() => openGitHubItem(repository!, kind!, number!)}>Open on GitHub to edit</button
                >
              {:else}
                <button
                  type="button"
                  class="link edit-open"
                  onclick={() => openPostedEdit(entry.comment.node as string, entry.comment.body)}
                  >Edit</button
                >
              {/if}
            </div>
          {/if}
        {/if}
      </article>
    {:else if entry.kind === "event"}
      <p class="event">{@render eventLine(entry.event)}</p>
    {:else if entry.review.body_html === "" && entry.review.threads.length === 0}
      <p class="review">{@render reviewLine(entry.review)}</p>
    {:else}
      <article>
        <header>{@render reviewLine(entry.review)}</header>
        {#if entry.review.body_html !== ""}
          <div class="body">{@render body(entry.id, entry.review.body_html, entry.review.hidden)}</div>
        {/if}
        <ul class="threads">
          {#each entry.review.threads as thread, position (`${thread.id}:${String(position)}`)}
            <li>
              {#if onthread}
                <button class="place" onclick={() => onthread(thread.id)}><code>{place(thread)}</code></button
                >
              {:else}
                <code class="place">{place(thread)}</code>
              {/if}
              {#if thread.opening.kind === "words"}
                <span>{thread.opening.words}</span>
              {:else}
                <span class="by">{REASONS[thread.opening.reason]}</span>
              {/if}
              {#if thread.replies > 0}
                <span class="by">{replies(thread.replies)}</span>
              {/if}
              {#if thread.resolution === "resolved"}
                <span class="chip">Resolved</span>
              {/if}
              {#if thread.anchor === "outdated"}
                <span class="chip">Outdated</span>
              {/if}
              <ThreadAction
                {repository}
                {number}
                thread={thread.id}
                action={thread.action}
                {repositoryState}
              />
            </li>
            {#if editingSubmitted !== undefined && thread.opening_comment?.posted === editingSubmitted.comment && diff !== undefined}
              <li class="edit-row">
                <ReviewComposer
                  {diff}
                  target={{
                    kind: "submitted_edit" as const,
                    comment: editingSubmitted.comment,
                    original: editingSubmitted.original,
                  }}
                  {repositoryState}
                  state={prState}
                  onclose={() => closeSubmittedEdit(diff)}
                />
              </li>
            {/if}
            {#if thread.opening_comment !== undefined && thread.opening_comment !== null && thread.opening_comment.posted != null && diff !== undefined && diff.isOwnSubmitted(thread.opening_comment) && editingSubmitted?.comment !== thread.opening_comment.posted}
              {@const opening = thread.opening_comment}
              <li class="post-actions-row">
                {#if readOnly}
                  {#if hasText(submittedEditUnsent?.(opening.posted as string))}
                    <button
                      type="button"
                      class="link edit-open"
                      onclick={() =>
                        openSubmittedEdit(diff, opening.posted as string, opening.body, true, thread.id)}
                      >Edit</button
                    >
                  {/if}
                  <button
                    type="button"
                    class="link edit-open"
                    onclick={() => openGitHubItem(repository!, kind!, number!)}>Open on GitHub to edit</button
                  >
                {:else}
                  <button
                    type="button"
                    class="link edit-open"
                    onclick={() =>
                      openSubmittedEdit(diff, opening.posted as string, opening.body, false, thread.id)}
                    >Edit</button
                  >
                {/if}
              </li>
            {/if}
          {/each}
        </ul>
      </article>
    {/if}
  {/each}
</div>

<style>
  /* Lines stay short enough to read in a wide window. */
  .conversation {
    max-width: 860px;
  }

  /* An orphaned edit composer above the Conversation, where no entry holds its comment (#1327). */
  .orphan-submitted {
    margin: 0 12px;
  }

  h3 {
    margin: 18px 0 6px;
    font-size: 13px;
  }

  .by {
    font-size: 12px;
    margin: 4px 0;
    color: var(--fg-muted);
  }

  .muted {
    color: var(--fg-muted);
  }

  /* The description, each comment and each Review with a body: a box with a header on the panel colour. */
  .post,
  article {
    margin: 10px 0;
    border: 1px solid var(--border);
    border-radius: 6px;
  }

  .post,
  .body {
    padding: 4px 12px;
  }

  header {
    padding: 6px 12px;
    font-size: 13px;
    background: var(--bg-chrome);
    border-bottom: 1px solid var(--border);
    border-radius: 6px 6px 0 0;
  }

  /* A Review with nothing to show but its state. */
  .review {
    margin: 10px 0;
    padding: 0 12px;
    font-size: 13px;
  }

  /* One event between the comments, on a line of its own. */
  .event {
    margin: 6px 0;
    font-size: 12px;
    color: var(--fg-muted);
  }

  .event b {
    font-weight: 600;
    color: var(--fg);
  }

  .event a {
    color: var(--accent);
  }

  .chip.approved {
    color: var(--state-open);
  }

  .chip.changes_requested {
    color: var(--danger);
  }

  .fold {
    display: block;
    font-size: 12px;
    margin: 4px 0;
    color: var(--fg-muted);
  }

  .threads {
    list-style: none;
    margin: 4px 0 8px;
    padding: 0 12px;
  }

  .threads li {
    display: flex;
    gap: 8px;
    font-size: 12px;
    overflow: hidden;
    white-space: nowrap;
  }

  .threads li > span {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* The thread's action keeps its width, as the chips do. */
  .threads li > :global(.thread-action) {
    flex: none;
    overflow: visible;
  }

  .place,
  .chip {
    flex: none;
  }

  /* A thread's place opens it in Files, and looks like a link. */
  button.place {
    all: unset;
    flex: none;
    cursor: pointer;
    text-decoration: underline;
  }

  button.place:focus-visible {
    outline: 1px solid currentColor;
  }

  /* The viewer's own posted comment's Edit, at the foot of its box (#1327). */
  .post-actions {
    display: flex;
    gap: 8px;
    padding: 4px 12px 8px;
    font-size: 12px;
  }

  /* The composer that replaces a comment while it is edited, at the comment's place (#1327). */
  .edit {
    padding: 4px 12px;
  }

  /* A submitted comment's edit composer in a Review's thread row, and its Edit row (#1327). */
  .threads li.edit-row {
    display: block;
    white-space: normal;
    overflow: visible;
    padding: 4px 0;
  }

  .threads li.post-actions-row {
    white-space: normal;
    overflow: visible;
    padding-bottom: 4px;
    font-size: 12px;
  }

  .edit-open {
    font-size: 12px;
  }
</style>
