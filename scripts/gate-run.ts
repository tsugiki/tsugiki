// The gates a run covers: which of them the branch's changes reach, which it skips, and what it reports for
// each.

import { readFileSync } from "node:fs";
import { join } from "node:path";

import { diagnostic, formatGate, type GateOutcome } from "./gate-report.ts";
import { type LoggedRun, slashed } from "./run.ts";
import type { Job } from "./scope.ts";

/** The gates CI can skip, each with CI's job for it. A gate named but not listed here always runs. */
const JOB_OF: Record<string, Job> = {
  clippy: "rust",
  "rust-coverage": "rust",
  deny: "dependencies",
  machete: "dependencies",
  e2e: "e2e",
};

/** How a gate's recipe runs, so a test can stand in for `just`. */
export type RunGate = (recipe: string, log: string) => LoggedRun;

/**
 * Runs the gates named, in that order, and reports each one as it finishes. A gate whose CI job the branch's
 * changes don't reach is skipped and never runs. The run stops at the first gate that fails, and ends with
 * that gate's exit code.
 */
export function runGates(
  gates: readonly string[],
  jobs: readonly Job[],
  folder: string,
  run: RunGate,
  report: (line: string) => void,
): number {
  for (const gate of gates) {
    const job = JOB_OF[gate];
    if (job !== undefined && !jobs.includes(job)) {
      report(
        formatGate({
          recipe: gate,
          outcome: "skipped",
          reason: `the branch doesn't change what CI's ${job} job reads`,
        }),
      );
      continue;
    }
    const log = slashed(join(folder, `${gate}.log`));
    const result = run(gate, log);
    const outcome: GateOutcome = {
      recipe: gate,
      outcome: result.exitCode === 0 ? "passed" : "failed",
      seconds: result.seconds,
      exitCode: result.exitCode,
      log,
    };
    report(formatGate(outcome));
    if (result.exitCode !== 0) {
      for (const line of diagnostic(readFileSync(log, "utf8"))) {
        report(line);
      }
      return result.exitCode;
    }
  }
  return 0;
}
