// The decisions behind `just prepare-release` and `just release`, kept apart from the git, cargo and GitHub
// calls in prepare-release.ts and tag-release.ts so that tests can reach them. docs/releasing.md says when
// to run each.

import {
  notesFor,
  versionHeading,
  versionHeadingStart,
  WIP,
  workspaceVersion,
  workspaceVersionLine,
} from "./release-notes.ts";
import { previewLine } from "./log-preview.ts";
import type { OpenPrLookup } from "./pr.ts";
import { attempt, ghGraphqlPages, git, messageOf } from "./run.ts";

/** The clone's branch, whether it has changes, and the commits of HEAD and `origin/main`. */
export interface Tree {
  branch: string;
  dirty: boolean;
  head: string;
  originMain: string;
}

/** Whether a tag exists in this clone, and on GitHub. */
export interface Existing {
  here: boolean;
  onGitHub: boolean;
}

/** Where CI's run on main's commit stands: a release PR that only sets the version runs no tests itself. */
export type MainCi = "passed" | "running" | "failed" | "missing";

/**
 * Reads what `gh run list --json status,conclusion` printed for CI's runs on main's commit, newest first.
 * Anything it can't read counts as `missing`, which stops the tag.
 */
export function mainCi(listed: string): MainCi {
  let runs: unknown;
  try {
    runs = JSON.parse(listed);
  } catch {
    return "missing";
  }
  const [run] = Array.isArray(runs) ? (runs as { status?: unknown; conclusion?: unknown }[]) : [];
  if (run === undefined) {
    return "missing";
  }
  if (run.status !== "completed") {
    return "running";
  }
  return run.conclusion === "success" ? "passed" : "failed";
}

/** `arg` when it's a version such as `0.2.4`, or `undefined` for anything else, such as `v0.2.4`. */
export function releaseVersion(arg: string | undefined): string | undefined {
  return arg !== undefined && /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/.test(arg) ? arg : undefined;
}

/** A version or milestone title as numbers, padded to three parts. Other titles sort last. */
function versionParts(title: string): number[] {
  const parts = title.split(".").map(Number);
  return parts.every(Number.isInteger) ? [...parts, 0, 0].slice(0, 3) : [Infinity, Infinity, Infinity];
}

/** Sorts versions or milestone titles, earliest first, for `Array.prototype.sort`. */
export function byVersion(a: string, b: string): number {
  const [x, y] = [versionParts(a), versionParts(b)];
  const at = x.findIndex((part, i) => part !== y[i]);
  return at === -1 ? 0 : Number(x[at]) - Number(y[at]);
}

/** The prefix of a release branch, the one kind the Release workflow rehearses (ADR 0012). */
const RELEASE_BRANCHES = "release/";

/** The branch of the PR that releases `version`. */
export function releaseBranch(version: string): string {
  return `${RELEASE_BRANCHES}${version}`;
}

/** Whether `branch` is a release branch, whatever version it names. */
export function isReleaseBranch(branch: string): boolean {
  return branch.startsWith(RELEASE_BRANCHES);
}

/** The prefix of a milestone branch, the integration branch a milestone's tickets merge into (#1339). */
const MILESTONE_BRANCHES = "milestone/";

/** The branch a milestone's tickets integrate on, for `version`. */
export function milestoneBranch(version: string): string {
  return `${MILESTONE_BRANCHES}${version}`;
}

/** Whether `branch` is a milestone branch, whatever version it names. */
export function isMilestoneBranch(branch: string): boolean {
  return branch.startsWith(MILESTONE_BRANCHES);
}

/**
 * A milestone as the callers that pick the current one read it: its title, and whether it has open tickets.
 */
export interface MilestoneSummary {
  title: string;
  open: boolean;
  openIssues: number;
}

/**
 * The earliest open milestone with open tickets, as `just next` picks it, or `undefined` when none has
 * any. Callers pass what GitHub answered, so no caller asks GitHub twice.
 */
export function currentMilestone<T extends MilestoneSummary>(milestones: readonly T[]): T | undefined {
  const [earliest] = [...milestones]
    .filter((milestone) => milestone.open && milestone.openIssues > 0)
    .sort((a, b) => byVersion(a.title, b.title));
  return earliest;
}

