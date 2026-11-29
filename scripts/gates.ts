// `node scripts/gates.ts <recipe>...` runs each recipe named, as `just` does, but skips a gate CI skips: one
// whose CI job reads nothing the branch changed since it left origin/main. scope.ts holds the rule, which CI
// applies too: a branch that changes only `ui/` and docs runs no Rust gate, one that only sets the version
// runs cargo-deny and cargo-machete alone, and one that changes only scripts runs no Playwright spec.
// Uncommitted and untracked files count, and so does each commit on the branch. On main, or when git can't
// say what changed, every gate runs. `just rust-gates`, `just check` and `just preflight` call it.
import { spawnSync } from "node:child_process";
import { statSync } from "node:fs";

import { commandLog, logLines } from "./command-log.ts";
import { gateFailureExcerpt } from "./gate-report.ts";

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
const recipe = args[0] === "--report" ? args[1] : undefined;
const GATES = recipe === undefined ? args : args.slice(2);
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

if (skipped.length > 0) {
  console.log(`Skipped ${skipped.join(", ")}: this branch doesn't change what CI's job for it reads.`);
}

if (recipe === undefined) {
  if (gates.length > 0) {
    process.exitCode = spawnSync("just", gates, { stdio: "inherit" }).status ?? 1;
  }
} else {
  const started = performance.now();
  const log = commandLog(recipe);
  let failure: { gate: string; offset: number; message: string | undefined } | undefined;
  let exitCode = 0;
  try {
    for (const gate of gates) {
      const offset = statSync(log.path).size;
      const result = log.run("just", [gate]);
      exitCode = result.status ?? 1;
      if (exitCode !== 0) {
        failure = { gate, offset, message: result.error?.message ?? result.signal ?? undefined };
        break;
      }
      console.log(`Passed ${gate}`);
    }
  } finally {
    log.close();
  }

  const seconds = ((performance.now() - started) / 1000).toFixed(1);
  console.log(
    `Result: ${exitCode === 0 ? "passed" : "failed"} | Recipe: ${recipe} | Time: ${seconds}s | Exit: ${exitCode}`,
  );
  console.log(`Log: ${log.path}`);
  if (failure) {
    console.error(`Failed ${failure.gate}`);
    if (failure.message) console.error(failure.message);
    const excerpt = await gateFailureExcerpt(logLines(log.path, failure.offset));
    if (excerpt.length > 0) console.error(excerpt.join("\n"));
  }
  process.exitCode = exitCode;
}
