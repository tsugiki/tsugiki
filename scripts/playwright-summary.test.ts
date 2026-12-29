import { resolve } from "node:path";
import { expect, test } from "vitest";
import { playwrightSummary } from "./playwright-summary.ts";

const flaky = "[chromium] › e2e/retry.spec.ts:1:1 › recovers";
const failing = "[webkit] › e2e/broken.spec.ts:2:1 › fails";
const trace = "../.temp/playwright-results/broken-webkit-retry1/trace.zip";

test("uses the final failing test even when the flaky test's block came first", async () => {
  const output = [
    `  1) ${flaky} ─────`,
    "    Error: transient error",
    `  2) ${failing} › nested step`,
    "    Error: failed on the first attempt",
    "    Retry #1 ─────",
    "    Error: failed again",
    "    attachment #1: trace (application/zip) ─────",
    `    ${trace}`,
    "  \u001b[31m1 failed\u001b[0m",
    `    ${failing} ─────`,
    "  1 flaky",
    `    ${flaky}`,
    "  2 skipped",
    "  3 passed (4.1s)",
  ];
  expect(await playwrightSummary(output, true)).toEqual({
    summary: "1 failed, 1 flaky, 2 skipped, 3 passed",
    excerpt: [
      `First failure: ${failing}`,
      "Error: failed on the first attempt",
      `Trace: ${resolve("ui", trace)}`,
    ],
  });
});

test("reports a failure without a trace", async () => {
  const title = "e2e/broken.spec.ts:2:1 › fails";
  expect(
    await playwrightSummary(
      [`  1) ${title} ─────`, "    Error: browser could not launch", "  1 failed", `    ${title}`],
      true,
    ),
  ).toEqual({
    summary: "1 failed",
    excerpt: [`First failure: ${title}`, "Error: browser could not launch"],
  });
});

test("a recovered retry leaves the run successful", async () => {
  expect(await playwrightSummary([`  1) ${flaky} ─────`, "  1 flaky", `    ${flaky}`], false)).toEqual({
    summary: "1 flaky",
    excerpt: [],
  });
});

test("bounds the failure tail for an unrecognized reporter", async () => {
  const long = "x".repeat(300);
  expect(
    await playwrightSummary(["older output", ...Array<string>(11).fill("noise"), long + "more"], true),
  ).toEqual({ summary: "", excerpt: [...Array<string>(11).fill("noise"), `${long.slice(0, 239)}…`] });
});

test("keeps the log tail when the failure count has no identifiable test", async () => {
  const output = ["  1 failed", "runner stopped before printing a test title"];
  expect(await playwrightSummary(output, true)).toEqual({ summary: "1 failed", excerpt: output });
});