/**
 * The milestone `arg` names, by title or by number, or `undefined`. A title wins over a number, so a
 * milestone titled `2` is found before the milestone numbered 2.
 */
export function findMilestone<T extends { number: number; title: string }>(
  milestones: readonly T[],
  arg: string,
): T | undefined {
  return (
    milestones.find((milestone) => milestone.title === arg) ??
    milestones.find((milestone) => String(milestone.number) === arg)
  );
}

/**
 * The version of the release being built: `currentMilestone`'s title, or `undefined` when none has open
 * tickets, or the earliest title isn't a version.
 */
export function currentMilestoneVersion(milestones: readonly MilestoneSummary[]): string | undefined {
  const earliest = currentMilestone(milestones);
  return earliest !== undefined && releaseVersion(earliest.title) !== undefined ? earliest.title : undefined;
}

/**
 * The branch a ticket starts from and its PR targets: the milestone branch for the release being built when
 * it exists, else `main`, which a hotfix targets. `main` when asked for it, from a release branch, which
 * always targets `main`; `main` from a milestone branch, whose PR is the checkpoint that merges it there.
 */
export function milestoneBase(
  version: string | undefined,
  milestoneExists: boolean,
  main: boolean,
  branch = "",
): string {
  if (isMilestoneBranch(branch) || isReleaseBranch(branch)) {
    return "main";
  }
  if (main || version === undefined || !milestoneExists) {
    return "main";
  }
  return milestoneBranch(version);
}

/**
 * Says on stderr that the milestone lookup failed, with its error, so a fallback built on it is never silent:
 * the caller names the base it fell back to, or that a failed `branchDiffBase` leaves it with none. `#1381`.
 * The error is its first non-empty line, capped by `previewLine` to one readable line, since a `gh` failure
 * can carry the whole query and command behind it; an empty cause reads as `unknown error` rather than empty
 * parentheses. Printing never defeats the fallback: a throw here is swallowed so the caller still returns
 * its base.
 */
function milestoneFallbackNotice(cause: unknown, fallback: string): void {
  try {
    const lines = messageOf(cause)
      .split("\n")
      .map((line) => line.replace(/\r$/, ""));
    const first = lines.find((line) => line.trim() !== "")?.trim() ?? "unknown error";
    console.error(`Couldn't decide the milestone base (${previewLine(first, 160)}), so ${fallback}.`);
  } catch {
    // The notice is best-effort: the fallback it announces matters more than the line itself.
  }
}

/** A base decision: the branch a ticket starts from and ships to, and whether it may be recorded as the
 * branch's permanent base. A lookup that failed falls back to `main` for that run only. Recording that
 * fallback would pin one run's guess on every later run (#1392). */
export interface MilestoneBase {
  base: string;
  record: boolean;
}

/**
 * The branch a ticket branch starts from and ships to, for the branch it runs on: the milestone branch for
 * the release being built when it exists on GitHub, else `main`. From a milestone branch it is `main`, from
 * a release branch `main`, and `--main` asks for `main`; none of those ask GitHub. `fetch` and `exists`
 * ask GitHub and git; tests pass their own. A lookup that fails — no network, no `gh` credentials —
 * targets `main`, as it did before the milestone branch existed, and says so on stderr; that fallback is
 * not recordable, so the next run with working credentials decides again (#1392).
 */
export function milestoneBaseFor(
  fetch: () => readonly MilestoneSummary[],
  exists: (version: string) => boolean,
  branch: string,
  askMain: boolean,
): MilestoneBase {
  if (askMain || isMilestoneBranch(branch) || isReleaseBranch(branch)) {
    return { base: "main", record: true };
  }
  try {
    const version = currentMilestoneVersion(fetch());
    return {
      base: milestoneBase(version, version !== undefined && exists(version), askMain, branch),
      record: true,
    };
  } catch (cause) {
    milestoneFallbackNotice(cause, "this targets main");
    return { base: "main", record: false };
  }
}

