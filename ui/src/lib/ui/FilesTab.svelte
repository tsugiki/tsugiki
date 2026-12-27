<!-- A PR's Files tab: its diff, or what it waits for, the mirror's clone or the PR's commits. A clone that
     waits for the user to say where the mirror gets its objects asks it here (#311). When the PR has moved
     on since the mirror's copy, the diff before shows while the mirror fetches the newer one, with its
     threads held back and counted (#185). A fetch of the PR's head that fails says why, and so does one that
     leaves GitHub's ref somewhere else or finds none, and "Try again" asks the core once more, which hands
     the head to the mirror again (#233, #213). A PR whose head only its Conversation names says why that
     read failed, in the Conversation tab's words (#782). While GitHub can't be reached, the mirror holds
     back git, and the tab says the PR's commits or the mirror's clone come once GitHub answers (#390).
     Ctrl+F opens a search over the diff's rows (#186). The header's switch, "All files | One file", fills
     the mode on show and switches to the other, and one file at a time a bar says which file shows, "‹ 12 of
     48 ›" and its path (#605, #775). Beside the switch, Go to definition says it searches, or for a moment
     that it found nothing (#444). A definition in a file the PR doesn't change opens the file view over the
     tab (#453). A split Definition peek shows below the diff, which stays where it was (#459). -->
<script lang="ts">
  import type { RepositoryState } from "$lib/state/repository-state.svelte";
  import type { PrState } from "$lib/state/workbench.svelte";
  import type { FilesMode, Page, PrFilesState, Unfetched } from "$lib/state/pr-files.svelte";
  import DiffRows from "./DiffRows.svelte";
  import FileView from "./FileView.svelte";
  import FindBar from "./FindBar.svelte";
  import { currentOs, withKey } from "./keys";
  import MirrorQuestion from "./MirrorQuestion.svelte";
  import ReviewComposer from "./ReviewComposer.svelte";
  import SplitPeek from "./SplitPeek.svelte";
  import { cloningWords } from "./synced";
  import { PR_UNREAD } from "./unread-words";

  let {
    files,
    now,
    onlink,
    onperson,
    repositoryState,
    state: prState = "OPEN",
  }: {
    files: PrFilesState;
    now: Date;
    onlink: (address: string) => void;
    /** Fills the Inbox's search box with the search for a clicked name (#472). */
    onperson: (login: string) => void;
    repositoryState?: RepositoryState | undefined;
    state?: PrState | undefined;
  } = $props();

  /** A commit's short name, as GitHub shows it. */
  const short = (commit: string) => commit.slice(0, 7);
  const waiting = (count: number) =>
    count === 1 ? "1 thread waits for it." : `${String(count)} threads wait for it.`;
  /** git's words for why a fetch failed, in brackets, or nothing if it said none. */
  const because = (words: string) => (words === "" ? "" : ` (${words})`);
  /** The tab's words for the reason the mirror lacks the PR's head, `head` being how the tab names it.
   * GitHub's ref can be behind the head the last sync stored, or past it after a force-push, so these words
   * claim neither. */
  const unfetchedWords = (why: Unfetched, head: string, git: string) => {
    switch (why.kind) {
      case "git":
        return `${git}${because(why.words)}.`;
      case "behind":
        return `GitHub's copy of this PR's branch isn't at ${head}.`;
      case "not_on_github":
        return "GitHub has no copy of this PR's branch.";
    }
  };
  const os = currentOs();
  const orphanEdit = $derived(files.orphanEdit);
  const orphanSubmittedEdit = $derived(files.orphanSubmittedEdit);
  const orphanStranded = $derived(files.orphanStranded);
  /** The bar's words for `page`: where its file comes among the files, and its path, or what it shows. */
  const pageWords = (page: Page) => {
    const counted = files.pages.counted(page);
    if (counted !== undefined)
      return { count: `${String(counted.at)} of ${String(counted.count)}`, path: counted.path };
    return { count: "", path: page.kind === "news" ? "NEWS entries" : "On files no longer in the diff" };
  };
</script>

<!-- The bar's button for the file before or after the one on show. -->
{#snippet stepper(page: Page, by: 1 | -1)}
  {@const [name, action, arrow] =
    by === 1
      ? (["Next file", "next_file", "›"] as const)
      : (["Previous file", "previous_file", "‹"] as const)}
  <button
    type="button"
    aria-label={name}
    title={withKey(name, action, os)}
    disabled={files.pages.step(page, by) === undefined}
    onclick={() => {
      files.nextFile(by);
    }}>{arrow}</button
  >
{/snippet}

<!-- The switch's segment for `mode`. The one on show is filled and a click on it does nothing; the other
     switches to its mode, and its tooltip names the key that does the same. -->
{#snippet segment(mode: FilesMode, name: string)}
  {@const on = files.mode === mode}
  <button
    type="button"
    aria-pressed={on}
    title={on ? undefined : withKey(name, "toggle_files_mode", os)}
    onclick={() => {
      files.showMode(mode);
    }}>{name}</button
  >
{/snippet}

<!-- The file view covers the tab, which takes no focus and no keys under it, and leaves the tree a screen
     reader reads. -->
<div class="covered" inert={files.fileView !== undefined}>
  {#if files.error}
    <p role="alert">{`Tsugiki can't show this PR's files: ${files.error}`}</p>
  {/if}
  {#if files.view?.state === "asking"}
    <MirrorQuestion repository={files.repository} />
  {:else if files.view?.state === "cloning"}
    {#if files.mirror?.state === "offline"}
      <p class="waiting" role="status">{`Cloning ${files.repository} starts once GitHub answers.`}</p>
    {:else}
      <p class="waiting">{cloningWords(files.cloning) ?? "Cloning the Repository's mirror…"}</p>
    {/if}
  {:else if files.view?.state === "fetching" || files.view?.state === "finding_head"}
    {#if files.waitsForNetwork}
      <p class="waiting" role="status">The PR's commits come once GitHub answers.</p>
    {:else if files.unfetched !== undefined}
      <p class="waiting" role="alert">
        {unfetchedWords(
          files.unfetched,
          "the commit Tsugiki last synced",
          "Tsugiki couldn't fetch the PR's commits",
        )}
        <button onclick={() => void files.ask()}>Try again</button>
      </p>
    {:else}
      <p class="waiting">Fetching the PR's commits…</p>
    {/if}
  {:else if files.view?.state === "unread"}
    <!-- The session reads the PR on screen again each minute, so there's no Try again, as on the
         Conversation tab. -->
    <p class="waiting" role="alert">{PR_UNREAD[files.view.why]}</p>
  {:else if files.view?.state === "ready"}
    {#if files.heldBack !== undefined && files.waitsForNetwork}
      <p class="waiting" role="status">
        {`Showing ${short(files.view.head)} · the newer ${short(files.heldBack.newer)} comes once GitHub answers.`}
        {#if files.heldBack.count > 0}{waiting(files.heldBack.count)}{/if}
      </p>
    {:else if files.heldBack !== undefined && files.unfetched !== undefined}
      {@const [shown, newer] = [short(files.view.head), short(files.heldBack.newer)]}
      <p class="waiting" role="alert">
        {`Showing ${shown} · ${unfetchedWords(files.unfetched, newer, `Tsugiki couldn't fetch the newer ${newer}`)}`}
        {#if files.heldBack.count > 0}{waiting(files.heldBack.count)}{/if}
        <button onclick={() => void files.ask()}>Try again</button>
      </p>
    {:else if files.heldBack !== undefined}
      <p class="waiting" role="status">
        {`Showing ${short(files.view.head)} · fetching the newer ${short(files.heldBack.newer)}.`}
        {#if files.heldBack.count > 0}{waiting(files.heldBack.count)}{/if}
      </p>
    {/if}
    <div class="header">
      {#if files.shown !== undefined}
        {@const shown = files.shown}
        {@const words = pageWords(shown)}
        <nav class="bar" aria-label="File on show">
          {@render stepper(shown, -1)}<span class="count">{words.count}</span>{@render stepper(shown, 1)}
          <span class="path">{words.path}</span>
        </nav>
      {/if}
      {#if files.notice !== undefined}
        <span class="notice" role="status">{files.notice}</span>
      {/if}
      {#if files.viewedSummary !== undefined}
        {@const summary = files.viewedSummary}
        <span class="count">{`${String(summary.viewed)} of ${String(summary.total)} viewed`}</span>
      {/if}
      <div class="switch" role="group" aria-label="Files">
        {@render segment("all", "All files")}{@render segment("one", "One file")}
      </div>
    </div>
    {#if files.searching}
      <FindBar {files} />
    {/if}
    <SplitPeek {files} peek={files.peekOn(undefined, "split")}>
      <div class="diff">
        {#each orphanStranded as entry (entry.target)}
          <!-- Stranded text on a file the current diff no longer has: the composer above the diff, so the
               text can still be recovered and placed (#420). -->
          <div class="orphan-edit">
            {#key entry.target}
              <ReviewComposer
                diff={files}
                target={entry.target}
                {repositoryState}
                state={prState}
                onclose={() => files.dismissStranded(entry.target)}
              />
            {/key}
          </div>
        {/each}
        <DiffRows
          diff={files}
          files={files.view.files}
          news={files.view.news}
          {now}
          {onlink}
          {onperson}
          {repositoryState}
          state={prState}
        />
        {#if orphanEdit !== undefined}
          <div class="orphan-edit">
            {#key orphanEdit.draft}
              <ReviewComposer
                diff={files}
                target={{ kind: "edit" as const, draft: orphanEdit.draft, original: orphanEdit.original }}
                {repositoryState}
                state={prState}
                onclose={() => files.closeEdit()}
              />
            {/key}
          </div>
        {/if}
        {#if orphanSubmittedEdit !== undefined}
          <div class="orphan-edit">
            {#key orphanSubmittedEdit.comment}
              <ReviewComposer
                diff={files}
                target={{
                  kind: "submitted_edit" as const,
                  comment: orphanSubmittedEdit.comment,
                  original: orphanSubmittedEdit.original,
                }}
                {repositoryState}
                state={prState}
                onclose={() => files.closeSubmittedEdit()}
              />
            {/key}
          </div>
        {/if}
      </div>
    </SplitPeek>
  {/if}
</div>
{#if files.fileView}
  <!-- Each file view draws afresh, so one that Go to definition opens from another takes the focus. -->
  {#key files.fileView}
    <FileView view={files.fileView} {files} />
  {/key}
{/if}

<style>
  /* Lays its children out in the tab as if it weren't there. */
  .covered {
    display: contents;
  }

  .waiting {
    font-size: 12px;
    color: var(--fg-muted);
  }

  /* One line over the diff: the bar on the left, the switch on the right. */
  .header {
    display: flex;
    gap: 8px;
    align-items: center;
    padding: 2px 8px;
    font-size: 12px;
  }

  .orphan-edit {
    padding: 0 8px;
  }

  .bar {
    display: flex;
    flex: 1;
    gap: 4px;
    align-items: center;
    min-width: 0;
  }

  .bar button {
    border: 0;
    background: none;
  }

  .bar button:disabled {
    opacity: 0.4;
  }

  .count {
    color: var(--fg-muted);
    white-space: nowrap;
  }

  .path {
    overflow: hidden;
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* Two segments in one frame, the mode on show filled. */
  .switch {
    display: flex;
    flex-shrink: 0;
    margin-left: auto;
    overflow: hidden;
    border: 1px solid var(--border);
    border-radius: 4px;
  }

  /* The frame rounds the outer corners, so the segments' own corners stay square. */
  .switch button {
    padding: 1px 8px;
    border: 0;
    border-radius: 0;
    color: var(--fg-muted);
    background: none;
    white-space: nowrap;
  }

  .switch button + button {
    border-left: 1px solid var(--border);
  }

  .switch button:hover {
    background: color-mix(in srgb, currentColor 8%, transparent);
  }

  .switch [aria-pressed="true"],
  .switch [aria-pressed="true"]:hover {
    color: var(--fg);
    background: var(--selected);
  }

  .switch button:focus-visible {
    outline: 1px solid var(--focus-border);
    outline-offset: -1px;
  }

  /* What Go to definition is doing, or that it found nothing. */
  .notice {
    overflow: hidden;
    color: var(--fg-muted);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* Windows' contrast themes drop the fill, so the segment on show takes the system's highlight, under the
     pointer too, and the focus ring takes the highlight's text color to show on it. The other segment shows
     the pointer with a highlight ring, and the divider takes the system's text color beside the fill. */
  @media (forced-colors: active) {
    .switch button + button {
      border-left-color: CanvasText;
    }

    .switch [aria-pressed="false"]:hover {
      outline: 1px solid Highlight;
      outline-offset: -1px;
    }

    .switch [aria-pressed="true"],
    .switch [aria-pressed="true"]:hover {
      forced-color-adjust: none;
      color: HighlightText;
      background: Highlight;
    }

    .switch [aria-pressed="true"]:focus-visible {
      outline-color: HighlightText;
    }
  }

  /* The diff fills what the tab leaves, and scrolls by itself. */
  .diff {
    position: relative;
    flex: 1;
    min-height: 0;
  }
</style>
