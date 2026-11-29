import { expect, test } from "vitest";

import { type GateOutcome, runGates } from "./gate-run.ts";

function outcome(overrides: Partial<GateOutcome> = {}): GateOutcome {
  return { seconds: 1.25, exitCode: 0, log: ".temp/gates-x/a.log", excerpt: [], notes: [], ...overrides };
}

/** A runner that records the gates it ran and the lines it printed. */
function context(gates: Record<string, GateOutcome>, runs: (gate: string) => boolean = () => true) {
  const ran: string[] = [];
  const printed: string[] = [];
  return {
    ran,
    printed,
    gateRun: {
      runs,
      run: async (gate: string) => {
        ran.push(gate);
        return gates[gate] ?? outcome();
      },
      print: (line: string) => printed.push(line),
    },
  };
}

test("runs each gate once, in order, and reports every pass", async () => {
  const c = context({ lint: outcome(), "doc-width": outcome({ seconds: 0.4 }) });
  expect(await runGates(["lint", "doc-width", "lint"], c.gateRun)).toBe(0);
  expect(c.ran).toEqual(["lint", "doc-width"]);
  expect(c.printed).toEqual([
    "lint: passed in 1.3s | exit 0 | log .temp/gates-x/a.log",
    "doc-width: passed in 0.4s | exit 0 | log .temp/gates-x/a.log",
  ]);
});

test("prints a skipped gate and never runs it", async () => {
  const c = context({ clippy: outcome() }, (gate) => gate !== "clippy");
  expect(await runGates(["clippy", "e2e"], c.gateRun)).toBe(0);
  expect(c.ran).toEqual(["e2e"]);
  expect(c.printed).toEqual([
    "clippy: skipped | this branch doesn't change what CI's job for it reads",
    "e2e: passed in 1.3s | exit 0 | log .temp/gates-x/a.log",
  ]);
});

test("stops at the first failure, prints its excerpt, and gives its exit code", async () => {
  const c = context({
    "doc-width": outcome({ exitCode: 1, excerpt: ["docs/x.md:4 is 112 columns"] }),
    dupes: outcome(),
  });
  expect(await runGates(["doc-width", "dupes"], c.gateRun)).toBe(1);
  expect(c.ran).toEqual(["doc-width"]);
  expect(c.printed).toEqual([
    "doc-width: failed in 1.3s | exit 1 | log .temp/gates-x/a.log",
    "docs/x.md:4 is 112 columns",
  ]);
});

test("stops without an excerpt when the failed gate left none", async () => {
  const c = context({ clippy: outcome({ exitCode: 2 }), deny: outcome() });
  expect(await runGates(["clippy", "deny"], c.gateRun)).toBe(2);
  expect(c.ran).toEqual(["clippy"]);
  expect(c.printed).toEqual(["clippy: failed in 1.3s | exit 2 | log .temp/gates-x/a.log"]);
});

test("prints a gate's notes after its line", async () => {
  const c = context({ clippy: outcome({ notes: ["spawn failed"] }) });
  expect(await runGates(["clippy"], c.gateRun)).toBe(0);
  expect(c.printed).toEqual(["clippy: passed in 1.3s | exit 0 | log .temp/gates-x/a.log", "spawn failed"]);
});

test("says nothing when there is no gate", async () => {
  const c = context({});
  expect(await runGates([], c.gateRun)).toBe(0);
  expect(c.ran).toEqual([]);
  expect(c.printed).toEqual([]);
});
