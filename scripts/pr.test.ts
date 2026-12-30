import { describe, expect, it } from "vitest";

import {
  type Pr,
  type ShipInput,
  branchRefusal,
  failureLogPath,
  failureSummary,
  prFromGh,
  shipArgs,
  shipTarget,
  unmergedReason,
} from "./pr.ts";

describe("shipArgs", () => {
  it.each([
    [[], { gates: "quick", release: false, main: false, bodyFile: undefined }],
    [["--check"], { gates: "check", release: false, main: false, bodyFile: undefined }],
    [["body.md"], { gates: "quick", release: false, main: false, bodyFile: "body.md" }],
    [["body.md", "--check"], { gates: "check", release: false, main: false, bodyFile: "body.md" }],
    [["--release"], { gates: "quick", release: true, main: false, bodyFile: undefined }],
    [["--main"], { gates: "quick", release: false, main: true, bodyFile: undefined }],
    [
      ["--release", "--check", "body.md"],
      { gates: "check", release: true, main: false, bodyFile: "body.md" },
    ],
    [["--main", "--check", "body.md"], { gates: "check", release: false, main: true, bodyFile: "body.md" }],
  ])("reads %j", (args, expected) => {
    expect(shipArgs(args)).toEqual(expected);
  });

  it.each([[["--no-check"]], [["--draft", "body.md"]], [["a.md", "b.md"]], [["--release", "--main"]]])(
    "refuses %j",
    (args) => {
      expect(shipArgs(args)).toBeUndefined();
    },
  );
});

describe("shipTarget", () => {
  const target = (given: ShipInput): ShipInput => given;

  it("targets the milestone branch a ticket branch ships to, unless asked for main", () => {
    expect(shipTarget(target({ branch: "1339-x", base: "milestone/0.3.13", release: false }))).toEqual({
      base: "milestone/0.3.13",
      gates: "quick",
    });
    expect(shipTarget(target({ branch: "1339-x", base: "main", release: false }))).toEqual({
      base: "main",
      gates: "quick",
    });
  });

  it("runs the heavy gates when an explicit --check names them, whatever the base", () => {
    expect(
      shipTarget(target({ branch: "1339-x", base: "milestone/0.3.13", release: false, check: true })),
    ).toEqual({ base: "milestone/0.3.13", gates: "check" });
  });

  it("runs the heavy gates from a milestone branch, whose base milestoneBaseFor already sent to main", () => {
    expect(shipTarget(target({ branch: "milestone/0.3.13", base: "main", release: false }))).toEqual({
      base: "main",
      gates: "check",
    });
  });

  it("targets main from a release branch, with the gates it was given", () => {
    expect(shipTarget(target({ branch: "release/0.3.13", base: "main", release: true }))).toEqual({
      base: "main",
      gates: "quick",
    });
    expect(
      shipTarget(target({ branch: "release/0.3.13", base: "main", release: true, check: true })),
    ).toEqual({ base: "main", gates: "check" });
  });
});

describe("prFromGh", () => {
  it("reads the open PR's base", () => {
    expect(prFromGh('{"state":"OPEN","baseRefName":"main"}')).toEqual({ found: true, base: "main" });
    expect(prFromGh('{"state":"OPEN","baseRefName":"milestone/0.3.13"}')).toEqual({
      found: true,
      base: "milestone/0.3.13",
    });
  });

  it("reports no open PR for a closed or merged PR, or the output of no PR", () => {
    expect(prFromGh('{"state":"MERGED","baseRefName":"main"}')).toEqual({
      found: false,
      lookupFailed: false,
    });
    expect(prFromGh('{"state":"CLOSED","baseRefName":"main"}')).toEqual({
      found: false,
      lookupFailed: false,
    });
    expect(prFromGh("")).toEqual({ found: false, lookupFailed: false });
    expect(prFromGh("not json")).toEqual({ found: false, lookupFailed: false });
    expect(prFromGh('{"state":"OPEN","baseRefName":""}')).toEqual({ found: false, lookupFailed: false });
    expect(prFromGh("{}")).toEqual({ found: false, lookupFailed: false });
  });

  it("reports a failed lookup, distinct from no open PR", () => {
    expect(prFromGh(undefined)).toEqual({ found: false, lookupFailed: true });
  });
});

describe("branchRefusal", () => {
  it.each([
    ["", false, "not main"],
    ["main", false, "not main"],
    ["main", true, "not main"],
    ["release/0.2.4", false, "--release"],
    ["fewer-steps-per-pr", true, "only a release/ branch"],
  ])("refuses %j with release %j", (branch, release, words) => {
    expect(branchRefusal(branch, release)).toContain(words);
  });

  it("lets a PR's branch push, and a release branch with --release", () => {
    expect(branchRefusal("fewer-steps-per-pr", false)).toBeUndefined();
    expect(branchRefusal("release/0.2.4", true)).toBeUndefined();
  });
});

describe("failureSummary", () => {
  it("keeps the last 30 lines, then the recipes that failed", () => {
    const lines = Array.from({ length: 40 }, (_, i) => `line ${String(i)}`);
    lines[5] = "error: recipe `lint` failed on line 59 with exit code 1";
    const summary = failureSummary(`${lines.join("\r\n")}\n`).split("\n");
    expect(summary.slice(0, 30)).toEqual(lines.slice(10));
    expect(summary.slice(30)).toEqual(["", "error: recipe `lint` failed on line 59 with exit code 1"]);
  });
});

describe("failureLogPath", () => {
  it("reads the full log path from a summarized child recipe", () => {
    const output = [
      "Result: failed | Recipe: check | Time: 3.2s | Exit: 1",
      "Log: /repo/.temp/scratchpad/check-abc123/output.log",
      "Failed gate: dupes",
    ].join("\r\n");
    expect(failureLogPath(output)).toBe("/repo/.temp/scratchpad/check-abc123/output.log");
  });

  it("returns undefined when the child wrote output directly", () => {
    expect(failureLogPath("Diff in crates/core/src/lib.rs:1:\n")).toBeUndefined();
  });
});

describe("unmergedReason", () => {
  const merged: Pr = { number: 750, state: "MERGED", headRefName: "738-x", headRefOid: "abcdef0123" };
  const never = () => {
    throw new Error("asked git");
  };

  it("counts a branch its merged PR ends at, without asking git", () => {
    expect(unmergedReason("738-x", "abcdef0123", merged, never)).toBeUndefined();
  });

  it("counts a branch whose last commit the PR's holds", () => {
    const asked: string[][] = [];
    const isAncestor = (commit: string, of: string) => {
      asked.push([commit, of]);
      return true;
    };
    expect(unmergedReason("738-x", "1234567890", merged, isAncestor)).toBeUndefined();
    expect(asked).toEqual([["1234567890", "abcdef0123"]]);
  });

  it("refuses another branch's PR", () => {
    expect(unmergedReason("738-x", "abcdef0123", { ...merged, headRefName: "other" }, never)).toBe(
      "gh found #750, whose branch is other.",
    );
  });

  it("refuses a PR that hasn't merged", () => {
    expect(unmergedReason("738-x", "abcdef0123", { ...merged, state: "OPEN" }, never)).toBe(
      "#750 is open, not merged.",
    );
  });

  it("refuses a commit the PR never got", () => {
    expect(unmergedReason("738-x", "1234567890", merged, () => false)).toBe(
      "738-x is at 1234567, which #750 doesn't hold.",
    );
  });
});
