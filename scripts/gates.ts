// `node scripts/gates.ts <recipe>...` runs each recipe named, as `just` does, but skips a gate CI skips: one
// whose CI job reads nothing the branch changed since it left origin/main. scope.ts holds the rule, which CI
// applies too: a branch that changes only `ui/` and docs runs no Rust gate, one that only sets the version
// runs cargo-deny and cargo-machete alone, and one that changes only scripts runs no Playwright spec.
// Uncommitted and untracked files count, and so does each commit on the branch. On main, or when git can't
// say what changed, every gate runs. `just rust-gates`, `just check` and `just preflight` call it.
import { spawnSync } from "node:child_process";
import { statSync } from "node:fs";

import { commandLog, logCommand, logLines } from "./command-log.ts";
import { gateExcerpt } from "./gate-report.ts";
import { git, untracked } from "./run.ts";
import { changedJobs, EVERY_JOB, type Job } from "./scope.ts";

/** The gates CI can skip, each with CI's job for it. A recipe named but not listed here always runs. */
const JOB_OF: Record<string, Job> = {
  clippy: "rust",
  "rust-coverage": "rust",
  deny: "dependencies",
  machete: "dependencies",
  e2e: "e2e",
};

const args = process.argv.slice(2);
const report = args[0] === "--report" ? args.splice(0, 2)[1] : undefined;
const GATES = args;
if (GATES.length === 0) {
  console.error("Name the recipes to run: `node scripts/gates.ts clippy e2e`.");
  process.exit(1);
}

/** The jobs the branch needs since it left origin/main, or every job on main or when git can't say. */
function branchJobs(): readonly Job[] {
  try {
    if (git("branch", "--show-current") === "main") {
      return EVERY_JOB;
    }
    return changedJobs(git, ["--merge-base", "origin/main"], untracked()).jobs;
  } catch {
    return EVERY_JOB;
  }
}

const needed = branchJobs();
const gates = GATES.filter((gate) => {
  const job = JOB_OF[gate];
  return job === undefined || needed.includes(job);
});
const skipped = GATES.filter((gate) => !gates.includes(gate));
if (report !== undefined) {
  await reportGates(report);
} else if (skipped.length > 0) {
  console.log(`Skipped ${skipped.join(", ")}: this branch doesn't change what CI's job for it reads.`);
}
if (report === undefined && gates.length > 0) {
  process.exit(spawnSync("just", gates, { stdio: "inherit" }).status ?? 1);
}

async function reportGates(recipe: string): Promise<void> {
  const started = performance.now();
  const log = commandLog(recipe);
  const passed: string[] = [];
  let failure: { gate: string; exit: number; diagnostic: string | undefined } | undefined;
  let offset = 0;
  for (const gate of gates) {
    const result = logCommand(log, "just", [gate]);
    if (result.status !== 0) {
      failure = {
        gate,
        exit: result.status ?? 1,
        diagnostic: result.error?.message ?? (result.signal ? `Signal: ${result.signal}` : undefined),
      };
      break;
    }
    passed.push(gate);
    offset = statSync(log).size;
  }
  const exit = failure?.exit ?? 0;
  process.exitCode = exit;
  const seconds = ((performance.now() - started) / 1000).toFixed(1);
  console.log(
    `Result: ${failure ? "failed" : "passed"} | Recipe: ${recipe} | Time: ${seconds}s | Exit: ${exit}`,
  );
  console.log(`Log: ${log}`);
  if (passed.length > 0) console.log(`Passed: ${passed.join(", ")}`);
  if (skipped.length > 0) console.log(`Skipped: ${skipped.join(", ")} (outside branch scope)`);
  if (failure) {
    console.log(`Failed: ${failure.gate}`);
    if (failure.diagnostic) console.log(failure.diagnostic);
    const excerpt = await gateExcerpt(logLines(log, offset), true);
    if (excerpt.length > 0) console.log(excerpt.join("\n"));
  }
}
