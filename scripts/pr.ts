// The decisions behind `just ship` and whether a branch's PR merged, kept apart from the git and GitHub calls
// in ship.ts, merged.ts and worktree.ts so that tests can reach them.

import { isMilestoneBranch, isReleaseBranch } from "./releasing.ts";

/**
 * The recipe `just ship` runs before it pushes: `quick` takes seconds, and `check`, which holds its gates,
 * runs every gate CI runs.
 */
export type ShipGates = "quick" | "check";

/** The options `just ship` was given. */
export interface ShipArgs {
  gates: ShipGates;
  release: boolean;
  main: boolean;
  bodyFile: string | undefined;
}

/**
 * `just ship [--check] [--release] [--main] [body.md]`, or `undefined` for anything else, such as a mistyped
 * flag. `--release` and `--main` never go together: a release branch always targets `main`.
 */
export function shipArgs(args: string[]): ShipArgs | undefined {
  const [bodyFile, ...extra] = args.filter(
    (arg) => arg !== "--check" && arg !== "--release" && arg !== "--main",
  );
  if (bodyFile?.startsWith("-") || extra.length > 0) {
    return undefined;
  }
  const release = args.includes("--release");
  const main = args.includes("--main");
  if (release && main) {
    return undefined;
  }
  return {
    gates: args.includes("--check") ? "check" : "quick",
    release,
    main,
    bodyFile,
  };
}

/** The base `just ship` opens the PR against, and which gates it runs first, for the branch it runs on. */
export interface ShipTarget {
  base: string;
  gates: ShipGates;
}

/**
 * The inputs `shipTarget` decides from: the branch, its base, whether it's a release, and whether `--check`
 * was given.
 */
export interface ShipInput {
  branch: string;
  base: string;
  release: boolean;
  check?: boolean;
}

/**
 * Which gates run before the push from `input.branch`: the heavy gates on a milestone branch, whose PR to
 * `main` is a checkpoint, or when `--check` named them; `quick` otherwise. Where the PR goes is its base,
 * which `milestoneBaseFor` decides — this function reads only the gates.
 */
export function shipTarget(input: ShipInput): ShipTarget {
  return {
    base: input.base,
    gates: input.check === true || isMilestoneBranch(input.branch) ? "check" : "quick",
  };
}

/** The reason `just ship` won't push from `branch`, or `undefined` when it may. */
export function branchRefusal(branch: string, release: boolean): string | undefined {
  if (branch === "" || branch === "main") {
    return "Ship from the PR's branch, not main.";
  }
  const isRelease = isReleaseBranch(branch);
  if (isRelease && !release) {
    return (
      "A push to a release/ branch rehearses the release on CI, smoke test included: ask the user, then " +
      "run `just ship --release`."
    );
  }
  if (!isRelease && release) {
    return `\`--release\` ships only a release/ branch, and this is ${branch}.`;
  }
  return undefined;
}

/** A branch's PR, as `gh pr view --json` gives it with `PR_FIELDS`. */
export interface Pr {
  number: number;
  state: string;
  headRefName: string;
  headRefOid: string;
}

/** Each field of `Pr`: TypeScript fails on one missing here, or one `Pr` lacks. */
const PR_FIELD_SET: Record<keyof Pr, true> = {
  number: true,
  state: true,
  headRefName: true,
  headRefOid: true,
};

/** The fields `gh pr view --json` takes to give a `Pr`. */
export const PR_FIELDS = Object.keys(PR_FIELD_SET).join(",");

/**
 * What a branch's open-PR lookup found: its base, that it has no open PR, or that the lookup failed.
 * A failed lookup is not a missing PR: `just ship --main` must not proceed as if there were none
 * when it couldn't read the branch's PR (#1414).
 */
export type OpenPrLookup =
  | { found: true; base: string; url: string; lookupFailed: false }
  | { found: false; lookupFailed: false }
  | { found: false; lookupFailed: true };

/**
 * The fields `just ship`'s lookup asks `gh pr list` for — state, baseRefName, headRefName,
 * isCrossRepository and url. The selection in `openPrFromList` reads every field listed, so the args
 * and the parse stay in this file and one test pins them together (#1414).
 */
export const OPEN_PR_FIELDS = "state,baseRefName,headRefName,isCrossRepository,url";

/**
 * The `gh pr list` args that list `branch`'s open PR candidates; `just ship` runs them with `attempt`.
 * `--limit 1000` lifts gh's default of 30, so a cap can't hide this branch's own PR behind same-named
 * fork branches (#1414).
 */
export function openPrListArgs(branch: string): string[] {
  return ["pr", "list", "--head", branch, "--state", "open", "--limit", "1000", "--json", OPEN_PR_FIELDS];
}

