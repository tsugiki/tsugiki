// `just block <ticket> <blocker>` makes <blocker> block <ticket> in GitHub's native issue dependencies, the
// edges `just next` and `just tree` read. It adds the edge when it is missing and says so when it is there
// already. Both numbers must be issues of this repository, not pull requests, and a ticket can't block
// itself. Every write is read back before the script reports it.
import { spawnSync } from "node:child_process";

import { attempt, run, stop } from "./run.ts";

interface Issue {
  number: number;
  /** GitHub's database id, unique across repositories: a blocker elsewhere with the same number differs. */
  id: number;
  pull_request?: unknown;
}

/** How many times the edges are read after a write, and how long to wait between two reads, for GitHub. */
const READS_AFTER_WRITE = 3;
const PAUSE_MS = 500;
const pauseCell = new Int32Array(new SharedArrayBuffer(4));

/** Whether `arg` is an issue number: digits with no zero first, and a value JavaScript holds exactly. */
function isIssueNumber(arg: string): boolean {
  return /^[1-9]\d*$/.test(arg) && Number.isSafeInteger(Number(arg));
}

/** The issue of this repository numbered `number`, or `undefined` when GitHub can't give it. */
function readIssue(number: number): Issue | undefined {
  const reply = attempt("gh", "api", `repos/{owner}/{repo}/issues/${String(number)}`);
  return reply === undefined ? undefined : (JSON.parse(reply) as Issue);
}

/** The issue numbered `number`, which must be an issue rather than a pull request. */
function issueOf(number: number): Issue {
  const issue = readIssue(number);
  if (issue === undefined) {
    stop(`No issue #${String(number)} in this repository, or GitHub can't be reached.`);
  }
  if (issue.pull_request !== undefined) {
    stop(`#${String(number)} is a pull request, not an issue.`);
  }
  return issue;
}

/** The database ids of every issue that blocks `ticket`, wherever it lives, across every page. */
function blockerIdsOf(ticket: number): number[] {
  const pages = JSON.parse(
    run(
      `Could not read the blockers of #${String(ticket)}.`,
      "gh",
      "api",
      "--paginate",
      "--slurp",
      `repos/{owner}/{repo}/issues/${String(ticket)}/dependencies/blocked_by`,
    ),
  ) as Issue[][];
  return pages.flat().map((issue) => issue.id);
}

const args = process.argv.slice(2);
if (args.length !== 2 || !args.every(isIssueNumber)) {
  stop("Usage: `just block <ticket> <blocker>`, two issue numbers, such as `just block 1340 1339`.");
}
const [ticket, blocker] = args.map(Number) as [number, number];
if (ticket === blocker) {
  stop(`#${String(ticket)} can't block itself.`);
}
issueOf(ticket);
const blockerIssue = issueOf(blocker);
const hasEdge = (): boolean => blockerIdsOf(ticket).includes(blockerIssue.id);

/** Whether GitHub shows the edge, read up to `READS_AFTER_WRITE` times, pausing between two reads. */
function edgeShown(): boolean {
  for (let read = 0; read < READS_AFTER_WRITE; read++) {
    if (read > 0) {
      Atomics.wait(pauseCell, 0, 0, PAUSE_MS);
    }
    if (hasEdge()) {
      return true;
    }
  }
  return false;
}

if (hasEdge()) {
  console.log(`#${String(ticket)} is already blocked by #${String(blocker)}`);
} else {
  const post = spawnSync(
    "gh",
    [
      "api",
      "-X",
      "POST",
      `repos/{owner}/{repo}/issues/${String(ticket)}/dependencies/blocked_by`,
      "-F",
      `issue_id=${String(blockerIssue.id)}`,
    ],
    { encoding: "utf8" },
  );
  if (post.status === 0) {
    // A success counts only once GitHub shows the edge: a concurrent `just block` may have removed it again.
    if (!edgeShown()) {
      stop(
        `GitHub doesn't show #${String(blocker)} blocking #${String(ticket)} after adding it: run ` +
          `\`just block ${String(ticket)} ${String(blocker)}\` again to check.`,
      );
    }
    console.log(`#${String(ticket)} blocked by #${String(blocker)}`);
  } else if (edgeShown()) {
    // A POST that failed still counts as done when a concurrent `just block` made the same edge.
    console.log(`#${String(ticket)} is already blocked by #${String(blocker)}`);
  } else {
    // gh's own reason, such as a permission or a 422, is the most useful line the maintainer can read.
    if (post.stderr.trim() !== "") {
      console.error(post.stderr.trim());
    }
    stop(`Could not make #${String(blocker)} block #${String(ticket)}, and GitHub shows no such edge.`);
  }
}
