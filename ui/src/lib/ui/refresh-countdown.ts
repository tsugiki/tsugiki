// The status bar's countdown ring, elapsed timers, and remaining-time estimates for the open Repository's
// Workbench sync (#1214, #1215).
import type { ActiveElapsed, OpenSync, PhaseEstimate, RefreshSchedule } from "$lib/state/status.svelte";
import { syncedTip } from "./synced";
import { MINUTE_MS, SECOND_MS } from "./time";

const SECONDS_IN_MINUTE = 60;
const MINUTES_IN_HOUR = 60;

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
  | { kind: "running"; text: string; tip: string };

/** Coarse remaining time until the next automatic Workbench refresh, for the tooltip and screen readers. */
export function nextRefreshWords(remainingMs: number): string {
  if (remainingMs < MINUTE_MS) return "Next automatic refresh in under 1 min";
  const minutes = Math.round(remainingMs / MINUTE_MS);
  return `Next automatic refresh in about ${String(minutes)} min`;
}

/** Total active milliseconds elapsed for `elapsed` at monotonic `now` (`performance.now()`). */
export function activeElapsedMs(elapsed: ActiveElapsed, now: number): number {
  return elapsed.priorMs + Math.max(0, now - elapsed.sinceAt);
}

/** Formats an active sync's elapsed duration: "8 s elapsed", "1 min 5 s elapsed", "2 min elapsed", or
 * "1 h 5 min elapsed" (#1215). */
export function elapsedWords(elapsedMs: number): string {
  const totalSeconds = Math.max(0, Math.floor(elapsedMs / SECOND_MS));
  if (totalSeconds < SECONDS_IN_MINUTE) return `${String(totalSeconds)} s elapsed`;
  const totalMinutes = Math.floor(totalSeconds / SECONDS_IN_MINUTE);
  const seconds = totalSeconds % SECONDS_IN_MINUTE;
  if (totalMinutes < MINUTES_IN_HOUR) {
    return seconds === 0
      ? `${String(totalMinutes)} min elapsed`
      : `${String(totalMinutes)} min ${String(seconds)} s elapsed`;
  }
  const hours = Math.floor(totalMinutes / MINUTES_IN_HOUR);
  const minutes = totalMinutes % MINUTES_IN_HOUR;
  return minutes === 0 ? `${String(hours)} h elapsed` : `${String(hours)} h ${String(minutes)} min elapsed`;
}

/** Coarse remaining time for a first-sync phase estimate: "under 1 min left", "about 1 min left", or
 * "about 2 h left" (#1215). */
export function remainingWords(remainingMs: number): string {
  if (remainingMs < MINUTE_MS) return "under 1 min left";
  const minutes = Math.round(remainingMs / MINUTE_MS);
  if (minutes < MINUTES_IN_HOUR) return `about ${String(minutes)} min left`;
  const hours = Math.round(minutes / MINUTES_IN_HOUR);
  return `about ${String(hours)} h left`;
}

const ESTIMATE_SCOPE = {
  recent_issues: "Recent Issues",
} as const;

/** Tooltip segment naming the estimated scope and its coarse remaining time (#1215). */
export function phaseEstimateWords(estimate: PhaseEstimate): string {
  return `${ESTIMATE_SCOPE[estimate.scope]} · ${remainingWords(estimate.remaining_ms)}`;
}

/** The ring or status for `schedule` at `now` (`performance.now()` milliseconds), or null when nothing is
 * scheduled. */
export function refreshDisplay(schedule: RefreshSchedule | null, now: number): RefreshDisplay | null {
  if (schedule === null) return null;
  switch (schedule.state.kind) {
    case "queued":
      return { kind: "queued", text: "Refresh queued", tip: "Refresh queued" };
    case "running": {
      const text =
        schedule.state.elapsed === null
          ? "Refreshing"
          : `Refreshing · ${elapsedWords(activeElapsedMs(schedule.state.elapsed, now))}`;
      return { kind: "running", text, tip: text };
    }
    case "scheduled": {
      const { startedAt, dueAt } = schedule.state;
      const total = dueAt - startedAt;
      if (total <= 0 || now >= dueAt) {
        return { kind: "queued", text: "Refresh queued", tip: "Refresh queued" };
      }
      const progress = Math.max(0, Math.min(1, (now - startedAt) / total));
      return {
        kind: "counting",
        progress,
        tip: nextRefreshWords(dueAt - now),
      };
    }
  }
}

/** Tooltip for an active first sync: elapsed time, plus a coarse remaining-time estimate when the current
 * phase has a stable total and enough samples (#1215). */
export function firstSyncTip(open: OpenSync | null, now: number): string | undefined {
  if (open === null || open.part === "refresh") return undefined;
  const parts: string[] = [];
  if (open.elapsed !== null) {
    parts.push(elapsedWords(activeElapsedMs(open.elapsed, now)));
  }
  if (open.estimate !== null) {
    parts.push(phaseEstimateWords(open.estimate));
  }
  return parts.length === 0 ? undefined : parts.join(" · ");
}

/** The tooltip for the sync status button: the last sync timestamp plus refresh state, or the first sync's
 * elapsed time and estimate while it runs. */
export function syncStatusTip(
  lastSyncAt: string | null,
  display: RefreshDisplay | null,
  firstSync?: string,
): string | undefined {
  const synced = syncedTip(lastSyncAt);
  if (synced === undefined) return firstSync;
  if (display === null) return synced;
  return `${synced} · ${display.tip}`;
}