/**
 * The open PR `branch`'s lookup found, from the full JSON list `gh pr list` prints for
 * `openPrListArgs(branch)`. `undefined` is that lookup failing — no credentials or no network.
 * Anything else that isn't a well-formed list of this branch's own open PRs is a failed lookup too:
 * gh answering garbage on stdout must not read as "no open PR" (#1414). Every entry is validated
 * first — an object with a string `state`, `headRefName` and `url` and a boolean
 * `isCrossRepository` — so a malformed entry anywhere fails the lookup rather than being skipped as
 * another branch's PR. A same-head PR from a fork (`isCrossRepository`) is not this branch's PR, so it
 * never counts. When this branch has open PRs to more than one base, the earliest-listed own PR's base
 * wins — gh lists newest first, so the newest PR's base — the same PR a push updates.
 */
export function openPrFromList(output: string | undefined, branch: string): OpenPrLookup {
  if (output === undefined) {
    return { found: false, lookupFailed: true };
  }
  let listed: unknown;
  try {
    listed = JSON.parse(output);
  } catch {
    return { found: false, lookupFailed: true };
  }
  if (!Array.isArray(listed)) {
    return { found: false, lookupFailed: true };
  }
  const wellFormed = listed.every(
    (entry) =>
      entry !== null &&
      typeof entry === "object" &&
      typeof (entry as { state?: unknown }).state === "string" &&
      typeof (entry as { headRefName?: unknown }).headRefName === "string" &&
      typeof (entry as { isCrossRepository?: unknown }).isCrossRepository === "boolean" &&
      typeof (entry as { url?: unknown }).url === "string",
  );
  if (!wellFormed) {
    return { found: false, lookupFailed: true };
  }
  const own = listed.find(
    (entry) =>
      (entry as { state?: unknown }).state === "OPEN" &&
      (entry as { headRefName?: unknown }).headRefName === branch &&
      (entry as { isCrossRepository?: unknown }).isCrossRepository === false,
  );
  if (own === undefined) {
    return { found: false, lookupFailed: false };
  }
  const base = (own as { baseRefName?: unknown }).baseRefName;
  const url = (own as { url?: unknown }).url;
  return typeof base === "string" && base !== "" && typeof url === "string" && url !== ""
    ? { found: true, base, url, lookupFailed: false }
    : { found: false, lookupFailed: true };
}

/** What `just ship` does after its push, from the open-PR lookup it ran after pushing. */
export type AfterPush =
  { action: "updated"; url: string } | { action: "create" } | { action: "stop"; refusal: string };

/**
 * What `just ship` does once its push landed, from the open-PR lookup (`openPr`) made then: report the
 * open PR the push updated, create one when the branch genuinely has none, or stop with the unreadable
 * PR and the landed push named when gh couldn't tell (#1427). A failed lookup must never read as "no
 * open PR", which would report a failed create after the push already updated one.
 */
export function afterPush(openPr: OpenPrLookup, branch: string): AfterPush {
  if (openPr.lookupFailed) {
    return {
      action: "stop",
      refusal:
        `The push landed, but gh couldn't read whether ${branch} has an open PR: ` +
        "stop here and retry once gh works again.",
    };
  }
  if (openPr.found) {
    return { action: "updated", url: openPr.url };
  }
  return { action: "create" };
}

/**
 * Why `branch`, whose last commit is `tip`, doesn't count as merged by `pr`, or `undefined` when it does:
 * when the PR is that branch's, has merged, and holds `tip`. PRs merge by squashing, so git alone can't tell.
 * `isAncestor(commit, of)` asks git whether `of` holds `commit`, and runs only when the rest holds.
 */
export function unmergedReason(
  branch: string,
  tip: string,
  pr: Pr,
  isAncestor: (commit: string, of: string) => boolean,
): string | undefined {
  if (pr.headRefName !== branch) return `gh found #${String(pr.number)}, whose branch is ${pr.headRefName}.`;
  if (pr.state !== "MERGED") return `#${String(pr.number)} is ${pr.state.toLowerCase()}, not merged.`;
  if (tip !== pr.headRefOid && !isAncestor(tip, pr.headRefOid)) {
    return `${branch} is at ${tip.slice(0, 7)}, which #${String(pr.number)} doesn't hold.`;
  }
  return undefined;
}

/** The lines of a failed `just check`'s log worth printing: its last 30, then the recipes that failed. */
export function failureSummary(log: string): string {
  const lines = log.trimEnd().split(/\r?\n/);
  const failed = lines.filter((line) => /recipe `[\w-]+` failed/.test(line));
  return [...lines.slice(-30), "", ...failed].join("\n");
}

/** The full log path a summarized child recipe printed, or `undefined` when it wrote to stdout itself. */
export function failureLogPath(log: string): string | undefined {
  return /^Log: (.+)$/m.exec(log)?.[1]?.trim();
}
