import { spawnSync } from "node:child_process";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { attempt, run } from "./run.ts";

vi.mock("node:child_process", () => ({
  spawnSync: vi.fn(),
}));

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
  vi.mocked(spawnSync).mockReset();
  vi.spyOn(console, "log").mockImplementation(() => undefined);
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  // The pause between reads is real time; the tests count it instead of waiting.
  vi.spyOn(Atomics, "wait").mockReturnValue("timed-out");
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

interface Blocker {
  number: number;
  id: number;
}

interface Answers {
  /** The issue reads by number; a number left out is one GitHub doesn't have. */
  issues: Record<number, unknown>;
  /**
   * The blocker reads the script makes, in order. Each read is the pages GitHub gives for it, as `--slurp`
   * joins them. A read past these sees one empty page.
   */
  reads?: Blocker[][][];
  /** The POST's exit status and stderr; zero is a success. */
  post?: { status: number; stderr?: string };
}

/** Answers `gh` the way GitHub does for `block`: the issue reads, the blocker reads and the POST. */
function github({ issues, reads = [], post = { status: 0 } }: Answers): void {
  let read = 0;
  vi.mocked(run).mockImplementation(() => JSON.stringify(reads[read++] ?? [[]]));
  vi.mocked(attempt).mockImplementation((_command, ...args) => {
    const number = Number(/issues\/(\d+)$/.exec(args[1] ?? "")?.[1]);
    const answer = issues[number];
    return answer === undefined ? undefined : JSON.stringify(answer);
  });
  vi.mocked(spawnSync).mockReturnValue({
    status: post.status,
    stderr: post.stderr ?? "",
  } as unknown as ReturnType<typeof spawnSync>);
}

const ticket = { number: 1340, id: 11 };
const blocker = { number: 1339, id: 7316267906 };
const postEndpoint = "repos/{owner}/{repo}/issues/1340/dependencies/blocked_by";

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
  github({ issues: { 1340: ticket } });

  await expect(block("1340", "999")).rejects.toThrow("No issue #999 in this repository");
  expect(run).not.toHaveBeenCalled();
});

test("refuses a ticket number GitHub has no issue for", async () => {
  github({ issues: { 1339: blocker } });

  await expect(block("1340", "1339")).rejects.toThrow("No issue #1340 in this repository");
  expect(run).not.toHaveBeenCalled();
});

test("refuses a pull request in place of the blocker", async () => {
  github({ issues: { 1340: ticket, 1341: { number: 1341, id: 9, pull_request: {} } } });

  await expect(block("1340", "1341")).rejects.toThrow("#1341 is a pull request, not an issue.");
  expect(run).not.toHaveBeenCalled();
});

test("refuses a pull request in place of the ticket", async () => {
  github({ issues: { 1340: { number: 1340, id: 11, pull_request: {} }, 1339: blocker } });

  await expect(block("1340", "1339")).rejects.toThrow("#1340 is a pull request, not an issue.");
  expect(run).not.toHaveBeenCalled();
});

test("reads the blockers from the blocked_by endpoint and searches every page of them", async () => {
  github({
    issues: { 1340: ticket, 1339: blocker },
    // The blocker is on the second page only, so a script that read just the first would add the edge again.
    reads: [[[{ number: 1300, id: 1 }], [blocker]]],
  });

  await block("1340", "1339");

  expect(run).toHaveBeenCalledWith(
    "Could not read the blockers of #1340.",
    "gh",
    "api",
    "--paginate",
    "--slurp",
    "repos/{owner}/{repo}/issues/1340/dependencies/blocked_by",
  );
  expect(spawnSync).not.toHaveBeenCalled();
  expect(console.log).toHaveBeenCalledWith("#1340 is already blocked by #1339");
});

test("adds the edge when the blocker is missing, and reports it once GitHub shows it", async () => {
  github({
    issues: { 1340: ticket, 1339: blocker },
    reads: [[[{ number: 1300, id: 1 }]], [[{ number: 1300, id: 1 }, blocker]]],
  });

  await block("1340", "1339");

  expect(spawnSync).toHaveBeenCalledWith(
    "gh",
    ["api", "-X", "POST", postEndpoint, "-F", "issue_id=7316267906"],
    { encoding: "utf8" },
  );
  expect(console.log).toHaveBeenCalledWith("#1340 blocked by #1339");
});

test("waits and reads again when GitHub shows the new edge only on a later read", async () => {
  github({
    issues: { 1340: ticket, 1339: blocker },
    reads: [[[]], [[]], [[blocker]]],
  });

  await block("1340", "1339");

  // The read before the POST, then one that misses, then the one that shows it: one pause between reads.
  expect(Atomics.wait).toHaveBeenCalledTimes(1);
  expect(console.log).toHaveBeenCalledWith("#1340 blocked by #1339");
});

test("stops when the POST succeeds but GitHub never shows the edge", async () => {
  github({ issues: { 1340: ticket, 1339: blocker } });

  await expect(block("1340", "1339")).rejects.toThrow(
    "GitHub doesn't show #1339 blocking #1340 after adding it",
  );
  expect(Atomics.wait).toHaveBeenCalledTimes(2);
  expect(console.log).not.toHaveBeenCalled();
});

test("adds the edge when a blocker elsewhere shares the number but not the id", async () => {
  // Issue 1339 of another repository is blocking #1340, under its own database id.
  github({
    issues: { 1340: ticket, 1339: blocker },
    reads: [[[{ number: 1339, id: 5 }]], [[blocker]]],
  });

  await block("1340", "1339");

  expect(spawnSync).toHaveBeenCalledWith(
    "gh",
    ["api", "-X", "POST", postEndpoint, "-F", "issue_id=7316267906"],
    { encoding: "utf8" },
  );
  expect(console.log).toHaveBeenCalledWith("#1340 blocked by #1339");
});

test("reports the edge when a concurrent block made it after a failed POST", async () => {
  github({
    issues: { 1340: ticket, 1339: blocker },
    reads: [[[]], [[blocker]]],
    post: { status: 1, stderr: "HTTP 422: already exists" },
  });

  await block("1340", "1339");

  expect(console.log).toHaveBeenCalledWith("#1340 is already blocked by #1339");
  expect(console.error).not.toHaveBeenCalled();
});

test("prints gh's own reason and stops when the POST fails and no edge shows", async () => {
  github({
    issues: { 1340: ticket, 1339: blocker },
    post: { status: 1, stderr: "HTTP 403: Resource not accessible by integration" },
  });

  await expect(block("1340", "1339")).rejects.toThrow(
    "Could not make #1339 block #1340, and GitHub shows no such edge.",
  );
  expect(console.error).toHaveBeenCalledWith("HTTP 403: Resource not accessible by integration");
});

test("stops without printing anything extra when the POST fails with no stderr", async () => {
  github({ issues: { 1340: ticket, 1339: blocker }, post: { status: 1 } });

  await expect(block("1340", "1339")).rejects.toThrow(
    "Could not make #1339 block #1340, and GitHub shows no such edge.",
  );
  expect(console.error).not.toHaveBeenCalled();
});
