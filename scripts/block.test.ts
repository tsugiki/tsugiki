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

/** Answers the issue reads by number, with `null` for a number GitHub doesn't have. */
function issues(answers: Record<number, unknown>): void {
  vi.mocked(attempt).mockImplementation((_command, ...args) => {
    const number = Number(/issues\/(\d+)$/.exec(args[1] ?? "")?.[1]);
    const answer = answers[number];
    return answer === undefined ? undefined : JSON.stringify(answer);
  });
}

/** Answers the blockers read with the pages given, and the POST with an empty reply. */
function blockers(pages: { number: number }[][]): void {
  vi.mocked(run).mockImplementation((_failed, _command, ...args) =>
    args.includes("POST") ? "" : JSON.stringify(pages),
  );
}

const ticket = { number: 1340, id: 11 };
const blocker = { number: 1339, id: 7316267906 };

test.each([[], ["1340"], ["1340", "x"], ["0", "1339"], ["1340", "1339", "1"]])(
  "rejects the arguments %j before calling GitHub",
  async (...args) => {
    await expect(block(...args)).rejects.toThrow("Usage: `just block <ticket> <blocker>`");
    expect(attempt).not.toHaveBeenCalled();
    expect(run).not.toHaveBeenCalled();
  },
);

test("refuses a ticket named as its own blocker before calling GitHub", async () => {
  await expect(block("1340", "1340")).rejects.toThrow("#1340 can't block itself.");
  expect(attempt).not.toHaveBeenCalled();
});

test("refuses a number GitHub has no issue for", async () => {
  issues({ 1340: ticket });

  await expect(block("1340", "999")).rejects.toThrow("No issue #999 in this repository");
  expect(run).not.toHaveBeenCalled();
});

test("refuses a ticket number GitHub has no issue for", async () => {
  issues({ 1339: blocker });

  await expect(block("1340", "1339")).rejects.toThrow("No issue #1340 in this repository");
  expect(run).not.toHaveBeenCalled();
});

test("refuses a pull request in place of an issue", async () => {
  issues({ 1340: ticket, 1341: { number: 1341, id: 9, pull_request: {} } });

  await expect(block("1340", "1341")).rejects.toThrow("#1341 is a pull request, not an issue.");
  expect(run).not.toHaveBeenCalled();
});

test("adds the edge when the blocker is missing, and says so", async () => {
  issues({ 1340: ticket, 1339: blocker });
  blockers([[{ number: 1300 }]]);

  await block("1340", "1339");

  expect(run).toHaveBeenLastCalledWith(
    expect.stringContaining("Could not make #1339 block #1340"),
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
  issues({ 1340: ticket, 1339: blocker });
  blockers([[{ number: 1300 }], [{ number: 1339 }]]);

  await block("1340", "1339");

  // Only the read of the blockers ran: no POST followed it.
  expect(run).toHaveBeenCalledTimes(1);
  expect(console.log).toHaveBeenCalledWith("#1340 is already blocked by #1339");
});
