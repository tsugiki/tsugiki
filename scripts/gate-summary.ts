// Planning, branch-scope filtering, log capture, and bounded failure summaries for `just preflight`,
// `just check`, and `scripts/gates.ts`.
import { appendFileSync, closeSync, openSync, readSync, statSync } from "node:fs";
import { stripVTControlCharacters } from "node:util";

import { keepLogTail, previewLine } from "./log-preview.ts";
import { type loggedCommand, logLines, scratchLogPath } from "./logged-command.ts";
import { git, untracked } from "./run.ts";
import { changedJobs, EVERY_JOB, type Git, type Job } from "./scope.ts";

/** Recipes summarized by `gate-run.ts`. */
export type GateRecipe = "preflight" | "check";

/** Outcome of running one gate step into the shared scratchpad log. */
export type GateStepResult = Pick<
  ReturnType<typeof loggedCommand>,
  "offset" | "exitCode" | "error" | "signal"
>;

/** The gates CI can skip, each with CI's job for it. A recipe not listed here always runs. */
export const JOB_OF: Record<string, Job> = {
  clippy: "rust",
  "rust-coverage": "rust",
  deny: "dependencies",
  machete: "dependencies",
  e2e: "e2e",
};

/** Ordered gate list for each composite recipe, matching the justfile's order with one run per gate. */
export const RECIPE_GATES: Record<GateRecipe, readonly string[]> = {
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

/** Parses the single recipe argument for `gate-run.ts`, returning `undefined` on invalid usage. */
export function parseGateRecipe(args: readonly string[]): GateRecipe | undefined {
  if (args.length !== 1) return undefined;
  const [recipe] = args;
  return recipe === "preflight" || recipe === "check" ? recipe : undefined;
}

/** The jobs the branch needs since it left `origin/main`, or every job on main or when git fails. */
export function resolveBranchJobs(gitFn: Git = git, untrackedFn: () => string[] = untracked): readonly Job[] {
  try {
    if (gitFn("branch", "--show-current") === "main") {
      return EVERY_JOB;
    }
    return changedJobs(gitFn, ["--merge-base", "origin/main"], untrackedFn()).jobs;
  } catch {
    return EVERY_JOB;
  }
}

/** Whether `gate` should run given the branch's `needed` jobs. */
export function shouldRunGate(gate: string, needed: readonly Job[]): boolean {
  const job = JOB_OF[gate];
  return job === undefined || needed.includes(job);
}

/** Splits `gates` into those that run for `needed` jobs and those skipped by branch scope. */
export function partitionGates(
  gates: readonly string[],
  needed: readonly Job[],
): { run: string[]; skipped: string[] } {
  const run = gates.filter((gate) => shouldRunGate(gate, needed));
  const skipped = gates.filter((gate) => !run.includes(gate));
  return { run, skipped };
}

/** Appends `text` to `log`, starting on a fresh line when the existing file has no trailing newline. */
export function appendLogLine(log: string, text: string): void {
  const size = statSync(log, { throwIfNoEntry: false })?.size ?? 0;
  let prefix = "";
  if (size > 0) {
    const fd = openSync(log, "r");
    try {
      const tail = Buffer.alloc(1);
      readSync(fd, tail, 0, 1, size - 1);
      if (tail[0] !== 10) prefix = "\n";
    } finally {
      closeSync(fd);
    }
  }
  appendFileSync(log, `${prefix}${text}\n`);
}

/** Strips ANSI control sequences and resolves bare carriage returns to the visible terminal line. */
export function visibleLine(raw: string): string {
  const stripped = stripVTControlCharacters(raw);
  if (!stripped.includes("\r")) return stripped;
  return (
    stripped
      .split("\r")
      .filter((segment) => segment !== "")
      .at(-1) ?? ""
  );
}

const WRAPPER_HEADER = /^(?:Result:\s+(?:passed|failed)\b|Log:\s+|error: recipe `[\w-]+` failed\b)/i;

/**
 * Whether a VT-stripped log line begins a useful diagnostic for any gate in `preflight` or `check`.
 * Ignores wrapper headers (`Result:`, `Log:`, and `just`'s trailing `error: recipe ... failed` line) so
 * tool diagnostics win, falling back to a bounded log tail when none matches.
 */
export function isGateDiagnostic(line: string): boolean {
  if (WRAPPER_HEADER.test(line)) return false;
  return (
    /^\s*error(?:\[[^\]]+\])?:/i.test(line) ||
    /^\s*(?:FAIL|ABORT|TIMEOUT)\s+\[/.test(line) ||
    /^\s*FAIL\s+\S/.test(line) ||
    /^\s*(?:AssertionError|TypeError|ReferenceError|SyntaxError):/.test(line) ||
    /^Failed Suites \d+/.test(line) ||
    /^svelte-check found [1-9]\d* errors?\b/.test(line) ||
    /^Clippy diagnostic counts \|/.test(line) ||
    /^Coverage for (?:lines|functions) \(/.test(line) ||
    /^First failure: /.test(line) ||
    /is out of date.*: run `npm run bindings`/.test(line) ||
    /^Diff in /.test(line) ||
    /^\[warn\] (?!Checking formatting)/.test(line) ||
    /^\s+\d+:\d+\s+error\s+/.test(line) ||
    /^\S+:\d+ is \d+ columns$/.test(line) ||
    / hold the same \d+ tokens$/.test(line) ||
    /^copies\.ts allows a copy of /.test(line) ||
    /^crates\/token\/Cargo\.toml depends on /.test(line) ||
    /\.{3,}Failed$/.test(line) ||
    /:\s+lines \d+\/\d+, functions \d+\/\d+$/.test(line) ||
    /^Coverage is below 100%\./.test(line) ||
    /^(?:advisories|bans|licenses|sources) FAILED$/.test(line) ||
    /found the following unused dependencies/.test(line) ||
    /^[\w-]+ -- .*Cargo\.toml:$/.test(line) ||
    /^\s*\d+\)\s+\[[^\]]+\]\s+/.test(line) ||
    /^npm (?:ERR!|error)\b/.test(line)
  );
}

