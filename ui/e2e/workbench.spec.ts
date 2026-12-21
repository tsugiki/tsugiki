import { expect, type Locator, type Page, test } from "@playwright/test";
import type { ListedItem_Serialize as ListedItem } from "../src/lib/data/bindings.ts";
import {
  done,
  HOUR_POINTS,
  inboxPage,
  listedIssue,
  OCTOCAT_ONLINE,
  ok,
  refused,
  workbenchPage,
  workbenchRow,
} from "../src/lib/testing/fixtures.ts";
import { grabEdge, home, own, repository } from "./fixtures.ts";
import { changeAnswer, callsOf, emitFromCore, mockCore } from "./mock-core.ts";
import { themes } from "./themes.ts";

const mine = { name: "Mine", query: "is:open author:@me", on_workbench: true, count: 1, problem: null };

const reviewRow = workbenchRow(160662, {
  title: "gh-112564: Fix UAF for gc debug print",
  author: "some-author",
  reasons: ["review_request"],
});

const review: ListedItem = listedIssue(112564, {
  title: "GIL drop during collection",
  people: ["issue-author", "some-author"],
  attention: { since: "2026-11-04T10:00:00Z", why: [{ kind: "review_requested" }] },
  pull_requests: [
    {
      kind: "pr",
      ...reviewRow,
      backports: [
        {
          ...workbenchRow(160700, {
            title: "[3.14] gh-112564: Fix UAF for gc debug print (GH-160662)",
            author: "some-author",
            state: "MERGED",
            target_branch: "3.14",
          }),
          backport: "bot",
        },
      ],
    },
  ],
  seen: {
    mark: { numbers: [112564, 160662, 160700], up_to: null, findings: [] },
    state: "seen",
  },
});

test("the Workbench lists what waits on the user", async ({ page }) => {
  await mockCore(page, { home, workbench: workbenchPage([review, own], { count: 2 }) });
  await page.goto("/");

  const rows = page.getByRole("listitem");
  await expect(rows).toHaveCount(2);
  await page.getByRole("button", { name: "PRs of #112564" }).click();
  await expect(rows).toHaveCount(4);
  await expect(rows.nth(0).locator("strong")).toHaveText("#112564 GIL drop during collection");
  await expect(rows.nth(0)).toContainText("Review requested from you");
  await expect(rows.nth(0).locator(".people")).toHaveText("issue-author, some-author");
  await expect(rows.nth(0).locator(".count").first()).toHaveText("2 PRs");
  await expect(rows.nth(1)).toContainText("#160662 gh-112564: Fix UAF for gc debug print");
  await expect(rows.nth(1)).toContainText("Review request · some-author · into main · Open · CI passed");
  await expect(rows.nth(2)).toContainText("Bot backport · some-author · into 3.14 · Merged · CI passed");
  await expect(rows.nth(3)).toContainText("Own PR · octocat · into 3.14 · Open · Draft · CI failed");
});

for (const view of ["Workbench", "Inbox", "Mine"] as const) {
  test(`clicking a state icon opens its Issue in ${view}`, async ({ page }) => {
    await mockCore(page, {
      home,
      workbench: workbenchPage([review], { count: 1, filters: [mine] }),
      inbox: inboxPage([review]),
      openIssue: done,
    });
    await page.goto("/");

    if (view !== "Workbench") {
      const sidebar = page.getByRole("navigation", { name: "Sidebar" });
      const entry = sidebar.getByRole("button", { name: view === "Mine" ? "Mine 1" : "Inbox" });
      await entry.click();
      await expect(entry).toHaveAttribute("aria-current", "true");
    }

    const row = page.getByRole("listitem").first();
    const icon = row.getByTitle("Open issue", { exact: true });
    const fold = row.getByRole("button", { name: "PRs of #112564" });
    await fold.click();
    await expect(fold).toHaveAttribute("aria-expanded", "true");
    await fold.click();
    await expect(fold).toHaveAttribute("aria-expanded", "false");
    expect(await callsOf(page, "openIssue")).toBe(0);

    await icon.hover();
    await icon.click();
    await expect.poll(() => callsOf(page, "openIssue")).toBe(1);
    await expect(row.getByRole("button", { name: "#112564 GIL drop during collection" })).toHaveAttribute(
      "aria-current",
      "true",
    );
  });
}

