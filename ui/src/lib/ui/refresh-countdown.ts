// The status bar's countdown ring and words for the open Repository's next automatic Workbench refresh
// (#1214).
import type { RefreshSchedule } from "$lib/state/status.svelte";
import { syncedTip } from "./synced";
import { MINUTE_MS } from "./time";

/** Radius of the 12x12 progress ring SVG, in viewBox units. */
export const RING_RADIUS = 4.5;

/** Circumference of the progress ring, used for `stroke-dasharray` and `stroke-dashoffset`. */
export const RING_CIRCUMFERENCE = 2 * Math.PI * RING_RADIUS;

/** The SVG `stroke-dashoffset` for a progress fraction in `[0, 1]`. */
export function ringOffset(progress: number): number {
  return RING_CIRCUMFERENCE * (1 - progress);
}

/** The countdown ring or status beside the last sync time for the open Repository's Workbench refresh. */
export type RefreshDisplay =
  | { kind: "counting"; progress: number; tip: string }
  | { kind: "queued"; text: "Refresh queued"; tip: "Refresh queued" }
  | { kind: "running"; text: "Refreshing"; tip: "Refreshing" };

/** Coarse remaining time until the next automatic Workbench refresh, for the tooltip and screen readers. */
export function nextRefreshWords(remainingMs: number): string {
  if (remainingMs < MINUTE_MS) return "Next automatic refresh in under 1 min";
  const minutes = Math.round(remainingMs / MINUTE_MS);
  return `Next automatic refresh in about ${String(minutes)} min`;
}

/** The ring or status for `schedule` at `now` (milliseconds since epoch), or null when nothing is
 * scheduled. */
export function refreshDisplay(schedule: RefreshSchedule | null, now: number): RefreshDisplay | null {
  if (schedule === null) return null;
  switch (schedule.state.kind) {
    case "queued":
      return { kind: "queued", text: "Refresh queued", tip: "Refresh queued" };
    case "running":
      return { kind: "running", text: "Refreshing", tip: "Refreshing" };
    case "scheduled": {
      const start = Date.parse(schedule.state.started_at);
      const due = Date.parse(schedule.state.due_at);
      const total = due - start;
      if (total <= 0 || now >= due) {
        return { kind: "queued", text: "Refresh queued", tip: "Refresh queued" };
      }
      const progress = Math.max(0, Math.min(1, (now - start) / total));
      return {
        kind: "counting",
        progress,
        tip: nextRefreshWords(due - now),
      };
    }
  }
}

/** The tooltip for the sync status button: the last sync timestamp, plus the next-refresh or active state. */
export function syncStatusTip(lastSyncAt: string | null, display: RefreshDisplay | null): string | undefined {
  const synced = syncedTip(lastSyncAt);
  if (synced === undefined) return undefined;
  if (display === null) return synced;
  return `${synced} · ${display.tip}`;
}
