import { expect, test } from "vitest";
import { coverageSummary } from "./coverage-summary.ts";

test("reports Vitest counts on success", async () => {
  const counts = ["Test Files  12 passed (12)", "Tests  120 passed (120)"];
  expect(await coverageSummary("vitest", [" RUN  v5.1.0", ...counts], false)).toEqual({
    counts,
    details: [],
    excerpt: [],
  });
});

test("keeps the first Vitest test name and assertion ahead of noisy output", async () => {
  const name = " FAIL  test/example.test.ts > saves a draft";
  const assertion = "AssertionError: expected 1 to be 2";
  const counts = ["Test Files  1 failed | 11 passed (12)", "Tests  1 failed | 119 passed (120)"];
  const result = await coverageSummary(
    "vitest",
    ["Error: a setup warning", name, assertion, ...Array<string>(20).fill("stack"), ...counts],
    true,
  );
  expect(result.counts).toEqual(counts);
  expect(result.excerpt).toContain(name);
  expect(result.excerpt).toContain(assertion);
  expect(result.excerpt).toHaveLength(12);
});

test("reports failed Vitest thresholds after passing counts", async () => {
  const counts = ["Tests  120 passed (120)"];
  const threshold = "ERROR: Coverage for lines (99.25%) does not meet global threshold (100%)";
  expect(await coverageSummary("vitest", [...counts, threshold, "npm error"], true)).toEqual({
    counts,
    details: [threshold],
    excerpt: [],
  });
});

test("reports failed Rust thresholds after passing counts", async () => {
  const summary = "Summary [ 1.0s] 120 tests run: 120 passed, 0 skipped";
  const threshold = "Coverage for functions (99.00%, 99/100) is below 100%";
  expect(await coverageSummary("rust-coverage", [summary, threshold], true)).toEqual({
    counts: [summary],
    details: [threshold],
    excerpt: [],
  });
});

test("keeps the name of a Rust test that aborts", async () => {
  const aborted = "   ABORT [ 0.1s] tsugiki-core mirror::tests::quitting_stops_a_clone_under_way";
  const result = await coverageSummary(
    "rust-coverage",
    [aborted, ...Array<string>(20).fill("unrelated output"), "error: test run failed"],
    true,
  );
  expect(result.excerpt[0]).toBe(aborted);
});

test("keeps stale-bindings guidance after a passing Nextest summary and outside the excerpt", async () => {
  const summary = "Summary [ 1.0s] 120 tests run: 120 passed, 0 skipped";
  const failed = "    FAIL [ 0.1s] tsugiki-app::bindings key_table_bindings_are_up_to_date";
  const stale = "ui/src/lib/data/keymap.ts is out of date: run `npm run bindings` and commit the result";
  const result = await coverageSummary(
    "rust-coverage",
    [summary, failed, ...Array<string>(20).fill("stack"), stale],
    true,
  );
  expect(result.counts).toEqual([summary]);
  expect(result.details).toEqual([stale]);
  expect(result.excerpt).toEqual([failed, ...Array<string>(10).fill("stack")]);
});