test("a row's state icon and fold chevron centre on its title's line, in either theme", async ({ page }) => {
  await mockCore(page, {
    themes: ok(themes),
    home,
    workbench: workbenchPage([review, own], { count: 2 }),
  });
  await page.setViewportSize({ width: 900, height: 600 });
  await page.goto("/");

  const item = page.getByRole("listitem").first();
  const title = item.locator("button.title");
  const icon = item.getByRole("img", { name: "Open issue" });
  const chevron = item.getByRole("button", { name: "PRs of #112564" });
  const middle = async (part: Locator) => {
    const box = await part.boundingBox();
    return (box?.y ?? Number.NaN) + (box?.height ?? Number.NaN) / 2;
  };
  // The icon's colour says which side's theme is in force: Light Modern's open green, then Dark Modern's.
  const colours = { light: "rgb(26, 127, 55)", dark: "rgb(63, 185, 80)" } as const;
  for (const colorScheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme });
    await expect(icon).toHaveCSS("color", colours[colorScheme]);
    const line = await middle(title);
    expect(Math.abs((await middle(icon)) - line)).toBeLessThanOrEqual(0.5);
    expect(Math.abs((await middle(chevron)) - line)).toBeLessThanOrEqual(0.5);
  }
});

test("an item that Needs attention shows an accent bar and title, and a long title ends in an ellipsis", async ({
  page,
}) => {
  const long = { ...own, title: "A title long enough to run past the list's edge ".repeat(4) };
  await mockCore(page, { home, workbench: workbenchPage([review, long], { count: 2 }) });
  await page.setViewportSize({ width: 900, height: 600 });
  await page.goto("/");

  const [unread, read] = [page.getByRole("listitem").nth(0), page.getByRole("listitem").nth(1)];
  const title = (item: typeof unread) => item.locator("button.title");
  const accent = await page.evaluate(() => {
    const probe = document.body.appendChild(document.createElement("i"));
    probe.style.color = "var(--accent)";
    return getComputedStyle(probe).color;
  });
  await expect(unread).toHaveCSS("border-left-color", accent);
  await expect(title(unread)).toHaveCSS("color", accent);
  await expect(unread.locator(".people")).toHaveCSS("font-weight", "600");
  await expect(title(read)).not.toHaveCSS("color", accent);
  await expect(read).toHaveCSS("border-left-color", "rgba(0, 0, 0, 0)");
  const text = title(read).getByText(long.title.trim(), { exact: false });
  expect(await text.evaluate((span) => span.scrollWidth > span.clientWidth)).toBe(true);
  await expect(text).toHaveCSS("text-overflow", "ellipsis");
});

test("an item with nothing waiting sits in the one list below what does, and Alt+← goes back to it", async ({
  page,
}) => {
  const ownView = {
    ...reviewRow,
    ...own,
    content: null,
    pending_review: null,
    totals: null,
    checks: null,
    shares_review_of: null,
    hidden: null,
    issues: [],
    holding: { key: own.key, mark: own.seen.mark },
    unsent: null,
    unsent_threads: [],
    unsent_replies: [],
    pending_close: null,
  };
  await mockCore(page, {
    home,
    workbench: workbenchPage([review, own]),
    openIssue: done,
    issue: ok({
      ...review,
      merged: [],
      merged_count: 0,
      author: "issue-author",
      assignees: [],
      labels: [],
      content: null,
      needs_attention: [],
      unsent: null,
      pending_close: null,
    }),
    openPullRequest: done,
    pullRequest: ok(ownView),
  });
  await page.goto("/");
  const ownRow = page
    .getByRole("list")
    .getByRole("button", { name: "#157178 GH-156425: Clear GC frame on early return" });
  await expect(ownRow).toBeVisible();
  await expect(page.getByRole("button", { name: /quiet/i })).toHaveCount(0);

  await ownRow.click();
  await expect(page.getByRole("region", { name: "PR view" })).toBeVisible();
  await page.getByRole("button", { name: "#112564 GIL drop during collection" }).click();
  await expect(page.getByRole("region", { name: "Issue view" })).toBeVisible();

  await page.keyboard.press("Alt+ArrowLeft");

  await expect(page.getByRole("region", { name: "PR view" })).toBeVisible();
  await expect(ownRow).toBeFocused();
});

