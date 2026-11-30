// What a run of gates reports: a line for each gate, and the diagnostic a failed gate's log holds.

import { stripVTControlCharacters } from "node:util";

/** What one gate's run did: it ran and passed or failed, or the branch's changes didn't reach it. */
export type GateOutcome =
  | { recipe: string; outcome: "passed" | "failed"; seconds: number; exitCode: number; log: string }
  | { recipe: string; outcome: "skipped"; reason: string };

/** How many lines of a failed gate's log to keep, and how wide each of them may be. */
const EXCERPT_LINES = 12;
const EXCERPT_WIDTH = 240;

/**
 * The line a gate's outcome prints: its recipe, its outcome, the time it took, the code it exited with and
 * the log its whole output is in.
 */
export function formatGate(gate: GateOutcome): string {
  if (gate.outcome === "skipped") {
    return `${gate.recipe}: skipped | ${gate.reason}`;
  }
  const seconds = gate.seconds.toFixed(1);
  return `${gate.recipe}: ${gate.outcome} in ${seconds}s | exit ${String(gate.exitCode)} | log ${gate.log}`;
}

/** The lines of a log that name a failure: an error, a failed test, or a marked failure. */
const DIAGNOSTIC = /^\s*(?:error\b|fail|npm error\b|\d+:\d+\s+error\b|[✗×✕]\s)/i;

/** The line `just` writes when a recipe fails. It names no failure of the gate's own. */
const JUST_FAILED = /^error: recipe `[\w-]+` failed/;

/**
 * The lines of a failed gate's log worth printing: the first one that names a failure and the lines after
 * it, or the log's last lines when it names none.
 */
export function diagnostic(log: string): string[] {
  const lines = log.split(/\r?\n/).map(preview);
  const first = lines.findIndex((line) => DIAGNOSTIC.test(line) && !JUST_FAILED.test(line));
  if (first === -1) {
    return lines.slice(-EXCERPT_LINES);
  }
  return lines.slice(first, first + EXCERPT_LINES);
}

/** A line as wide as an excerpt keeps it, without the terminal's control characters. */
function preview(line: string): string {
  const plain = stripVTControlCharacters(line);
  return plain.length > EXCERPT_WIDTH ? `${plain.slice(0, EXCERPT_WIDTH)}…` : plain;
}