/**
 * The git config key a branch's base is recorded under, on the branch itself: `just worktree` writes it
 * when it makes the branch, and `just ship` writes it for a branch made before the record existed. A
 * `--main` hotfix branch would otherwise be rediscovered as milestone-targeting by every later reader —
 * there is no marker distinguishing it from a milestone ticket branch.
 */
export function baseConfigKey(branch: string): string {
  return `branch.${branch}.tsugiki-base`;
}

/**
 * The base a local reader — `just check`'s branch scope and `just prose-check` — diffs `branch` against:
 * `main` on `main`, a milestone branch, a release branch or a detached HEAD; else the base recorded on the
 * branch when `just worktree` made it; else the milestone branch for the release being built when it
 * exists; else `main`. `undefined` when the milestone lookup fails, so the reader doesn't diff against
 * `main` and read the milestone's commits as the branch's own, and says so on stderr. `fetch` and `exists`
 * ask GitHub and git; tests pass their own.
 */
export function branchDiffBase(
  branch: string,
  fetch: () => readonly MilestoneSummary[],
  exists: (version: string) => boolean,
): string | undefined {
  try {
    if (branch === "" || branch === "main" || isMilestoneBranch(branch) || isReleaseBranch(branch)) {
      return "main";
    }
    const recorded = attempt("git", "config", "--get", baseConfigKey(branch));
    if (recorded !== undefined && recorded !== "") {
      return recorded;
    }
    const version = currentMilestoneVersion(fetch());
    return milestoneBase(version, version !== undefined && exists(version), false, branch);
  } catch (cause) {
    milestoneFallbackNotice(cause, "this has no diff base");
    return undefined;
  }
}

/**
 * The base `branch` ships to: the one recorded on it when `just worktree` made it, else
 * `milestoneBaseFor`'s decision. `recorded` reads git config; tests pass their own. `--main` asks for
 * `main` ahead of the record. An explicit ask is recorded as the branch's base, as a recorded base already
 * is; `record: false` marks the failed-lookup fallback, which `just ship` must not write down (#1392).
 */
export function branchBase(
  recorded: string | undefined,
  fetch: () => readonly MilestoneSummary[],
  exists: (version: string) => boolean,
  branch: string,
  askMain: boolean,
): MilestoneBase {
  if (askMain) {
    return { base: "main", record: true };
  }
  if (recorded !== undefined && recorded !== "") {
    return { base: recorded, record: true };
  }
  return milestoneBaseFor(fetch, exists, branch, askMain);
}

/**
 * The base to write under `baseConfigKey(branch)` after a decision, or `undefined` to write nothing. Both
 * recording sites — `just worktree` making the branch and `just ship` settling a branch made before the
 * record existed — ask here, so the failed-lookup fallback stays unrecorded at both (#1392). It is also
 * left off when the branch already holds this base, so `just ship` writes a decision once. An empty
 * `alreadyRecorded` — a config key present but blank — holds no base, as `branchBase` reads it.
 */
export function baseToRecord(
  decision: MilestoneBase,
  alreadyRecorded: string | undefined,
): string | undefined {
  if (!decision.record) {
    return undefined;
  }
  return alreadyRecorded === decision.base ? undefined : decision.base;
}

/**
 * What `just ship` ships to and records, or why it stops. A push can't retarget an open PR, so `--main`
 * and `--release` — `askMain` — can't retarget one either: when the branch already has an open PR whose
 * base isn't `main`, the run stops with that base named rather than silently shipping to it (#1395).
 * `askMain` carries the flag for that arm's message: `--release` has no ship-without-the-flag remedy,
 * so it names retargeting the branch's PR on GitHub as the only way, where `--main` can simply be dropped.
 */
export type ShipBase =
  | {
      base: string;
      toRecord: string | undefined;
      refusal?: undefined;
    }
  | {
      base?: undefined;
      toRecord?: undefined;
      refusal: string;
    };

