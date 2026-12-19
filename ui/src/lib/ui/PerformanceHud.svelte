<script lang="ts">
  // The performance HUD's panel (ADR 0017): each number against its budget, red while it misses, and a
  // recording that writes a summary line for the release's notes to the log, and a line per long frame.
  import { itemName } from "$lib/state/action-notice.svelte";
  import { describeCause } from "$lib/state/frame-causes";
  import { nextFrameLimit } from "$lib/state/frames";
  import {
    BUDGETS,
    hudBottom,
    type HudState,
    type ItemOpening,
    type JumpTimes,
    type StartupBreakdown,
    type StartupPhase,
  } from "$lib/state/hud.svelte";

  let {
    hud,
    refreshing,
    statusBarHeight = 0,
  }: { hud: HudState; refreshing: boolean; statusBarHeight?: number } = $props();

  $effect(() => {
    hud.refreshing(refreshing);
  });

  /** The panel's drawn height, which a floating panel above it clears (#1072). */
  let drawn = $state(0);
  $effect(() => {
    hud.height = drawn;
  });

  /** Whether the Start-up row shows its phases. */
  let startupOpen = $state(false);

  /** The start-up phases by start time, each with its duration, as the log words them. */
  function startupDetails(breakdown: StartupBreakdown | undefined): string[] {
    if (breakdown === undefined) return [];
    const details: { start: number; words: string }[] = [];
    const add = (name: string, phase: StartupPhase | null | undefined) => {
      if (phase) {
        details.push({
          start: phase.start_ms,
          words: `${name} started at ${phase.start_ms.toFixed(1)} ms and took ${phase.duration_ms.toFixed(1)} ms`,
        });
      }
    };
    add("Webview navigation", breakdown.webview_navigation);
    add("Window and webview setup", breakdown.window);
    add("Core and database readiness", breakdown.core_database);
    add("Window shown to home request", breakdown.window_shown_to_home_request);
    add("Home request", breakdown.home_request);
    add("Home reply to Workbench listeners", breakdown.home_reply_to_listeners);
    add("Workbench listener registration", breakdown.workbench_listener_registration);
    add("Workbench listeners to first request", breakdown.workbench_listeners_to_first_request);
    if (typeof breakdown.first_request_ms === "number") {
      details.push({
        start: breakdown.first_request_ms,
        words: `First Workbench request at ${breakdown.first_request_ms.toFixed(1)} ms`,
      });
    }
    add("First Workbench query", breakdown.first_query);
    add("Rows to a usable Workbench", breakdown.render);
    return details.sort((a, b) => a.start - b.start).map((detail) => detail.words);
  }

  const ms = (value: number | undefined, digits = 1) =>
    value === undefined ? "—" : `${value.toFixed(digits)} ms`;
  const over = (value: number | undefined, budget: number) => value !== undefined && value > budget;

  const keyLimit = $derived(nextFrameLimit(hud.interval));
  const frameBudget = `${String(BUDGETS.frame)} ms`;
  /** The item last timed as the HUD names it: "Issue #1234" or "PR #1234", or "Item" before one opens. */
  const opened = $derived(
    hud.item === undefined ? "Item" : itemName({ kind: hud.item.kind, number: hud.item.number }),
  );
  const lines = $derived([
    {
      name: "Start-up",
      value: ms(hud.startup, 0),
      budget: "1 s",
      missed: over(hud.startup, BUDGETS.startup),
    },
    { name: "Key to frame", value: ms(hud.key), budget: ms(keyLimit), missed: over(hud.key, keyLimit) },
    {
      name: "Frame, latest",
      value: ms(hud.frames?.latest),
      budget: frameBudget,
      missed: over(hud.frames?.latest, BUDGETS.frame),
    },
    {
      name: "Frame, p95",
      value: ms(hud.frames?.p95),
      budget: frameBudget,
      missed: over(hud.frames?.p95, BUDGETS.frame),
    },
    {
      name: "Frame, worst",
      value: ms(hud.frames?.worst),
      budget: frameBudget,
      missed: over(hud.frames?.worst, BUDGETS.frame),
    },
    {
      name: `Frames over ${frameBudget}`,
      value: hud.frames ? `${String(hud.frames.overLimit)} of ${String(hud.frames.count)}` : "—",
      budget: "none",
      missed: over(hud.frames?.overLimit, 0),
    },
    {
      name: "Dropped in last refresh",
      value: hud.lastRefresh === undefined ? "—" : String(hud.lastRefresh),
      budget: "none",
      missed: over(hud.lastRefresh, 0),
    },
    {
      name: "View query",
      value: ms(hud.viewQuery),
      budget: `${String(BUDGETS.viewQuery)} ms`,
      missed: over(hud.viewQuery, BUDGETS.viewQuery),
    },
    {
      name: `${opened} from the database`,
      value: databaseWords(hud.item),
      budget: `${String(BUDGETS.itemFromDatabase)} ms`,
      missed: over(fromDatabase(hud.item), BUDGETS.itemFromDatabase),
    },
    {
      name: `${opened} from GitHub`,
      value: gitHubWords(hud.item),
      budget: "none set",
      missed: false,
    },
    {
      name: "Jump in a diff",
      value: jumpWords(hud.jump),
      budget: `${String(BUDGETS.jump)} ms`,
      missed: over(hud.jump?.rows, BUDGETS.jump),
    },
  ]);

  /** The jump's rows, and when their spans came if they showed plain. */
  function jumpWords(jump: JumpTimes | undefined): string {
    if (jump === undefined) return "—";
    if (jump.spans === jump.rows) return ms(jump.rows);
    return `${ms(jump.rows)}, plain ${jump.spans === null ? "so far" : `until ${ms(jump.spans)}`}`;
  }

  /** The database's part, once the window has shown it. */
  function fromDatabase(item: ItemOpening | undefined): number | undefined {
    return item === undefined || item.stage === "database" ? undefined : item.fromDatabase;
  }

  function databaseWords(item: ItemOpening | undefined): string {
    if (item === undefined) return "—";
    return item.stage === "database" ? "waiting" : ms(item.fromDatabase);
  }

  function gitHubWords(item: ItemOpening | undefined): string {
    switch (item?.stage) {
      case undefined:
        return "—";
      case "database":
      case "github":
        return "waiting";
      case "held":
        return "held";
      case "read":
        return ms(item.fromGitHub);
    }
  }

  /** The last long frame, with how long ago it was and its cause. */
  const longFrame = $derived.by(() => {
    const frame = hud.longFrame;
    if (frame === undefined) return undefined;
    const ago = Math.max(Math.round((hud.now - frame.end) / 1000), 0);
    return `Last long frame: ${ms(frame.duration)}, ${String(ago)} s ago, ${describeCause(frame.cause)}`;
  });
