// Planning and reporting for multi-gate recipes (`just preflight` and `just check`).
import { stripVTControlCharacters } from "node:util";

import type { TestOutput } from "./crate-test-summary.ts";
import { keepLogTail, previewLine } from "./log-preview.ts";
import { changedJobs, EVERY_JOB, type Git, type Job } from "./scope.ts";

export type GateSuite = "preflight" | "check";

/** The gates CI can skip, each with CI's job for it. A gate not listed here always runs. */
export const JOB_OF: Readonly<Record<string, Job>> = {
  clippy: "rust",
  "rust-coverage": "rust",
  deny: "dependencies",
  machete: "dependencies",
  e2e: "e2e",
};

/** The gates each suite runs, in order, matching the dependencies in `justfile`. */
export const SUITE_GATES: Readonly<Record<GateSuite, readonly string[]>> = {
  preflight: [
    "rustfmt",
    "prettier",
    "doc-width",
    "dupes",
    "typos",
    "svelte-check",
    "vitest",
    "clippy",
    "rust-coverage",
  ],
  check: [
    "lint",
    "doc-width",
    "dupes",
    "svelte-check",
    "vitest",
    "clippy",
    "rust-coverage",
    "deny",
    "machete",
    "release-check",
    "e2e",
  ],
};

export function isGateSuite(value: string | undefined): value is GateSuite {
  return value === "preflight" || value === "check";
}

/** The jobs the branch needs since it left origin/main, or every job on main or when git can't say. */
export function branchJobs(runGit: Git, listUntracked: () => string[]): readonly Job[] {
  try {
    if (runGit("branch", "--show-current") === "main") {
      return EVERY_JOB;
    }
    return changedJobs(runGit, ["--merge-base", "origin/main"], listUntracked()).jobs;
  } catch {
    return EVERY_JOB;
  }
}

export interface GatePlan {
  run: string[];
  skipped: string[];
}

/** Splits `gates` into those `needed` jobs require and those skipped by branch scope, preserving order. */
export function partitionGates(gates: readonly string[], needed: readonly Job[]): GatePlan {
  const run: string[] = [];
  const skipped: string[] = [];
  for (const gate of gates) {
    const job = JOB_OF[gate];
    if (job === undefined || needed.includes(job)) {
      run.push(gate);
    } else {
      skipped.push(gate);
    }
  }
  return { run, skipped };
}

export interface GateStepResult {
  exitCode: number;
}

export interface GateRunOutcome<T extends GateStepResult> {
  completed: string[];
  skipped: string[];
  failedGate: string | undefined;
  lastStep: T | undefined;
}

/** Runs `plan.run` in order, stopping at the first gate that exits non-zero. */
export function executeGatePlan<T extends GateStepResult>(
  plan: GatePlan,
  runGate: (gate: string) => T,
): GateRunOutcome<T> {
  const completed: string[] = [];
  let failedGate: string | undefined;
  let lastStep: T | undefined;
  for (const gate of plan.run) {
    const step = runGate(gate);
    lastStep = step;
    if (step.exitCode !== 0) {
      failedGate = gate;
      break;
    }
    completed.push(gate);
  }
  return { completed, skipped: [...plan.skipped], failedGate, lastStep };
}

const JUST_RECIPE_FAILED = /^error: recipe `[^`]+` failed\b/i;
const WRAPPED_FAILED = /^Result: failed \| /;
const WRAPPED_LOG = /^Log: (.+)$/;
const DIAGNOSTIC =
  /^\s*(?:error(?:\[[^\]]+\])?:|Error:|FAIL\b|ABORT\b|TIMEOUT\b|Diff in |\[warn\] |✖ \d+ problem|Found \d+ |\d+:\d+\s+error\b)|^[^\s:][^:]*:\d+(?::\d+)?(?:: | is \d+ columns)/;

const MAX_EXCERPT_LINES = 12;

/**
 * Extracts a bounded failure excerpt from a single gate's captured output.
 * Wrapped gates (`vitest`, `svelte-check`, `clippy`, `rust-coverage`, `e2e`) already print a compact summary
 * and child log path, which this preserves. Direct gates keep a bounded window around the first diagnostic,
 * falling back to the bounded log tail when no recognized diagnostic appears.
 */
export async function gateFailureExcerpt(lines: TestOutput): Promise<string[]> {
  const tail: string[] = [];
  const wrapped: string[] = [];
  const window: string[] = [];
  let sawWrappedHeader = false;
  let readingWrapped = false;

  for await (const raw of lines) {
    const line = stripVTControlCharacters(raw);
    if (JUST_RECIPE_FAILED.test(line)) continue;

    if (WRAPPED_FAILED.test(line)) {
      sawWrappedHeader = true;
      continue;
    }
    if (sawWrappedHeader && !readingWrapped) {
      const logMatch = WRAPPED_LOG.exec(line);
      if (logMatch) {
        readingWrapped = true;
        wrapped.push(previewLine(`Gate log: ${logMatch[1]}`));
        continue;
      }
    }
    if (readingWrapped) {
      if (line.trim() !== "" && wrapped.length < MAX_EXCERPT_LINES) {
        wrapped.push(previewLine(line));
      }
      continue;
    }

    const preview = previewLine(line);
    if (window.length === 0 && DIAGNOSTIC.test(line)) {
      window.push(...tail.slice(-2), preview);
    } else if (window.length > 0 && window.length < MAX_EXCERPT_LINES) {
      window.push(preview);
    }
    keepLogTail(tail, line);
  }

  if (wrapped.length > 0) return wrapped;
  return window.length > 0 ? window : tail;
}

export interface GateSummaryInput {
  completed: readonly string[];
  skipped: readonly string[];
  failedGate?: string | undefined;
  excerpt?: readonly string[];
}

/** Formats the gate breakdown and bounded failure diagnostic printed after `printCommandResult`. */
export function formatGateRunSummary({
  completed,
  skipped,
  failedGate,
  excerpt = [],
}: GateSummaryInput): string[] {
  const lines = [`Completed gates: ${completed.length > 0 ? completed.join(", ") : "none"}`];
  if (skipped.length > 0) {
    lines.push(`Skipped gates: ${skipped.join(", ")}`);
  }
  if (failedGate !== undefined) {
    lines.push(`Failed gate: ${failedGate}`);
    lines.push(...excerpt);
  }
  return lines;
}
