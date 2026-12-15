import { expect, it } from "vitest";
import type {
  CantCheck,
  IssueItem,
  TreeEntry,
  WorkbenchRow,
  Why,
  YourReview,
} from "$lib/state/workbench.svelte";
import { placeholderItem, workbenchRow } from "$lib/testing/fixtures";
import { stampOf } from "./time";
import {
  MERGE_CONFLICTS,
  actionTimeTip,
  actionWords,
  ago,
  ageTip,
  backportWords,
  details,
  detailWords,
  foldedTip,
  hasMergeConflicts,
  headline,
  preview,
  prStateWords,
  staleReviewLine,
  summary,
  treeCount,
  updatedTip,
} from "./workbench-row";

/** The commit the user's Review covered. */
/** What the list says of an item beside its facts: nothing Needs attention, and it isn't hidden. The key
 * plays no part here. */
const unmarked = {
  attention: null,
  key: { kind: "issue", number: 1 } as const,
  hidden: null,
  unpin: "stays" as const,
};

const REVIEWED = "1".repeat(40);
/** The head the check compared it with. */
const HEAD = "2".repeat(40);

const row: WorkbenchRow = workbenchRow(160662, {
  title: "gh-112564: Fix UAF for gc debug print",
  author: "some-author",
  reasons: ["review_request"],
});

const issue: IssueItem = {
  number: 112564,
  title: "GIL drop during collection",
  state: "OPEN",
  people: ["issue-author", "some-author"],
  mute_author: { kind: "mute", login: "issue-author" },
  pinned: false,
  updated_at: "2026-11-04T10:00:00Z",
  issue_updated_at: "2026-11-04T10:00:00Z",
  pull_requests: [
    { kind: "pr", ...row, backports: [] },
    { kind: "pr", ...row, number: 160663, backports: [] },
  ],
  seen: {
    mark: { numbers: [112564, 160662, 160663], up_to: null, findings: [] },
    state: "seen",
  },
};

it("starts with the PR's number and title", () => {
  expect(headline(row)).toBe("#160662 gh-112564: Fix UAF for gc debug print");
});

it("says why the PR is here, who wrote it, where it goes and how CI went", () => {
  expect(details(row)).toBe("Review request · some-author · into main · Open · CI passed");
});

it("lists every reason", () => {
  expect(details({ ...row, reasons: ["review_request", "own_pr", "reviewed"] })).toBe(
    "Review request · Own PR · Reviewed · some-author · into main · Open · CI passed",
  );
});

it("says a PR is a draft only while it is open", () => {
  expect(details({ ...row, is_draft: true })).toBe(
    "Review request · some-author · into main · Open · Draft · CI passed",
  );
  expect(details({ ...row, is_draft: true, state: "CLOSED" })).toBe(
    "Review request · some-author · into main · Closed · CI passed",
  );
  expect(details({ ...row, is_draft: true, state: "MERGED" })).toBe(
    "Review request · some-author · into main · Merged · CI passed",
  );
});

it("leaves CI out of a PR that has none", () => {
  expect(details({ ...row, ci: null })).toBe("Review request · some-author · into main · Open");
});

it("names a PR whose author's account has gone", () => {
  expect(details({ ...row, author: null })).toBe(
    "Review request · deleted user · into main · Open · CI passed",
  );
});

it.each([
  ["EXPECTED", "CI expected"],
  ["ERROR", "CI error"],
  ["FAILURE", "CI failed"],
  ["PENDING", "CI running"],
] as const)("says what %s means", (ci, words) => {
  expect(details({ ...row, ci })).toBe(`Review request · some-author · into main · Open · ${words}`);
});

it("sends each PR into its own branch", () => {
  expect(details({ ...row, target_branch: "3.14" })).toBe(
    "Review request · some-author · into 3.14 · Open · CI passed",
  );
});

it.each([
  ["2026-11-04T10:00:30Z", "just now"],
  ["2026-11-04T10:01:00Z", "1m ago"],
  ["2026-11-04T10:59:59Z", "59m ago"],
  ["2026-11-04T11:00:00Z", "1h ago"],
  ["2026-11-05T09:59:59Z", "23h ago"],
  ["2026-11-05T10:00:00Z", "1d ago"],
  ["2026-11-14T10:00:00Z", "10d ago"],
])("at %s says %s", (now, words) => {
  expect(ago("2026-11-04T10:00:00Z", new Date(now))).toBe(words);
});

