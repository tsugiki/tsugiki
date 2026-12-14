import { describe, expect, it } from "vitest";
import {
  activeElapsedMs,
  elapsedWords,
  firstSyncTip,
  nextRefreshWords,
  phaseEstimateWords,
  refreshDisplay,
  remainingWords,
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

describe("elapsedWords", () => {
  it("formats seconds, minutes and hours cleanly", () => {
    expect(elapsedWords(-500)).toBe("0 s elapsed");
    expect(elapsedWords(0)).toBe("0 s elapsed");
    expect(elapsedWords(8_900)).toBe("8 s elapsed");
    expect(elapsedWords(59_999)).toBe("59 s elapsed");
    expect(elapsedWords(60_000)).toBe("1 min elapsed");
    expect(elapsedWords(65_000)).toBe("1 min 5 s elapsed");
    expect(elapsedWords(120_000)).toBe("2 min elapsed");
    expect(elapsedWords(3_600_000)).toBe("1 h elapsed");
    expect(elapsedWords(3_900_000)).toBe("1 h 5 min elapsed");
  });
});

describe("remainingWords and phaseEstimateWords", () => {
  it("rounds remaining time coarsely and names the scope", () => {
    expect(remainingWords(0)).toBe("under 1 min left");
    expect(remainingWords(59_999)).toBe("under 1 min left");
    expect(remainingWords(60_000)).toBe("about 1 min left");
    expect(remainingWords(89_999)).toBe("about 1 min left");
    expect(remainingWords(90_000)).toBe("about 2 min left");
    expect(remainingWords(3_540_000)).toBe("about 59 min left");
    expect(remainingWords(3_600_000)).toBe("about 1 h left");
    expect(remainingWords(5_400_000)).toBe("about 2 h left");
    expect(phaseEstimateWords({ scope: "recent_issues", remaining_ms: 70_000 })).toBe(
      "Recent Issues · about 1 min left",
    );
  });
});

describe("activeElapsedMs", () => {
  it("adds prior active time and clamps negative clock skew to zero", () => {
    expect(activeElapsedMs({ priorMs: 5_000, sinceAt: 20_000 }, 23_000)).toBe(8_000);
    expect(activeElapsedMs({ priorMs: 5_000, sinceAt: 20_000 }, 19_000)).toBe(5_000);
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

  it("reports explicit queued and running states, with elapsed time once calibrated", () => {
    expect(refreshDisplay({ repository: "python/cpython", state: { kind: "queued" } }, 0)).toEqual({
      kind: "queued",
      text: "Refresh queued",
      tip: "Refresh queued",
    });
    expect(
      refreshDisplay({ repository: "python/cpython", state: { kind: "running", elapsed: null } }, 0),
    ).toEqual({
      kind: "running",
      text: "Refreshing",
      tip: "Refreshing",
    });
    expect(
      refreshDisplay(
        {
          repository: "python/cpython",
          state: { kind: "running", elapsed: { priorMs: 3_000, sinceAt: 10_000 } },
        },
        15_000,
      ),
    ).toEqual({
      kind: "running",
      text: "Refreshing · 8 s elapsed",
      tip: "Refreshing · 8 s elapsed",
    });
  });
});

describe("firstSyncTip", () => {
  const base = {
    repository: "python/cpython",
    part: "window" as const,
    pages: 3,
    load: null,
    elapsed: null,
    estimate: null,
  };

  it("returns undefined for null, refresh, or uncalibrated paused state", () => {
    expect(firstSyncTip(null, 10_000)).toBeUndefined();
    expect(firstSyncTip({ ...base, part: "refresh" }, 10_000)).toBeUndefined();
    expect(firstSyncTip(base, 10_000)).toBeUndefined();
  });

  it("formats elapsed time alone and appends a phase estimate when present", () => {
    expect(firstSyncTip({ ...base, elapsed: { priorMs: 0, sinceAt: 10_000 } }, 22_000)).toBe("12 s elapsed");
    expect(
      firstSyncTip(
        {
          ...base,
          elapsed: { priorMs: 10_000, sinceAt: 20_000 },
          estimate: { scope: "recent_issues", remaining_ms: 70_000 },
        },
        25_000,
      ),
    ).toBe("15 s elapsed · Recent Issues · about 1 min left");
    expect(
      firstSyncTip({ ...base, estimate: { scope: "recent_issues", remaining_ms: 30_000 } }, 25_000),
    ).toBe("Recent Issues · under 1 min left");
  });
});

describe("syncStatusTip", () => {
  it("keeps the last sync timestamp and appends the refresh state, or uses the first-sync tooltip", () => {
    expect(syncStatusTip(null, null)).toBeUndefined();
    expect(syncStatusTip(null, null, "12 s elapsed · Recent Issues · about 1 min left")).toBe(
      "12 s elapsed · Recent Issues · about 1 min left",
    );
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
    expect(
      syncStatusTip(SYNCED_AT, {
        kind: "running",
        text: "Refreshing · 8 s elapsed",
        tip: "Refreshing · 8 s elapsed",
      }),
    ).toBe(`Last synced ${stampOf(SYNCED_AT)} · Refreshing · 8 s elapsed`);
  });
});
