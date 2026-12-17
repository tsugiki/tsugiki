import { expect, it } from "vitest";
import type { Check, PrChecks } from "$lib/state/pr-view.svelte";
import { checkGroups, checksSummary, checkWords } from "./pr-checks";

const check = (name: string, outcome: Check["outcome"]): Check => ({
  name,
  outcome,
  details_url: null,
  started_at: null,
  completed_at: null,
});

const prChecks = (checks: Check[], state: PrChecks["state"] = "PENDING"): PrChecks => ({
  head: "0123abcdef0123abcdef0123abcdef0123abcdef",
  headline: "Fix the crash",
  parents: 1,
  state,
  checks,
});

it("groups checks under Failed, In progress and Finished, leaving out empty groups", () => {
  const groups = checkGroups([
    check("Tests / Docs", "passed"),
    check("Tests / Ubuntu", "running"),
    check("netlify", "failed"),
    check("Tests / Windows", "queued"),
    check("Tests / macOS", "skipped"),
    check("CodeQL", "timed_out"),
  ]);

  expect(groups.map((group) => [group.name, group.checks.map((one) => one.name)])).toEqual([
    ["Failed", ["netlify", "CodeQL"]],
    ["In progress", ["Tests / Ubuntu", "Tests / Windows"]],
    ["Finished", ["Tests / Docs", "Tests / macOS"]],
  ]);
  expect(checkGroups([check("Tests / Docs", "passed")]).map((group) => group.name)).toEqual(["Finished"]);
});

it("says what happened to each check in distinct words", () => {
  expect(
    (["queued", "running", "passed", "skipped", "failed", "timed_out", "cancelled"] as const).map(checkWords),
  ).toEqual(["Queued", "Running", "Passed", "Skipped", "Failed", "Timed out", "Cancelled"]);
});

it("says how many checks finished while some are pending", () => {
  const summary = checksSummary(
    prChecks([
      check("Tests / Docs", "passed"),
      check("Tests / Ubuntu", "running"),
      check("Tests / Windows", "queued"),
      check("netlify", "failed"),
    ]),
    "PENDING",
    false,
  );

  expect(summary).toEqual({
    words: "CI · 2 of 4 checks finished",
    tone: "plain",
  });
});

it("shows a failure as soon as GitHub's overall state says so, even while checks run", () => {
  const summary = checksSummary(
    prChecks(
      [check("Tests / Docs", "passed"), check("Tests / Ubuntu", "running"), check("netlify", "failed")],
      "FAILURE",
    ),
    "PENDING",
    false,
  );

  expect(summary).toEqual({ words: "CI failed · 2 of 3 checks finished", tone: "bad" });
});

it("says the count once every check finished, with GitHub's verdict", () => {
  expect(
    checksSummary(
      prChecks([check("Tests / Docs", "passed"), check("Tests / macOS", "skipped")], "SUCCESS"),
      "PENDING",
      false,
    ),
  ).toEqual({ words: "CI passed · 2 checks", tone: "good" });
  expect(
    checksSummary(
      prChecks([check("Tests / Docs", "failed"), check("Tests / macOS", "passed")], "FAILURE"),
      "PENDING",
      false,
    ),
  ).toEqual({ words: "CI failed · 2 checks", tone: "bad" });
});

it("marks cached details as last known while offline", () => {
  expect(checksSummary(prChecks([check("Tests / Docs", "passed")], "SUCCESS"), "SUCCESS", true)).toEqual({
    words: "CI passed · 1 check · last known",
    tone: "good",
  });
});

it("leaves the overall state word when no detailed checks are known", () => {
  expect(checksSummary(null, "PENDING", false)).toBeNull();
  expect(checksSummary(prChecks([]), "PENDING", false)).toBeNull();
});

it("falls back to the row's CI state and then to plain CI when the checks carry no verdict", () => {
  expect(checksSummary(prChecks([check("Tests / Ubuntu", "running")], null), "PENDING", false)).toEqual({
    words: "CI · 0 of 1 checks finished",
    tone: "plain",
  });
  expect(checksSummary(prChecks([check("Tests / Ubuntu", "running")], null), null, false)).toEqual({
    words: "CI · 0 of 1 checks finished",
    tone: "plain",
  });
  expect(checksSummary(prChecks([check("Tests / Docs", "passed")], null), null, false)).toEqual({
    words: "CI · 1 check",
    tone: "plain",
  });
  expect(checksSummary(prChecks([check("Tests / Ubuntu", "running")], "ERROR"), "PENDING", false)).toEqual({
    words: "CI error · 0 of 1 checks finished",
    tone: "bad",
  });
});
