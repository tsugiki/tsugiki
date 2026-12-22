<!-- A review thread in the Files tab (#184): who started it and how many comments it has, then its comments
     oldest first, or that one line alone once folded. A hidden comment folds to why GitHub hid it, and opens
     on a click. A thread on the whole file, an Outdated one, one on a line no hunk shows and one on a file no
     longer in the diff say so, and an Outdated one shows the last lines of the code it was written against,
     or the whole hunk on "Show more". A draft from the user's Pending review is marked as theirs (#185). -->
<script lang="ts">
  import { SvelteSet } from "svelte/reactivity";
  import { CODE_ROWS, type DiffThread, type PrFilesState } from "$lib/state/pr-files.svelte";
  import type { RepositoryState } from "$lib/state/repository-state.svelte";
  import type { PrState } from "$lib/state/workbench.svelte";
  import { REASONS } from "./hidden";
  import RenderedHtml from "./RenderedHtml.svelte";
  import ReviewComposer from "./ReviewComposer.svelte";
  import ThreadAction from "./ThreadAction.svelte";
  import ThreadCode from "./ThreadCode.svelte";
  import { rangeLabel } from "./line-range";
  import { stampOf } from "./time";
  import { ago, commentCount } from "./workbench-row";
  import PersonLink from "./PersonLink.svelte";

  let {
    thread,
    folded,
    now,
    ontoggle,
    onlink,
    onperson,
    diff,
    repository,
    number,
    repositoryState,
    state: prState = "OPEN",
  }: {
    thread: DiffThread;
    folded: boolean;
    now: Date;
    ontoggle: () => void;
    onlink: (address: string) => void;
    /** Fills the Inbox's search box with the search for a clicked name (#472). */
    onperson: (login: string) => void;
    diff?: PrFilesState | undefined;
    repository?: string | undefined;
    number?: number | undefined;
    repositoryState?: RepositoryState | undefined;
    state?: PrState;
  } = $props();

  const readOnly = $derived((repositoryState?.read_only.length ?? 0) > 0);

  /** The hidden comments the user opened, by their place in the thread. */
  const opened = new SvelteSet<number>();
  /** Whether the whole hunk shows, not only its last rows. */
  let whole = $state(false);

  const count = $derived(thread.comments.length + thread.later_comments);
  const first = $derived(thread.comments.at(0)?.author ?? null);
  const started = $derived(first ?? "deleted user");
  const summary = $derived(`${started} · ${commentCount(count)}`);
  /** Where the thread is, when it isn't under a line of the diff. */
  const where = $derived.by(() => {
    const at = thread.at;
    switch (at.kind) {
      case "row":
        return undefined;
      case "file":
        return "On the file";
      case "outdated":
        return "Outdated";
      case "outside":
        return `Line ${String(at.line)}, outside the diff`;
      case "gone":
        return at.path;
    }
  });
  const code = $derived(thread.at.kind === "outdated" || thread.at.kind === "gone" ? thread.at.code : null);
  const checkLine = $derived(
    thread.line_check === "check_its_line" &&
      thread.comments.some((comment) => comment.submission === "pending"),
  );
  const marks = $derived([
    where ?? (thread.range ? rangeLabel(thread.range.start, thread.range.end) : undefined),
    thread.resolution === "resolved" ? "Resolved" : undefined,
    checkLine ? "check its line" : undefined,
  ]);
  const label = $derived([summary, ...marks.filter((mark) => mark !== undefined)].join(", "));
  const later = (count: number) =>
    count === 1 ? "1 later comment is on GitHub." : `${String(count)} later comments are on GitHub.`;
</script>

<div class="head">
  <button type="button" class="toggle" aria-expanded={!folded} aria-label={label} onclick={ontoggle}>
    <span class="chevron">{folded ? "▸" : "▾"}</span>
  </button>{#if first}<PersonLink login={first} onopen={onperson} />{:else}deleted user{/if}<span
    >{` · ${commentCount(count)}`}</span
  >{#each marks as mark, at (at)}{#if mark !== undefined}<span
        class={["chip", mark === "check its line" && "check"]}>{mark}</span
      >{/if}{/each}<ThreadAction
    {repository}
    {number}
    thread={thread.id}
    action={thread.action}
    {repositoryState}
  />
</div>
{#if !folded}
  {#if checkLine}
    <p class="warn">
      GitHub placed this on a newer push than the diff shows, so its line may have moved. Delete it and place
      it again if it's wrong.
    </p>
  {/if}
  {#if code !== null}
    <ThreadCode
      rows={whole ? code.rows : code.rows.slice(-CODE_ROWS)}
      spans={whole ? code.spans : code.spans.slice(-CODE_ROWS)}
    />
    {#if code.rows.length > CODE_ROWS}
      <button
        type="button"
        class="link fold more"
        aria-expanded={whole}
        onclick={() => {
          whole = !whole;
        }}>{whole ? "Show less" : "Show more"}</button
      >
    {/if}
  {/if}
  {#each thread.comments as comment, at (at)}
    <article>
      <p class="by" title={stampOf(comment.created_at)}>
        {#if comment.author}<PersonLink login={comment.author} onopen={onperson} />{:else}deleted user{/if}{` · ${ago(comment.created_at, now)}`}{#if comment.submission === "pending"}<span
            class="chip pending"
            title="Only you see it until you submit your review on github.com.">Pending, yours</span
          >{/if}
      </p>
      {#if comment.hidden === null}
        <RenderedHtml html={comment.body_html} {onlink} />
      {:else}
        <button
          type="button"
          class="link fold"
          aria-expanded={opened.has(at)}
          onclick={() => {
            if (!opened.delete(at)) opened.add(at);
          }}>{REASONS[comment.hidden]}</button
        >
        {#if opened.has(at)}
          <RenderedHtml html={comment.body_html} {onlink} />
        {/if}
      {/if}
    </article>
  {/each}
  {#if thread.later_comments > 0}
    <p class="by">{later(thread.later_comments)}</p>
  {/if}
  {#if diff !== undefined && diff.canOpenReply(thread.id, readOnly)}
    <div class="reply">
      {#if diff.replyThread === thread.id}
        {#key thread.id}
          <ReviewComposer
            {diff}
            target={{ kind: "reply" as const, thread: thread.id }}
            {repositoryState}
            state={prState}
            onclose={() => diff.closeReply()}
          />
        {/key}
      {:else}
        <button type="button" class="link reply-open" onclick={() => diff.openReply(thread.id, readOnly)}
          >Reply</button
        >
      {/if}
    </div>
  {/if}
{/if}

<style>
  .head {
    position: relative;
    display: flex;
    align-items: center;
    box-sizing: border-box;
    width: 100%;
    height: 20px;
    padding: 0 8px;
    text-align: left;
  }

  /* The chevron folds the thread from the keyboard, and its cover carries a click anywhere on the line to
     it, as a row's title does. The name link keeps itself above the cover. */
  .toggle {
    all: unset;
    display: flex;
    align-items: center;
    cursor: pointer;
  }

  .toggle::after {
    content: "";
    position: absolute;
    inset: 0;
    cursor: pointer;
  }

  .head:hover {
    text-decoration: underline;
  }

  .toggle:focus-visible::after {
    outline: 1px solid var(--accent);
  }

  .chevron {
    width: 1ch;
    margin-right: 6px;
  }

  /* The marks follow the count with the room the line's parts had between them. */
  .head .chip {
    margin-left: 6px;
  }

  /* The action stays above the chevron's cover, so a click on it doesn't fold the thread. */
  .head > :global(.thread-action) {
    position: relative;
    z-index: 1;
    margin-left: auto;
    padding-left: 8px;
    text-decoration: none;
  }

  /* The theme's attention colour, for a draft only the user sees. */
  .pending,
  .check,
  .warn {
    color: var(--attention);
    border-color: var(--attention);
  }

  .pending {
    margin-left: 6px;
  }

  .warn {
    margin: 4px 8px;
  }

  article {
    padding: 0 8px 4px;
    border-top: 1px solid color-mix(in srgb, currentColor 12%, transparent);
  }

  .by {
    margin: 4px 0;
    color: var(--fg-muted);
  }

  .fold {
    display: block;
    margin: 4px 0;
    color: var(--fg-muted);
  }

  .more {
    margin: 0 8px 4px;
  }

  .reply {
    padding: 4px 8px 6px;
  }

  .reply :global(.composer) {
    margin: 0;
  }

  .reply-open {
    margin: 0;
    color: var(--fg-muted);
  }
</style>
