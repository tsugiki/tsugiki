// `just prose-check` lists lines to reread against /stop-slop: the comments, docstrings and Markdown this
// branch adds compared with its base — its milestone branch when it has one, else main. On `main` or a
// milestone branch it diffs from `main`, whose checkpoint PR is the heavy run. `just prose-check draft.md`
// reads the whole of a file, such as a PR body you drafted. It always exits 0, because a match is a
// reason to look, and a diff it can't make reads as nothing added.
import { existsSync, readFileSync } from "node:fs";

import { isDocFile } from "./doc-lines.ts";
import { addedLines, findings, RULES } from "./prose.ts";
import {
  baseConfigKey,
  branchBase,
  isMilestoneBranch,
  milestoneBranchExists,
  openMilestones,
} from "./releasing.ts";
import { attempt, git, tryRun, untracked } from "./run.ts";

/**
 * The branch this branch diffs from: the one recorded on it when `just worktree` made it — so a `--main`
 * hotfix branch diffs from `main` — else the milestone branch when it exists, else `main`. On `main`
 * itself and on a milestone branch it is `main`, whose checkpoint PR is the heavy run.
 */
function base(): string {
  try {
    const branch = git("branch", "--show-current");
    if (branch === "" || branch === "main" || isMilestoneBranch(branch)) {
      return "main";
    }
    const recorded = attempt("git", "config", "--get", baseConfigKey(branch));
    return branchBase(recorded, openMilestones, milestoneBranchExists, branch, false);
  } catch {
    return "main";
  }
}

/**
 * The lines this branch adds against `base`, or nothing when git can't diff against it — a milestone
 * branch this clone never fetched. Falling back to `main` there would report the whole milestone's prose
 * as this branch's, so the run reads as nothing added instead, as it always exits 0.
 */
function addedAgainst(base: string): string {
  return tryRun("git", "diff", "--merge-base", `origin/${base}`, "--unified=0", "--no-color") ?? "";
}

/** The lines to read in each file. `undefined` means all of them. */
function targets(named: string[]): Map<string, Set<number> | undefined> {
  if (named.length > 0) {
    return new Map(named.map((path) => [path, undefined]));
  }
  const added = addedLines(addedAgainst(base()));
  const lines = new Map<string, Set<number> | undefined>([...added].filter(([path]) => isDocFile(path)));
  const newFiles = untracked().filter(isDocFile);
  return new Map([...lines, ...newFiles.map((path): [string, undefined] => [path, undefined])]);
}

const seen = new Set<string>();
for (const [path, only] of targets(process.argv.slice(2))) {
  if (existsSync(path)) {
    for (const { at, rule, text } of findings(path, readFileSync(path, "utf8"), only)) {
      console.log(`${path}:${at} [${rule}] ${text}`);
      seen.add(rule);
    }
  }
}
for (const rule of RULES.filter(({ name }) => seen.has(name))) {
  console.log(`${rule.name}: ${rule.reason}`);
}
console.log(seen.size === 0 ? "Nothing to reread." : "Reread these against /stop-slop.");
