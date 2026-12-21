import { expect, type Locator, type Page } from "@playwright/test";
import { callsOf } from "./mock-core.ts";
import type {
  Filter_Serialize as Filter,
  IssueView_Serialize as IssueView,
  ListedItem_Serialize as ListedItem,
  PrView_Serialize as PrView,
  Review_Serialize as Review,
} from "../src/lib/data/bindings.ts";
import { openOn, workbenchRow } from "../src/lib/testing/fixtures.ts";

// What the specs share: the Repository they open, the items they list, and the moves they make with the
// mouse and the palette. What the core answers is built in src/lib/testing/fixtures.ts, which the unit tests
// share too.

/** The Repository each spec opens, with no Filter. */
export const repository = {
  name: "python/cpython",
  conventions: "cpython",
  filters: [] as Filter[],
} as const;

/** What `home` answers when the app opens on `repository`, with no other Repository added. */
export const home = openOn(repository);

/** PR #10's row: open and unreviewed, its CI passed, seen. */
export const row = workbenchRow(10);

/** Issue #7, with PR #10 under it, seen, and with nothing waiting. */
export const issue: Extract<ListedItem, { kind: "issue" }> = {
  kind: "issue",
  number: 7,
  title: "Issue 7",
  state: "OPEN",
  people: ["issue-author"],
  mute_author: { kind: "mute", login: "issue-author" },
  pinned: false,
  updated_at: "2026-11-04T10:00:00Z",
  issue_updated_at: "2026-11-04T10:00:00Z",
  pull_requests: [{ ...row, kind: "pr", backports: [] }],
  seen: { mark: { numbers: [7, 10], up_to: null, findings: [] }, state: "seen" },
  attention: null,
  key: { kind: "issue", number: 7 },
  hidden: null,
  unpin: "stays",
};

/** The user's own draft PR #157178 into 3.14, a Standalone PR with failed CI and nothing waiting. */
export const own: Extract<ListedItem, { kind: "standalone_pr" }> = {
  attention: null,
  key: { kind: "pull_request", number: 157178 },
  hidden: null,
  unpin: "stays",
  kind: "standalone_pr",
  ...workbenchRow(157178, {
    title: "GH-156425: Clear GC frame on early return",
    author: "octocat",
    is_draft: true,
    target_branch: "3.14",
    ci: "FAILURE",
    updated_at: "2026-11-04T09:00:00Z",
    reasons: ["own_pr"],
  }),
  backports: [],
};

/** What `issue` answers for Issue #7 before Tsugiki has read it from GitHub. */
export const issueView: IssueView = {
  ...issue,
  merged: [],
  merged_count: 0,
  author: "issue-author",
  assignees: [],
  labels: [],
  content: null,
  needs_attention: [],
  unsent: null,
  pending_close: null,
};

/** What `pullRequest` answers for PR #10: its description says "The fix", `reviews` are its Reviews, and
 * Issue #7's tree holds it. */
export const prView = (reviews: Review[] = []): PrView => ({
  ...row,
  content: {
    body_html: "<p>The fix</p>",
    comments: [],
    earlier_comments: 0,
    events: [],
    earlier_events: 0,
    opened_at: null,
    reviews,
    earlier_reviews: 0,
  },
  pending_review: null,
  unsent_threads: [],
  unsent_replies: [],
  totals: null,
  checks: null,
  shares_review_of: null,
  issues: [{ number: issue.number, pinned: false }],
  hidden: null,
  holding: {
    key: { kind: "issue", number: issue.number },
    mark: issue.seen.mark,
  },
  unsent: null,
  pending_close: null,
});

/** Runs palette command `title`, as the user picks it from the palette's commands. */
export async function palette(page: Page, title: string) {
  await page.keyboard.press("ControlOrMeta+Shift+P");
  // The box opens with `>` typed, which marks the commands, and `fill` replaces it.
  await page.getByRole("combobox", { name: "Command" }).fill(`>${title}`);
  // One row, named for what it does: its key describes it, and stays out of its name.
  await expect(page.getByRole("option")).toHaveAccessibleName(title);
  await page.keyboard.press("Enter");
}

/** Takes hold of the pane edge `edge`, and gives the moves that drag it `by` pixels from where it was
 * taken, right if `by` is more than 0, and let go of it. */
export async function grabEdge(edge: Locator) {
  const { mouse } = edge.page();
  const box = (await edge.boundingBox()) ?? { x: 0, y: 0 };
  const [x, y] = [box.x + 8, box.y + 20];
  await mouse.move(x, y);
  await mouse.down();
  return {
    moveBy: (by: number) => mouse.move(x + by, y, { steps: 4 }),
    release: () => mouse.up(),
  };
}

/** Drags the pane edge `edge` `by` pixels, right if `by` is more than 0. */
export async function dragEdge(edge: Locator, by: number) {
  const grip = await grabEdge(edge);
  await grip.moveBy(by);
  await grip.release();
}

/** Expects the title link `link` in `heading` to hug its own text, and a click in the heading past it to
 * open nothing (#1082): the button grew across the heading before, so that space opened the item. */
export async function expectShortTitleHugsItsText(page: Page, heading: Locator, link: Locator) {
  const text = await link.evaluate((element) => {
    const range = document.createRange();
    range.selectNodeContents(element);
    return Math.max(0, ...[...range.getClientRects()].map((line) => line.width));
  });
  const [headingBox, linkBox] = [await heading.boundingBox(), await link.boundingBox()];
  expect(Math.abs((linkBox?.width ?? Number.NaN) - text)).toBeLessThanOrEqual(2);

  const calls = await callsOf(page, "openOnGithub");
  await page.mouse.click((headingBox?.x ?? 0) + (headingBox?.width ?? 0) - 10, (headingBox?.y ?? 0) + 2);
  expect(await callsOf(page, "openOnGithub")).toBe(calls);
}

/** Expects the title heading `heading` shows to wrap beside its state icon (#1082): the icon centres on the
 * title's first line, the title starts past the icon, and each later line starts under the title's start. */
export async function expectTitleBesideItsIcon(heading: Locator) {
  const { icon, lines, titleLeft } = await heading.evaluate((element) => {
    const box = element.querySelector(".state-icon")?.getBoundingClientRect();
    const title = element.querySelector("button");
    if (box === undefined || title === null) throw new Error("the heading shows no state icon or title");
    const range = document.createRange();
    range.selectNodeContents(title);
    const lines = [...range.getClientRects()].map((line) => ({
      left: line.left,
      middle: (line.top + line.bottom) / 2,
    }));
    return {
      icon: { middle: (box.top + box.bottom) / 2, right: box.right },
      lines,
      titleLeft: title.getBoundingClientRect().left,
    };
  });
  expect(lines.length).toBeGreaterThan(1);
  expect(Math.abs(icon.middle - (lines[0]?.middle ?? Number.NaN))).toBeLessThanOrEqual(0.5);
  for (const line of lines) expect(Math.abs(line.left - titleLeft)).toBeLessThanOrEqual(0.5);
  expect(titleLeft).toBeGreaterThanOrEqual(icon.right - 0.5);
}
