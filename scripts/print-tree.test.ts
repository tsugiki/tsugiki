import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { ghGraphqlPages } from "./run.ts";

vi.mock("./run.ts", () => ({
  ghGraphqlPages: vi.fn(),
  stop: (message: string): never => {
    throw new Error(message);
  },
}));

const argv = process.argv;

beforeEach(() => {
  vi.resetModules();
  vi.mocked(ghGraphqlPages).mockReset();
  vi.spyOn(console, "log").mockImplementation(() => undefined);
  vi.spyOn(console, "error").mockImplementation(() => undefined);
});

afterEach(() => {
  process.argv = argv;
  vi.restoreAllMocks();
});

/** Runs `scripts/print-tree.ts` with `args`, as `just tree` passes them. */
async function tree(...args: string[]): Promise<void> {
  process.argv = [...argv.slice(0, 2), ...args];
  await import("./print-tree.ts");
}

/** One open issue's GraphQL page node, as `QUERY` asks for it. */
function issue(number: number, title: string): unknown {
  return {
    number,
    title,
    milestone: null,
    blockedBy: { totalCount: 0, nodes: [] },
  };
}

test("prints the tree of the open tickets, paging through every page", async () => {
  vi.mocked(ghGraphqlPages).mockReturnValue([
    { data: { repository: { nameWithOwner: "tsugiki/tsugiki", issues: { nodes: [issue(1, "First")] } } } },
    { data: { repository: { nameWithOwner: "tsugiki/tsugiki", issues: { nodes: [issue(2, "Second")] } } } },
  ]);

  await tree();

  expect(console.log).toHaveBeenCalledWith("#1 First (1)\n#2 Second (1)\nmax depth: 1");
});

test("refuses a ticket that is not open, naming it", async () => {
  vi.mocked(ghGraphqlPages).mockReturnValue([
    { data: { repository: { nameWithOwner: "tsugiki/tsugiki", issues: { nodes: [issue(1, "First")] } } } },
  ]);

  await expect(tree("9")).rejects.toThrow("Not an open issue: #9");
});