</script>

<aside
  class="mono"
  aria-label="Performance HUD"
  style:bottom={`${String(hudBottom(statusBarHeight))}px`}
  bind:clientHeight={drawn}
>
  <table>
    <thead>
      <tr><th scope="col">Measure</th><th scope="col">Now</th><th scope="col">Budget</th></tr>
    </thead>
    <tbody>
      {#each lines as line (line.name)}
        <tr class:miss={line.missed}>
          <th scope="row">
            {#if line.name === "Start-up"}
              <button
                type="button"
                class="disclosure"
                aria-expanded={startupOpen}
                onclick={() => {
                  startupOpen = !startupOpen;
                }}
              >
                <span aria-hidden="true">{startupOpen ? "▾" : "▸"}</span><span>{line.name}</span>
              </button>
            {:else}
              {line.name}
            {/if}
          </th>
          <td>{line.value}</td>
          <td>{line.budget}</td>
        </tr>
        {#if line.name === "Start-up" && startupOpen}
          <tr class="startup-detail">
            <td colspan="3">
              <ul>
                {#each startupDetails(hud.startupBreakdown) as detail (detail)}
                  <li>{detail}</li>
                {/each}
              </ul>
            </td>
          </tr>
        {/if}
      {/each}
    </tbody>
  </table>
  {#if longFrame}
    <p class="miss">{longFrame}</p>
  {/if}
  <!-- Above the button, which stays at the panel's pinned bottom edge as these lines come and go. -->
  {#if hud.written}
    <p class="written">{`Written to tsugiki.log: ${hud.written}`}</p>
  {/if}
  {#if hud.error}
    <p role="alert">{hud.error}</p>
  {/if}
  {#if hud.recording}
    <button onclick={() => void hud.stop()}>Stop recording</button>
  {:else}
    <button
      onclick={() => {
        hud.start();
      }}>Start recording</button
    >
  {/if}
</aside>

<style>
  /* A fixed width: a panel pinned to the right that grew with its lines would move its button out from under
     the pointer (#232). The button comes last, at the pinned bottom edge, for the same reason. */
  aside {
    position: fixed;
    /* Over the palette and the dialogs too, so "Stop recording" takes its click (window.css). */
    z-index: var(--layer-hud);
    right: 8px;
    width: 360px;
    padding: 6px 8px;
    font-size: 12px;
    line-height: 1.4;
    background: color-mix(in srgb, var(--bg-overlay) 95%, transparent);
    border: 1px solid var(--border);
    border-radius: 4px;
    box-shadow: 0 2px 8px var(--shadow);
  }

  table {
    border-collapse: collapse;
  }

  th,
  td {
    padding: 1px 6px 1px 0;
    font-weight: normal;
    text-align: left;
    white-space: nowrap;
  }

  thead th {
    color: var(--fg-muted);
  }

  td {
    text-align: right;
  }

  .miss {
    color: var(--danger);
  }

  button {
    margin-top: 4px;
  }

  .disclosure {
    margin-top: 0;
    padding: 0;
    border: none;
    background: none;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }

  .disclosure span[aria-hidden="true"] {
    margin-right: 4px;
  }

  .startup-detail td {
    padding: 2px 0 2px 10px;
    text-align: left;
    white-space: normal;
  }

  .startup-detail ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  p {
    margin: 4px 0 0;
    overflow-wrap: anywhere;
    user-select: text;
  }

  [role="alert"] {
    color: var(--danger);
  }
</style>
