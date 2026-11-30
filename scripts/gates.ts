// `node scripts/gates.ts <recipe>...` runs the gates named and reports each one: its recipe, its outcome,
// the time it took, the code it exited with and the log its whole output is in. A gate whose CI job the
// branch's changes don't reach is skipped, and the run stops at the first gate that fails, with that gate's
// diagnostic. `just check`, `just preflight`, `just quick` and `just rust-gates` call it.
import { runGates } from "./gate-run.ts";
import { git, runLogged, SCRATCH, scratchFolder, stop, untracked } from "./run.ts";
import { changedJobs, EVERY_JOB, type Job } from "./scope.ts";

const GATES = [...new Set(process.argv.slice(2))];
if (GATES.length === 0) {
  stop("Name the recipes to run: `node scripts/gates.ts clippy e2e`.");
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

const jobs = branchJobs();
const folder = scratchFolder(SCRATCH, "gates-");
process.exitCode = runGates(
  GATES,
  jobs,
  folder,
  (recipe, log) => runLogged("just", [recipe], log),
  (line) => console.log(line),
);
