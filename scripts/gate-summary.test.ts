import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  branchJobs,
  branchJobsFrom,
  executeGatePlan,
  formatGateRunSummary,
  gateFailureExcerpt,
  partitionGates,
} from "./gate-summary.ts";
import { attempt, gh, ghGraphqlPages, git, run, stop, tryRun, untracked } from "./run.ts";
import { EVERY_JOB } from "./scope.ts";
import { notices, silenceConsoleError } from "./testing/notices.ts";

vi.mock("./run.ts", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./run.ts")>();
  return {
    ...actual,
    attempt: vi.fn(),
    gh: vi.fn(),
    ghGraphqlPages: vi.fn(),
    git: vi.fn(),
    run: vi.fn(),
    stop: vi.fn(),
    tryRun: vi.fn(),
    untracked: vi.fn(),
  };
});

beforeEach(() => {
  vi.mocked(attempt).mockReset();
  vi.mocked(gh).mockReset();
  vi.mocked(ghGraphqlPages).mockReset();
  vi.mocked(git).mockReset();
  vi.mocked(run).mockReset();
  vi.mocked(stop).mockReset();
  vi.mocked(tryRun).mockReset();
  vi.mocked(untracked).mockReset();
  silenceConsoleError();
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("branchJobs", () => {
  /** A git that names `branch` and lists `changed` on every other command. */
  const gitOn = (branch: string, changed: string) => {
    const runGit = (...args: string[]) => {
      if (args[0] === "branch") return branch;
      if (args[0] === "diff") return changed;
      return "";
    };
    return runGit;
  };

  it("runs every job on main", () => {
    expect(branchJobs(gitOn("main", ""), () => [])).toEqual(EVERY_JOB);
  });

  it("asks scope.ts for a feature branch's changed and untracked files", () => {
    // No milestone branch on GitHub yet, so the base is main. Fakes keep the test off GitHub, which CI
    // has no credentials for.
    const fetch = () => [{ title: "0.3.13", open: true, openIssues: 8 }];
    expect(
      branchJobsFrom(
        fetch,
        () => false,
        gitOn("1180-summarize-preflight-check", "scripts/gate-run.ts\n"),
        () => ["scripts/gate-summary.ts"],
      ),
    ).toEqual(["rust", "dependencies", "ui"]);
  });

  it("diffs a hotfix branch from the base recorded on it, not from the milestone branch", () => {
    const seen: string[][] = [];
    const git = (...args: string[]) => {
      seen.push(args);
      if (args[0] === "branch" && args[1] === "--show-current") return "1342-hotfix";
      if (args[0] === "diff") return "crates/core/src/lib.rs\n";
      return "";
    };
    const fetch = () => [{ title: "0.3.13", open: true, openIssues: 8 }];
    vi.mocked(attempt).mockReturnValue("main");
    expect(
      branchJobsFrom(
        fetch,
        () => true,
        git,
        () => [],
      ),
    ).toEqual(["rust", "dependencies"]);
    expect(seen).toContainEqual(["diff", "--no-renames", "--name-only", "--merge-base", "origin/main"]);
  });

  it("diffs a ticket branch from the milestone branch of the release being built when one exists", () => {
    const seen: string[][] = [];
    const gitWithMilestone = (...args: string[]) => {
      seen.push(args);
      if (args[0] === "branch" && args[1] === "--show-current") return "1339-build-milestone-own";
      if (args[0] === "diff") return "crates/core/src/lib.rs\n";
      return "";
    };
    // The earliest open milestone with open tickets, as `just ship` picks it — not the latest remote
    // milestone branch, which a stale `milestone/0.3.14` would otherwise win.
    const fetch = () => [
      { title: "0.3.14", open: true, openIssues: 3 },
      { title: "0.3.13", open: true, openIssues: 8 },
    ];
    const exists = (version: string): boolean => version === "0.3.13" || version === "0.3.14";
    expect(branchJobsFrom(fetch, exists, gitWithMilestone, () => [])).toEqual(["rust", "dependencies"]);
    expect(seen).toContainEqual([
      "diff",
      "--no-renames",
      "--name-only",
      "--merge-base",
      "origin/milestone/0.3.13",
    ]);
    // No milestone branch on GitHub: it diffs from main, as before.
    expect(
      branchJobsFrom(
        fetch,
        () => false,
        gitWithMilestone,
        () => [],
      ),
    ).toEqual(["rust", "dependencies"]);
    expect(seen).toContainEqual(["diff", "--no-renames", "--name-only", "--merge-base", "origin/main"]);
  });

  it("runs every job when the milestone lookup fails, and says so on stderr", () => {
    const deadFetch = (): { title: string; open: boolean; openIssues: number }[] => {
      throw new Error("gh is signed out");
    };
    expect(
      branchJobsFrom(
        deadFetch,
        () => false,
        gitOn("1339-build-milestone-own", "crates/core/src/lib.rs\n"),
        () => [],
      ),
    ).toEqual(EVERY_JOB);
    expect(notices()).toEqual([
      "Couldn't decide the milestone base (gh is signed out), so this has no diff base.",
    ]);
    expect(
      branchJobsFrom(
        () => [{ title: "0.3.13", open: true, openIssues: 8 }],
        () => {
          throw new Error("no network");
        },
        gitOn("1339-build-milestone-own", "crates/core/src/lib.rs\n"),
        () => [],
      ),
    ).toEqual(EVERY_JOB);
    expect(notices()).toEqual([
      "Couldn't decide the milestone base (gh is signed out), so this has no diff base.",
      "Couldn't decide the milestone base (no network), so this has no diff base.",
    ]);
  });

  it("runs every job on a milestone branch, whatever it changes", () => {
    expect(branchJobs(gitOn("milestone/0.3.13", "ui/src/App.svelte\n"), () => [])).toEqual(EVERY_JOB);
  });

  it("runs every job when git fails", () => {
    const runGit = () => {
      throw new Error("not a git repository");
    };
    expect(branchJobs(runGit, () => [])).toEqual(EVERY_JOB);
  });

  it("reads the base recorded on the branch through git config, and asks nothing for an unnamed one", () => {
    const seen: string[][] = [];
    const git = (...args: string[]) => {
      seen.push(args);
      if (args[0] === "branch" && args[1] === "--show-current") return "1342-hotfix";
      if (args[0] === "diff") return "crates/core/src/lib.rs\n";
      return "";
    };
    vi.mocked(attempt).mockReturnValue("main");
    expect(branchJobs(git, () => [])).toEqual(["rust", "dependencies"]);
    expect(attempt).toHaveBeenCalledExactlyOnceWith(
      "git",
      "config",
      "--get",
      "branch.1342-hotfix.tsugiki-base",
    );
    expect(seen).toContainEqual(["diff", "--no-renames", "--name-only", "--merge-base", "origin/main"]);

    // A detached HEAD names no branch, so there is no config to read for it.
    const unnamed = (...args: string[]) => {
      if (args[0] === "branch") return "";
      if (args[0] === "diff") return "crates/core/src/lib.rs\n";
      return "";
    };
    vi.mocked(attempt).mockClear();
    branchJobs(unnamed, () => []);
    expect(attempt).not.toHaveBeenCalledWith("git", "config", "--get", expect.anything());
  });
});

describe("detached HEAD", () => {
  it("runs every job, as main does", () => {
    const unnamed = (...args: string[]) => {
      if (args[0] === "branch") return "";
      if (args[0] === "diff") return "crates/core/src/lib.rs\n";
      return "";
    };
    expect(branchJobs(unnamed, () => [])).toEqual(EVERY_JOB);
    expect(attempt).not.toHaveBeenCalledWith("git", "config", "--get", expect.anything());
  });
});

describe("partitionGates", () => {
  it("skips Rust gates in preflight for a UI-only branch while preserving order", () => {
    expect(partitionGates(["rustfmt", "clippy", "vitest", "rust-coverage"], ["ui", "e2e"])).toEqual({
      run: ["rustfmt", "vitest"],
      skipped: ["clippy", "rust-coverage"],
    });
  });

  it("skips e2e in check for a scripts-only branch", () => {
    expect(partitionGates(["doc-width", "clippy", "deny", "e2e"], ["rust", "dependencies", "ui"])).toEqual({
      run: ["doc-width", "clippy", "deny"],
      skipped: ["e2e"],
    });
  });

  it("runs every gate in check when every job is needed", () => {
    expect(partitionGates(["clippy", "deny", "e2e"], EVERY_JOB)).toEqual({
      run: ["clippy", "deny", "e2e"],
      skipped: [],
    });
  });
});

describe("executeGatePlan", () => {
  it("runs planned gates in order and never marks skipped gates as completed", () => {
    const started: string[] = [];
    const outcome = executeGatePlan(
      { run: ["rustfmt", "prettier", "doc-width"], skipped: ["clippy", "rust-coverage"] },
      (gate) => {
        started.push(gate);
        return { exitCode: 0 };
      },
    );
    expect(started).toEqual(["rustfmt", "prettier", "doc-width"]);
    expect(outcome).toEqual({
      completed: ["rustfmt", "prettier", "doc-width"],
      skipped: ["clippy", "rust-coverage"],
      failedGate: undefined,
      lastStep: { exitCode: 0 },
    });
  });

  it("stops on the first failing gate, preserves its exit code, and never starts later gates", () => {
    const started: string[] = [];
    const outcome = executeGatePlan(
      { run: ["lint", "doc-width", "dupes", "vitest"], skipped: ["e2e"] },
      (gate) => {
        started.push(gate);
        return { exitCode: gate === "doc-width" ? 2 : 0 };
      },
    );
    expect(started).toEqual(["lint", "doc-width"]);
    expect(outcome).toEqual({
      completed: ["lint"],
      skipped: ["e2e"],
      failedGate: "doc-width",
      lastStep: { exitCode: 2 },
    });
  });

  it("handles an empty run plan when every gate is skipped", () => {
    const outcome = executeGatePlan({ run: [], skipped: ["e2e"] }, () => {
      throw new Error("should not run");
    });
    expect(outcome).toEqual({
      completed: [],
      skipped: ["e2e"],
      failedGate: undefined,
      lastStep: undefined,
    });
  });
});

describe("gateFailureExcerpt", () => {
  it("preserves a wrapped gate's child log and bounded summary without just's wrapper error", async () => {
    const lines = [
      "Result: failed | Recipe: vitest | Time: 4.2s | Exit: 1",
      "Log: /repo/.temp/scratchpad/vitest-abc123/output.log",
      "",
      "Test Files  1 failed | 11 passed (12)",
      "Tests  1 failed | 119 passed (120)",
      " FAIL  scripts/gate-summary.test.ts > fails",
      ...Array<string>(15).fill("extra detail"),
      "error: Recipe `vitest` failed on line 165 with exit code 1",
    ];
    const excerpt = await gateFailureExcerpt(lines);
    expect(excerpt).toHaveLength(12);
    expect(excerpt[0]).toBe("Gate log: /repo/.temp/scratchpad/vitest-abc123/output.log");
    expect(excerpt[1]).toBe("Test Files  1 failed | 11 passed (12)");
    expect(excerpt).not.toContain("error: Recipe `vitest` failed on line 165 with exit code 1");
  });

  it("keeps the wrapped log and Clippy diagnostic on a compiler failure", async () => {
    const excerpt = await gateFailureExcerpt([
      "Result: failed | Recipe: clippy | Time: 1.0s | Exit: 42",
      "Log: /repo/output.log",
      "error[E0308]: mismatched types",
    ]);
    expect(excerpt).toEqual(["Gate log: /repo/output.log", "error[E0308]: mismatched types"]);
  });

  it("falls back when a wrapped header has no following Log line", async () => {
    const lines = ["Result: failed | Recipe: clippy | Time: 1.0s | Exit: 1", "unexpected stderr line"];
    expect(await gateFailureExcerpt(lines)).toEqual(["unexpected stderr line"]);
  });

  it("keeps the first diagnostic with leading context and strips ANSI codes", async () => {
    const lines = [
      "checking files",
      "docs/guide.md",
      "\u001b[31mdocs/guide.md:14 is 118 columns\u001b[0m",
      ...Array<string>(20).fill("later output"),
      "error: recipe `doc-width` failed on line 128 with exit code 1",
    ];
    const excerpt = await gateFailureExcerpt(lines);
    expect(excerpt).toEqual([
      "checking files",
      "docs/guide.md",
      "docs/guide.md:14 is 118 columns",
      ...Array<string>(9).fill("later output"),
    ]);
  });

  it.each([[[]], [["Result: failed | Recipe: vitest | Time: 4.2s | Exit: 42", "Log: /repo/output.log"]]])(
    "prefers the failing test after incidental stderr (%j)",
    async (header) => {
      const excerpt = await gateFailureExcerpt([
        ...header,
        "error: incidental console output",
        ...Array<string>(20).fill("ordinary context"),
        "FAIL ui/src/widget.test.ts > actual failure",
        "AssertionError: expected 1 to be 2",
      ]);
      expect(excerpt).toContain("FAIL ui/src/widget.test.ts > actual failure");
      expect(excerpt).not.toContain("error: incidental console output");
      if (header.length > 0) expect(excerpt[0]).toBe("Gate log: /repo/output.log");
    },
  );

  it("falls back to a bounded tail with line-length truncation when no diagnostic matches", async () => {
    const long = "x".repeat(300);
    const lines = [
      "old line",
      ...Array<string>(11).fill("plain output"),
      `${long}extra`,
      "error: Recipe `lint` failed on line 116 with exit code 1",
    ];
    expect(await gateFailureExcerpt(lines)).toEqual([
      ...Array<string>(11).fill("plain output"),
      `${long.slice(0, 239)}…`,
    ]);
  });
});

describe("formatGateRunSummary", () => {
  it("formats a passing run with and without skipped gates", () => {
    expect(formatGateRunSummary({ completed: ["lint", "doc-width"], skipped: [] })).toEqual([
      "Completed gates: lint, doc-width",
    ]);
    expect(formatGateRunSummary({ completed: ["lint"], skipped: ["e2e"] })).toEqual([
      "Completed gates: lint",
      "Skipped gates: e2e",
    ]);
  });

  it("formats an early failure with completed, skipped, failed gate, and excerpt", () => {
    expect(
      formatGateRunSummary({
        completed: [],
        skipped: ["clippy", "rust-coverage"],
        failedGate: "rustfmt",
        excerpt: ["Diff in crates/core/src/lib.rs:10:"],
      }),
    ).toEqual([
      "Completed gates: none",
      "Skipped gates: clippy, rust-coverage",
      "Failed gate: rustfmt",
      "Diff in crates/core/src/lib.rs:10:",
    ]);
  });
});
