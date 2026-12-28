// `just block <ticket> <blocker>` makes <blocker> block <ticket> in GitHub's native issue dependencies, the
// edges `just next` and `just tree` read. It adds the edge when it is missing and says so when it is there
// already. Both numbers must be issues of this repository, not pull requests, and a ticket can't block
// itself.
import { attempt, run, stop } from "./run.ts";

interface Issue {
  number: number;
  id: number;
  pull_request?: unknown;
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

/** The numbers of the open and closed issues that block `ticket`, every page of them. */
function blockersOf(ticket: number): number[] {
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
  return pages.flat().map((issue) => issue.number);
}

const args = process.argv.slice(2);
if (args.length !== 2 || !args.every((arg) => /^[1-9]\d*$/.test(arg))) {
  stop("Usage: `just block <ticket> <blocker>`, two issue numbers, such as `just block 1340 1339`.");
}
const [ticket, blocker] = args.map(Number) as [number, number];
if (ticket === blocker) {
  stop(`#${String(ticket)} can't block itself.`);
}
issueOf(ticket);
const blockerIssue = issueOf(blocker);

if (blockersOf(ticket).includes(blocker)) {
  console.log(`#${String(ticket)} is already blocked by #${String(blocker)}`);
} else {
  run(
    `Could not make #${String(blocker)} block #${String(ticket)}.`,
    "gh",
    "api",
    "-X",
    "POST",
    `repos/{owner}/{repo}/issues/${String(ticket)}/dependencies/blocked_by`,
    "-F",
    `issue_id=${String(blockerIssue.id)}`,
  );
  console.log(`#${String(ticket)} blocked by #${String(blocker)}`);
}
