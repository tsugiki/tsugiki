import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { gh, ghGraphqlPages } from "./run.ts";

vi.mock("./run.ts", () => ({
  gh: vi.fn(),
  ghGraphqlPages: vi.fn(),
  messageOf: (cause: unknown): string => (cause instanceof Error ? cause.message : String(cause)),
  stop: (message: string): never => {
    throw new Error(message);
  },
}));

const argv = process.argv;

beforeEach(() => {
  vi.resetModules();
  vi.mocked(gh).mockReset();
  vi.mocked(ghGraphqlPages).mockReset();
  vi.spyOn(console, "log").mockImplementation(() => undefined);
  vi.spyOn(console, "error").mockImplementation(() => undefined);
});

afterEach(() => {
  process.argv = argv;
  vi.restoreAllMocks();
});

/** Runs `scripts/print-waves.ts` with `args`, as `just waves` passes them. */
async function waves(...args: string[]): Promise<void> {
  process.argv = [...argv.slice(0, 2), ...args];
  await import("./print-waves.ts");
}

const PLAN = `## Waves

| Wave | Tickets |
|---|---|
| 1 | #464, #465 |
`;

/** One of `MILESTONES`' pages: the open milestone being built, past the first 100. */
function page(title: string): unknown {
  return {
    data: {
      repository: {
        milestones: {
          nodes: [{ title, state: "OPEN", description: PLAN, issues: { totalCount: 2 } }],
        },
      },
    },
  };
}

test("prints the waves of the current milestone, paging through every page", async () => {
  vi.mocked(ghGraphqlPages).mockReturnValue([page("0.3.13"), page("0.3.14")]);

  await waves();

  // The earliest open milestone with open tickets wins, on the first page; the second is read too.
  expect(console.log).toHaveBeenCalledWith("Wave 1: #464, #465");
  expect(vi.mocked(ghGraphqlPages)).toHaveBeenCalledTimes(1);
  expect(vi.mocked(ghGraphqlPages).mock.calls[0]?.[0]).toContain("milestones(first: 100");
});
