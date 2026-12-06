<script module lang="ts">
  export type MenuEntry = { label: string; run: (() => void) | undefined };
  export type MenuClose = "return-focus" | "outside-click" | "focus-away";
</script>

<script lang="ts">
  import { onMount } from "svelte";

  let {
    label,
    entries,
    x,
    y,
    contextRegion,
    onclose,
  }: {
    label: string;
    entries: MenuEntry[];
    x: number;
    y: number;
    contextRegion?: HTMLElement;
    onclose: (reason: MenuClose) => void;
  } = $props();

  let menu: HTMLElement;
  let outsidePress = false;
  const buttons = () => [...menu.querySelectorAll<HTMLButtonElement>("button:not(:disabled)")];

  function place() {
    const { width, height } = menu.getBoundingClientRect();
    menu.style.left = `${String(Math.max(0, Math.min(x, window.innerWidth - width)))}px`;
    menu.style.top = `${String(Math.max(0, Math.min(y, window.innerHeight - height)))}px`;
  }

  onMount(() => {
    place();
    (buttons()[0] ?? menu).focus({ preventScroll: true });
  });

  const inside = (target: EventTarget | null) => target instanceof Node && menu.contains(target);
  const inContext = (target: EventTarget | null) => target instanceof Node && contextRegion?.contains(target);

  function pick(run: () => void) {
    onclose("return-focus");
    run();
  }

  function keydown(e: KeyboardEvent) {
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      onclose("return-focus");
      return;
    }
    if (e.key === "Tab") {
      onclose("return-focus");
      return;
    }
    const items = buttons();
    const at = items.findIndex((item) => item === document.activeElement);
    if (e.key === "Enter") {
      e.preventDefault();
      if (!e.repeat) items[at]?.click();
      return;
    }
    const moves: Partial<Record<string, number>> = {
      ArrowDown: at + 1,
      ArrowUp: at - 1,
      Home: 0,
      End: items.length - 1,
    };
    const to = moves[e.key];
    if (to === undefined) return;
    e.preventDefault();
    items[Math.min(Math.max(to, 0), items.length - 1)]?.focus();
  }
</script>

<svelte:window
  onresize={place}
  onpointerdowncapture={(e) => (outsidePress = !inside(e.target))}
  onpointerupcapture={() => (outsidePress = false)}
  onpointercancelcapture={() => (outsidePress = false)}
  onclick={(e) => {
    if (!inside(e.target)) onclose("outside-click");
  }}
  oncontextmenucapture={(e) => {
    if (inside(e.target)) e.preventDefault();
    else if (!inContext(e.target)) onclose("focus-away");
  }}
/>

<div
  class="menu"
  role="menu"
  tabindex="-1"
  aria-label={label}
  bind:this={menu}
  onkeydown={keydown}
  onfocusout={(e) => {
    // Let an outside pointer press reach click or contextmenu before dismissing.
    if (!outsidePress && !inside(e.relatedTarget) && !inContext(e.relatedTarget)) onclose("focus-away");
  }}
>
  {#each entries as { label: title, run }, index (index)}
    <button
      type="button"
      role="menuitem"
      tabindex="-1"
      disabled={run === undefined}
      onclick={run && (() => pick(run))}>{title}</button
    >
  {/each}
</div>

<style>
  .menu {
    position: fixed;
    z-index: 3;
    display: flex;
    flex-direction: column;
    box-sizing: border-box;
    max-width: min(480px, 100vw);
    max-height: 100vh;
    overflow-y: auto;
    padding: 4px 0;
    font-size: 12px;
    background: var(--bg-overlay, Canvas);
    border: 1px solid color-mix(in srgb, currentColor 25%, transparent);
    border-radius: 4px;
  }

  .menu button {
    all: unset;
    flex-shrink: 0;
    overflow: hidden;
    padding: 2px 10px;
    text-overflow: ellipsis;
    white-space: nowrap;
    cursor: pointer;
  }

  .menu button:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .menu button:not(:disabled):hover,
  .menu button:focus-visible {
    background: color-mix(in srgb, currentColor 12%, transparent);
  }
</style>
