import { expect, test } from "vitest";
import { gateExcerpt } from "./gate-report.ts";

test.each([
  "error[E0308]: mismatched types",
  "[warn] scripts/gates.ts",
  "  19:6  error  Unexpected any",
  " FAIL  src/routes/page.test.ts",
])("retains the first diagnostic from a noisy failure (%s)", async (diagnostic) => {
  const noise = Array<string>(30).fill("later output");
  const lines = ["older output", "running gate", `\u001b[31m${diagnostic}\u001b[0m`, ...noise];
  expect(await gateExcerpt(lines, true)).toEqual([
    "older output",
    "running gate",
    diagnostic,
    ...noise.slice(0, 9),
  ]);
});

test("falls back to the bounded tail when only Just reports a failure", async () => {
  const long = "x".repeat(240);
  const footer = "error: recipe `lint` failed on line 2 with exit code 7";
  const end = [...Array<string>(10).fill("output"), `${long}…`, footer];
  expect(await gateExcerpt(["old", ...end.slice(0, 10), long + "extra", footer], true)).toEqual(end);
});

test("keeps the check report at the end of captured ship output", async () => {
  const report = [
    "Result: failed | Recipe: check | Time: 1.2s | Exit: 7",
    "Log: .temp/scratchpad/check-abc/output.log",
    "Passed: lint",
    "Skipped: e2e (outside branch scope)",
    "Failed: doc-width",
    ...Array<string>(12).fill("diagnostic"),
    "error: recipe `check` failed on line 4 with exit code 7",
  ];
  expect(await gateExcerpt(["old output", ...report], false)).toEqual(report);
});