test("the first sync's rows appear as the core saves them", async ({ page }) => {
  await mockCore(page, { home, workbench: workbenchPage([]) });
  await page.goto("/");
  await expect(page.getByText(/Nothing here yet/)).toBeVisible();

  await changeAnswer(page, "workbench", workbenchPage([own], { count: 1 }));
  await emitFromCore(page, "changed", { repository: "tsugiki/tsugiki", items: [1] });
  await emitFromCore(page, "changed", { repository: repository.name, items: [1] });

  await expect(page.getByRole("listitem")).toHaveCount(1);
  await expect(page.getByText(/Nothing here yet/)).toBeHidden();
});

test("the Sidebar lists the Filters, and selecting one shows its Issues", async ({ page }) => {
  const more = { count: 2, filters: [mine] };
  await mockCore(page, { home, workbench: workbenchPage([review, own], more) });
  await page.goto("/");

  const sidebar = page.getByRole("navigation", { name: "Sidebar" });
  await expect(sidebar.getByRole("button", { name: "Workbench 2" })).toHaveAttribute("aria-current", "true");
  await expect(page.getByRole("listitem")).toHaveCount(2);

  await changeAnswer(page, "workbench", workbenchPage([own], more));
  await sidebar.getByRole("button", { name: "Mine 1" }).click();

  await expect(page.getByRole("listitem")).toHaveCount(1);
  await expect(page.getByRole("listitem")).toContainText("#157178 GH-156425: Clear GC frame on early return");
  await expect(sidebar.getByRole("button", { name: "Mine 1" })).toHaveAttribute("aria-current", "true");
});

