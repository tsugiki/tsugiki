import { describe, expect, it } from "vitest";
import {
  nextRefreshWords,
  refreshDisplay,
  RING_CIRCUMFERENCE,
  ringOffset,
  syncStatusTip,
} from "./refresh-countdown";
import { stampOf } from "./time";

const START_MS = 10_000;
const DUE_MS = START_MS + 180_000;
const SYNCED_AT = "2026-11-05T12:00:00Z";
const scheduled = {
  repository: "python/cpython",
  state: { kind: "scheduled", startedAt: START_MS, dueAt: DUE_MS },
} as const;

describe("nextRefreshWords", () => {
  it("rounds remaining time to minutes and uses under 1 min below a minute", () => {
    expect(nextRefreshWords(180_000)).toBe("Next automatic refresh in about 3 min");
    expect(nextRefreshWords(90_000)).toBe("Next automatic refresh in about 2 min");
    expect(nextRefreshWords(60_000)).toBe("Next automatic refresh in about 1 min");
    expect(nextRefreshWords(59_999)).toBe("Next automatic refresh in under 1 min");
    expect(nextRefreshWords(1_000)).toBe("Next automatic refresh in under 1 min");
  });
});

describe("ringOffset", () => {
  it("goes from the full circumference at 0 to 0 at 1", () => {
    expect(ringOffset(0)).toBeCloseTo(RING_CIRCUMFERENCE);
    expect(ringOffset(0.5)).toBeCloseTo(RING_CIRCUMFERENCE / 2);
    expect(ringOffset(1)).toBeCloseTo(0);
  });
});

describe("refreshDisplay", () => {
  it("returns null when no schedule is published", () => {
    expect(refreshDisplay(null, START_MS)).toBeNull();
  });

  it("tracks beginning, halfway, near-end and deadline of a scheduled interval", () => {
    expect(refreshDisplay(scheduled, START_MS)).toEqual({
      kind: "counting",
      progress: 0,
      tip: "Next automatic refresh in about 3 min",
    });
    // Before start clamps progress at 0.
    expect(refreshDisplay(scheduled, START_MS - 1_000)).toEqual({
      kind: "counting",
      progress: 0,
      tip: "Next automatic refresh in about 3 min",
    });
    expect(refreshDisplay(scheduled, START_MS + 90_000)).toEqual({
      kind: "counting",
      progress: 0.5,
      tip: "Next automatic refresh in about 2 min",
    });
    expect(refreshDisplay(scheduled, START_MS + 120_000)).toEqual({
      kind: "counting",
      progress: 2 / 3,
      tip: "Next automatic refresh in about 1 min",
    });
    expect(refreshDisplay(scheduled, START_MS + 150_000)).toEqual({
      kind: "counting",
      progress: 5 / 6,
      tip: "Next automatic refresh in under 1 min",
    });
    // At and past the deadline, switches to Refresh queued instead of sticking at zero.
    expect(refreshDisplay(scheduled, DUE_MS)).toEqual({
      kind: "queued",
      text: "Refresh queued",
      tip: "Refresh queued",
    });
    expect(refreshDisplay(scheduled, DUE_MS + 60_000)).toEqual({
      kind: "queued",
      text: "Refresh queued",
      tip: "Refresh queued",
    });
  });

  it("treats a zero-length window as queued", () => {
    const empty = {
      repository: "python/cpython",
      state: { kind: "scheduled", startedAt: START_MS, dueAt: START_MS },
    } as const;
    expect(refreshDisplay(empty, START_MS)).toEqual({
      kind: "queued",
      text: "Refresh queued",
      tip: "Refresh queued",
    });
  });

  it("reports explicit queued and running states from the core", () => {
    expect(refreshDisplay({ repository: "python/cpython", state: { kind: "queued" } }, 0)).toEqual({
      kind: "queued",
      text: "Refresh queued",
      tip: "Refresh queued",
    });
    expect(refreshDisplay({ repository: "python/cpython", state: { kind: "running" } }, 0)).toEqual({
      kind: "running",
      text: "Refreshing",
      tip: "Refreshing",
    });
  });
});

describe("syncStatusTip", () => {
  it("keeps the last sync timestamp and appends the refresh state when present", () => {
    expect(syncStatusTip(null, null)).toBeUndefined();
    expect(syncStatusTip(SYNCED_AT, null)).toBe(`Last synced ${stampOf(SYNCED_AT)}`);
    expect(
      syncStatusTip(SYNCED_AT, {
        kind: "counting",
        progress: 0.5,
        tip: "Next automatic refresh in about 1 min",
      }),
    ).toBe(`Last synced ${stampOf(SYNCED_AT)} · Next automatic refresh in about 1 min`);
    expect(syncStatusTip(SYNCED_AT, { kind: "queued", text: "Refresh queued", tip: "Refresh queued" })).toBe(
      `Last synced ${stampOf(SYNCED_AT)} · Refresh queued`,
    );
  });
});
