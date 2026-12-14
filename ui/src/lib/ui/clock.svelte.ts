// Clocks that move words such as "3m ago" and "4 s" on by themselves.
import { MINUTE_MS, SECOND_MS } from "./time";

/** A monotonic window in `performance.now()` milliseconds; `dueAt` is null for an open-ended timer. */
export type MonotonicWindow = { startedAt: number; dueAt: number | null };

function tickingClock(
  readNow: () => number,
  span: () => { start: number; end: number | null } | null,
  after: number,
): { readonly now: number } {
  let now = $state(readNow());
  $effect(() => {
    const bounds = span();
    if (bounds === null) return;
    const { start, end } = bounds;
    let ticking: ReturnType<typeof setTimeout> | undefined;
    const tick = () => {
      const at = readNow();
      now = at;
      if (end !== null && at >= end) return;
      const waited = Math.max(0, at - start);
      // To `after`, then to the next whole second after `start`, which a late timer doesn't push back.
      const step = waited < after ? after - waited : SECOND_MS - (waited % SECOND_MS);
      const next = end === null ? step : Math.min(step, end - at);
      ticking = setTimeout(tick, next);
    };
    const refresh = () => {
      clearTimeout(ticking);
      tick();
    };
    tick();
    document.addEventListener("visibilitychange", refresh);
    window.addEventListener("focus", refresh);
    return () => {
      clearTimeout(ticking);
      document.removeEventListener("visibilitychange", refresh);
      window.removeEventListener("focus", refresh);
    };
  });
  return {
    get now() {
      return now;
    },
  };
}

/** The wall-clock time now in milliseconds, set as the moment `since` gives changes, then again `after`
 * milliseconds past it and on each whole second after it, while it gives one and the component that calls
 * this as it starts is on screen, so a count of seconds since then moves on by itself once it shows. */
export function secondClock(since: () => string | null, after: number): { readonly now: number } {
  return tickingClock(
    () => Date.now(),
    () => {
      const start = since();
      return start === null ? null : { start: Date.parse(start), end: null };
    },
    after,
  );
}

/** Monotonic `performance.now()` time in milliseconds across `window`, ticking on whole seconds until
 * `dueAt` (stopping on the exact boundary) and catching up when the window returns into view or focus.
 * Using monotonic time keeps the countdown locked to the core's `Instant` scheduler across macOS sleep and
 * wall-clock jumps (#1214). */
export function monotonicSecondClock(window: () => MonotonicWindow | null): { readonly now: number } {
  return tickingClock(
    () => performance.now(),
    () => {
      const bounds = window();
      return bounds === null ? null : { start: bounds.startedAt, end: bounds.dueAt };
    },
    0,
  );
}

/** The time now, set again each minute while the component that calls this as it starts is on screen, so
 * words such as "3m ago" move on between syncs, and again when the window comes back into view or takes the
 * focus.
 * The time is a plain number, not a SvelteDate: a derived that read a SvelteDate's time once kept that time
 * for good, so the window's words stopped at launch (#1066). */
export function minuteClock(): { readonly now: Date } {
  let at = $state(Date.now());
  $effect(() => {
    const tick = () => {
      at = Date.now();
    };
    const ticking = setInterval(tick, MINUTE_MS);
    document.addEventListener("visibilitychange", tick);
    window.addEventListener("focus", tick);
    return () => {
      clearInterval(ticking);
      document.removeEventListener("visibilitychange", tick);
      window.removeEventListener("focus", tick);
    };
  });
  return {
    get now() {
      // Made anew on each read, so no reader can change it, and the `$state` above is what's reactive.
      // eslint-disable-next-line svelte/prefer-svelte-reactivity
      return new Date(at);
    },
  };
}