test("a clicked name fills the Inbox's search box, and its Save saves that search", async ({ page }) => {
  const query = "is:open author:issue-author";
  await mockCore(page, {
    home,
    personQuery: ok(query),
    workbench: workbenchPage([review], { count: 1 }),
    inbox: inboxPage([review], null, "off", false, null, query),
  });
  await page.goto("/");

  await page.getByRole("button", { name: "issue-author", exact: true }).click();

  const box = page.getByRole("searchbox", { name: "Search the Inbox" });
  await expect(box).toHaveValue(query);
  await expect(page.getByRole("listitem")).toHaveCount(1);
  await expect(page.getByRole("listitem")).toContainText("#112564 GIL drop during collection");
  await expect.poll(() => callsOf(page, "searchInbox")).toBe(1);

  await page.getByRole("button", { name: "Save", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Save as Filter" });
  await expect(dialog.getByRole("textbox", { name: "Name" })).toHaveValue(query);
  await expect(dialog.getByRole("textbox", { name: "Query" })).toHaveValue(query);
  await dialog.getByRole("button", { name: "Save" }).click();

  // The new Filter opens in place of the Inbox, under the name the box had.
  await expect(dialog).toHaveCount(0);
  await expect(page.getByRole("heading", { name: query })).toBeVisible();
  await expect.poll(() => callsOf(page, "saveFilter")).toBe(1);
});

test("the Sidebar's Pinned issues lists the pins, and an unpin takes the row away and lowers the count", async ({
  page,
}) => {
  const asked: ListedItem = { ...review, pinned: true };
  const kept: ListedItem = {
    ...review,
    attention: null,
    key: { kind: "issue", number: 7 },
    number: 7,
    title: "Kept",
    pinned: true,
  };
  const more = { count: 1, filters: [mine], pinned: 1 };
  await mockCore(page, { home, workbench: workbenchPage([asked, kept], more), unpin: done });
  await page.goto("/");
  const sidebar = page.getByRole("navigation", { name: "Sidebar" });

  await sidebar.getByRole("button", { name: "Pinned issues 1" }).click();
  await expect(page.getByRole("heading", { name: "Pinned issues" })).toBeVisible();
  await expect(page.locator(".list li.item")).toHaveCount(2);

  await changeAnswer(page, "workbench", workbenchPage([kept], { ...more, pinned: 0 }));
  await page.getByRole("button", { name: "Unpin #112564" }).click();
  await emitFromCore(page, "changed", { repository: repository.name, items: [112564] });

  await expect(page.getByRole("button", { name: "#112564 GIL drop during collection" })).toHaveCount(0);
  await expect(page.locator(".list li.item")).toHaveCount(1);
  await expect(sidebar.getByRole("button", { name: "Pinned issues 0" })).toHaveAttribute(
    "aria-current",
    "true",
  );

  await changeAnswer(page, "workbench", workbenchPage([], { ...more, pinned: 0 }));
  await page.getByRole("button", { name: "Unpin #7" }).click();
  await emitFromCore(page, "changed", { repository: repository.name, items: [7] });

  await expect(
    page.getByText(/^No Pinned issue to show\. (Ctrl|Cmd)\+K P pins the Issue under the cursor/),
  ).toBeVisible();
});

test("a Filter's view switches it off the Workbench, beside its name and the list's order", async ({
  page,
}) => {
  await mockCore(page, {
    home,
    workbench: workbenchPage([own], { count: 1, filters: [mine] }),
    putFilterOnWorkbench: done,
  });
  await page.goto("/");
  const sidebar = page.getByRole("navigation", { name: "Sidebar" });
  const onWorkbench = page.getByRole("checkbox", { name: "On the Workbench" });
  await expect(sidebar.getByRole("button", { name: "Mine 1" })).toBeVisible();
  await expect(onWorkbench).toHaveCount(0);

  await sidebar.getByRole("button", { name: "Mine 1" }).click();
  await expect(onWorkbench).toBeChecked();
  const header = page.locator("header.view");
  // A part with no box has no place, and NaN is greater than nothing.
  const leftOf = async (part: Locator) => (await part.boundingBox())?.x ?? Number.NaN;
  const headingAt = await leftOf(header.getByRole("heading", { name: "Mine" }));
  const switchAt = await leftOf(onWorkbench);
  const orderAt = await leftOf(header.getByRole("button"));
  expect(switchAt).toBeGreaterThan(headingAt);
  expect(orderAt).toBeGreaterThan(switchAt);

  const off = workbenchPage([own], { count: 1, filters: [{ ...mine, on_workbench: false, count: 4 }] });
  await changeAnswer(page, "workbench", off);
  await onWorkbench.click();

  await expect(onWorkbench).not.toBeChecked();
  await expect(sidebar.getByRole("button", { name: "Mine 4" })).toBeVisible();
});

test("a drag past the Sidebar's least width folds it to icons, and a click on one brings it back", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1200, height: 600 });
  await mockCore(page, { home, workbench: workbenchPage([review, own], { count: 2, filters: [mine] }) });
  await page.goto("/");
  const sidebar = page.getByRole("navigation", { name: "Sidebar" });
  await expect(sidebar.getByRole("button", { name: "Workbench 2" })).toBeVisible();
  const width = async () => (await sidebar.boundingBox())?.width ?? 0;

  // From 200 px, 70 px left is past the least width and short of where it folds, and 90 px is past that.
  const grip = await grabEdge(page.getByRole("separator", { name: "Sidebar width" }));
  await grip.moveBy(-70);
  const short = await width();
  await grip.moveBy(-90);
  await grip.release();
  await expect(sidebar).toHaveClass(/icons/);
  const strip = await width();
  await expect(sidebar.getByRole("button", { name: "Workbench (2)" })).toHaveText("2");
  await page.keyboard.press("ControlOrMeta+B");
  await expect(sidebar).toHaveCount(0);
  await page.keyboard.press("ControlOrMeta+B");
  await expect(sidebar).toHaveClass(/icons/);
  await sidebar.getByRole("button", { name: "Mine (1)" }).click();

  await expect(sidebar.getByRole("button", { name: "Mine 1" })).toHaveAttribute("aria-current", "true");
  expect([short, strip, await width()]).toEqual([140, 48, 200]);
});

test("a change keeps the selected Filter and the place the user had scrolled to", async ({ page }) => {
  const many = Array.from({ length: 80 }, (_, at) => ({ ...own, number: 1000 + at }));
  const more = { count: 80, filters: [mine] };
  await page.setViewportSize({ width: 800, height: 400 });
  await mockCore(page, { home, workbench: workbenchPage(many, more) });
  await page.goto("/");

  const sidebar = page.getByRole("navigation", { name: "Sidebar" });
  await sidebar.getByRole("button", { name: "Mine 1" }).click();
  await expect(page.getByRole("listitem").first()).toBeVisible();
  const list = page.locator(".list");
  const scrolled = () => list.evaluate((element) => element.scrollTop);
  await list.evaluate((element) => {
    element.scrollTop = 600;
  });
  await expect.poll(scrolled).toBe(600);

  const fresher = many.map((item, at) => (at === 5 ? { ...item, title: "A title that changed" } : item));
  await changeAnswer(page, "workbench", workbenchPage(fresher, more));
  await emitFromCore(page, "changed", { repository: repository.name, items: [1005] });

  await expect(page.getByText("A title that changed")).toBeAttached();
  expect(await scrolled()).toBe(600);
  await expect(sidebar.getByRole("button", { name: "Mine 1" })).toHaveAttribute("aria-current", "true");
});

