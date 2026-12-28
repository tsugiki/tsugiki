import { readFileSync } from "node:fs";
import { expect, it } from "vitest";
import { CHANGED_LINES, hasText, needsPlacement } from "./unsent-text";

it("counts Unsent text that is a draft with words or a check in flight, and nothing else", () => {
  expect([
    hasText(null),
    hasText(undefined),
    hasText({ revision: 1, state: { kind: "draft", body: "", not_sent: false } }),
    hasText({
      revision: 1,
      state: { kind: "draft", body: "Some words", not_sent: false },
    }),
    hasText({ revision: 1, state: { kind: "checking", body: "" } }),
    hasText({
      revision: 1,
      state: { kind: "stranded", body: "Some words", not_sent: false },
    }),
    hasText({
      revision: 1,
      state: { kind: "stranded", body: "", not_sent: false },
    }),
  ]).toEqual([false, false, false, true, true, true, false]);
});

it("matches the core's changed-lines refusal word for word, so stranding still triggers", () => {
  const reviewLines = readFileSync("../crates/core/src/fetching/review_lines.rs", "utf8");
  expect(reviewLines).toContain(`CHANGED_LINES: &str = "${CHANGED_LINES}"`);
});

it("names only stranded text as waiting for placement", () => {
  expect([
    needsPlacement(null),
    needsPlacement(undefined),
    needsPlacement({ revision: 1, state: { kind: "empty" } }),
    needsPlacement({ revision: 1, state: { kind: "checking", body: "Words" } }),
    needsPlacement({
      revision: 1,
      state: { kind: "draft", body: "Words", not_sent: false },
    }),
    needsPlacement({
      revision: 1,
      state: { kind: "stranded", body: "Words", not_sent: false },
    }),
  ]).toEqual([false, false, false, false, false, true]);
});