/**
 * The base `branch` ships to and the base to record on it, or the reason `just ship` stops: an open PR's
 * base when the branch has one, so re-shipping never moves it and nothing is recorded over the base
 * GitHub holds — but a refusal when `--main` or `--release` asked for `main` and that base isn't `main`,
 * since a push can't retarget the PR and the flag must not silently do nothing (#1395); a refusal too
 * when the open-PR lookup failed and the flag asked for `main`, since proceeding as if there were no PR
 * would silently update one the flag can't retarget (#1414). Without the flag both lookups fall through
 * to `branchBase`'s decision as before. `openPr` is that lookup's outcome. `askMain` is the flag
 * `just ship` was given — `--main`, `--release`, or neither — and only the refusal arms read which one
 * it was, for the remedy they name. `recorded` is the base already on the
 * branch, read lazily so the open-PR path never asks GitHub for a decision it discards — on a failed
 * lookup that would print a fallback notice for a base this run never ships to. `just ship` keeps the
 * whole choice here, tested, rather than in its script body.
 */
export function shipBase(
  openPr: OpenPrLookup,
  recorded: () => string | undefined,
  fetch: () => readonly MilestoneSummary[],
  exists: (version: string) => boolean,
  branch: string,
  askMain: "--main" | "--release" | undefined,
): ShipBase {
  if (openPr.lookupFailed && askMain !== undefined) {
    return {
      refusal:
        `${askMain} needs to know whether ${branch} already has an open PR, and gh couldn't read it: ` +
        `stop here and retry once gh works again (#1414).`,
    };
  }
  if (openPr.found) {
    if (askMain !== undefined && openPr.base !== "main") {
      return {
        refusal:
          `${askMain} can't retarget ${branch}'s open PR to main, and a push can't either: ` +
          `the PR still targets ${openPr.base}, so stop here and retarget it on GitHub` +
          (askMain === "--release" ? "." : ", or ship without the flag."),
      };
    }
    return { base: openPr.base, toRecord: undefined };
  }
  const already = recorded();
  const decision = branchBase(already, fetch, exists, branch, askMain !== undefined);
  return { base: decision.base, toRecord: baseToRecord(decision, already) };
}

/** An open milestone with its number, for the calls that name a milestone by number. */
export interface OpenMilestone extends MilestoneSummary {
  number: number;
}

/**
 * The open milestones GitHub answered, as `milestoneBaseFor` reads them. The count is open issues only,
 * as `just next` reads it: GitHub's REST `open_issues` counts open pull requests too, and a milestone
 * holding none but PRs is not the release being built. Every page is read, a page of 100 at a time: a
 * repository with more than 100 open milestones would otherwise hide the earliest one with open tickets
 * past the first page. `gh` fills only a cursor named `$endCursor`, so the connection is paged that way.
 */
export function openMilestones(): OpenMilestone[] {
  const query = `query($owner: String!, $name: String!, $endCursor: String) {
  repository(owner: $owner, name: $name) {
    milestones(first: 100, states: OPEN, after: $endCursor) {
      nodes {
        number
        title
        issues(states: OPEN) { totalCount }
      }
      pageInfo { hasNextPage endCursor }
    }
  }
}`;
  const pages = ghGraphqlPages<{
    data: {
      repository: {
        milestones: { nodes: { number: number; title: string; issues: { totalCount: number } }[] };
      };
    };
  }>(query);
  return pages.flatMap((page) =>
    page.data.repository.milestones.nodes.map((milestone) => ({
      number: milestone.number,
      title: milestone.title,
      open: true,
      openIssues: milestone.issues.totalCount,
    })),
  );
}

/**
 * Whether `version`'s milestone branch is on GitHub. Throws when git can't ask, so a caller doesn't mistake
 * a failed lookup for a missing branch.
 */
export function milestoneBranchExists(version: string): boolean {
  return git("ls-remote", "origin", `refs/heads/milestone/${version}`) !== "";
}

/** `cargoToml` with `version` in `[workspace.package]`, every other line as it was. */
export function withVersion(cargoToml: string, version: string): string {
  const lines = cargoToml.split("\n");
  lines[workspaceVersionLine(lines).at] = `version = "${version}"`;
  return lines.join("\n");
}

/**
 * `changelog` with its `## WIP` heading renamed to `version`'s, released on `date`, under a new empty
 * `## WIP`. The notes stay where they were, still to edit by hand.
 */
