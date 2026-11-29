// The order `just check` and `just preflight` run their gates in: each gate runs once, a gate the branch's
// changes don't reach says it was skipped instead, and the first failure stops the run with the gate's own
// exit code. gates.ts does the spawning, logging and printing; this module holds the decisions so a test can
// drive them.
import { gateLine } from "./gate-summary.ts";

/** Why a gate was skipped: scope.ts read what the branch changes and CI's job for it reads none of it. */
export const SKIP_REASON = "this branch doesn't change what CI's job for it reads";

/** What one gate's run gives back. */
export interface GateOutcome {
  /** How long the gate took, in seconds. */
  seconds: number;
  /** The exit code the gate returned. */
  exitCode: number;
  /** Where the gate's whole stdout and stderr went. */
  log: string;
  /** The bounded excerpt of the log to print when the gate failed. */
  excerpt: string[];
  /** Extra lines to print after the gate's own, such as why it could not start. */
  notes: string[];
}

/** What `runGates` asks of its caller: which gates run, how to run one, and where to print. */
export interface GateRun {
  /** Whether this branch reaches CI's job for the gate, so the gate runs. */
  runs(gate: string): boolean;
  /** Runs a gate and gives its result. */
  run(gate: string): Promise<GateOutcome>;
  /** Prints a line to the terminal. */
  print(line: string): void;
}

/**
 * Runs `gates` in the order given, once each, and stops at the first that fails. A gate `runs` rejects is
 * printed as skipped and never run. Gives the first failure's exit code, or 0 when every gate passed or was
 * skipped.
 */
export async function runGates(gates: readonly string[], context: GateRun): Promise<number> {
  for (const gate of new Set(gates)) {
    if (!context.runs(gate)) {
      context.print(gateLine({ gate, outcome: "skipped", why: SKIP_REASON }));
      continue;
    }
    const { seconds, exitCode, log, excerpt, notes } = await context.run(gate);
    context.print(gateLine({ gate, outcome: exitCode === 0 ? "passed" : "failed", seconds, exitCode, log }));
    for (const note of notes) context.print(note);
    if (exitCode === 0) continue;
    if (excerpt.length > 0) context.print(excerpt.join("\n"));
    return exitCode;
  }
  return 0;
}
