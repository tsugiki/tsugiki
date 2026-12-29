import { expect, test } from "vitest";
import { crateTestSummary } from "./crate-test-summary.ts";

test("reports Nextest counts on success", async () => {
  const summary = "Summary [ 0.1s] 1 test run: 1 passed, 0 skipped";
  expect(await crateTestSummary(["Compiling", ` \u001b[32m${summary}\u001b[0m`], false)).toEqual({
    summary,
    excerpt: [],
  });
});

test("keeps the first compiler error when later output is noisy", async () => {
  const error = "error[E0308]: mismatched types";
  const { excerpt } = await crateTestSummary(["Compiling", error, ...Array<string>(30).fill("noise")], true);
  expect(excerpt).toEqual(["Compiling", error, ...Array<string>(10).fill("noise")]);
});

test("reports a failing test and its summary", async () => {
  const fail = "   FAIL [ 0.1s] sample::fails";
  const summary = "Summary [ 0.1s] 1 test run: 0 passed, 1 failed, 0 skipped";
  expect(await crateTestSummary([fail, summary], true)).toEqual({ summary, excerpt: [fail, summary] });
});

test("keeps a line whole when its grapheme count fits, even past the UTF-16 limit", async () => {
  // 61 flags are 244 UTF-16 units but 61 grapheme clusters: past the fast path, under the 240 cap.
  const flags = "🇺🇸".repeat(61);
  expect(flags.length).toBeGreaterThan(240);
  expect(await crateTestSummary([flags], true)).toEqual({ summary: "", excerpt: [flags] });
});

test("bounds the fallback tail by line count and length", async () => {
  const long = "x".repeat(300);
  const lines = ["old", ...Array<string>(11).fill("noise"), long + "more"];
  expect(await crateTestSummary(lines, true)).toEqual({
    summary: "",
    excerpt: [...Array<string>(11).fill("noise"), `${long.slice(0, 239)}…`],
  });
});
