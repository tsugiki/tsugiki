// `just ship` pushes the branch and opens the PR, or says which PR the push updated. The branch's first
// commit against its base gives the PR its title and, without `just ship body.md`, its body.
// Before each push it runs the gates for where the PR goes: `just quick` on a ticket branch, `just check`
// when `--check` names it or the branch is a milestone branch, whose PR to `main` is a checkpoint. Each run
// has its own output log. On failure ship prints the failed recipe and the log's tail.
// Ship a PR without `--check` and let CI run the gates, unless it changes the gates (AGENTS.md).
// `just ship --release` is the only way it pushes a `release/` branch, since that push rehearses the release
// on CI: ask the user first. It refuses unless the branch names Cargo.toml's version and `just release-check`
// passes. A release PR that only sets the version ships with `just ship --release`, and CI runs the gates.
// A ticket branch targets the milestone branch for the release being built when it exists, else `main`;
// `--main` asks for `main`, for a hotfix.
import { readFileSync, writeFileSync } from "node:fs";

import { loggedCommand } from "./logged-command.ts";
import {
  afterPush,
  branchRefusal,
  failureLogPath,
  failureSummary,
  openPrFromList,
  openPrListArgs,
  shipArgs,
  shipTarget,
} from "./pr.ts";
import { baseConfigKey, milestoneBranchExists, openMilestones, shipBase, shipRefusal } from "./releasing.ts";
import { attempt, run, stop } from "./run.ts";

const args = shipArgs(process.argv.slice(2));
if (args === undefined) stop("Usage: `just ship [--check] [--release] [--main] [body.md]`.");
const { gates: asked, release, main, bodyFile } = args;

const branch = run("git can't name the current branch.", "git", "branch", "--show-current");
const refusal = branchRefusal(branch, release);
if (refusal !== undefined) stop(refusal);
// Untracked files count too: the tests saw them, and the push would leave them out.
if (run("git status failed.", "git", "status", "--porcelain") !== "") {
  stop("Commit, delete or ignore every change first: the PR should hold what you tested.");
}
if (release) {
  const why = shipRefusal(branch, readFileSync("Cargo.toml", "utf8"), readFileSync("CHANGELOG.md", "utf8"));
  if (why !== undefined) stop(why);
}
// Where the PR goes: an open PR's base, when the branch already has one, so re-shipping never moves it —
// unless `--main` or `--release` asked for `main` and the PR targets something else, which `shipBase`
// refuses below (#1395), or the lookup itself failed while the flag asked for `main`, which it refuses
// too (#1414);
// else the base recorded on the branch when `just worktree` made it — so a `--main` hotfix branch ships
// to `main` without `--main` being repeated — else the milestone branch for the release being built when
// it exists, else `main`. A milestone branch ships its checkpoint PR to `main`, and a release branch
// always ships to `main`, so neither asks GitHub for its base. `gh pr list` answers `[]` when the
// branch has no open PR and fails the lookup otherwise, so the two never read alike; `openPrFromList`
// parses the whole list and picks this branch's own PR, so no jq in this script decides what a failed
// lookup means (#1414).
const openPr = openPrFromList(attempt("gh", ...openPrListArgs(branch)), branch);
// `shipBase` decides where the PR goes and what this run records on the branch, and asks for the recorded
// base only when it needs one: with an open PR it takes the PR's base and records nothing — unless
// `--main` or `--release` asked for `main`, which can't retarget that PR, so it refuses before the gates
// run (#1395), or the lookup failed under the flag, which it refuses for the same reason (#1414).
const decided = shipBase(
  openPr,
  () => attempt("git", "config", "--get", baseConfigKey(branch)),
  openMilestones,
  milestoneBranchExists,
  branch,
  release ? "--release" : main ? "--main" : undefined,
);
if (decided.refusal !== undefined) stop(decided.refusal);
const { base: decidedBase, toRecord } = decided;
const { base, gates } = shipTarget({
  branch,
  base: decidedBase,
  release,
  check: asked === "check",
});
// Same rule for a branch made before the base was recorded: after this ship it is on the branch, unless
// `shipBase` leaves it off — for a failed lookup's fallback to `main` it does (#1392), so this run ships
// to it and the next run decides again, now that credentials may work.
if (toRecord !== undefined) {
  run("git couldn't record the branch's base.", "git", "config", baseConfigKey(branch), toRecord);
}
const result = loggedCommand(`ship-${gates}`, "just", [gates], { stdin: "ignore" });
const logPath = result.log;
const minutes = (Number(result.seconds) / 60).toFixed(1);
if (result.exitCode !== 0) {
  const output = readFileSync(logPath, "utf8");
  const childLog = gates === "check" ? failureLogPath(output) : undefined;
  const fullLog = childLog === undefined ? logPath : `${childLog} (summary in ${logPath})`;
  console.error(failureSummary(output));
  if (result.error) console.error(result.error.message);
  console.error(
    `\`just ${gates}\` failed after ${minutes} min; the whole log is in ${fullLog}. Fix it and commit.`,
  );
  if (result.signal) console.error(`Signal: ${result.signal}`);
  process.exit(result.exitCode);
}
console.log(`\`just ${gates}\` passed in ${minutes} min.`);

run(
  "git push failed. If you rewrote the branch, ask the user before a force push.",
  "git",
  "push",
  "-q",
  "-u",
  "origin",
  branch,
);
// A list-based lookup after the push: `[]` means genuinely no PR, while gh failing is a failed read
// that must not become a create attempt (#1427).
const afterPr = openPrFromList(attempt("gh", ...openPrListArgs(branch)), branch);
const outcome = afterPush(afterPr, branch);
if (outcome.action === "stop") {
  stop(outcome.refusal);
}
if (outcome.action === "updated") {
  console.log(`Pushed to ${outcome.url}`);
} else {
  // The milestone branch may exist on GitHub without this clone ever having fetched it. `ls-remote`
  // found it but the local ref is missing, so fetch the base before reading commits against it.
  run("git fetch failed.", "git", "fetch", "-q", "origin", base);
  // The branch's first commit names the PR; later ones tend to be fixes from review.
  const first = run("git log failed.", "git", "rev-list", "--reverse", `origin/${base}..HEAD`).split("\n")[0];
  if (first === undefined || first === "") stop(`The branch holds no commit that ${base} lacks.`);
  const body = bodyFile ?? ".temp/ship-body.md";
  if (bodyFile === undefined) {
    writeFileSync(body, run("git log failed.", "git", "log", "-1", "--format=%b", first));
  }
  const title = run("git log failed.", "git", "log", "-1", "--format=%s", first);
  console.log(
    run(
      "gh pr create failed.",
      "gh",
      "pr",
      "create",
      "--base",
      base,
      "--head",
      branch,
      "--title",
      title,
      "--body-file",
      body,
    ),
  );
}