export function withReleasedWip(changelog: string, version: string, date: string): string {
  const lines = changelog.split("\n");
  const wip = lines.flatMap((line, at) => (line === WIP ? [at] : []));
  const [at] = wip;
  if (at === undefined) {
    throw new Error(`CHANGELOG.md has no section "${WIP}".`);
  }
  if (wip.length > 1) {
    throw new Error(`CHANGELOG.md has ${String(wip.length)} sections "${WIP}".`);
  }
  // Any heading for the version counts, even one whose date the release check wouldn't read.
  if (lines.some((line) => line.startsWith(versionHeadingStart(version)))) {
    throw new Error(`CHANGELOG.md has a section for ${version} already.`);
  }
  lines.splice(at, 1, WIP, "", versionHeading(version, date));
  return lines.join("\n");
}

/** `date` as `YYYY-MM-DD`, in the local time zone, as the maintainer's calendar shows it. */
export function isoDate(date: Date): string {
  const pad = (part: number): string => String(part).padStart(2, "0");
  return `${String(date.getFullYear())}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

/** The reason `tree` can't start or tag a release, or `undefined` for a clean main that matches GitHub's. */
function treeRefusal(tree: Tree): string | undefined {
  if (tree.branch !== "main") {
    return `Switch to main first; this is ${tree.branch === "" ? "a detached HEAD" : tree.branch}.`;
  }
  if (tree.dirty) {
    return "Commit, delete or ignore every change first.";
  }
  if (tree.head !== tree.originMain) {
    return "main doesn't match origin/main: run `git pull --ff-only`, or push what main has that GitHub lacks.";
  }
  return undefined;
}

/** The reason `just prepare-release` won't start `version`, or `undefined` when it may. */
export function prepareRefusal(tree: Tree, version: string | undefined, current: string): string | undefined {
  if (version === undefined) {
    return "Usage: `just prepare-release X.Y.Z`, such as `just prepare-release 0.2.4`.";
  }
  if (byVersion(version, current) <= 0) {
    return `The version has to be later than ${current}, the one in Cargo.toml.`;
  }
  return treeRefusal(tree);
}

/**
 * The reason `just ship --release` won't push `branch`, or `undefined` when it may: the branch has to name
 * Cargo.toml's version, and CHANGELOG.md has to hold that version's notes.
 */
export function shipRefusal(branch: string, cargoToml: string, changelog: string): string | undefined {
  try {
    const version = workspaceVersion(cargoToml);
    const expected = releaseBranch(version);
    if (branch !== expected) {
      return `Cargo.toml says ${version}, so the branch should be ${expected}, not ${branch}.`;
    }
    notesFor(changelog, version);
  } catch (cause) {
    // Both throw only `Error`s, with a message for the maintainer.
    return `\`just release-check\` fails: ${(cause as Error).message}`;
  }
  return undefined;
}

/** Why `ci` stops a tag, or `undefined` once CI passed on main's commit. */
const CI_REFUSALS: Record<MainCi, string | undefined> = {
  passed: undefined,
  running: "CI is still running on main's commit: tag it once the run passes.",
  failed: "CI failed on main's commit: fix it in a PR, then tag the commit that passes.",
  missing: "CI hasn't run on main's commit yet, or gh can't say: wait for the run to pass, then tag.",
};

/** The reason `just release` won't push `tag`, or `undefined` when it may. */
export function tagRefusal(tree: Tree, tag: string, existing: Existing, ci: MainCi): string | undefined {
  const refusal = treeRefusal(tree);
  if (refusal !== undefined) {
    return refusal;
  }
  if (CI_REFUSALS[ci] !== undefined) {
    return CI_REFUSALS[ci];
  }
  if (existing.here) {
    return (
      `${tag} exists in this clone already. If its push failed, \`git push origin ${tag}\` sends it, ` +
      `and \`git tag -d ${tag}\` drops it.`
    );
  }
  if (existing.onGitHub) {
    return `${tag} exists on GitHub already: bump the version, or see docs/releasing.md to delete it.`;
  }
  return undefined;
}