/** Thirty items with nothing waiting, `#1000` to `#1029`, in a window that shows only a few of them. */
const thirty = Array.from({ length: 30 }, (_, at): ListedItem => {
  const number = 1000 + at;
  return {
    ...own,
    number,
    title: `Item ${String(number)}`,
    seen: { ...own.seen, mark: { numbers: [number], up_to: null, findings: [] } },
  };
});

/** Opens `#1020` from the list in the Detail pane, with its row on the screen part way down the list. */
async function openFarDown(page: Page) {
  await page.setViewportSize({ width: 900, height: 400 });
  await mockCore(page, {
    home,
    workbench: workbenchPage(thirty, { count: 30 }),
    openPullRequest: done,
    pullRequest: ok({
      ...reviewRow,
      number: 1020,
      title: "Item 1020",
      content: null,
      pending_review: null,
      unsent_threads: [],
      unsent_replies: [],
      totals: null,
      checks: null,
      shares_review_of: null,
      issues: [],
      hidden: null,
      holding: { key: { kind: "pull_request", number: 1020 }, mark: reviewRow.seen.mark },
      unsent: null,
      pending_close: null,
    }),
  });
  await page.goto("/");
  const list = page.locator(".list");
  const row = list.getByRole("button", { name: "#1020 Item 1020" });
  await row.scrollIntoViewIfNeeded();
  await row.click();
  await expect(page.getByRole("region", { name: "PR view" })).toBeVisible();
  /** A change that moves item `number` to the top of the list, as an update does By last update. */
  const moveToTop = async (number = 1020) => {
    const at = number - 1000;
    const moved = [thirty[at] as ListedItem, ...thirty.filter((_, other) => other !== at)];
    await changeAnswer(page, "workbench", workbenchPage(moved, { count: 30 }));
    await emitFromCore(page, "changed", { repository: repository.name, items: [number] });
    await expect(list.getByRole("listitem").first()).toContainText(
      `#${String(number)} Item ${String(number)}`,
    );
  };
  /** The place of each item's row on the screen, by its name. The browser's scroll anchoring keeps a row
   * where it was as rows above it move, so the place on the screen, not `scrollTop`, says whether the list
   * moved under the user. */
  const onScreen = () =>
    list.evaluate((element) => {
      const shown = element.getBoundingClientRect();
      const rows = Array.from(element.querySelectorAll(".item > .row"), (row) => {
        const { top, bottom } = row.getBoundingClientRect();
        return { name: row.getAttribute("data-row"), top, bottom };
      });
      return rows.filter((row) => row.bottom > shown.top && row.top < shown.bottom);
    });
  /** The top of row `name` on the screen. */
  const topOf = async (name: string | null) => (await onScreen()).find((row) => row.name === name)?.top;
  /** Expects row `name` on the screen within half a pixel of `top`: a HiDPI screen can land an anchored
   * scroll a fraction of a pixel off, and a scroll the browser didn't anchor moves the row a whole row. */
  const expectAt = async (name: string | null, top: number | undefined) => {
    expect(top).toBeDefined();
    expect(await topOf(name)).toBeCloseTo(top ?? Number.NaN, 0);
  };
  return { list, row, onScreen, topOf, expectAt, moveToTop };
}

test("a change that moves the Detail pane's row off the screen scrolls the list to it, and the row keeps the focus", async ({
  page,
}) => {
  const { row, moveToTop } = await openFarDown(page);
  // WebKit doesn't focus a button it clicks, as Safari doesn't.
  await row.focus();

  await moveToTop();

  await expect(row).toBeInViewport();
  await expect(row).toHaveAttribute("aria-current", "true");
  await expect(row).toBeFocused();
});

test("a change that moves the Detail pane's row off the screen scrolls the list, and the Detail pane keeps the focus", async ({
  page,
}) => {
  const { row, moveToTop } = await openFarDown(page);
  const tab = page.getByRole("region", { name: "PR view" }).getByRole("tab", { name: "Conversation" });
  await tab.focus();

  await moveToTop();

  await expect(row).toBeInViewport();
  await expect(tab).toBeFocused();
});

