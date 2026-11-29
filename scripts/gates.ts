// `node scripts/gates.ts <recipe>...` runs each recipe named, once, in the order given, and stops at the
// first that fails. Each gate's full stdout and stderr go to a log of its own under
// `.temp/scratchpad/gates-<unique>/`, so the terminal gets one line per gate and, on failure, a bounded
// excerpt around its first diagnostic.
//
// It skips a gate CI skips: one whose CI job reads nothing the branch changed since it left origin/main.
// scope.ts holds the rule, which CI applies too: a branch that changes only `ui/` and docs runs no Rust gate,
// one that only sets the version runs cargo-deny and cargo-machete alone, and one that changes only scripts
// runs no Playwright spec. Uncommitted and untracked files count, and so does each commit on the branch. On
// main, or when git can't say what changed, every gate runs. `just quick`, `rust-gates`, `check` and
// `preflight` call it, and `just ship` reads the short output it leaves in its log.
import { spawnSync } from "node:child_process";
import { closeSync, createReadStream, mkdirSync, mkdtempSync, openSync } from "node:fs";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";

import { runGates } from "./gate-run.ts";
import { isGateDiagnostic, isGateFailureMarker, isJustWrapper } from "./gate-summary.ts";
import { LogExcerpt } from "./log-excerpt.ts";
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

const GATES = process.argv.slice(2);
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

/** The bounded excerpt of a failed gate's log, streamed so a long log never has to fit in memory. */
async function failureExcerpt(log: string): Promise<string[]> {
  const excerpt = new LogExcerpt(isGateDiagnostic, isGateFailureMarker);
  const lines = createInterface({ input: createReadStream(log), crlfDelay: Infinity });
  // Just's wrapper names the recipe but says nothing about why it failed; the gate's own message is above.
  for await (const line of lines) if (!isJustWrapper(line)) excerpt.add(line);
  return excerpt.lines;
}

const needed = branchJobs();
const scratch = resolve(".temp/scratchpad");
let logs: string | undefined;

process.exitCode = await runGates(GATES, {
  runs(gate) {
    const job = JOB_OF[gate];
    return job === undefined || needed.includes(job);
  },
  async run(gate) {
    // The log is open before the gate starts, so setup output lands in it too, and it outlives this process.
    if (logs === undefined) {
      mkdirSync(scratch, { recursive: true });
      logs = mkdtempSync(join(scratch, "gates-"));
    }
    const log = join(logs, `${gate}.log`);
    const fd = openSync(log, "w");
    const started = performance.now();
    const result = (() => {
      try {
        return spawnSync("just", [gate], { stdio: ["inherit", fd, fd] });
      } finally {
        closeSync(fd);
      }
    })();
    const seconds = (performance.now() - started) / 1000;
    const exitCode = result.status ?? 1;
    const notes: string[] = [];
    if (result.error) notes.push(result.error.message);
    if (result.signal) notes.push(`Signal: ${result.signal}`);
    return { seconds, exitCode, log, excerpt: exitCode === 0 ? [] : await failureExcerpt(log), notes };
  },
  print(line) {
    console.log(line);
  },
});
