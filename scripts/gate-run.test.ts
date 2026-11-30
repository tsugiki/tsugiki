import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

import { type RunGate, runGates } from "./gate-run.ts";
import { slashed } from "./run.ts";
import { EVERY_JOB } from "./scope.ts";

/** A stand-in for `just`: it writes the gate's output to the log and exits with the code it was given. */
function standIn(outputs: Record<string, string>, codes: Record<string, number>, ran: string[]): RunGate {
  return (recipe, log) => {
    ran.push(recipe);
    writeFileSync(log, outputs[recipe] ?? "");
    return { exitCode: codes[recipe] ?? 0, seconds: 1.5, signal: null };
  };
}

/** A folder of its own for the logs of one run. */
function folder(): string {
  return mkdtempSync(join(tmpdir(), "gates-"));
}

describe("runGates", () => {
  it("reports each gate it runs, with the log its output is in", () => {
    const logs = folder();
    const ran: string[] = [];
    const lines: string[] = [];
    const exitCode = runGates(["doc-width", "dupes"], EVERY_JOB, logs, standIn({}, {}, ran), (line) =>
      lines.push(line),
    );
    expect(ran).toEqual(["doc-width", "dupes"]);
    expect(exitCode).toBe(0);
    expect(lines).toEqual([
      `doc-width: passed in 1.5s | exit 0 | log ${slashed(join(logs, "doc-width.log"))}`,
      `dupes: passed in 1.5s | exit 0 | log ${slashed(join(logs, "dupes.log"))}`,
    ]);
  });

  it("reports a gate as it finishes, before the next one runs", () => {
    const logs = folder();
    const ran: string[] = [];
    const lines: string[] = [];
    const run: RunGate = (recipe, log) => {
      lines.push(`${recipe} ran`);
      return standIn({}, {}, ran)(recipe, log);
    };
    runGates(["doc-width", "dupes"], EVERY_JOB, logs, run, (line) => lines.push(line));
    expect(lines).toEqual([
      "doc-width ran",
      `doc-width: passed in 1.5s | exit 0 | log ${slashed(join(logs, "doc-width.log"))}`,
      "dupes ran",
      `dupes: passed in 1.5s | exit 0 | log ${slashed(join(logs, "dupes.log"))}`,
    ]);
  });

  it("skips a gate the branch's changes don't reach, and never runs it", () => {
    const logs = folder();
    const ran: string[] = [];
    const lines: string[] = [];
    const exitCode = runGates(["clippy", "doc-width"], ["ui"], logs, standIn({}, {}, ran), (line) =>
      lines.push(line),
    );
    expect(ran).toEqual(["doc-width"]);
    expect(exitCode).toBe(0);
    expect(lines[0]).toBe("clippy: skipped | the branch doesn't change what CI's rust job reads");
  });

  it("stops at the first gate that fails, and never starts the next one", () => {
    const logs = folder();
    const ran: string[] = [];
    const lines: string[] = [];
    const exitCode = runGates(
      ["doc-width", "dupes"],
      EVERY_JOB,
      logs,
      standIn({ "doc-width": "error: the line runs past 110 columns" }, { "doc-width": 1 }, ran),
      (line) => lines.push(line),
    );
    expect(ran).toEqual(["doc-width"]);
    expect(exitCode).toBe(1);
    expect(lines).toEqual([
      `doc-width: failed in 1.5s | exit 1 | log ${slashed(join(logs, "doc-width.log"))}`,
      "error: the line runs past 110 columns",
    ]);
  });

  it("ends with the code the failed gate exited with", () => {
    const logs = folder();
    const exitCode = runGates(
      ["clippy"],
      EVERY_JOB,
      logs,
      standIn({ clippy: "error[E0308]: mismatched types" }, { clippy: 101 }, []),
      () => undefined,
    );
    expect(exitCode).toBe(101);
  });
});