it("gives a PR's own update in the tooltip beside its time", () => {
  expect(updatedTip(row)).toBe(`Updated ${stampOf("2026-11-04T10:00:00Z")}`);
});

it("lists in an Issue's tooltip its own update and each PR's", () => {
  const timed: IssueItem = {
    ...issue,
    updated_at: "2026-11-04T12:00:00Z",
    issue_updated_at: "2026-11-04T10:00:00Z",
    pull_requests: [
      { kind: "pr", ...row, updated_at: "2026-11-04T12:00:00Z", backports: [] },
      { kind: "pr", ...row, number: 160663, updated_at: "2026-11-04T09:00:00Z", backports: [] },
    ],
  };
  expect(ageTip({ kind: "issue", ...timed, ...unmarked })).toBe(
    [
      `Issue updated ${stampOf("2026-11-04T10:00:00Z")}`,
      `#160662 updated ${stampOf("2026-11-04T12:00:00Z")}`,
      `#160663 updated ${stampOf("2026-11-04T09:00:00Z")}`,
    ].join("\n"),
  );
});

it("names a Standalone PR or a Backport in its row's tooltip", () => {
  expect(ageTip({ kind: "standalone_pr", ...row, backports: [], ...unmarked })).toBe(
    `PR updated ${stampOf(row.updated_at)}`,
  );
  expect(ageTip({ kind: "standalone_backport", ...row, backport: "bot", ...unmarked })).toBe(
    `Backport updated ${stampOf(row.updated_at)}`,
  );
});

it("says in the line of merged PRs the latest of their updates", () => {
  const merged: TreeEntry[] = [
    { kind: "pr", ...row, updated_at: "2026-11-04T12:00:00Z", backports: [] },
    { kind: "pr", ...row, number: 160663, updated_at: "2026-11-04T09:00:00Z", backports: [] },
  ];
  expect(foldedTip(merged)).toBe(`Latest update of these PRs: ${stampOf("2026-11-04T12:00:00Z")}`);
  expect(foldedTip(merged.reverse())).toBe(`Latest update of these PRs: ${stampOf("2026-11-04T12:00:00Z")}`);
});

it("reads a time ahead of this computer's clock as now", () => {
  expect(ago("2026-11-04T10:00:00Z", new Date("2026-11-04T09:00:00Z"))).toBe("just now");
});

it("says what state a PR is in", () => {
  expect(details({ ...row, state: "MERGED" })).toContain("· Merged ·");
  expect(details({ ...row, state: "CLOSED" })).toContain("· Closed ·");
});

it("names a Backport's kind", () => {
  expect(details({ ...row, reasons: [], backport: "bot" })).toBe(
    "Bot backport · some-author · into main · Open · CI passed",
  );
  expect(details({ ...row, reasons: [], backport: "manual" })).toBe(
    "Manual backport · some-author · into main · Open · CI passed",
  );
});

it("shows the review state a Bot backport shares with its Origin PR, Reviewed too", () => {
  const bot = { ...row, reasons: [], backport: "bot" as const };
  expect(details({ ...bot, your_review: { kind: "reviewed" } })).toBe(
    "Reviewed · Bot backport · some-author · into main · Open · CI passed",
  );
  const stale = detailWords({
    ...bot,
    your_review: {
      kind: "stale_review",
      reviewed: REVIEWED,
      head: HEAD,
      files: [{ path: "Lib/ast.py", whitespace_only: false }],
    },
  });
  expect(stale[0]).toEqual({
    words: "Stale review",
    tone: "bad",
    hover: "Changed since your Review: 1 file\nLib/ast.py",
  });
  expect(details({ ...bot, reasons: ["reviewed"], your_review: { kind: "reviewed" } })).toBe(
    "Reviewed · Bot backport · some-author · into main · Open · CI passed",
  );
  // The user's Review of the Backport itself doesn't make its row say Reviewed while the Origin PR is
  // Unreviewed.
  expect(details({ ...bot, reasons: ["reviewed"], your_review: { kind: "unreviewed" } })).toBe(
    "Bot backport · some-author · into main · Open · CI passed",
  );
  // Once someone else pushes to it, it is a Manual backport with a review state of its own.
  expect(details({ ...bot, backport: "manual", your_review: { kind: "unreviewed" } })).toBe(
    "Manual backport · some-author · into main · Open · CI passed",
  );
});

