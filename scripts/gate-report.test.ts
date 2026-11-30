import { describe, expect, it } from "vitest";

import { diagnostic, formatGate } from "./gate-report.ts";

describe("formatGate", () => {
  it("names the recipe, the outcome, the time, the exit code and the log", () => {
    const line = formatGate({
      recipe: "doc-width",
      outcome: "passed",
      seconds: 0.7,
      exitCode: 0,
      log: ".temp/scratchpad/gates-a/doc-width.log",
    });
    expect(line).toBe("doc-width: passed in 0.7s | exit 0 | log .temp/scratchpad/gates-a/doc-width.log");
  });

  it("names the gate that failed and the code it exited with", () => {
    const line = formatGate({
      recipe: "clippy",
      outcome: "failed",
      seconds: 12.34,
      exitCode: 101,
      log: ".temp/scratchpad/gates-a/clippy.log",
    });
    expect(line).toBe("clippy: failed in 12.3s | exit 101 | log .temp/scratchpad/gates-a/clippy.log");
  });

  it("says why a gate was skipped", () => {
    const line = formatGate({
      recipe: "e2e",
      outcome: "skipped",
      reason: "the branch doesn't change what CI's e2e job reads",
    });
    expect(line).toBe("e2e: skipped | the branch doesn't change what CI's e2e job reads");
  });
});

describe("diagnostic", () => {
  it("keeps the first line that names a failure, and the lines after it", () => {
    const log = ["a line of output", "error: the gate failed", "  at line 3", "more output"].join("\n");
    expect(diagnostic(log)).toEqual(["error: the gate failed", "  at line 3", "more output"]);
  });

  it.each([
    ["FAIL ui/src/lib/a.test.ts > suite > test", "a failed test"],
    ["Error: src/lib/a.svelte:3:2: 'x' is not defined.", "a type error"],
    ["  12:3  error  'x' is not defined  no-undef", "a lint error"],
    ["npm error code ELIFECYCLE", "a failed npm script"],
    ["  × the test failed", "a marked failure"],
    ["error[E0308]: mismatched types", "a compiler error"],
  ])("keeps %j, which names %s", (line) => {
    expect(diagnostic(`some output\n${line}\nmore output`)).toEqual([line, "more output"]);
  });

  it("keeps the log's last lines when none of them names a failure", () => {
    const log = Array.from({ length: 20 }, (_, at) => `line ${String(at)}`).join("\n");
    expect(diagnostic(log)).toEqual(Array.from({ length: 12 }, (_, at) => `line ${String(at + 8)}`));
  });

  it("passes over the line `just` writes when a recipe fails", () => {
    const log = ["docs/a.md:1 is 112 columns", "error: recipe `doc-width` failed on line 135"].join("\n");
    expect(diagnostic(log)).toEqual([
      "docs/a.md:1 is 112 columns",
      "error: recipe `doc-width` failed on line 135",
    ]);
  });

  it("keeps twelve lines at most", () => {
    const log = [
      "error: the gate failed",
      ...Array.from({ length: 20 }, (_, at) => `line ${String(at)}`),
    ].join("\n");
    expect(diagnostic(log)).toHaveLength(12);
  });

  it("cuts a long line short and drops the terminal's control characters", () => {
    const log = `error: ${"x".repeat(300)}${String.fromCharCode(27)}[31m`;
    const [line] = diagnostic(log);
    expect(line).toBe(`error: ${"x".repeat(233)}…`);
  });
});
