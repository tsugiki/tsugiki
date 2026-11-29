import { expect, test } from "vitest";
import { gateDiagnostic } from "./gate-diagnostic.ts";

test.each([
  "error[E0308]: mismatched types",
  "src/widget.ts(8,1): error TS2322: Type mismatch",
  " FAIL  src/widget.test.ts",
  "typos....................................................................Failed",
  "[warn] scripts/widget.ts",
  "npm ERR! Missing script: lint",
  "docs/scope.md:27 is 112 columns",
  "scripts/one.ts:4-9 and scripts/two.ts:6-11 hold the same 37 tokens",
  "  21:5  error  Unexpected console statement  no-console",
  "Diff in /work/crates/core/src/lib.rs:23:",
  "ERROR: Coverage for lines (97%) does not meet global threshold (100%)",
])("retains the first diagnostic %s", async (diagnostic) => {
  const lines = [
    "older",
    "checking",
    "widget",
    `\u001b[31m${diagnostic}\u001b[0m`,
    ...Array<string>(20).fill("detail"),
    "error: a later failure",
  ];
  expect(await gateDiagnostic(lines)).toEqual(["checking", "widget", diagnostic, ...lines.slice(4, 13)]);
});

test("keeps a bounded tail when only Just reports an error", async () => {
  const long = "x".repeat(240);
  const wrapper = "error: Recipe `doc-width` failed on line 132 with exit code 7";
  expect(await gateDiagnostic(["old", ...Array<string>(10).fill("noise"), long + "more", wrapper])).toEqual([
    ...Array<string>(10).fill("noise"),
    long + "…",
    wrapper,
  ]);
});

test("omits Just's wrapper after a diagnostic", async () => {
  expect(await gateDiagnostic(["error: compiler stopped", "error: Recipe `clippy` failed"])).toEqual([
    "error: compiler stopped",
  ]);
});

test("returns no excerpt for empty output", async () => {
  expect(await gateDiagnostic([])).toEqual([]);
});