test("a change that moves the Detail pane's item leaves the scroll alone while the cursor is on another row", async ({
  page,
}) => {
  const { row, topOf, expectAt, moveToTop } = await openFarDown(page);
  await row.focus();
  await page.keyboard.press("ArrowDown");
  const cursor = page.getByRole("button", { name: "#1021 Item 1021" });
  await expect(cursor).toBeFocused();
  // The row above the Detail pane's stays put. The rows below it close the gap it leaves, as they must.
  const above = await topOf("#1019");
  expect(above).toBeDefined();

  await moveToTop();

  await expectAt("#1019", above);
  await expect(row).not.toBeInViewport();
  await expect(cursor).toBeFocused();
});

test("a change that moves the Detail pane's row leaves the scroll alone once the user scrolled the row away", async ({
  page,
}) => {
  const { list, row, onScreen, expectAt, moveToTop } = await openFarDown(page);
  await list.evaluate((element) => {
    element.scrollTop = element.scrollHeight;
  });
  await expect(row).not.toBeInViewport();
  const before = await onScreen();

  await moveToTop();

  expect(before.length).toBeGreaterThan(0);
  for (const { name, top } of before) await expectAt(name, top);
  await expect(row).not.toBeInViewport();
});

test("a change that moves the focused row under the cursor off the screen scrolls the list to it and gives it back the focus, though the Detail pane shows another item (#1052)", async ({
  page,
}) => {
  const { row, moveToTop } = await openFarDown(page);
  await row.focus();
  await page.keyboard.press("ArrowDown");
  const cursor = page.getByRole("button", { name: "#1021 Item 1021" });
  await expect(cursor).toBeFocused();

  await moveToTop(1021);

  await expect(cursor).toBeInViewport();
  await expect(cursor).toBeFocused();
  await expect(cursor).toHaveAttribute("aria-current", "true");
  await expect(page.getByRole("heading", { name: /Item 1020/ })).toBeVisible();
});

test("the status bar offers Refresh after the Repository syncs, and a click asks again", async ({ page }) => {
  await mockCore(page, {
    home,
    workbench: workbenchPage([]),
    status: OCTOCAT_ONLINE,
    lastSync: { repository: repository.name, at: null },
  });
  await page.goto("/");

  const before = await callsOf(page, "refresh");
  await page.getByRole("button", { name: "Not synced yet" }).click();
  await expect.poll(() => callsOf(page, "refresh")).toBe(before + 1);
  await emitFromCore(page, "last-sync-changed", {
    repository: repository.name,
    at: new Date().toISOString(),
  });

  const refresh = page.getByRole("button", { name: "Refresh" });
  await expect(refresh).toBeVisible();
  const afterSync = await callsOf(page, "refresh");
  await refresh.click();
  await expect.poll(() => callsOf(page, "refresh")).toBe(afterSync + 1);
});

test("the status bar shows the hour's points from GitHub's first answer, and each answer after, until the reset", async ({
  page,
}) => {
  await mockCore(page, {
    home,
    workbench: workbenchPage([]),
    status: OCTOCAT_ONLINE,
  });
  await page.goto("/");
  // The status comes after the page listens for the core's events.
  await expect(page.getByRole("status")).toContainText("octocat");
  const points = page.getByTitle(/^This hour:/);
  // What a screen reader reads, as it can't reach the tooltip.
  const read = page.getByText(/points left · resets .* · This hour:/);
  await expect(points).toHaveCount(0);

  await emitFromCore(page, "hour-points-changed", HOUR_POINTS);
  await expect(points).toHaveText(/^1,240 points left · resets [^·]+$/);
  await expect(points).toHaveAttribute(
    "title",
    /^This hour: 3,760 of 5,000 points used\. Tsugiki spent 3,610/,
  );
  await expect(read).toContainText("Tsugiki spent 3,610 of them");

  await emitFromCore(page, "hour-points-changed", { ...HOUR_POINTS, used: 3770, remaining: 1230 });
  await expect(points).toHaveText(/^1,230 points left/);

  // The hour reset, and the next hour's count waits for GitHub's next answer.
  await emitFromCore(page, "hour-points-changed", null);
  await expect(points).toHaveCount(0);
  await expect(read).toHaveCount(0);
});

test("the Workbench says why it can't read", async ({ page }) => {
  await mockCore(page, { home, workbench: refused("The database stopped.") });
  await page.goto("/");
  await expect(page.getByRole("alert")).toHaveText(
    "Tsugiki can't read this Workbench: The database stopped.",
  );
});