it("counts each Backport and each PR in an Issue's tree", () => {
  const tree: IssueItem = {
    ...issue,
    pull_requests: [
      { kind: "pr", ...row, backports: [{ ...row, number: 2, backport: "bot", state: "MERGED" }] },
      { kind: "backport", ...row, number: 3, backport: "manual" },
    ],
  };
  expect(treeCount(tree)).toBe("3 PRs");
  expect(summary({ kind: "issue", ...tree, ...unmarked })).toBe("2 open of 3 PRs");
});

it("counts one PR in the singular", () => {
  expect(treeCount({ ...issue, pull_requests: [{ kind: "pr", ...row, backports: [] }] })).toBe("1 PR");
});

it("starts an Issue with its number and title", () => {
  expect(headline(issue)).toBe("#112564 GIL drop during collection");
});

it("says an Issue has no PR yet, and gives a PR's facts", () => {
  expect(summary({ kind: "issue", ...issue, pull_requests: [], ...unmarked })).toBe("No PR yet");
  expect(summary({ kind: "standalone_pr", ...row, backports: [], ...unmarked })).toBe(details(row));
});

it("says nothing of a placeholder, as the cache holds nothing of it", () => {
  const placeholder = placeholderItem(4242, "pull_request");
  expect(ageTip(placeholder)).toBe("");
  expect(summary(placeholder)).toBe("");
});

it.each<[Why, string]>([
  [{ kind: "review_requested" }, "Review requested from you"],
  [{ kind: "assigned" }, "Assigned to you"],
  [{ kind: "stale_review" }, "Changed since your Review"],
  [{ kind: "ci_failed", checks: [] }, "CI failed"],
  [{ kind: "ci_failed", checks: ["Tests / Ubuntu", "Docs"] }, "CI failed: Tests / Ubuntu, Docs"],
  [{ kind: "ci_passed" }, "CI passed"],
  [{ kind: "changes_requested", by: "some-reviewer" }, "Changes requested by some-reviewer"],
  [{ kind: "approved", by: "some-reviewer" }, "Approved by some-reviewer"],
  [{ kind: "reviewed", by: "some-reviewer" }, "Reviewed by some-reviewer"],
  [{ kind: "comment", by: "some-author" }, "New comment from some-author"],
  [{ kind: "commits", by: "some-author" }, "New commits from some-author"],
  [{ kind: "ready_for_review", by: "some-author" }, "Ready for review, from some-author"],
  [{ kind: "mentioned" }, "You were mentioned"],
  [{ kind: "backport_failed", target: "3.13" }, "Bot backport to 3.13 failed"],
  [{ kind: "new_issue" }, "New Issue"],
  [{ kind: "marked_unseen" }, "Marked unseen"],
])("a preview says %j as %s", (why, words) => {
  expect(preview({ since: "2026-11-04T10:00:00Z", why: [why] })).toBe(words);
});

it("a preview lists every reason in the order it came", () => {
  const why: Why[] = [{ kind: "ci_passed" }, { kind: "mentioned" }];
  expect(preview({ since: "2026-11-04T10:00:00Z", why })).toBe("CI passed · You were mentioned");
});

it("says a PR's state, CI and where the user stands in the Issue view, each with its tone", () => {
  expect(prStateWords(row)).toEqual([
    { words: "Open", tone: "plain" },
    { words: "CI passed", tone: "good" },
    { words: "Review request", tone: "request" },
  ]);
  const words = (changes: Partial<WorkbenchRow>) => prStateWords({ ...row, ...changes }).map((w) => w.words);
  expect(words({ reasons: [], your_review: { kind: "reviewed" } })).toEqual([
    "Open",
    "CI passed",
    "Reviewed",
  ]);
  expect(words({ reasons: [], is_draft: true, ci: null })).toEqual(["Open", "Draft"]);
  expect(words({ reasons: [], is_draft: true, ci: null, state: "CLOSED" })).toEqual(["Closed"]);
  expect(words({ reasons: [], is_draft: true, ci: null, state: "MERGED" })).toEqual(["Merged"]);
});

