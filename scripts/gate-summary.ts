// Planning and reporting for multi-gate recipes (`just ticket-gates`, `just preflight` and `just check`).
import { stripVTControlCharacters } from "node:util";

import type { TestOutput } from "./crate-test-summary.ts";
import { keepLogTail, previewLine } from "./log-preview.ts";
import {
  type MilestoneSummary,
  baseConfigKey,
  branchBase,
  isMilestoneBranch,
  milestoneBranchExists,
  openMilestones,
} from "./releasing.ts";
import { attempt } from "./run.ts";
import { changedJobs, EVERY_JOB, type Git, type Job } from "./scope.ts";

/** The gates CI can skip, each with CI's job for it. A gate not listed here always runs. */
export const JOB_OF: Readonly<Record<string, Job>> = {
  clippy: "rust",
  "rust-coverage": "rust",
  deny: "dependencies",
  machete: "dependencies",
  e2e: "e2e",
};

/**
 * The jobs the branch needs since it left its base. The base is the one recorded on the branch when
 * `just worktree` made it — so a `--main` hotfix branch diffs from `main`, not from a milestone branch
 * that exists — else the milestone branch for the release being built when it exists, else `main`.
 * `fetch`, `exists` and `recorded` ask GitHub and git; tests pass their own.
 */
export function branchJobsFrom(
  fetch: () => readonly MilestoneSummary[],
  exists: (version: string) => boolean,
  recorded: (branch: string) => string | undefined,
  runGit: Git,
  listUntracked: () => string[],
): readonly Job[] {
  try {
    const branch = runGit("branch", "--show-current");
    if (branch === "main" || isMilestoneBranch(branch)) {
      return EVERY_JOB;
    }
    const base = branchBase(recorded(branch), fetch, exists, branch, false);
    return changedJobs(runGit, ["--merge-base", `origin/${base}`], listUntracked()).jobs;
  } catch {
    return EVERY_JOB;
  }
}

/**
 * The jobs the branch needs since it left its base, as `branchJobsFrom` decides with GitHub and git asked
 * for real. A milestone branch runs every job: its PR to `main` is a checkpoint that runs the heavy gates.
 */
export function branchJobs(runGit: Git, listUntracked: () => string[]): readonly Job[] {
  return branchJobsFrom(openMilestones, milestoneBranchExists, readRecordedBase, runGit, listUntracked);
}

/** The base recorded on `branch`, or `undefined` when git has none for it. */
function readRecordedBase(branch: string): string | undefined {
  return branch === "" ? undefined : attempt("git", "config", "--get", baseConfigKey(branch));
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
const TEST_FAILURE = /^\s*(?:(?:FAIL|ABORT|TIMEOUT)\b|✘|First failure:)/;
const DIAGNOSTIC =
  /^\s*(?:error(?:\[[^\]]+\])?:|Error:|Diff in |\[warn\] |✖ \d+ problem|Found \d+ |\d+:\d+\s+error\b)|^[^\s:][^:]*:\d+(?::\d+)?(?:: | is \d+ columns)/;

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
  const failedTest: string[] = [];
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
    const preview = previewLine(line);
    if (failedTest.length === 0 && TEST_FAILURE.test(line)) {
      failedTest.push(...tail.slice(-2), preview);
    } else if (failedTest.length > 0 && failedTest.length < MAX_EXCERPT_LINES) {
      failedTest.push(preview);
    }

    if (readingWrapped) {
      if (line.trim() !== "" && wrapped.length < MAX_EXCERPT_LINES) {
        wrapped.push(preview);
      }
    } else if (window.length === 0 && DIAGNOSTIC.test(line)) {
      window.push(...tail.slice(-2), preview);
    } else if (window.length > 0 && window.length < MAX_EXCERPT_LINES) {
      window.push(preview);
    }
    keepLogTail(tail, line);
  }

  if (wrapped.length > 0) {
    return failedTest.length > 0
      ? [...wrapped.slice(0, 1), ...failedTest.slice(0, MAX_EXCERPT_LINES - 1)]
      : wrapped;
  }
  if (failedTest.length > 0) return failedTest;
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