/**
 * Extracts a bounded failure excerpt and any child gate `Log:` path from the failed gate's lines,
 * falling back to its bounded tail when no recognized diagnostic appears.
 */
export async function gateFailureDetails(
  lines: Iterable<string> | AsyncIterable<string>,
): Promise<{ gateLog: string | undefined; excerpt: string[] }> {
  const excerpt: string[] = [];
  const tail: string[] = [];
  let gateLog: string | undefined;
  for await (const raw of lines) {
    const line = visibleLine(raw);
    const childLog = /^Log:\s+(.+)$/.exec(line)?.[1];
    if (childLog !== undefined) gateLog ??= childLog.trim();

    const preview = previewLine(line);
    if (excerpt.length === 0 && isGateDiagnostic(line)) {
      excerpt.push(...tail.slice(-2), preview);
    } else if (excerpt.length > 0 && excerpt.length < 12) {
      excerpt.push(preview);
    }
    keepLogTail(tail, line);
  }
  return { gateLog, excerpt: excerpt.length > 0 ? excerpt : tail };
}

/** Structured result of running `preflight` or `check`. */
export interface GateRunReport {
  recipe: GateRecipe;
  exitCode: number;
  seconds: string;
  log: string;
  passed: string[];
  skipped: string[];
  failedGate: string | undefined;
  gateLog: string | undefined;
  error: string | undefined;
  signal: NodeJS.Signals | null;
  excerpt: string[];
}

/** Formats the concise terminal summary for a `preflight` or `check` run. */
export function formatGateSummary(report: GateRunReport): string {
  const outcome = report.exitCode === 0 ? "passed" : "failed";
  const lines = [
    `Result: ${outcome} | Recipe: ${report.recipe} | Time: ${report.seconds}s | Exit: ${String(report.exitCode)}`,
    `Log: ${report.log}`,
    `Passed: ${report.passed.length > 0 ? report.passed.join(", ") : "none"}`,
  ];
  if (report.skipped.length > 0) {
    lines.push(`Skipped: ${report.skipped.join(", ")}`);
  }
  if (report.failedGate !== undefined) {
    lines.push(`Failed gate: ${report.failedGate}`);
  }
  if (report.gateLog !== undefined) {
    lines.push(`Gate log: ${report.gateLog}`);
  }
  if (report.error !== undefined) {
    lines.push(report.error);
  }
  if (report.signal !== null) {
    lines.push(`Signal: ${report.signal}`);
  }
  if (report.excerpt.length > 0) {
    lines.push(...report.excerpt);
  }
  return lines.join("\n");
}

/** Dependencies injected into `executeGateRun` so tests can drive real child processes and git repos. */
export interface GateRunOptions {
  recipe: GateRecipe;
  root: string;
  neededJobs: readonly Job[];
  runGate: (log: string, gate: string) => GateStepResult;
  now: () => number;
}

/**
 * Runs a recipe's gates in order into a unique `.temp/scratchpad/` log, skipping gates outside
 * `neededJobs` and stopping at the first failure, then returns the summary and exit status.
 */
export async function executeGateRun(options: GateRunOptions): Promise<GateRunReport & { summary: string }> {
  const started = options.now();
  const log = scratchLogPath(options.recipe, options.root);
  const passed: string[] = [];
  const skipped: string[] = [];
  let failedGate: string | undefined;
  let gateLog: string | undefined;
  let exitCode = 0;
  let error: string | undefined;
  let signal: NodeJS.Signals | null = null;
  let excerpt: string[] = [];

  for (const gate of RECIPE_GATES[options.recipe]) {
    if (!shouldRunGate(gate, options.neededJobs)) {
      appendLogLine(
        log,
        `==> skipped: ${gate}\nSkipped ${gate}: this branch doesn't change what CI's job for it reads.`,
      );
      skipped.push(gate);
      continue;
    }

    appendLogLine(log, `==> gate: ${gate}`);
    const run = options.runGate(log, gate);
    if (run.error !== undefined) appendLogLine(log, run.error.message);
    if (run.signal !== null) appendLogLine(log, `Signal: ${run.signal}`);
    if (run.exitCode !== 0) {
      exitCode = run.exitCode;
      failedGate = gate;
      error = run.error?.message;
      signal = run.signal;
      ({ gateLog, excerpt } = await gateFailureDetails(logLines(log, run.offset)));
      break;
    }
    passed.push(gate);
  }

  const seconds = ((options.now() - started) / 1000).toFixed(1);
  const report: GateRunReport = {
    recipe: options.recipe,
    exitCode,
    seconds,
    log,
    passed,
    skipped,
    failedGate,
    gateLog,
    error,
    signal,
    excerpt,
  };
  return { ...report, summary: formatGateSummary(report) };
}
