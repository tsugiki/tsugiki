// `just next` lists the open tickets of the earliest open milestone that has any, the release being built,
// so a session can pick its next ticket in one step. `just next 0.3.13` lists that milestone's open tickets
// instead, named by title or number, open or closed. A ticket prints under the blockers it has in the
// milestone, and the ones ready for an agent come first: `tickets.ts` holds that order.
import { BLOCKED_BY, type BlockedBy, cutWarning, openBlockers } from "./blockers.ts";
import { currentMilestone, findMilestone, openMilestones } from "./releasing.ts";
import { gh, stop } from "./run.ts";
import { type Ticket, ticketLines } from "./tickets.ts";

interface Milestone {
  number: number;
  title: string;
}
interface Issues {
  totalCount: number;
  nodes: {
    number: number;
    title: string;
    labels: { nodes: { name: string }[] };
    blockedBy: BlockedBy;
  }[];
}

// A milestone's `issues` holds no PRs, unlike its `open_issues` count. GitHub caps each page at 100, and the
// newest issues come first, as `gh issue list` gives them.
const QUERY = `query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    nameWithOwner
    milestone(number: $number) {
      issues(states: OPEN, first: 100, orderBy: {field: CREATED_AT, direction: DESC}) {
        totalCount
        nodes {
          number
          title
          labels(first: 100) { nodes { name } }
          ${BLOCKED_BY}
        }
      }
    }
  }
}`;

interface Repository {
  nameWithOwner: string;
  milestone: { issues: Issues };
}

function openIssues(milestone: Milestone): Repository {
  const reply = gh(
    "api",
    "graphql",
    "-F",
    "owner={owner}",
    "-F",
    "name={repo}",
    "-F",
    `number=${String(milestone.number)}`,
    "-f",
    `query=${QUERY}`,
  );
  return (JSON.parse(reply) as { data: { repository: Repository } }).data.repository;
}

const args = process.argv.slice(2);
if (args.length > 1) {
  stop(`just next takes one milestone, not ${args.map((arg) => JSON.stringify(arg)).join(" ")}`);
}
const [requested] = args;
if (requested === "") {
  stop("Usage: `just next` or `just next <milestone>`, a title or a number, such as `just next 0.3.13`.");
}

// Without an argument, the current milestone comes from the open summaries, one call, so `just next` and the
// base decisions agree on which release is being built. Only its tickets are then fetched in full. A named
// milestone is looked up in every milestone, open or closed, paged.
let milestone: Milestone | undefined;
if (requested === undefined) {
  milestone = currentMilestone(openMilestones());
} else {
  const listed = (
    JSON.parse(
      gh("api", "repos/{owner}/{repo}/milestones?state=all&per_page=100", "--paginate", "--slurp"),
    ) as Milestone[][]
  ).flat();
  milestone = findMilestone(listed, requested);
  if (milestone === undefined) {
    stop(`No milestone titled or numbered ${requested}.`);
  }
}
if (milestone !== undefined) {
  const repository = openIssues(milestone);
  const issues = repository.milestone.issues;
  const tickets: Ticket[] = issues.nodes.map((issue) => ({
    number: issue.number,
    title: issue.title,
    labels: issue.labels.nodes.map((label) => label.name),
    ...openBlockers(issue.blockedBy, repository.nameWithOwner),
  }));
  const warning = cutWarning(issues.nodes);
  if (warning !== undefined) {
    console.error(warning);
  }
  const shown =
    issues.nodes.length < issues.totalCount ? `, the newest ${String(issues.nodes.length)} shown` : "";
  console.log(
    `${milestone.title}: ${String(issues.totalCount)} open${shown}, each under its blockers, ready for an agent first`,
  );
  for (const line of ticketLines(tickets)) {
    console.log(line);
  }
  process.exit(0);
}
console.log("No open milestone has open tickets.");
