import { readFileSync } from "node:fs";
import { expect, it } from "vitest";
import { CHANGED_LINES, hasText, needsPlacement } from "./unsent-text";

it("counts Unsent text that is a draft with words or a check in flight, and nothing else", () => {
  expect([
    hasText(null),
    hasText(undefined),
    hasText({ revision: 1, state: { kind: "draft", body: "", not_sent: false, needs_placement: false } }),
    hasText({
      revision: 1,
      state: { kind: "draft", body: "Some words", not_sent: false, needs_placement: false },
    }),
    hasText({ revision: 1, state: { kind: "checking", body: "" } }),
  ]).toEqual([false, false, false, true, true]);
});

it("matches the core's changed-lines refusal word for word, so stranding still triggers", () => {
  const reviewLines = readFileSync("../crates/core/src/fetching/review_lines.rs", "utf8");
  expect(reviewLines).toContain(`CHANGED_LINES: &str = "${CHANGED_LINES}"`);
});

it("names only a draft flagged as waiting for placement", () => {
  expect([
    needsPlacement(null),
    needsPlacement(undefined),
    needsPlacement({ revision: 1, state: { kind: "empty" } }),
    needsPlacement({ revision: 1, state: { kind: "checking", body: "Words" } }),
    needsPlacement({
      revision: 1,
      state: { kind: "draft", body: "Words", not_sent: false, needs_placement: false },
    }),
    needsPlacement({
      revision: 1,
      state: { kind: "draft", body: "Words", not_sent: false, needs_placement: true },
    }),
  ]).toEqual([false, false, false, false, false, true]);
});
