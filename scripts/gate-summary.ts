// The line of a gate's output that starts the useful part of a failure, and the line that reports a gate's
// own outcome. `just check` and `just preflight` run many tools, each with its own reporter, so
// `isGateDiagnostic` matches the forms they share; `LogExcerpt` falls back to the log's end when none does.
import { isErrorLine } from "./log-excerpt.ts";

/**
 * A test reporter's explicit failure marker, which beats a generic error line: Nextest's, Vitest's or
 * Playwright's `FAIL`, and Playwright's `✘`. A passing Vitest test can print `Error:` in captured stderr
 * before the run reaches the failed test's `FAIL`.
 */
const FAILURE_MARKER = /^\s*(?:FAIL\b|✘)/;

/**
 * A line that starts a failure report in a gate's output, besides a compiler's own error: a capital `Error:`
 * from svelte-check, Prettier's `[error]`, ESLint's `3:1  error` detail or `✖` summary, or a TypeScript
 * `- error TS` line.
 */
const DIAGNOSTIC = /^\s*(?:✖|Error:|\[error\]|\d+:\d+\s+error\s|.*\s-\serror\sTS\d+)/;

/** Whether `line` is a test reporter's explicit failure marker. */
export function isGateFailureMarker(line: string): boolean {
  return FAILURE_MARKER.test(line);
}

/**
 * Whether `line` is the error just prints after a recipe's command fails. A gate's own message is above it,
 * so the excerpt drops it and keeps looking for that message or falls back to the log's end.
 */
export function isJustWrapper(line: string): boolean {
  return /^\s*error: recipe `[^`]+` failed\b/i.test(line);
}

/** Whether `line` starts a failure report in the output of `just check` or `just preflight`. */
export function isGateDiagnostic(line: string): boolean {
  return isGateFailureMarker(line) || isErrorLine(line) || DIAGNOSTIC.test(line);
}

/**
 * What a gate's run reports. Each outcome holds the fields it has, so a skipped gate has no exit code, time
 * or log to show.
 */
export type GateReport =
  | { gate: string; outcome: "passed" | "failed"; seconds: number; exitCode: number; log: string }
  | { gate: string; outcome: "skipped"; why: string };

/** The line that reports a finished or skipped gate to the terminal. */
export function gateLine(report: GateReport): string {
  if (report.outcome === "skipped") {
    return `${report.gate}: skipped | ${report.why}`;
  }
  const time = report.seconds.toFixed(1);
  return `${report.gate}: ${report.outcome} in ${time}s | exit ${String(report.exitCode)} | log ${report.log}`;
}