const stale: WorkbenchRow = {
  ...row,
  reasons: ["reviewed"],
  your_review: {
    kind: "stale_review",
    reviewed: REVIEWED,
    head: HEAD,
    files: [
      { path: "Lib/ast.py", whitespace_only: false },
      { path: "Python/ast.c", whitespace_only: true },
    ],
  },
};

it("says a Stale review in the danger tone, and its hover lists the files changed since the Review", () => {
  expect(prStateWords(stale).at(-1)).toEqual({
    words: "Stale review",
    tone: "bad",
    hover: "Changed since your Review: 2 files\nLib/ast.py\nPython/ast.c (whitespace only)",
  });
});

it("counts one file changed since the Review as one", () => {
  const one: WorkbenchRow = {
    ...stale,
    your_review: {
      kind: "stale_review",
      reviewed: REVIEWED,
      head: HEAD,
      files: [{ path: "Lib/ast.py", whitespace_only: false }],
    },
  };
  expect(prStateWords(one).at(-1)?.hover).toBe("Changed since your Review: 1 file\nLib/ast.py");
});

it("shows a Stale review on the Workbench row in place of the Reviewed reason", () => {
  const words = detailWords(stale);
  expect(words.map((word) => word.words)).toEqual([
    "Stale review",
    "some-author",
    "into main",
    "Open",
    "CI passed",
  ]);
  expect(words[0]?.hover).toContain("Python/ast.c (whitespace only)");
  expect(details(stale)).toBe("Stale review · some-author · into main · Open · CI passed");
});

it("shows a Stale review on the row of a PR that is no longer open, which has no reasons", () => {
  const merged = detailWords({ ...stale, reasons: [], state: "MERGED" });
  expect(merged.map((word) => word.words)).toEqual([
    "Stale review",
    "some-author",
    "into main",
    "Merged",
    "CI passed",
  ]);
  expect(merged[0]?.hover).toBe(
    "Changed since your Review: 2 files\nLib/ast.py\nPython/ast.c (whitespace only)",
  );
});

it("says why a closed PR's check can't run, on its row", () => {
  const unchecked: WorkbenchRow = {
    ...stale,
    reasons: [],
    state: "CLOSED",
    your_review: { kind: "cant_check", reviewed: REVIEWED, reason: { kind: "cloning" } },
  };
  expect(detailWords(unchecked)[0]).toEqual({
    words: "Stale review",
    tone: "bad",
    hover: "Tsugiki can't check your Review until the mirror is cloned",
  });
});

it.each<[CantCheck, string]>([
  [{ kind: "cloning" }, "Tsugiki can't check your Review until the mirror is cloned"],
  [
    { kind: "broken" },
    "Tsugiki can't check your Review until the mirror, which git said was broken, is cloned again",
  ],
  [{ kind: "no_git" }, "Tsugiki can't check your Review without git"],
  [
    { kind: "old_git", version: "git version 2.38.1", needed: "2.39" },
    "Tsugiki can't check your Review with git version 2.38.1: it needs git 2.39 or newer",
  ],
  [{ kind: "refused" }, "Tsugiki can't check your Review: GitHub refused to send the commit it covered"],
])("says a Stale review whose check can't run, and its hover says why: %j", (reason, hover) => {
  const unchecked: WorkbenchRow = {
    ...stale,
    your_review: { kind: "cant_check", reviewed: REVIEWED, reason },
  };
  expect(prStateWords(unchecked).at(-1)).toEqual({ words: "Stale review", tone: "bad", hover });
  expect(details(unchecked)).toBe("Stale review · some-author · into main · Open · CI passed");
});

type ChangedFile = Extract<YourReview, { kind: "stale_review" }>["files"][number];

it.each<[string, ChangedFile[], string]>([
  ["one", [{ path: "Lib/ast.py", whitespace_only: false }], "1 file changed"],
  [
    "some, one only in whitespace",
    [
      { path: "Lib/ast.py", whitespace_only: false },
      { path: "Lib/os.py", whitespace_only: true },
      { path: "Lib/re.py", whitespace_only: false },
    ],
    "3 files changed, 1 only in whitespace",
  ],
  [
    "one only in whitespace",
    [{ path: "Lib/os.py", whitespace_only: true }],
    "1 file changed, 1 only in whitespace",
  ],
])(
  "says over a stale PR which commit the Review covered and how many files changed: %s",
  (_, files, counts) => {
    const review: YourReview = { kind: "stale_review", reviewed: "abc1234def5678", head: HEAD, files };

    expect(staleReviewLine(review, null)).toBe(`Your Review at abc1234 is stale: ${counts}`);
  },
);

