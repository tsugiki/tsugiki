// Tells a workflow which of its checks a run needs, by a line it writes to `$GITHUB_OUTPUT`. scope.ts holds
// the rules, which `just check` applies too. A rename counts as both of its paths. On a PR the checkout
// is the merge commit HEAD of the base HEAD^1 and the PR's head HEAD^2.
//
// CI's `changes` job writes the jobs to run, as `jobs=["rust", ...]`, and whether the run is heavy:
//
//   node scripts/changes.ts --every
//     On a push to main: every job, heavy.
//   node scripts/changes.ts --pr <last-tested.json> <tested.json>
//     On a PR: the jobs the PR needs against its base, less those whose inputs are the same as in the tree
//     its last passed run tested (scope.ts's `sincePassed`). That run left `last-tested.json`. It writes
//     this run's head and base to `tested.json`, for the runs after it. A ticket PR against a milestone
//     branch is not heavy, and runs the per-ticket jobs only; a PR to main is heavy.
//
// The benchmarks' `scope` step writes whether tsugiki-core's benchmarks run, as `rust=true` or `rust=false`:
//
//   node scripts/changes.ts --all-benchmarks
//     On a push to main or a run by hand: true, which keeps CodSpeed's baseline whole.
//   node scripts/changes.ts --benchmarks
//     On a PR: whether the whole PR changes what they read against its base, not since its last run.
//     CodSpeed fills a benchmark a run skips with the base's figure, so a run can skip only what the PR
//     doesn't change.
import { appendFileSync, readFileSync, writeFileSync } from "node:fs";

import { currentMilestoneVersion, isMilestoneBranch, milestoneBranch, openMilestones } from "./releasing.ts";
import { attempt, git, stop } from "./run.ts";
import {
  cargoDiffArgs,
  changedJobs,
  changedPaths,
  EVERY_JOB,
  type Job,
  narrowed,
  needsRustBenchmarks,
  outputs,
  perTicketJobs,
  sincePassed,
} from "./scope.ts";

/** The PR's checkout against its base. */
const AGAINST_BASE = ["HEAD^1", "HEAD"];

/** The file's text, or `undefined` when it can't be read. */
function readIfThere(file: string): string | undefined {
  try {
    return readFileSync(file, "utf8");
  } catch {
    return undefined;
  }
}

/** Logs `changed`, the paths the PR changes against its base, and passes them on. */
function logged(changed: string[]): string[] {
  console.log(
    `Against its base the PR changes ${changed.length > 0 ? changed.join(", ") : "nothing git can name"}.`,
  );
  return changed;
}

/** The jobs this PR's run needs, whether it's heavy, and writes what it tests to `record`. */
function prJobs(lastTested: string, record: string): { jobs: Job[]; heavy: boolean } {
  const whole = changedJobs(git, AGAINST_BASE);
  logged(whole.paths);
  console.log(`The whole PR needs ${JSON.stringify(whole.jobs)}.`);
  const since = sincePassed(readIfThere(lastTested), git);
  console.log(
    since.jobs === undefined ? since.note : `${since.note} That needs ${JSON.stringify(since.jobs)}.`,
  );
  const base = git("rev-parse", "HEAD^1");
  writeFileSync(record, JSON.stringify({ head: git("rev-parse", "HEAD^2"), base }));
  const needed = narrowed(whole.jobs, since.jobs);
  // A ticket PR against a milestone branch runs only the per-ticket gates; a PR to main — a hotfix, the
  // milestone's own checkpoint, a release — runs the heavy ones too. CI names the base branch in
  // `GITHUB_BASE_REF`. Off CI this can only say, so it asks which branch is the current milestone and
  // whether its tip is the base commit: any other milestone branch containing the base — main's commits
  // land in every later one — would call a PR to main a ticket PR and skip its heavy gates. When the
  // lookup fails or the tip differs, the run is heavy, never a thrown run.
  const envBase = process.env["GITHUB_BASE_REF"];
  let baseBranch: string | undefined;
  if (envBase !== undefined && envBase !== "") {
    baseBranch = envBase;
  } else {
    try {
      const version = currentMilestoneVersion(openMilestones());
      if (version !== undefined) {
        const candidate = milestoneBranch(version);
        const tip = attempt("git", "rev-parse", `refs/remotes/origin/${candidate}`);
        if (tip !== undefined && tip === base) {
          baseBranch = candidate;
        }
      }
    } catch {
      baseBranch = undefined;
    }
  }
  const heavy = baseBranch === undefined || !isMilestoneBranch(baseBranch);
  return { jobs: heavy ? needed : perTicketJobs(needed), heavy };
}

/** The line for CI's jobs. */
function jobsLine(needed: Job[], heavy = false): string {
  console.log(`This run needs ${JSON.stringify(needed)}${heavy ? ", heavy" : ", per-ticket only"}.`);
  return outputs(needed, heavy);
}

/** The line for the benchmarks. */
function benchmarksLine(rust: boolean): string {
  console.log(rust ? "tsugiki-core's benchmarks run." : "tsugiki-core's benchmarks skip.");
  return `rust=${rust}\n`;
}

const [mode, lastTested, record] = process.argv.slice(2);
const output = process.env["GITHUB_OUTPUT"];
let line: string;
if (output !== undefined && mode === "--every") {
  line = jobsLine([...EVERY_JOB], true);
} else if (output !== undefined && mode === "--pr" && lastTested !== undefined && record !== undefined) {
  const { jobs, heavy } = prJobs(lastTested, record);
  line = jobsLine(jobs, heavy);
} else if (output !== undefined && mode === "--all-benchmarks") {
  line = benchmarksLine(true);
} else if (output !== undefined && mode === "--benchmarks") {
  const changed = logged(changedPaths(git, AGAINST_BASE));
  line = benchmarksLine(needsRustBenchmarks(changed, () => git(...cargoDiffArgs(...AGAINST_BASE))));
} else {
  stop(
    "Usage: `node scripts/changes.ts` with `--every`, `--pr <last-tested.json> <tested.json>`, " +
      "`--all-benchmarks` or `--benchmarks`, from a GitHub Actions step.",
  );
}
appendFileSync(output, line);
