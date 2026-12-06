// Clocks that move words such as "3m ago" and "4 s" on by themselves.
import { MINUTE_MS, SECOND_MS } from "./time";

/** The span a `secondClock` ticks across: a start moment alone, or a start-to-end window. */
export type ClockSpan = string | { started_at: string; due_at: string };

/** The time now in milliseconds, set as the span `since` gives changes, then again `after` milliseconds past
 * its start and on each whole second after it, while it gives one and the component that calls this as it
 * starts is on screen, so a count of seconds since then moves on by itself once it shows. For a start-to-end
 * window, the clock stops once `now` reaches `due_at`, waking on the exact boundary if it falls between whole
 * seconds. */
export function secondClock(since: () => ClockSpan | null, after: number): { readonly now: number } {
  let now = $state(Date.now());
  $effect(() => {
    const span = since();
    if (span === null) return;
    const start = Date.parse(typeof span === "string" ? span : span.started_at);
    const end = typeof span === "string" ? null : Date.parse(span.due_at);
    let ticking: ReturnType<typeof setTimeout> | undefined;
    const tick = () => {
      const at = Date.now();
      now = at;
      if (end !== null && at >= end) return;
      const waited = at - start;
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
