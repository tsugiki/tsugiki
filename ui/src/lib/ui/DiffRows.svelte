<!-- The rows of a PR's diff, drawn only near what the tab shows, below its NEWS entries. Every row has the
     same height, so a row's place follows from where it shows, and the core sends the rows in chunks as they
     come near (ADR 0001). A collapsed file shows only its header (#181, #581), which says whether the file
     changed since the user's Stale review, or only in whitespace (#387), and whether GitHub marks it Viewed,
     with "Changed since viewed" beside its checkbox when it changed after the mark (#582). A hunk's row
     offers to show the lines its gap leaves out, and the row after a file's last hunk the lines after it
     (#182).
     Side by side, a line of context shows on both sides, and a change shows its removed rows on the left
     beside its added ones on the right (#183). A review thread takes as many rows' places under its line
     as it is tall, and the tab measures it once drawn (#184); side by side, it stays in the column of its
     line's side, as wide as that column (#1080). A thread on a line no hunk shows opens the
     lines around it, with buttons above and below for the lines still hidden, and the threads on files no
     longer in the diff come under a heading after the last file (#185). One file at a time, it shows the
     page on show: the NEWS entries, one file, or those threads (#605). A click on a word of code puts the
     caret on it and highlights it, and a double-click selects it, for Go to definition (#437). The
     Definition peek takes places under the picked word's line as a thread does (#438). Ctrl+click, Cmd+click
     on macOS, goes to the word's definition, and the line Go to definition lands on is marked for a moment:
     side by side, only on the side of its hit (#444). A line no hunk shows opens with the lines around it
     first, as a thread's does (#445). -->
<script lang="ts">
  import { untrack } from "svelte";
  import { actionOn } from "$lib/state/keymap.svelte";
  import type { PrState } from "$lib/state/workbench.svelte";
  import type { Column, Pick, Picked, PickedLine } from "$lib/state/pick";
  import {
    COMPOSER_ID,
    EXPAND,
    newThreadKey,
    strandedId,
    type DiffFile,
    type HiddenLines,
    type NewsEntry,
    type PrFilesState,
    type Span,
  } from "$lib/state/pr-files.svelte";
  import { PEEK_ID, ROW } from "$lib/state/peek";
  import type { RepositoryState } from "$lib/state/repository-state.svelte";
  import ChangeCounts from "./ChangeCounts.svelte";
  import CodePieces from "./CodePieces.svelte";
  import { SCROLL_STEP } from "./focus";
  import { currentOs, goesToDefinition, keyName } from "./keys";
  import NewsEntries from "./NewsEntries.svelte";
  import PeekBox from "./PeekBox.svelte";
  import { wordPicker } from "./picking";
  import ReviewComposer from "./ReviewComposer.svelte";
  import ReviewThread from "./ReviewThread.svelte";
  import type { Match } from "./spans";

  let {
    diff,
    files,
    news,
    now,
    onlink,
    onperson,
    repositoryState,
    state: prState = "OPEN",
  }: {
    diff: PrFilesState;
    files: DiffFile[];
    news: NewsEntry[];
    now: Date;
    onlink: (address: string) => void;
    /** Fills the Inbox's search box with the search for a clicked name (#472). */
    onperson: (login: string) => void;
    repositoryState?: RepositoryState | undefined;
    state?: PrState;
  } = $props();

  const os = currentOs();
  /** Whether the Repository's state holds a mark from going to GitHub. */
  const readOnly = $derived((repositoryState?.read_only.length ?? 0) > 0);
  const offline = $derived(repositoryState?.connection === "offline");
  /** The reason the Viewed checkbox can't change the mark now, or nothing while it can. */
  const viewedTitle = $derived(
    readOnly
      ? "Read-only · change the token on the Account page"
      : offline
        ? "Offline · mark it once the connection is back"
        : undefined,
  );
  /** Rows drawn above and below the visible ones, so a quick scroll doesn't show blanks. */
  const OVERSCAN = 40;
  /** Rows of code that show above a thread, a change or a match the tab moves to. */
  const LEAD = 3;

  let scroller = $state<HTMLElement>();
  let scrollTop = $state(0);
  let scrollLeft = $state(0);
  let height = $state(0);
  let width = $state(0);
  /** How tall the NEWS entries above the rows are. */
  let newsHeight = $state(0);
  /** The line a press on a number began on, while the user may drag across line numbers (#407). */
  let dragging:
    | {
        from: number;
        fromPicked: Column | undefined;
        to: number;
        toPicked: Column | undefined;
        moved: boolean;
      }
    | undefined;
  function startDrag(row: number, picked: Column | undefined) {
    dragging = { from: row, fromPicked: picked, to: row, toPicked: picked, moved: false };
  }

  function hoverDrag(row: number, picked: Column | undefined) {
    if (dragging === undefined) return;
    dragging.to = row;
    dragging.toPicked = picked;
    if (row !== dragging.from) dragging.moved = true;
  }

  function endDrag() {
    const active = dragging;
    dragging = undefined;
    if (active === undefined || !active.moved) return;
    diff.dragLines(active.from, active.fromPicked, active.to, active.toPicked, readOnly);
  }
  /** The NEWS entries, whose height a scroll right after the tab opens reads before `newsHeight` has it. */
  let newsBox = $state<HTMLElement>();
  const rows = $derived(diff.layout.count);
  const first = $derived(Math.max(0, Math.floor((scrollTop - newsHeight) / ROW) - OVERSCAN));
  const last = $derived(Math.min(rows - 1, Math.ceil((scrollTop + height - newsHeight) / ROW) + OVERSCAN));
  const shown = $derived(Array.from({ length: Math.max(0, last - first + 1) }, (_, i) => first + i));
  /** Room for the longest line, so the scroll width doesn't change as rows come and go. */
  const columns = $derived(files.reduce((widest, file) => Math.max(widest, file.columns), diff.columns));
  const sideBySide = $derived(diff.shownAs === "side-by-side");
  /** Where the line Go to definition landed on shows: a row, or a line a gap opened to show (#445). */
  const markedPlace = $derived.by(() => {
    const at = diff.marked?.at;
    if (at === undefined) return undefined;
    return at.kind === "row"
      ? diff.layout.placeOfRow(at.row)
      : diff.layout.placeOfLine(at.file, at.head_line);
  });
  /** The NEWS entries, which show above all the files, or on a page of their own one file at a time. */
  const newsShown = $derived(diff.shown === undefined || diff.shown.kind === "news" ? news : []);

  $effect(() => {
    diff.need(first, last);
  });

  // The tab goes to the file after the one at the top, and shows that one alone as it switches. The rail's
  // tree marks the file on screen.
  $effect(() => {
    // It runs again on a scroll, and as the NEWS entries grow or shrink.
    void scrollTop;
    void newsHeight;
    report(false);
  });

  /** Tells the tab the place at the top and whether it is scrolled as far as it goes, or as `landing`, where
   * a move to a page scrolled it. It reads the region's scroll and the NEWS entries' height afresh, as
   * `scrollTop` and `newsHeight` catch up only after a frame, as the browser keeps the rows in place while
   * the NEWS entries grow. */
  function report(landing: boolean) {
    // An effect runs once the tab is drawn, so both are bound.
    const region = scroller as HTMLElement;
    const news = (newsBox as HTMLElement).offsetHeight;
    const end = region.scrollTop + region.clientHeight >= region.scrollHeight - 1;
    const place = Math.floor((region.scrollTop - news) / ROW);
    untrack(() => {
      diff.scrolled(place, { end, landing });
    });
  }

  /** The layout the rows were last drawn from, which a new layout starts from. */
  let drawn: PrFilesState["layout"] | undefined;
  /** Whether the NEWS entries showed above the rows last drawn. */
  let drawnNews = false;
  /** Scrolls to the thread, the change or the match the user moved to, with a few rows of code above it.
   * Otherwise, keeps the place at the top in view as the layout changes, as the view switches or a thread
   * above it grows: the same row, line, button or thread, as far into it as it was. Then a peek that opened
   * below the rows on screen scrolls into view (#458), and a split one keeps its line in view (#459). */
  $effect(() => {
    const layout = diff.layout;
    const jump = diff.jump;
    const opened = diff.peekOpened;
    const before = drawn;
    const newsBefore = drawnNews;
    drawn = layout;
    drawnNews = untrack(() => newsShown.length > 0);
    untrack(() => {
      // An effect runs once the tab is drawn, so both are bound.
      const region = scroller as HTMLElement;
      const news = (newsBox as HTMLElement).offsetHeight;
      const target = scrolledTo(layout, before, jump, newsBefore !== drawnNews, region, news);
      if (target !== undefined)
        region.scrollTop =
          target === "top" ? 0 : "exact" in target ? target.exact : news + target.place * ROW + target.into;
      // A peek in the file view over the diff is the file view's to show (#457).
      if (opened && diff.peek?.at.kind !== "view") {
        diff.peekOpened = false;
        reveal(layout, region, news);
      }
      // The rows to draw follow at once, as the scroll event comes after the next frame.
      scrollTop = region.scrollTop;
      diff.noteDiffScroll(scrollTop);
      if (jump !== undefined && "page" in jump) report(true);
    });
  });

  /** Scrolls `region` as little as it takes to show the whole peek in `layout`, below NEWS entries `news`
   * pixels tall, but never so far that the line it opened under leaves the top. A peek in a file collapsed
   * or on another page has no place to show, and a tab not laid out yet has no rows on screen to bring it
   * into. A split peek below the rows takes their room, so they scroll as little as it takes to keep the
   * line it opened under in view, as the region measures now that the peek shows (#459). */
  function reveal(layout: PrFilesState["layout"], region: HTMLElement, news: number) {
    const split = diff.peekOn(undefined, "split");
    if (split !== undefined) {
      const line = layout.placeOf(split.at);
      const room = region.clientHeight;
      if (line !== undefined && (line + 1) * ROW - room > region.scrollTop - news)
        region.scrollTop = news + (line + 1) * ROW - room;
      return;
    }
    const place = layout.threadAt(PEEK_ID);
    if (place === undefined || height === 0) return;
    const peeks = layout.threadsIn(place, place).filter((thread) => thread.laid.id === PEEK_ID);
    for (const { shown, length } of peeks) {
      const wanted = Math.min((shown + length) * ROW - height, (shown - 1) * ROW);
      if (wanted > region.scrollTop - news) region.scrollTop = news + wanted;
    }
  }

  /** The place the tab scrolls to as `layout` replaces `before` or the user moves to a thread, a change, a
   * match or a page, and how many pixels into it, if it scrolls, or the top for the NEWS entries, which
   * sit above every place. It takes the move, so a later layout doesn't scroll back to it. `newsMoved`
   * says the NEWS entries above the rows went or came back with the layout, as switching between all
   * the files and one at a time does, so the same place sits higher or lower. */
  function scrolledTo(
    layout: PrFilesState["layout"],
    before: PrFilesState["layout"] | undefined,
    jump: PrFilesState["jump"],
    newsMoved: boolean,
    region: HTMLElement,
    news: number,
  ): { place: number; into: number } | { exact: number } | "top" | undefined {
    if (jump !== undefined) {
      diff.jump = undefined;
      if ("scrollTop" in jump) return { exact: jump.scrollTop };
      if ("reveal" in jump) {
        const top = region.scrollTop - news;
        const rowTop = jump.reveal * ROW;
        if (rowTop < top) return { exact: Math.max(0, news + rowTop) };
        const room = region.clientHeight;
        if (room > 0 && rowTop + ROW > top + room) return { exact: news + rowTop + ROW - room };
        return undefined;
      }
      if ("page" in jump) {
        if (jump.page.kind === "news") return "top";
        const header = layout.headerOf(jump.page);
        return header === undefined ? undefined : { place: header, into: 0 };
      }
      const place =
        "id" in jump
          ? layout.threadAt(jump.id)
          : "row" in jump
            ? layout.placeOfRow(jump.row)
            : layout.placeOfLine(jump.file, jump.line);
      if (place === undefined || (!("id" in jump) && inView(place))) return undefined;
      return { place: Math.max(0, place - LEAD), into: 0 };
    }
    // `newsHeight` is still the height of the NEWS entries above the rows last drawn.
    const into = scrollTop - newsHeight;
    if (before === undefined || into < 0) return undefined;
    const place = Math.floor(into / ROW);
    const moved = layout.moved(before, place);
    return moved === place && !newsMoved ? undefined : { place: moved, into: into % ROW };
  }

  /** Whether place `place` shows whole: a change or a match there stays where it is, as VS Code leaves a
   * match it shows. */
  const inView = (place: number) => {
    const top = scrollTop - newsHeight;
    return place * ROW >= top && (place + 1) * ROW <= top + height;
  };

  /** Tells the tab how many places open thread `thread`, by its place among the threads, takes, as it
   * draws and whenever its height changes. Without `thread`, for the new thread composer. */
  const measure = (id: string, thread?: number) => (element: HTMLElement) => {
    const observer = new ResizeObserver(() => {
      if (thread === undefined || !diff.folded(thread))
        diff.measured(id, Math.max(1, Math.ceil(element.offsetHeight / ROW)));
    });
    observer.observe(element);
    return () => {
      observer.disconnect();
    };
  };

  /** Picks words in the lines of code. A line's code starts with its marker: a caret before it is on no
   * word, and one after it is at the start of the line, as in an editor. A button, a link, a field, the
   * peek's edge or the peek, whose code takes picks of its own (#447), keeps the pick. */
  const picker = wordPicker<Pick>(
    ".text:is([data-row], [data-line])",
    {
      pick: (line, caret) => {
        const data = line.dataset;
        const at: PickedLine =
          data["row"] === undefined
            ? { kind: "line", file: Number(data["file"]), line: Number(data["line"]) }
            : { kind: "row", row: Number(data["row"]) };
        const column = data["column"] === "left" || data["column"] === "right" ? data["column"] : null;
        return diff.pickWord(at, column, caret - 1, false);
      },
      drop: () => {
        diff.dropPick();
      },
      current: () => diff.picked,
      select: (pick) => {
        diff.pickWord(pick.at, pick.column, pick.start, true);
      },
    },
    "button, a, input, textarea, select, summary, [role=separator], .peek",
  );

  /** Layout places visible in the diff viewport, or the drawn window when unmeasured in jsdom. */
  function visibleRange(): { first: number; last: number } {
    const region = scroller as HTMLElement;
    const news = (newsBox as HTMLElement).offsetHeight;
    const top = region.scrollTop - news;
    const room = region.clientHeight;
    const start = Math.max(0, Math.floor(top / ROW));
    const end = room > 0 ? Math.min(rows - 1, Math.ceil((top + room) / ROW) - 1) : last;
    return { first: start, last: end };
  }

  const ARROWS: Readonly<Record<string, "left" | "right" | "up" | "down">> = {
    ArrowLeft: "left",
    ArrowRight: "right",
    ArrowUp: "up",
    ArrowDown: "down",
  };

  /** Moves the keyboard caret on plain arrows and scrolls the viewport on the diff's scroll keys
   * (Ctrl+Up/Down, Option+Up/Down on macOS) while the diff's code region holds focus (#1240). Keys on child
   * controls pass through, and a key another action has taken runs that action instead (#1258). */
  function handleKeyDown(e: KeyboardEvent) {
    if (e.target !== e.currentTarget) return;
    const action = actionOn(keyName(e, currentOs()));
    if (action === "scroll_diff_up" || action === "scroll_diff_down") {
      e.preventDefault();
      e.stopPropagation();
      (e.currentTarget as HTMLElement).scrollBy({
        top: (action === "scroll_diff_down" ? 1 : -1) * SCROLL_STEP,
      });
      return;
    }
    const direction = !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey ? ARROWS[e.key] : undefined;
    if (direction === undefined) return;
    e.preventDefault();
    e.stopPropagation();
    if (diff.moveCaret(direction, visibleRange()) === "scroll") {
      (e.currentTarget as HTMLElement).scrollBy({ top: (direction === "down" ? 1 : -1) * SCROLL_STEP });
    }
  }

  const named = (file: { path: string; old_path: string | null }) =>
    file.old_path === null ? file.path : `${file.old_path} → ${file.path}`;
  /** The place among the files of the file whose header is row `index` of the diff, if the tab has it. */
  const fileOfHeader = (index: number) => {
    const at = diff.layout.fileAt(index);
    return at !== undefined && files[at] !== undefined ? at : undefined;
  };
</script>

<!-- A line of code after its marker, highlighted once its spans come, with search matches, the picked word
     and other symbol occurrences marked (#178, #186, #437, #839). -->
<!-- prettier-ignore -->
{#snippet code(marker: string, text: string, spans: Span[], found: Match[], where: PickedLine, column: Column, picked: Picked | undefined, old?: number)}<span class="text" data-row={where.kind === "row" ? where.row : undefined} data-file={where.kind === "line" ? where.file : undefined} data-line={where.kind === "line" ? where.line : undefined} data-column={column ?? undefined}>{marker}<CodePieces {text} {spans} {found} {picked} caret={diff.caretIn(where, column)} occurrences={diff.occurrencesIn(where, column, old)} /></span>{/snippet}

<!-- A commentable line's number, which opens the new review thread composer under its row. The button
     reads out the line it opens on, the target's line: a context line's left number opens on its new line
     (#406). `picked` is the half the number sits in side by side, which says the target's side. -->
{#snippet commentNumber(index: number, line: number, picked?: Column)}
  {@const lines = diff.lineTarget(index, picked)}
  {#if lines?.kind === "line" && (!readOnly || diff.canOpenLine(index, readOnly) || diff.stranded.length > 0)}
    <button
      type="button"
      class="number"
      aria-label={`Comment on line ${String(lines.line)}`}
      title={`Comment on line ${String(lines.line)}`}
      onpointerdown={(event) => {
        if (event.button !== 0 || event.shiftKey) return;
        startDrag(index, picked);
      }}
      onpointerover={() => {
        hoverDrag(index, picked);
      }}
      onclick={(event) => {
        event.stopPropagation();
        diff.openLine(index, readOnly, picked, event.shiftKey);
      }}>{line}</button
    >
  {:else}
    <span class="number">{line}</span>
  {/if}
{/snippet}

<!-- One side of a row side by side: a line's number and its code. Side by side, a commentable line's
     number is a button on either side, and a context line's number on the left still counts as RIGHT on
     the new line (#406). Expanded lines keep their plain numbers. -->
<!-- prettier-ignore -->
{#snippet side(kind: string, number: number, marker: string, text: string, spans: Span[], found: Match[], where: PickedLine, column: Column, old?: number)}{@const picked = diff.pickedIn(where, column)}{@const tinted = diff.tintedIn(where, column)}<span class={["side", kind, tinted && "picked-line"]}>{#if where.kind === "row"}{@render commentNumber(where.row, number, column)}{:else}<span class="number">{number}</span>{/if}<span class="clip">{@render code(marker, text, spans, found, where, column, picked, old)}</span></span>{/snippet}

<!-- A side with nothing on it, as the right side of a removed row has, or one whose row hasn't come. -->
{#snippet blank(kind: string)}<span class={`side ${kind}`}></span>{/snippet}

<!-- A line of context side by side: its old number and its new, with its code and its matches on both
     sides. -->
{#snippet both(
  kind: string,
  old: number,
  line: number,
  text: string,
  spans: Span[],
  found: Match[],
  where: PickedLine,
)}
  {@render side(kind, old, " ", text, spans, found, where, "left", old)}{@render side(
    kind,
    line,
    " ",
    text,
    spans,
    found,
    where,
    "right",
    old,
  )}
{/snippet}

<!-- Side by side, one side of a change: row `index` of the diff, removed or added, the note that the line
     above has no newline, or nothing. -->
{#snippet paired(index: number | null)}
  {@const row = index === null ? undefined : diff.row(index)}
  {#if index === null}
    {@render blank("")}
  {:else if row?.kind === "removed"}
    {@render side(
      "removed",
      row.old,
      "-",
      row.text,
      diff.spans(index) ?? [],
      diff.foundIn(index),
      {
        kind: "row",
        row: index,
      },
      "left",
    )}
  {:else if row?.kind === "added"}
    {@render side(
      "added",
      row.new,
      "+",
      row.text,
      diff.spans(index) ?? [],
      diff.foundIn(index),
      {
        kind: "row",
        row: index,
      },
      "right",
    )}
  {:else if row?.kind === "note"}
    <span class="side note"
      ><span class="number"></span><span class="clip"><span class="text">{row.text}</span></span></span
    >
  {:else}
    {@render blank("waiting")}
  {/if}
{/snippet}

<!-- The button that shows the whole file. -->
{#snippet whole(file: number)}
  <button
    type="button"
    class="whole"
    onclick={() => {
      void diff.expandFile(file);
    }}>Whole file</button
  >
{/snippet}

<!-- The buttons for lines a gap or the end of a file still hides, in the place of the line numbers: 20 more
     from the bottom up or from the top down, or all of a short run. As on GitHub, lines from a file's start
     have nothing above them, so they show only from the bottom up. -->
{#snippet gap(hidden: HiddenLines)}
  <span class="expand">
    {#if hidden.lines > EXPAND}
      <button
        type="button"
        class="step"
        aria-label={`Show ${String(EXPAND)} lines above`}
        title={`Show ${String(EXPAND)} lines above`}
        onclick={() => {
          diff.expandAbove(hidden);
        }}>↑</button
      >{#if hidden.new > 1}<button
          type="button"
          class="step"
          aria-label={`Show ${String(EXPAND)} lines below`}
          title={`Show ${String(EXPAND)} lines below`}
          onclick={() => {
            diff.expandBelow(hidden);
          }}>↓</button
        >{/if}
    {:else}
      <button
        type="button"
        class="step"
        aria-label={`Show ${String(hidden.lines)} hidden lines`}
        title={`Show ${String(hidden.lines)} hidden lines`}
        onclick={() => {
          diff.expandGap(hidden);
        }}>↕</button
      >
    {/if}
  </span>{@render whole(hidden.file)}
{/snippet}

<svelte:window onpointerup={endDrag} onpointercancel={() => (dragging = undefined)} />

<!-- A region that scrolls takes focus, so keyboard navigation moves the caret in it and the Detail pane's
     paging keys scroll it, which `data-scrolls` marks it for (#1240). `data-diff-code` lets F6 land here. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<div
  class="scroller mono code-lines"
  role="region"
  aria-label={sideBySide ? "Side-by-side diff" : "Diff"}
  tabindex="0"
  data-scrolls
  data-diff-code
  bind:this={scroller}
  {@attach (region) => diff.attachDiffScroll(() => region.scrollTop)}
  {@attach (region) => {
    // The search hands the diff its focus back as it closes, or history restores a diff stop.
    if (!diff.diffWantsFocus) return;
    diff.diffWantsFocus = false;
    region.focus({ preventScroll: true });
  }}
  bind:clientHeight={height}
  bind:clientWidth={width}
  onscroll={(event) => {
    scrollTop = event.currentTarget.scrollTop;
    scrollLeft = event.currentTarget.scrollLeft;
    diff.noteDiffScroll(scrollTop);
  }}
  onkeydown={handleKeyDown}
  onclick={(event) => {
    const pick = picker.click(event);
    if (pick !== undefined && goesToDefinition(event, os)) void diff.goToDefinition();
  }}
  ondblclick={picker.doubleClick}
>
  <div bind:this={newsBox} bind:clientHeight={newsHeight}>
    <NewsEntries
      news={newsShown}
      {onlink}
      onfile={(path) => {
        diff.showPath(path);
      }}
    />
  </div>
  <div
    class="spacer"
    style:height={`${String(rows * ROW)}px`}
    style:min-width={sideBySide
      ? `calc(${String(width)}px + max(0px, ${String(columns + 1)}ch + 56px - ${String(width / 2)}px))`
      : `calc(${String(columns)}ch + 112px)`}
    style:--across={`${String(scrollLeft)}px`}
    style:--width={`${String(width)}px`}
  >
    {#each shown as place (place)}
      {@const at = diff.layout.at(place)}
      {#if at.kind === "thread"}
        <!-- Drawn below, once for all its places. -->
      {:else if at.kind === "line" && sideBySide}
        {@const line = diff.line(at.file, at.new)}
        <div class="row split" style:top={`${String(place * ROW)}px`}>
          {@render both("context expanded", at.old, at.new, line.text, line.spans, [], {
            kind: "line",
            file: at.file,
            line: at.new,
          })}
        </div>
      {:else if at.kind === "line"}
        {@const line = diff.line(at.file, at.new)}
        {@const where: PickedLine = { kind: "line", file: at.file, line: at.new }}
        {@const picked = diff.pickedIn(where, null)}
        {@const tinted = diff.tintedIn(where, null)}
        <div class={["row context expanded", tinted && "picked-line"]} style:top={`${String(place * ROW)}px`}>
          <span class="number">{at.old}</span><span class="number">{at.new}</span>{@render code(
            " ",
            line.text,
            line.spans,
            [],
            where,
            null,
            picked,
            at.old,
          )}
        </div>
      {:else if at.kind === "pair"}
        <div class="row split" style:top={`${String(place * ROW)}px`}>
          {@render paired(at.removed)}{@render paired(at.added)}
        </div>
      {:else if at.kind === "hidden"}
        <div class="row hunk" style:top={`${String(place * ROW)}px`}>{@render gap(at)}</div>
      {:else if at.kind === "gone"}
        <div class="row file" style:top={`${String(place * ROW)}px`}>
          <span class="path">On files no longer in the diff</span>
        </div>
      {:else if at.kind === "more"}
        {@const file = at.file}
        <div class="row more" style:top={`${String(place * ROW)}px`}>
          <span class="expand"
            ><button
              type="button"
              class="step"
              aria-label={`Show ${String(EXPAND)} more lines`}
              title={`Show ${String(EXPAND)} more lines`}
              onclick={() => {
                void diff.expandRest(file);
              }}>↓</button
            ></span
          >{@render whole(file)}
        </div>
      {:else}
        {@const index = at.row}
        {@const row = diff.row(index)}
        {#if sideBySide && row?.kind === "context"}
          <div class="row split" style:top={`${String(place * ROW)}px`}>
            {@render both(
              "context",
              row.old,
              row.new,
              row.text,
              diff.spans(index) ?? [],
              diff.foundIn(index),
              { kind: "row", row: index },
            )}
          </div>
        {:else}
          {@const where: PickedLine = { kind: "row", row: index }}
          {@const codeRow = row?.kind === "context" || row?.kind === "added" || row?.kind === "removed"}
          {@const picked = codeRow ? diff.pickedIn(where, null) : undefined}
          {@const tinted = codeRow && diff.tintedIn(where, null)}
          <div
            class={["row", row?.kind ?? "waiting", tinted && "picked-line"]}
            style:top={`${String(place * ROW)}px`}
          >
            {#if row?.kind === "file"}
              {@const file = fileOfHeader(index)}
              {#if file === undefined}
                <span class="path">{named(row)}</span><ChangeCounts change={row.change} />
              {:else}
                <button
                  type="button"
                  class="toggle"
                  aria-expanded={!diff.collapsed(file)}
                  onclick={() => {
                    diff.toggle(file);
                  }}
                  ><span class="chevron">{diff.collapsed(file) ? "▸" : "▾"}</span><span class="path"
                    >{named(row)}</span
                  ></button
                ><ChangeCounts change={row.change} />{#if files[file]?.generated}<span class="count"
                    >Generated</span
                  >{/if}{#if diff.sinceReview(file) === "changed"}<span class="since"
                    >Changed since your Review</span
                  >{:else if diff.sinceReview(file) === "whitespace_only"}<span class="since"
                    >Whitespace only</span
                  >{/if}{@const viewed = diff.viewedOf(file)}{#if viewed !== undefined}<span class="viewed"
                    >{#if viewed === "changed_since_viewed"}<span class="since">Changed since viewed</span
                      >{/if}<label class="viewed-label"
                      ><input
                        type="checkbox"
                        checked={viewed === "viewed"}
                        disabled={readOnly || offline || diff.viewedPending(file)}
                        title={viewedTitle}
                        onchange={() => {
                          diff.toggleViewed(file, repositoryState);
                        }}
                      />Viewed</label
                    ></span
                  >{/if}
              {/if}
            {:else if row?.kind === "hunk"}
              {@const hidden = diff.layout.gapAt(index)}
              {#if hidden === undefined}
                <span class="number"></span><span class="number"></span>
              {:else}
                {@render gap(hidden)}
              {/if}<span class="text">{row.text}</span>
            {:else if row?.kind === "note"}
              <span class="number"></span><span class="number"></span><span class="text">{row.text}</span>
            {:else if row?.kind === "context"}
              {@render commentNumber(index, row.old)}{@render commentNumber(index, row.new)}{@render code(
                " ",
                row.text,
                diff.spans(index) ?? [],
                diff.foundIn(index),
                where,
                null,
                picked,
              )}
            {:else if row?.kind === "added"}
              <span class="number"></span>{@render commentNumber(index, row.new)}{@render code(
                "+",
                row.text,
                diff.spans(index) ?? [],
                diff.foundIn(index),
                where,
                null,
                picked,
              )}
            {:else if row?.kind === "removed"}
              {@render commentNumber(index, row.old)}<span class="number"></span>{@render code(
                "-",
                row.text,
                diff.spans(index) ?? [],
                diff.foundIn(index),
                where,
                null,
                picked,
              )}
            {/if}
          </div>
        {/if}
      {/if}
    {/each}
    {#each diff.layout.threadsIn(first, last) as placed (placed.laid.id)}
      {@const block = placed.laid.block}
      {#if block.kind === "peek"}
        {@const column = sideBySide ? block.peek.column : null}
        <PeekBox
          {diff}
          peek={block.peek}
          place={{
            kind: "inline",
            top: placed.shown * ROW,
            rows: placed.length,
            gutter: column === null ? 96 : 48,
            ...(column && { column }),
          }}
        />
      {:else if block.kind === "composer"}
        {@const composerSide = sideBySide && block.target.kind === "line" ? block.target.side : undefined}
        <div
          class={[
            "composer-block sans",
            composerSide === "LEFT" ? "left" : composerSide === "RIGHT" ? "right" : undefined,
          ]}
          style:top={`${String(placed.shown * ROW)}px`}
          {@attach measure(COMPOSER_ID)}
        >
          {#key block.target}
            <ReviewComposer
              {diff}
              target={block.target}
              {repositoryState}
              state={prState}
              onclose={() => diff.closeComposer()}
            />
          {/key}
        </div>
      {:else if block.kind === "stranded"}
        <!-- The stranded composer above its file's threads (#420): same form, measuring under its own id. -->
        {@const strandedSide = sideBySide && block.target.kind === "line" ? block.target.side : undefined}
        <div
          class={[
            "composer-block sans",
            strandedSide === "LEFT" ? "left" : strandedSide === "RIGHT" ? "right" : undefined,
          ]}
          style:top={`${String(placed.shown * ROW)}px`}
          {@attach measure(strandedId(newThreadKey(block.target)))}
        >
          {#key block.target}
            <ReviewComposer
              {diff}
              target={block.target}
              {repositoryState}
              state={prState}
              onclose={() => diff.dismissStranded(block.target)}
            />
          {/key}
        </div>
      {:else}
        {@const at = block.thread.at}
        {@const side = sideBySide && (at.kind === "row" || at.kind === "outside") ? at.side : undefined}
        <div
          class={["thread sans", side === "LEFT" ? "left" : side === "RIGHT" ? "right" : undefined]}
          role="group"
          aria-label="Review thread"
          style:top={`${String(placed.shown * ROW)}px`}
          {@attach measure(block.thread.id, block.index)}
        >
          <ReviewThread
            thread={block.thread}
            folded={diff.folded(block.index)}
            {now}
            ontoggle={() => {
              diff.toggleThread(block.index);
            }}
            {onlink}
            {onperson}
            {diff}
            repository={diff.repository}
            number={diff.number}
            {repositoryState}
            state={prState}
          />
        </div>
      {/if}
    {/each}
    {#if markedPlace !== undefined}
      <!-- A new landing draws the mark afresh, so it fades again. Once faded it goes, so a page the user
           comes back to doesn't mark the line again. -->
      {#key diff.marked}
        <div
          class={["mark landed", sideBySide && diff.marked?.side]}
          style:top={`${String(markedPlace * ROW)}px`}
          onanimationend={() => {
            diff.marked = undefined;
          }}
        ></div>
      {/key}
    {/if}
  </div>
</div>

<style>
  .scroller {
    position: absolute;
    inset: 0;
    overflow: auto;
    overscroll-behavior: contain;
  }

  .scroller:focus-visible {
    outline: 1px solid currentColor;
  }

  /* A thread stays as wide as the tab, however far across the code scrolls, and reads as prose. Side by
     side, one on a line stays in the column of its side, as wide as that column and past its 48 px gutter,
     while the other column stays empty beside it (#1080). */
  .thread {
    position: absolute;
    left: var(--across);
    width: var(--width);
    box-sizing: border-box;
    padding-left: 96px;
    border-top: 1px solid color-mix(in srgb, currentColor 15%, transparent);
    border-bottom: 1px solid color-mix(in srgb, currentColor 15%, transparent);
    background: color-mix(in srgb, currentColor 4%, transparent);
  }

  .thread.left,
  .thread.right {
    width: calc(var(--width) / 2);
    padding-left: var(--gutter);
  }

  .thread.right {
    left: calc(var(--across) + var(--width) / 2);
  }

  /* The new review thread composer stays as wide as the tab, however far across the code scrolls. Side
     by side, it stays in the column of its target's side, as wide as that column and past its 48 px gutter,
     as a review thread does (#406, #1080). The form's own margin gives the gutter in the unified view. */
  .composer-block {
    position: absolute;
    left: var(--across);
    width: var(--width);
    box-sizing: border-box;
  }

  .composer-block.left,
  .composer-block.right {
    width: calc(var(--width) / 2);
  }

  .composer-block.right {
    left: calc(var(--across) + var(--width) / 2);
  }

  .composer-block.left :global(.composer),
  .composer-block.right :global(.composer) {
    margin-left: var(--gutter);
  }

  /* A commentable line's number looks like the plain number, and shows what it offers. */
  button.number {
    height: 20px;
    padding: 0 8px 0 0;
    border: 0;
    font: inherit;
    line-height: 20px;
    background: none;
    cursor: pointer;
    user-select: none;
  }

  button.number:hover {
    background: color-mix(in srgb, var(--accent) 20%, transparent);
    color: var(--accent);
  }

  /* The line Go to definition landed on, in window.css's `landed` colour, which fades out. Side by side,
     only the half of its hit's side. */
  .mark {
    position: absolute;
    right: 0;
    left: 0;
    height: 20px;
    pointer-events: none;
    animation: fade 1.6s ease-out forwards;
  }

  .mark.base,
  .mark.head {
    right: auto;
    width: calc(var(--width) / 2);
  }

  .mark.base {
    left: var(--across);
  }

  .mark.head {
    left: calc(var(--across) + var(--width) / 2);
  }

  @keyframes fade {
    to {
      opacity: 0;
    }
  }

  /* Its own stacking context, so the peek's edge rises only above the rows and threads. */
  .spacer {
    position: relative;
    isolation: isolate;
  }

  .row {
    position: absolute;
    left: 0;
    right: 0;
  }

  .file {
    gap: 12px;
    padding-left: 8px;
    font-weight: 600;
    border-top: 1px solid color-mix(in srgb, currentColor 20%, transparent);
    background: color-mix(in srgb, currentColor 6%, transparent);
  }

  .count {
    font-weight: normal;
    color: var(--fg-muted);
  }

  /* A file changed since the user's Stale review, in the danger colour its badge has. */
  .since {
    font-weight: normal;
    color: var(--danger);
  }

  /* The file's Viewed checkbox sits at the header's right end, showing GitHub's state without changing it. */
  .viewed {
    display: flex;
    gap: 8px;
    align-items: center;
    padding-right: 8px;
    margin-left: auto;
    font-weight: normal;
    color: var(--fg-muted);
  }

  .viewed-label {
    display: flex;
    gap: 4px;
    align-items: center;
  }

  .viewed-label input {
    margin: 0;
  }

  /* A file's header opens and closes it, and looks like the text around it. */
  .toggle {
    display: flex;
    gap: 4px;
    padding: 0;
    border: 0;
    background: none;
  }

  .chevron {
    width: 1ch;
  }

  .hunk,
  .more {
    background: color-mix(in srgb, var(--accent) 10%, transparent);
    color: var(--fg-muted);
  }

  /* A gap's buttons take the place of the two columns of line numbers. */
  .expand {
    display: flex;
    flex: none;
    width: 96px;
  }

  .step,
  .whole {
    padding: 0 6px;
    border: 0;
    background: none;
  }

  .step {
    width: 24px;
    padding: 0;
  }

  .whole {
    flex: none;
    margin-right: 8px;
    text-decoration: underline;
  }

  .step:hover,
  .whole:hover {
    background: color-mix(in srgb, var(--accent) 20%, transparent);
  }

  /* Side by side, each side takes half the row, and keeps its own background. */
  .side {
    display: flex;
    flex: 1 1 50%;
    min-width: 0;
  }

  /* Side by side, a row stays as wide as the tab, and scrolling across moves the code on both sides while
     the line numbers stay. Each side holds as much of its line as fits, so the halves stay in view however
     long the PR's longest line is. */
  .split {
    left: var(--across);
    right: auto;
    width: var(--width);
  }

  .clip {
    flex: 1;
    min-width: 0;
    overflow: hidden;
  }

  /* The code moves across inside its side's clip, the only clip a side has. */
  .clip > .text {
    margin-left: calc(-1 * var(--across));
  }

  .side + .side {
    border-left: 1px solid color-mix(in srgb, currentColor 15%, transparent);
  }

  .note {
    font-style: italic;
    color: var(--fg-muted);
  }

  /* The search's matches show on the theme's find colour, and the one the tab is on stands out from them. */
  .text :global(.match) {
    background: color-mix(in srgb, var(--find) 40%, transparent);
  }

  .text :global(.current) {
    background: var(--find-current);
    color: var(--find-current-fg);
  }
</style>
