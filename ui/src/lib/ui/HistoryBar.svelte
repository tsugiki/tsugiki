<!-- The slim bar over the Detail pane (#586): ‹ and › through what the pane showed, greyed out when there's
     nothing that way, and the title of the item on show. A right-click on an arrow lists the recent items
     that way, the nearest first. -->
<script lang="ts">
  import { currentOs, withKey } from "./keys";
  import PopupMenu, { type MenuClose } from "./PopupMenu.svelte";

  let {
    back,
    forward,
    current,
    ongo,
  }: {
    /** The titles of the items before the one on show, the nearest first. */
    back: string[];
    /** The titles of the items ahead of it, the nearest first. */
    forward: string[];
    /** The title of the item on show. */
    current: string;
    /** Goes `steps` items away, back for a negative number. */
    ongo: (steps: number) => void;
  } = $props();

  let menu = $state<{ way: -1 | 1; arrow: HTMLButtonElement; x: number; y: number }>();
  let bar = $state<HTMLElement>();
  const os = currentOs();

  const titles = (way: -1 | 1) => (way < 0 ? back : forward);
  const tooltip = (way: -1 | 1) => {
    const target = titles(way)[0];
    const word = way < 0 ? "Back" : "Forward";
    const action = way < 0 ? "go_back" : "go_forward";
    return target === undefined
      ? `${withKey(word, action, os)}: nothing there`
      : withKey(`${word} to ${target}`, action, os);
  };
  const go = (steps: number) => {
    menu = undefined;
    ongo(steps);
  };
  const entries = (way: -1 | 1) =>
    titles(way).map((label, index) => ({ label, run: () => go(way * (index + 1)) }));
  const openMenu = (e: MouseEvent & { currentTarget: HTMLButtonElement }, way: -1 | 1) => {
    e.preventDefault();
    if (menu?.way === way) {
      closeMenu("return-focus");
      return;
    }
    const arrow = e.currentTarget;
    const { left, bottom } = arrow.getBoundingClientRect();
    menu = { way, arrow, x: left, y: bottom };
  };
  const closeMenu = (reason: MenuClose) => {
    const arrow = menu?.arrow;
    menu = undefined;
    if (reason === "return-focus") arrow?.focus({ preventScroll: true });
  };
</script>

<nav class="history" aria-label="History" bind:this={bar}>
  {#each [-1, 1] as const as way (way)}
    <button
      class="arrow"
      aria-label={way < 0 ? "Back" : "Forward"}
      aria-haspopup="menu"
      title={tooltip(way)}
      disabled={titles(way).length === 0}
      onclick={() => {
        go(way);
      }}
      oncontextmenu={(e) => openMenu(e, way)}>{way < 0 ? "‹" : "›"}</button
    >
  {/each}
  <span class="current">{current}</span>
  {#if menu !== undefined}
    {@const { way, x, y } = menu}
    {#key way}
      <PopupMenu
        {x}
        {y}
        label={way < 0 ? "Recent items back" : "Recent items forward"}
        contextRegion={bar}
        entries={entries(way)}
        onclose={closeMenu}
      />
    {/key}
  {/if}
</nav>

<style>
  /* Stays at the top of the pane while a long Issue scrolls under it. */
  .history {
    position: sticky;
    top: 0;
    z-index: 1;
    display: flex;
    align-items: center;
    gap: 2px;
    min-width: 0;
    padding: 2px 0;
    font-size: 12px;
    background: var(--bg, Canvas);
    border-bottom: 1px solid color-mix(in srgb, currentColor 15%, transparent);
  }

  .arrow {
    all: unset;
    padding: 0 6px;
    font-size: 16px;
    line-height: 1;
    cursor: pointer;
  }

  .arrow:disabled {
    opacity: 0.35;
    cursor: default;
  }

  .arrow:not(:disabled):hover,
  .arrow:focus-visible {
    background: color-mix(in srgb, currentColor 12%, transparent);
  }

  .current {
    overflow: hidden;
    margin-left: 4px;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--fg-muted);
  }
</style>
