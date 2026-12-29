import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { attempt, gh, ghGraphqlPages, git, run, tryRun, untracked } from "./run.ts";

vi.mock("./run.ts", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./run.ts")>();
  return {
    ...actual,
    attempt: vi.fn(),
    gh: vi.fn(),
    ghGraphqlPages: vi.fn(),
    git: vi.fn(),
    run: vi.fn(),
    stop: (message: string): never => {
      throw new Error(message);
    },
    tryRun: vi.fn(),
    untracked: vi.fn(),
  };
});

/** What `process.exit` throws in these tests, so a listing ends the import the way the real exit does. */
class Exit extends Error {}

const argv = process.argv;

beforeEach(() => {
  vi.resetModules();
  vi.mocked(attempt).mockReset();
  vi.mocked(gh).mockReset();
  vi.mocked(ghGraphqlPages).mockReset();
  vi.mocked(git).mockReset();
  vi.mocked(run).mockReset();
  vi.mocked(tryRun).mockReset();
  vi.mocked(untracked).mockReset();
  vi.spyOn(console, "log").mockImplementation(() => undefined);
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  vi.spyOn(process, "exit").mockImplementation(() => {
    throw new Exit("exit");
  });
});

afterEach(() => {
  process.argv = argv;
  vi.restoreAllMocks();
});

/** Runs `scripts/next.ts` with `args`, as `just next` passes them, and resolves once it is done. */
async function next(...args: string[]): Promise<void> {
  process.argv = [...argv.slice(0, 2), ...args];
  try {
    await import("./next.ts");
  } catch (cause) {
    if (!(cause instanceof Exit)) {
      throw cause;
    }
  }
}

interface Node {
  number: number;
  title: string;
}

/**
 * Answers GitHub the way it does for `next`: the open milestones with their open-issue counts, every
 * milestone in the REST list, and the issues of whichever milestone the issues query names.
 */
function github(open: { number: number; title: string; openIssues: number }[], listed: Node[] = []): void {
  // The open summaries, paged: one page holding every open milestone the test names.
  vi.mocked(ghGraphqlPages).mockImplementation((query: string) => {
    if (!query.includes("milestones(first: 100, states: OPEN") || !query.includes("$endCursor: String")) {
      throw new Error(`unexpected paged GraphQL query ${query}`);
    }
    return [
      {
        data: {
          repository: {
            milestones: {
              nodes: open.map((entry) => ({
                number: entry.number,
                title: entry.title,
                issues: { totalCount: entry.openIssues },
              })),
            },
          },
        },
      },
    ];
  });
  vi.mocked(gh).mockImplementation((...args) => {
    // Routed by the endpoint of a REST call, or the field a GraphQL query selects. A call that matches
    // neither fails the test, rather than getting another call's answer.
    const endpoint = args.find((arg) => arg.startsWith("repos/"));
    if (endpoint !== undefined) {
      if (endpoint !== "repos/{owner}/{repo}/milestones?state=all&per_page=100") {
        throw new Error(`unexpected REST call to ${endpoint}`);
      }
      return JSON.stringify([listed]);
    }
    const query = args.find((arg) => arg.startsWith("query=")) ?? "";
    if (query.includes("milestones(first: 100, states: OPEN") && query.includes("$endCursor: String")) {
      // The paged summaries go through `ghGraphqlPages`, not `gh`, so this branch should not be reached.
      throw new Error("the open summaries were asked through gh, not ghGraphqlPages");
    }
    if (!query.includes("milestone(number: $number)")) {
      throw new Error(`unexpected GraphQL query ${query}`);
    }
    return JSON.stringify({
      data: {
        repository: {
          nameWithOwner: "tsugiki/tsugiki",
          milestone: {
            issues: {
              totalCount: 1,
              nodes: [
                {
                  number: 1342,
                  title: "Add `just next`",
                  labels: { nodes: [{ name: "ready-for-agent" }] },
                  blockedBy: { totalCount: 0, nodes: [] },
                },
              ],
            },
          },
        },
      },
    });
  });
}

/** The milestone numbers the issues query asked for, in the order it was asked. */
function issueQueries(): string[] {
  return vi
    .mocked(gh)
    .mock.calls.map((args) => args.find((arg) => arg.startsWith("number=")))
    .filter((arg): arg is string => arg !== undefined);
}

test("with no argument, lists the open milestone with open tickets, asking GitHub once for the milestones", async () => {
  github([{ number: 9, title: "0.3.13", openIssues: 1 }]);

  await next();

  expect(console.log).toHaveBeenCalledWith(
    "0.3.13: 1 open, each under its blockers, ready for an agent first",
  );
  expect(console.log).toHaveBeenCalledWith(expect.stringContaining("#1342 Add `just next`"));
  // One paged call for the open summaries, one call for the milestone's issues, and no REST list.
  expect(vi.mocked(ghGraphqlPages)).toHaveBeenCalledTimes(1);
  expect(vi.mocked(gh)).toHaveBeenCalledTimes(1);
  expect(issueQueries()).toEqual(["number=9"]);
});

test("with no argument, a milestone with no open tickets is not the one listed", async () => {
  github([{ number: 9, title: "0.3.13", openIssues: 0 }]);

  await next();

  expect(console.log).toHaveBeenCalledWith("No open milestone has open tickets.");
  expect(issueQueries()).toEqual([]);
});

test("names a milestone by its title, open or closed", async () => {
  github(
    [],
    [
      { number: 8, title: "0.3.12" },
      { number: 9, title: "0.3.13" },
    ],
  );

  await next("0.3.13");

  expect(issueQueries()).toEqual(["number=9"]);
  expect(console.log).toHaveBeenCalledWith(expect.stringMatching(/^0\.3\.13: 1 open/));
});

test("names a milestone by its number", async () => {
  github([], [{ number: 8, title: "0.3.12" }]);

  await next("8");

  expect(issueQueries()).toEqual(["number=8"]);
});

test("the named lookup pages through every milestone, open or closed", async () => {
  github([], [{ number: 8, title: "0.3.12" }]);

  await next("0.3.12");

  const listing = vi.mocked(gh).mock.calls.find((args) => args.includes("--paginate"));
  expect(listing).toEqual([
    "api",
    "repos/{owner}/{repo}/milestones?state=all&per_page=100",
    "--paginate",
    "--slurp",
  ]);
});

test("stops with a message for a milestone no title or number names", async () => {
  github([], [{ number: 8, title: "0.3.12" }]);

  await expect(next("nope")).rejects.toThrow("No milestone titled or numbered nope.");
  expect(issueQueries()).toEqual([]);
});

test("stops, naming the requested milestone and the extra one, when more than one is given", async () => {
  github([], [{ number: 8, title: "0.3.12" }]);

  await expect(next("0.3.12", "oops")).rejects.toThrow('just next takes one milestone, not "0.3.12" "oops"');
  expect(gh).not.toHaveBeenCalled();
  expect(vi.mocked(ghGraphqlPages)).not.toHaveBeenCalled();
});

test("treats a present but empty milestone as usage, not as no argument", async () => {
  github([{ number: 9, title: "0.3.13", openIssues: 1 }]);

  await expect(next("")).rejects.toThrow("Usage: `just next` or `just next <milestone>`");
  expect(gh).not.toHaveBeenCalled();
  expect(vi.mocked(ghGraphqlPages)).not.toHaveBeenCalled();
});