it("names the Origin PR whose Review a Bot backport shares", () => {
  const review: YourReview = {
    kind: "stale_review",
    reviewed: "abc1234def5678",
    head: HEAD,
    files: [{ path: "Lib/ast.py", whitespace_only: false }],
  };

  expect(staleReviewLine(review, 160662)).toBe("Your Review of #160662 at abc1234 is stale: 1 file changed");
});

it("says over a PR whose check can't run why, in place of the counts", () => {
  const review: YourReview = { kind: "cant_check", reviewed: "abc1234def5678", reason: { kind: "no_git" } };

  expect(staleReviewLine(review, null)).toBe(
    "Your Review at abc1234 may be stale: Tsugiki can't check it without git",
  );
});

it.each<YourReview>([{ kind: "unreviewed" }, { kind: "reviewed" }])("says nothing over a PR %j", (review) => {
  expect(staleReviewLine(review, null)).toBeUndefined();
});

it.each([
  ["FAILURE", "bad"],
  ["ERROR", "bad"],
  ["PENDING", "plain"],
  ["EXPECTED", "plain"],
] as const)("gives CI that is %s the %s tone", (ci, tone) => {
  expect(prStateWords({ ...row, reasons: [], ci })[1]?.tone).toBe(tone);
});

it("names a Backport by its branch and state", () => {
  expect(backportWords({ ...row, state: "MERGED", target_branch: "3.14" })).toBe("3.14 Merged");
});

it("names each local triage action and formats its tooltip timestamp", () => {
  const at = "2026-11-04T10:00:00Z";
  const key = { kind: "issue" as const, number: 10 };
  expect(
    (["archive", "unarchive", "mute", "unmute", "mark_seen", "mark_unseen", "pin", "unpin"] as const).map(
      (action) => actionWords({ id: 1, target: "item", action, key, title: null, at, undone: false }),
    ),
  ).toEqual([
    "Archived",
    "Unarchived",
    "Muted",
    "Unmuted",
    "Marked seen",
    "Marked unseen",
    "Pinned",
    "Unpinned",
  ]);
  expect(
    (["mute_author", "unmute_author"] as const).map((action) =>
      actionWords({ id: 2, target: "author", action, author: "some-author", at, undone: false }),
    ),
  ).toEqual(["Muted author", "Unmuted author"]);
  expect(actionTimeTip({ at })).toBe(stampOf(at));
});

it("shows merge conflicts on open PRs and open drafts, and hides them on closed or merged PRs", () => {
  const openConflict = { ...row, merge_conflicts: true };
  const draftConflict = { ...row, is_draft: true, merge_conflicts: true };
  const closedConflict = { ...row, state: "CLOSED" as const, merge_conflicts: true };
  const mergedConflict = { ...row, state: "MERGED" as const, merge_conflicts: true };

  expect(hasMergeConflicts(row)).toBe(false);
  expect(hasMergeConflicts(openConflict)).toBe(true);
  expect(hasMergeConflicts(draftConflict)).toBe(true);
  expect(hasMergeConflicts(closedConflict)).toBe(false);
  expect(hasMergeConflicts(mergedConflict)).toBe(false);

  expect(detailWords(openConflict)).toContainEqual({
    words: MERGE_CONFLICTS,
    tone: "bad",
    role: "note",
  });
  expect(details(draftConflict)).toBe(
    "Review request · some-author · into main · Open · Draft · Merge conflicts · CI passed",
  );
  expect(details(closedConflict)).not.toContain(MERGE_CONFLICTS);
  expect(details(mergedConflict)).not.toContain(MERGE_CONFLICTS);

  expect(prStateWords(openConflict)).toContainEqual({
    words: MERGE_CONFLICTS,
    tone: "bad",
    role: "note",
  });
  expect(prStateWords(draftConflict)).toContainEqual({
    words: MERGE_CONFLICTS,
    tone: "bad",
    role: "note",
  });
  expect(prStateWords(closedConflict).map((w) => w.words)).not.toContain(MERGE_CONFLICTS);
  expect(prStateWords(mergedConflict).map((w) => w.words)).not.toContain(MERGE_CONFLICTS);
});
