import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { attempt, run } from "./run.ts";

vi.mock("./run.ts", () => ({
  attempt: vi.fn(),
  run: vi.fn(),
  stop: (message: string): never => {
    throw new Error(message);
  },
}));

const argv = process.argv;

beforeEach(() => {
  vi.resetModules();
  vi.mocked(attempt).mockReset();
  vi.mocked(run).mockReset();
  vi.spyOn(console, "log").mockImplementation(() => undefined);
});

afterEach(() => {
  process.argv = argv;
  vi.restoreAllMocks();
});

/** Runs `scripts/block.ts` with `args`, as `just block` passes them. */
async function block(...args: string[]): Promise<void> {
  process.argv = [...argv.slice(0, 2), ...args];
  await import("./block.ts");
}

interface Answers {
  /** The issue reads by number; a number left out is one GitHub doesn't have. */
  issues: Record<number, unknown>;
  /** The blockers of the ticket, one entry per read the script makes, in the order it makes them. */
  pages: { number: number; id: number }[][];
  /** Whether the POST succeeds; a failed POST reads as `undefined`, as `attempt` returns it. */
  post?: boolean;
}

/** Answers `gh` the way GitHub does for `block`: issue reads by number, the blocker pages, and the POST. */
function github({ issues, pages, post = true }: Answers): void {
  vi.mocked(attempt).mockImplementation((_command, ...args) => {
    if (args.includes("POST")) {
      return post ? "{}" : undefined;
    }
    const number = Number(/issues\/(\d+)$/.exec(args[1] ?? "")?.[1]);
    const answer = issues[number];
    return answer === undefined ? undefined : JSON.stringify(answer);
  });
  for (const blockers of pages) {
    // `--slurp` gives one array of pages, here a single page.
    vi.mocked(run).mockReturnValueOnce(JSON.stringify([blockers]));
  }
}

const ticket = { number: 1340, id: 11 };
const blocker = { number: 1339, id: 7316267906 };

test.each([
  [],
  ["1340"],
  ["1340", "x"],
  ["0", "1339"],
  ["1340", "1339", "1"],
  ["1340", "12345678901234567890"],
])("rejects the arguments %j before calling GitHub", async (...args) => {
  await expect(block(...args)).rejects.toThrow("Usage: `just block <ticket> <blocker>`");
  expect(attempt).not.toHaveBeenCalled();
  expect(run).not.toHaveBeenCalled();
});

test("refuses a ticket named as its own blocker before calling GitHub", async () => {
  await expect(block("1340", "1340")).rejects.toThrow("#1340 can't block itself.");
  expect(attempt).not.toHaveBeenCalled();
});

test("refuses a blocker number GitHub has no issue for", async () => {
  github({ issues: { 1340: ticket }, pages: [] });

  await expect(block("1340", "999")).rejects.toThrow("No issue #999 in this repository");
  expect(run).not.toHaveBeenCalled();
});

test("refuses a ticket number GitHub has no issue for", async () => {
  github({ issues: { 1339: blocker }, pages: [] });

  await expect(block("1340", "1339")).rejects.toThrow("No issue #1340 in this repository");
  expect(run).not.toHaveBeenCalled();
});

test("refuses a pull request in place of the blocker", async () => {
  github({ issues: { 1340: ticket, 1341: { number: 1341, id: 9, pull_request: {} } }, pages: [] });

  await expect(block("1340", "1341")).rejects.toThrow("#1341 is a pull request, not an issue.");
  expect(run).not.toHaveBeenCalled();
});

test("refuses a pull request in place of the ticket", async () => {
  github({ issues: { 1340: { number: 1340, id: 11, pull_request: {} }, 1339: blocker }, pages: [] });

  await expect(block("1340", "1339")).rejects.toThrow("#1340 is a pull request, not an issue.");
  expect(run).not.toHaveBeenCalled();
});

test("reads the blockers of the ticket from its blocked_by endpoint, every page", async () => {
  github({ issues: { 1340: ticket, 1339: blocker }, pages: [[{ number: 1300, id: 1 }]] });

  await block("1340", "1339");

  expect(run).toHaveBeenCalledWith(
    "Could not read the blockers of #1340.",
    "gh",
    "api",
    "--paginate",
    "--slurp",
    "repos/{owner}/{repo}/issues/1340/dependencies/blocked_by",
  );
});

test("adds the edge when the blocker is missing, and says so", async () => {
  github({ issues: { 1340: ticket, 1339: blocker }, pages: [[{ number: 1300, id: 1 }]] });

  await block("1340", "1339");

  expect(attempt).toHaveBeenLastCalledWith(
    "gh",
    "api",
    "-X",
    "POST",
    "repos/{owner}/{repo}/issues/1340/dependencies/blocked_by",
    "-F",
    "issue_id=7316267906",
  );
  expect(console.log).toHaveBeenCalledWith("#1340 blocked by #1339");
});

test("reports an edge that is there already, without adding it again", async () => {
  github({
    issues: { 1340: ticket, 1339: blocker },
    pages: [
      [
        { number: 1300, id: 1 },
        { number: 1339, id: 7316267906 },
      ],
    ],
  });

  await block("1340", "1339");

  expect(run).toHaveBeenCalledTimes(1);
  expect(vi.mocked(attempt).mock.calls.some((args) => args.includes("POST"))).toBe(false);
  expect(console.log).toHaveBeenCalledWith("#1340 is already blocked by #1339");
});

test("adds the edge when a blocker elsewhere shares the number but not the id", async () => {
  // Issue 1339 of another repository is blocking #1340, under its own database id.
  github({ issues: { 1340: ticket, 1339: blocker }, pages: [[{ number: 1339, id: 5 }]] });

  await block("1340", "1339");

  expect(attempt).toHaveBeenLastCalledWith(
    "gh",
    "api",
    "-X",
    "POST",
    "repos/{owner}/{repo}/issues/1340/dependencies/blocked_by",
    "-F",
    "issue_id=7316267906",
  );
  expect(console.log).toHaveBeenCalledWith("#1340 blocked by #1339");
});

test("reports the edge when a concurrent block made it after the first read", async () => {
  github({
    issues: { 1340: ticket, 1339: blocker },
    pages: [[{ number: 1300, id: 1 }], [{ number: 1339, id: 7316267906 }]],
    post: false,
  });

  await block("1340", "1339");

  expect(console.log).toHaveBeenCalledWith("#1340 is already blocked by #1339");
});

test("stops when the POST fails and the edge is still missing", async () => {
  github({
    issues: { 1340: ticket, 1339: blocker },
    pages: [[{ number: 1300, id: 1 }], [{ number: 1300, id: 1 }]],
    post: false,
  });

  await expect(block("1340", "1339")).rejects.toThrow(
    "Could not make #1339 block #1340, and GitHub shows no such edge.",
  );
});
