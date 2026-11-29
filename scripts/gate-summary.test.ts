import { expect, test } from "vitest";

import {
  type GateReport,
  gateLine,
  isGateDiagnostic,
  isGateFailureMarker,
  isJustWrapper,
} from "./gate-summary.ts";

test.each([
  "error: unused variable",
  "error[E0308]: mismatched types",
  "Error: Expected `;`",
  "FAIL src/lib/sample.test.ts > adds",
  "✖ 2 problems (2 errors, 0 warnings)",
  "[error] scripts/sample.ts: SyntaxError: Unexpected token",
  "src/lib/sample.svelte:3:5 - error TS2304: Cannot find name 'x'.",
  "  3:1  error  Unexpected var  no-var",
])("recognizes %j as a diagnostic", (line) => {
  expect(isGateDiagnostic(line)).toBe(true);
});

test.each(["FAIL src/lib/sample.test.ts > adds", "  ✘ failing"])(
  "recognizes %j as a reporter's failure marker",
  (line) => {
    expect(isGateFailureMarker(line)).toBe(true);
  },
);

test.each(["error: recipe `dupes` failed on line 141 with exit code 1", "error: Recipe `x` failed"])(
  "recognizes %j as just's wrapper",
  (line) => {
    expect(isJustWrapper(line)).toBe(true);
  },
);

test.each(["error: unused variable", "error: Justfile does not contain recipe `nope`"])(
  "leaves %j out of just's wrappers",
  (line) => {
    expect(isJustWrapper(line)).toBe(false);
  },
);

test.each(["error: unused variable", "Error: Expected `;`", "✖ 2 problems (2 errors, 0 warnings)"])(
  "leaves the generic %j out of the reporter's markers",
  (line) => {
    expect(isGateFailureMarker(line)).toBe(false);
  },
);

test.each([
  "Compiling tsugiki-core",
  "[warn] scripts/sample.ts",
  "  warning: unused import",
  "Summary [ 0.1s] 1 test run: 1 passed",
])("leaves %j to the fallback", (line) => {
  expect(isGateDiagnostic(line)).toBe(false);
});

test("reports a passed gate with its time, exit code and log", () => {
  const report: GateReport = {
    gate: "clippy",
    outcome: "passed",
    seconds: 12.34,
    exitCode: 0,
    log: ".temp/scratchpad/gates-a1/clippy.log",
  };
  expect(gateLine(report)).toBe(
    "clippy: passed in 12.3s | exit 0 | log .temp/scratchpad/gates-a1/clippy.log",
  );
});

test("reports a failed gate with its time, exit code and log", () => {
  const report: GateReport = {
    gate: "vitest",
    outcome: "failed",
    seconds: 45.6,
    exitCode: 1,
    log: ".temp/scratchpad/gates-a1/vitest.log",
  };
  expect(gateLine(report)).toBe(
    "vitest: failed in 45.6s | exit 1 | log .temp/scratchpad/gates-a1/vitest.log",
  );
});

test("reports a skipped gate as skipped, never as passed", () => {
  const report: GateReport = {
    gate: "clippy",
    outcome: "skipped",
    why: "this branch doesn't change what CI's job for it reads",
  };
  expect(gateLine(report)).toBe("clippy: skipped | this branch doesn't change what CI's job for it reads");
});
