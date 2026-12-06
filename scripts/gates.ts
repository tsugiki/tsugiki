// `node scripts/gates.ts <recipe>...` runs each recipe named, as `just` does, but skips a gate CI skips: one
// whose CI job reads nothing the branch changed since it left origin/main. scope.ts holds the rule, which CI
// applies too: a branch that changes only `ui/` and docs runs no Rust gate, one that only sets the version
// runs cargo-deny and cargo-machete alone, and one that changes only scripts runs no Playwright spec.
// Uncommitted and untracked files count, and so does each commit on the branch. On main, or when git can't
// say what changed, every gate runs. `just rust-gates` calls it.
import { spawnSync } from "node:child_process";

import { branchJobs, partitionGates } from "./gate-summary.ts";
import { git, untracked } from "./run.ts";

const GATES = process.argv.slice(2);
if (GATES.length === 0) {
  console.error("Name the recipes to run: `node scripts/gates.ts clippy e2e`.");
  process.exit(1);
}

const { run: gates, skipped } = partitionGates(GATES, branchJobs(git, untracked));
if (skipped.length > 0) {
  console.log(`Skipped ${skipped.join(", ")}: this branch doesn't change what CI's job for it reads.`);
}
if (gates.length > 0) {
  process.exit(spawnSync("just", gates, { stdio: "inherit" }).status ?? 1);
}
