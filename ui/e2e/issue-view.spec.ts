import { expect, type Locator, type Page, test } from "@playwright/test";
import type {
  IssueView_Serialize as IssueView,
  ListedItem_Serialize as ListedItem,
  TreeEntry_Serialize as TreeEntry,
} from "../src/lib/data/bindings.ts";
import { done, ok, workbenchPage, workbenchRow } from "../src/lib/testing/fixtures.ts";
import {
  dragEdge,
  expectShortTitleHugsItsText,
  expectTitleBesideItsIcon,
  home,
  palette,
} from "./fixtures.ts";
import { callsOf, changeAnswer, emitFromCore, mockCore } from "./mock-core.ts";
import { cspViolations, imageHosts, serveUnderTauriCsp, watchCspViolations } from "./tauri-csp.ts";
import { themes } from "./themes.ts";

/** A merged PR's row, reviewed, which each place that spreads it numbers. */
const row = workbenchRow(10, {
  author: "some-author",
  state: "MERGED",
  your_review: { kind: "reviewed" },
  seen: { mark: { numbers: [], up_to: null, findings: [] }, state: "seen" },
});

const issue = (number: number, waiting: boolean, pullRequests: TreeEntry[] = []): ListedItem => ({
  kind: "issue",
  number,
  title: `Issue ${String(number)}`,
  state: "OPEN",
  people: ["issue-author"],
  mute_author: { kind: "mute", login: "issue-author" },
  pinned: false,
  updated_at: "2026-11-04T10:00:00Z",
  issue_updated_at: "2026-11-04T10:00:00Z",
  pull_requests: pullRequests,
  seen: { mark: { numbers: [number], up_to: null, findings: [] }, state: "seen" },
  attention: waiting
    ? { since: "2026-11-04T10:00:00Z", why: [{ kind: "comment", by: "some-reviewer" }] }
    : null,
  key: { kind: "issue", number },
  hidden: null,
  unpin: "stays",
});

const listing = (waiting: boolean) => workbenchPage([issue(7, waiting), issue(8, false)]);

const view = (bodyHtml: string, commentHtml = "<p>Which build?</p>"): IssueView => ({
  number: 7,
  title: "Issue 7",
  state: "OPEN",
  people: ["issue-author"],
  mute_author: { kind: "mute", login: "issue-author" },
  pinned: false,
  updated_at: "2026-11-04T10:00:00Z",
  issue_updated_at: "2026-11-04T10:00:00Z",
  author: "issue-author",
  assignees: ["some-assignee"],
  labels: ["type-bug"],
  needs_attention: [10],
  hidden: null,
  unsent: null,
  unsent_posted_edits: [],
  unsent_title: null,
  unsent_body: null,
  viewer: null,
  pending_close: null,
  seen: { mark: { numbers: [7, 10], up_to: null, findings: [] }, state: "seen" },
  pull_requests: [
    {
      kind: "pr",
      ...row,
      number: 10,
      backports: [{ ...row, number: 11, target_branch: "3.14", backport: "bot" }],
    },
  ],
  merged: [],
  merged_count: 0,
  content: {
    body: "",
    can_edit: false,
    body_html: bodyHtml,
    comments: [
      {
        id: 1,
        author: "some-reviewer",
        created_at: "2026-11-04T09:00:00Z",
        body_html: commentHtml,
        body: "A comment",
        hidden: null,
      },
    ],
    earlier_comments: 0,
    events: [],
    earlier_events: 0,
    opened_at: "2026-11-01T09:00:00Z",
  },
});

const answers = (bodyHtml: string) => ({
  home,
  workbench: listing(true),
  openIssue: done,
  openOnGithub: done,
  openLink: done,
  issue: ok(view(bodyHtml)),
});

test("an Issue opens in the Detail pane and stops looking unread", async ({ page }) => {
  await mockCore(page, answers("<p>It crashes</p>"));
  await page.goto("/");

  await page.getByRole("button", { name: "#7 Issue 7" }).click();

  const pane = page.getByRole("region", { name: "Issue view" });
  await expect(pane.getByRole("heading", { level: 2 })).toHaveText("#7 Issue 7");
  await expect(pane.getByRole("heading", { name: /Origin PRs/ })).toHaveText("Origin PRs");
  await expect(pane.getByRole("button", { name: "#10 gh-7: Fix it" })).toHaveCSS("font-weight", "600");
  await expect(pane).toContainText(
    /issue-author opened this \d+d ago · 1 comment · assigned to some-assignee/,
  );
  await expect(pane.getByRole("list", { name: "Labels" }).getByRole("listitem")).toHaveText(["type-bug"]);
  await expect(pane).toContainText("It crashes");
  await expect(pane).toContainText("Which build?");
  await expect(pane).toContainText("Merged · CI passed · Reviewed");
  await expect(pane).toContainText("3.14 Merged");

  await changeAnswer(page, "workbench", listing(false));
  await emitFromCore(page, "changed", { repository: "python/cpython", items: [7] });
  await expect(page.getByRole("button", { name: "#7 Issue 7" }).locator("strong")).toHaveCount(0);
});

test("a posted comment appears in the Issue after the Store announces the change", async ({ page }) => {
  const description = "<p>It crashes</p>";
  await mockCore(page, { ...answers(description), postComment: ok("2026-11-04T10:00:00Z") });
  await page.goto("/");
  await page.getByRole("button", { name: "#7 Issue 7" }).click();

  const pane = page.getByRole("region", { name: "Issue view" });
  const comment = pane.getByRole("textbox", { name: "Comment" });
  await comment.fill("Thanks for checking.");

  await changeAnswer(page, "issue", ok(view(description, "<p>Extra details</p>")));
  await emitFromCore(page, "changed", { repository: "python/cpython", items: [7] });
  await expect(pane.getByText("Extra details")).toBeVisible();
  await expect(comment).toHaveValue("Thanks for checking.");

  await pane.getByRole("button", { name: "Send" }).click();

  await expect(comment).toHaveValue("");
  expect(await callsOf(page, "postComment")).toBe(1);
  await changeAnswer(page, "issue", ok(view(description, "<p>Thanks for checking.</p>")));
  await emitFromCore(page, "changed", { repository: "python/cpython", items: [7] });
  await expect(pane.getByText("Thanks for checking.")).toBeVisible();
});

test("an Issue's events show between the comments, naming what they point at", async ({ page }) => {
  const withEvents: IssueView = {
    ...view("<p>It crashes</p>"),
    content: {
      body: "",
      can_edit: false,
      body_html: "<p>It crashes</p>",
      comments: [
        {
          id: 1,
          author: "some-reviewer",
          created_at: "2026-11-04T09:00:00Z",
          body_html: "<p>Which build?</p>",
          body: "Which build?",
          hidden: null,
        },
      ],
      earlier_comments: 0,
      events: [
        {
          actor: "some-author",
          created_at: "2026-11-04T08:00:00Z",
          kind: "labeled",
          label: "type-bug",
        },
        {
          actor: "some-author",
          created_at: "2026-11-04T10:00:00Z",
          kind: "cross-referenced",
          reference: {
            repository: "python/cpython",
            number: 12,
            title: "Fix it",
            url: "https://github.com/python/cpython/pull/12",
          },
        },
      ],
      earlier_events: 2,
      opened_at: "2026-11-01T09:00:00Z",
    },
  };
  await mockCore(page, { ...answers("<p>It crashes</p>"), issue: ok(withEvents) });
  await page.goto("/");
  await page.getByRole("button", { name: "#7 Issue 7" }).click();

  const pane = page.getByRole("region", { name: "Issue view" });
  await expect(pane.locator(".event").first()).toContainText("some-author added the type-bug label");
  await expect(pane.locator(".event").last()).toContainText(
    "some-author mentioned this in python/cpython#12 Fix it",
  );
  await expect(pane.getByText("2 earlier events are on GitHub.")).toBeVisible();
  // The event's link says where it goes, as any link in the window does (#1079).
  const link = pane.getByRole("link", { name: "python/cpython#12" });
  await expect(link).toHaveAttribute(
    "title",
    "Open in the browser: https://github.com/python/cpython/pull/12",
  );
  await link.click();
  expect(await callsOf(page, "openLink")).toBe(1);
});

test("a title that wraps keeps the state icon on its first line", async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 600 });
  const title =
    "A title long enough that it cannot fit on one line beside its icon in a narrow pane, whatever the Theme";
  await mockCore(page, { ...answers("<p>It crashes</p>"), issue: ok({ ...view(""), title }) });
  await page.goto("/");

  await page.getByRole("button", { name: "#7 Issue 7" }).click();

  const heading = page.getByRole("region", { name: "Issue view" }).getByRole("heading", { level: 2 });
  await expectTitleBesideItsIcon(heading);
});

test("a title that fits on one line leaves the rest of its heading to no link", async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 600 });
  await mockCore(page, answers("<p>It crashes</p>"));
  await page.goto("/");

  await page.getByRole("button", { name: "#7 Issue 7" }).click();

  const pane = page.getByRole("region", { name: "Issue view" });
  await expectShortTitleHugsItsText(
    page,
    pane.getByRole("heading", { level: 2 }),
    pane.getByRole("button", { name: "#7 Issue 7" }),
  );
});

test("a row above the tree counts the PRs of each state, and mutes a state at 0", async ({ page }) => {
  // An open PR with a draft Backport, and a merged PR with its Backport folded away: no PR is closed.
  const counted: IssueView = {
    ...view("<p>It crashes</p>"),
    pull_requests: [
      {
        kind: "pr",
        ...row,
        number: 10,
        state: "OPEN",
        backports: [
          { ...row, number: 11, state: "OPEN", is_draft: true, target_branch: "3.14", backport: "manual" },
        ],
      },
    ],
    merged: [
      {
        kind: "pr",
        ...row,
        number: 20,
        backports: [{ ...row, number: 21, target_branch: "3.14", backport: "bot" }],
      },
    ],
    merged_count: 2,
  };
  await page.emulateMedia({ colorScheme: "light" });
  await mockCore(page, {
    ...answers(""),
    issue: ok(counted),
    themes: ok(themes),
  });
  await page.goto("/");

  await page.getByRole("button", { name: "#7 Issue 7" }).click();

  const pane = page.getByRole("region", { name: "Issue view" });
  const countRow = pane.getByRole("list", { name: "PR counts" });
  const entries = countRow.getByRole("listitem");
  // What a screen reader hears: each entry's word and count, without the icons, the dots or "Bold". The
  // snapshot puts a space between an entry's parts, as each is an item of its flex box.
  await expect(countRow).toMatchAriaSnapshot(`
    - list "PR counts":
      - listitem: Open , 1
      - listitem: Draft , 1
      - listitem: Merged , 2
      - listitem: Closed , 0
      - listitem: Needs attention , 1
  `);
  await expect(entries.last()).toHaveText("Bold: Needs attention, 1");
  // The comma is for a screen reader alone: on screen the count follows the word after a gap.
  await expect(entries.first().getByText(",", { exact: true })).toHaveCSS("position", "absolute");
  await expect(pane.getByText("Needs attention", { exact: false })).toHaveCount(1);
  // A dot stands in the gap before each entry. The row cuts off the dot of each entry that starts a line, in
  // a row narrow enough to wrap too, and shows the rest.
  const dots = await countRow.evaluate((list) => {
    list.style.width = "160px";
    const edge = list.getBoundingClientRect().left;
    const clips = getComputedStyle(list).overflow === "hidden";
    return [...list.children].map((entry) => {
      const dot = getComputedStyle(entry, "::before");
      const at = entry.getBoundingClientRect().left + parseFloat(dot.left);
      const startsLine = entry.getBoundingClientRect().left === edge;
      return { dot: dot.content.includes("·"), startsLine, shown: !(clips && at < edge) };
    });
  });
  expect(dots.filter((entry) => entry.startsLine).length).toBeGreaterThan(1);
  for (const entry of dots) expect(entry).toEqual({ ...entry, dot: true, shown: !entry.startsLine });

  // Light Modern's text, muted text, and green for an open PR. Its muted state colour is its muted text's.
  const [fg, muted, green] = ["rgb(59, 59, 59)", "rgb(118, 118, 118)", "rgb(26, 127, 55)"];
  await expect(entries.nth(0).getByText("Open", { exact: true })).toHaveCSS("color", fg);
  await expect(entries.nth(0).getByText("1", { exact: true })).toHaveCSS("color", muted);
  await expect(entries.nth(0).getByTitle("Open PR")).toHaveCSS("color", green);
  // The Closed icon fades from its red, and its word with it.
  await expect(entries.nth(3).getByText("Closed", { exact: true })).toHaveCSS("color", muted);
  await expect(entries.nth(3).getByTitle("Closed PR")).toHaveCSS("color", muted);
});

test("the arrows move through the list and Enter opens the selection", async ({ page }) => {
  await mockCore(page, answers("<p>It crashes</p>"));
  await page.goto("/");
  await expect(page.getByRole("button", { name: "#7 Issue 7" })).toBeVisible();

  await page.keyboard.press("ArrowDown");
  await expect(page.getByRole("button", { name: "#7 Issue 7" })).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(page.getByRole("button", { name: "#8 Issue 8" })).toBeFocused();
  await page.keyboard.press("ArrowUp");
  await expect(page.getByRole("region", { name: "Issue view" })).toHaveCount(0);

  await page.keyboard.press("Enter");

  await expect(page.getByRole("region", { name: "Issue view" })).toContainText("It crashes");
});

test("Ctrl+K waits for a chord's second key, and an unbound key or a click ends the wait", async ({
  page,
}) => {
  await mockCore(page, answers("<p>It crashes</p>"));
  await page.goto("/");
  const row = page.getByRole("button", { name: "#7 Issue 7" });
  const chord = page.getByText(/^(Ctrl|Cmd)\+K$/);
  await expect(row).toBeVisible();

  await page.keyboard.press("ControlOrMeta+K");
  await expect(chord).toBeVisible();
  await page.keyboard.press("ArrowDown");
  await expect(chord).toHaveCount(0);
  await expect(row).not.toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(row).toBeFocused();

  await page.keyboard.press("ControlOrMeta+K");
  await expect(chord).toBeVisible();
  await page.getByRole("button", { name: "#8 Issue 8" }).click();
  await expect(chord).toHaveCount(0);
});

test("an Issue opened far down a long list shows beside it", async ({ page }) => {
  await page.setViewportSize({ width: 1000, height: 400 });
  const numbers = Array.from({ length: 40 }, (_, at) => 100 + at);
  await mockCore(page, {
    ...answers("<p>It crashes</p>"),
    workbench: workbenchPage(numbers.map((number) => issue(number, false))),
  });
  await page.goto("/");

  await page.getByRole("button", { name: "#139 Issue 139" }).click();

  await expect(
    page.getByRole("region", { name: "Issue view" }).getByRole("heading", { level: 2 }),
  ).toBeInViewport();
});

/** A long Issue 7 with PR 10 in its tree, in a window too short to show it whole. */
const longIssue = async (page: Page) => {
  await page.setViewportSize({ width: 1000, height: 400 });
  const paragraphs = Array.from({ length: 60 }, (_, at) => `<p>Paragraph ${String(at)}</p>`).join("");
  const tree = issue(7, false, [{ kind: "pr", ...row, number: 10, backports: [] }]);
  await mockCore(page, {
    ...answers(paragraphs),
    workbench: workbenchPage([tree, issue(8, false)]),
    openPullRequest: done,
    pullRequest: done,
  });
  await page.goto("/");
  await page.getByRole("button", { name: "PRs of #7" }).click();
  await inList(page, "#7 Issue 7").click();
  const pane = page.getByRole("region", { name: "Issue view" });
  await expect(pane).toContainText("Paragraph 59");
  return pane;
};

/** The line named `name` in the list, as the Issue view has a button of that name too. */
const inList = (page: Page, name: string) => page.locator(".list").getByRole("button", { name });

/** Scrolls `pane` to `top` pixels from its top, and waits for the page to hear of it. */
const scrollTo = async (pane: Locator, top: number) => {
  await pane.evaluate(async (element, top) => {
    element.scrollTop = top;
    await new Promise(requestAnimationFrame);
  }, top);
};

const scrolled = (pane: Locator) => pane.evaluate((element) => element.scrollTop);

test("the Issue view comes back where the user left it after a PR from its tree", async ({ page }) => {
  const pane = await longIssue(page);
  await scrollTo(pane, 300);
  const pr = inList(page, "#10 gh-7: Fix it");

  await pr.click();
  await expect(page.getByRole("region", { name: "PR view" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(pane).toBeVisible();
  const afterEsc = await scrolled(pane);
  await scrollTo(pane, 200);
  await pr.click();
  await expect(page.getByRole("region", { name: "PR view" })).toBeVisible();
  await page.keyboard.press("Alt+ArrowLeft");
  await expect(pane).toBeVisible();

  expect([afterEsc, await scrolled(pane)]).toEqual([300, 200]);
});

test("Back and Forward restore each Issue visit, and a fresh list click starts at the top", async ({
  page,
}) => {
  const pane = await longIssue(page);
  const seven = inList(page, "#7 Issue 7");
  const eight = inList(page, "#8 Issue 8");
  await scrollTo(pane, 300);
  await eight.click();
  await expect(pane).toContainText("Paragraph 59");
  await scrollTo(pane, 200);
  await seven.click();
  await expect(pane).toContainText("Paragraph 59");
  expect(await scrolled(pane)).toBe(0);
  await scrollTo(pane, 100);

  for (const [direction, row, top] of [
    ["Left", eight, 200],
    ["Left", seven, 300],
    ["Right", eight, 200],
    ["Right", seven, 100],
  ] as const) {
    await page.keyboard.press(`Alt+Arrow${direction}`);
    await expect(row).toBeFocused();
    await expect.poll(() => scrolled(pane)).toBe(top);
  }

  await inList(page, "#10 gh-7: Fix it").click();
  const history = page.getByRole("navigation", { name: "History" });
  await history.getByRole("button", { name: "Back" }).click({ button: "right" });
  await history.getByRole("menuitem", { name: "#7 Issue 7" }).last().click();
  await expect.poll(() => scrolled(pane)).toBe(300);
});

test("the wheel scrolls the pane under the pointer, and stops at the pane's end", async ({ page }) => {
  await page.setViewportSize({ width: 1000, height: 400 });
  const paragraphs = Array.from({ length: 60 }, (_, at) => `<p>Paragraph ${String(at)}</p>`).join("");
  const many = [issue(7, false), ...Array.from({ length: 40 }, (_, at) => issue(100 + at, false))];
  await mockCore(page, {
    ...answers(paragraphs),
    workbench: workbenchPage(many),
  });
  await page.goto("/");
  await inList(page, "#7 Issue 7").click();
  const pane = page.getByRole("region", { name: "Issue view" });
  await expect(pane).toContainText("Paragraph 59");
  const list = page.locator(".list");
  const bottom = (part: Locator) => part.evaluate((element) => element.scrollHeight - element.clientHeight);

  await page.getByRole("navigation", { name: "Sidebar" }).hover();
  await page.mouse.wheel(0, 300);
  await pane.hover();
  for (let turn = 0; turn < 3; turn += 1) await page.mouse.wheel(0, 2000);
  // A scroll offset can be a fraction of a pixel.
  await expect.poll(async () => (await bottom(pane)) - (await scrolled(pane))).toBeLessThan(1);
  await list.hover();
  await page.mouse.wheel(0, 200);
  await expect.poll(() => scrolled(list)).toBeGreaterThan(0);

  // Only the wheel over the list scrolled it. Neither the window nor the screen around the panes scrolled,
  // and the window has nothing to scroll, so no scrollbar of its own at the right edge.
  expect(await scrolled(list)).toBeLessThanOrEqual(200);
  expect(await scrolled(page.locator("main"))).toBe(0);
  expect(await page.evaluate(() => document.documentElement.scrollHeight - innerHeight)).toBe(0);
});

test("an Issue's PRs fold away and come back, and Alt+← to one of them unfolds its Issue", async ({
  page,
}) => {
  await longIssue(page);
  const pr = inList(page, "#10 gh-7: Fix it");
  await pr.click();
  await expect(page.getByRole("region", { name: "PR view" })).toBeVisible();
  await inList(page, "#8 Issue 8").click();
  await page.getByRole("button", { name: "PRs of #7" }).click();
  await expect(pr).toHaveCount(0);

  await page.keyboard.press("Alt+ArrowLeft");
  await expect(page.getByRole("region", { name: "PR view" })).toBeVisible();
  await expect(pr).toBeFocused();
  await page.keyboard.press("ArrowLeft");
  await expect(inList(page, "#7 Issue 7")).toBeFocused();
  await expect(pr).toBeVisible();
  await page.keyboard.press("ArrowLeft");
  await expect(pr).toHaveCount(0);
  await page.keyboard.press("ArrowRight");

  await expect(pr).toBeVisible();
});

test("the Issue view starts at the top when the user opens it from the list", async ({ page }) => {
  const pane = await longIssue(page);
  await scrollTo(pane, 300);
  await inList(page, "#10 gh-7: Fix it").click();
  await expect(page.getByRole("region", { name: "PR view" })).toBeVisible();

  await inList(page, "#7 Issue 7").click();

  await expect(pane).toBeVisible();
  expect(await scrolled(pane)).toBe(0);
});

for (const duplicate of [false, true]) {
  test(`a footnote reference scrolls to its comment's footnote${duplicate ? " despite a repeated ID" : ""}`, async ({
    page,
  }) => {
    const body = duplicate
      ? '<p id="user-content-fn-1">A footnote in the description.</p>'
      : "<p>It crashes</p>";
    const paragraphs = "<p>Details of the crash</p>".repeat(60);
    const comment = `
        <p>A build failed.<sup><a href="#user-content-fn-1">1</a></sup></p>
        ${paragraphs}
        <ol><li id="user-content-fn-1">The debug build.</li></ol>`;
    await mockCore(page, { ...answers(""), issue: ok(view(body, comment)) });
    await page.goto("/");
    await inList(page, "#7 Issue 7").click();
    const footnote = page.getByText("The debug build.");
    await expect(footnote).not.toBeInViewport();

    await page.getByRole("link", { name: "1", exact: true }).click();

    await expect(footnote).toBeInViewport();
    expect(await callsOf(page, "openLink")).toBe(0);
  });
}

test("a link in a description leaves the window where it is", async ({ page }) => {
  await mockCore(page, answers('<p><a href="https://github.com/python/cpython">the code</a></p>'));
  await page.goto("/");
  const address = page.url();

  await page.getByRole("button", { name: "#7 Issue 7" }).click();
  await page.getByRole("link", { name: "the code" }).click();

  await expect(page.getByRole("region", { name: "Issue view" })).toContainText("the code");
  expect(page.url()).toBe(address);
});

test("a refresh or a base address in a description leaves the window where it is", async ({ page }) => {
  await mockCore(
    page,
    answers(
      '<meta http-equiv="refresh" content="0; url=/?moved">' +
        '<base href="https://github.com/elsewhere/"><p>Read this</p>',
    ),
  );
  await page.goto("/");
  const address = page.url();

  await page.getByRole("button", { name: "#7 Issue 7" }).click();
  await expect(page.getByRole("region", { name: "Issue view" })).toContainText("Read this");
  // A refresh of 0 seconds would have moved the page by the time it settles.
  await page.waitForLoadState("networkidle");

  expect(page.url()).toBe(address);
  expect(await page.evaluate(() => document.baseURI)).toBe(address);
});

test("the content security policy stops what a description tries to run or load", async ({ page }) => {
  await serveUnderTauriCsp(page);
  await mockCore(
    page,
    answers(
      '<img alt="handler" src="data:," onerror="window.ranFromDescription = true">' +
        '<img alt="remote" src="https://example.com/favicon.ico">',
    ),
  );
  const asked: string[] = [];
  page.on("request", (request) => {
    if (request.url().startsWith("https://")) asked.push(request.url());
  });
  await page.goto("/");

  await page.getByRole("button", { name: "#7 Issue 7" }).click();
  const remote = page.getByAltText("remote");
  await expect(remote).toBeAttached();
  await expect(page.getByAltText("handler")).toBeAttached();
  // Each image has had its chance to fail by the time the page settles.
  await page.waitForLoadState("networkidle");

  expect(await page.evaluate(() => "ranFromDescription" in window)).toBe(false);
  expect(asked).toEqual([]);
});

/** GitHub's image proxy, which its rendered HTML sends each third-party image through (#761). */
const camo = "https://camo.githubusercontent.com";
const codspeedDark = `${camo}/1790/636f6473706565642d6461726b`;
const codspeedLight = `${camo}/c88a/636f6473706565642d6c69676874`;
/** CodSpeed's button as GitHub renders it: a source for each side, each through camo. */
const codspeedButton =
  "<picture>" +
  `<source media="(prefers-color-scheme: dark)" srcset="${codspeedDark}" ` +
  'data-canonical-src="https://codspeed.io/pr-report/open-in-codspeed-dark.svg">' +
  `<source media="(prefers-color-scheme: light)" srcset="${codspeedLight}" ` +
  'data-canonical-src="https://codspeed.io/pr-report/open-in-codspeed-light.svg">' +
  `<img alt="Open in CodSpeed" src="${codspeedLight}" width="169" height="32" ` +
  'data-canonical-src="https://codspeed.io/pr-report/open-in-codspeed-light.svg">' +
  "</picture>";

/** Serves the page under Tauri's CSP, keeping what it refuses, and answers each image the policy's hosts
 * are asked for with a small picture. */
const serveImagesUnderCsp = async (page: Page) => {
  await watchCspViolations(page);
  await serveUnderTauriCsp(page);
  await page.route(
    (address) => imageHosts.includes(address.origin),
    (route) =>
      route.fulfill({
        contentType: "image/svg+xml",
        body: '<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"></svg>',
      }),
  );
};

/** The addresses the content security policy refused, each with the directive that refused it. */
const refused = async (page: Page) =>
  (await cspViolations(page)).map(({ directive, blocked }) => `${directive} ${blocked}`);

/** Whether the image `alt` names has loaded. */
const loaded = (page: Page, alt: string) =>
  page.getByAltText(alt).evaluate((image: HTMLImageElement) => image.complete && image.naturalWidth > 0);

test("a description shows the images GitHub's image hosts serve, and loads no other host's", async ({
  page,
}) => {
  const images = {
    "Dependabot compatibility score": `${camo}/f3d2/6465706`,
    ":shipit:": "https://github.githubassets.com/images/icons/emoji/shipit.png",
    "an older upload": "https://user-images.githubusercontent.com/1/2-a1b2.png",
    "an upload": "https://private-user-images.githubusercontent.com/1/3-c3d4.png?jwt=x",
    "a workflow's badge": "https://github.com/octo-org/octo-repo/actions/workflows/ci.yml/badge.svg",
    "a file of a Repository": "https://raw.githubusercontent.com/octo-org/octo-repo/main/docs/screen.png",
    "a Git LFS file": "https://media.githubusercontent.com/media/octo-org/octo-repo/0a1b/sprite.webp",
    "an avatar": "https://avatars.githubusercontent.com/u/1?v=4",
  };
  await serveImagesUnderCsp(page);
  await mockCore(
    page,
    answers(
      Object.entries(images)
        .map(([alt, address]) => `<p><img alt="${alt}" src="${address}"></p>`)
        .join("") +
        '<p><img alt="a stranger" src="https://codspeed.io/pr-report/open-in-codspeed-light.svg"></p>',
    ),
  );
  await page.goto("/");

  await page.getByRole("button", { name: "#7 Issue 7" }).click();
  for (const alt of Object.keys(images)) {
    await expect.poll(() => loaded(page, alt), alt).toBe(true);
  }
  await expect
    .poll(() => refused(page))
    .toEqual(["img-src https://codspeed.io/pr-report/open-in-codspeed-light.svg"]);
  expect(await loaded(page, "a stranger")).toBe(false);
});

test("CodSpeed's button shows the variant of the theme's side", async ({ page }) => {
  await serveImagesUnderCsp(page);
  await mockCore(page, answers(codspeedButton));
  // The window turns to the side of the theme in force, and the webview's media query with it.
  await page.emulateMedia({ colorScheme: "dark" });
  await page.goto("/");
  await page.getByRole("button", { name: "#7 Issue 7" }).click();
  const button = page.getByAltText("Open in CodSpeed");

  await expect.poll(() => loaded(page, "Open in CodSpeed")).toBe(true);
  await expect.poll(() => button.evaluate((image: HTMLImageElement) => image.currentSrc)).toBe(codspeedDark);

  await page.emulateMedia({ colorScheme: "light" });
  await expect.poll(() => button.evaluate((image: HTMLImageElement) => image.currentSrc)).toBe(codspeedLight);
  await expect.poll(() => loaded(page, "Open in CodSpeed")).toBe(true);
  expect(await refused(page)).toEqual([]);
});

test("a refresh that signs an upload's address afresh leaves the description as it was", async ({ page }) => {
  const upload = (signature: string) =>
    `https://private-user-images.githubusercontent.com/1/2-a1b2.png?jwt=${signature}`;
  const screenshot = (signature: string) =>
    `<details><summary>Steps</summary><a href="${upload(signature)}">` +
    `<img alt="a screenshot" src="${upload(signature)}"></a></details>`;
  await serveImagesUnderCsp(page);
  const fetched: string[] = [];
  page.on("request", (request) => {
    if (request.url().startsWith("https://private-user-images.")) fetched.push(request.url());
  });
  await mockCore(page, answers(screenshot("one")));
  await page.goto("/");
  await page.getByRole("button", { name: "#7 Issue 7" }).click();
  await page.getByText("Steps").click();
  const image = page.getByAltText("a screenshot");
  await expect.poll(() => loaded(page, "a screenshot")).toBe(true);
  await image.evaluate((drawn) => Object.assign(drawn, { drawnBefore: true }));

  await changeAnswer(page, "issue", ok(view(screenshot("two"))));
  // Listening from before the refresh, which would ask for the fresh address at once if it loaded it.
  const refetch = page.waitForRequest(upload("two"), { timeout: 1000 }).then(
    () => true,
    () => false,
  );
  await emitFromCore(page, "changed", { repository: "python/cpython", items: [7] });

  await expect(page.getByRole("link", { name: "a screenshot" })).toHaveAttribute("href", upload("two"));
  expect(await image.evaluate((shown) => "drawnBefore" in shown)).toBe(true);
  await expect(page.locator(".rendered details")).toHaveAttribute("open", "");
  expect(await refetch).toBe(false);
  expect(fetched).toEqual([upload("one")]);
});

test("the edges between the panes drag, a double-click resets one, and the list gives way first", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1200, height: 600 });
  await mockCore(page, answers("<p>It crashes</p>"));
  await page.goto("/");
  await page.getByRole("button", { name: "#7 Issue 7" }).click();
  const sidebar = page.getByRole("navigation", { name: "Sidebar" });
  const list = page.locator(".list");
  const pane = page.getByRole("region", { name: "Issue view" });
  const width = async (part: typeof list) => (await part.boundingBox())?.width ?? 0;
  await dragEdge(page.getByRole("separator", { name: "Sidebar width" }), 60);
  const even = await width(list);

  await dragEdge(page.getByRole("separator", { name: "Workbench width" }), 100);
  const dragged = [await width(sidebar), await width(list)];
  await page.setViewportSize({ width: 900, height: 600 });
  const narrow = [await width(list), await width(pane)];
  await page.setViewportSize({ width: 1200, height: 600 });
  await page.getByRole("separator", { name: "Workbench width" }).dblclick();

  expect(dragged).toEqual([260, Math.round(even) + 100]);
  expect(narrow[0]).toBeLessThan(dragged[1] ?? 0);
  expect(narrow[1]).toBeGreaterThanOrEqual(320);
  expect(Math.abs((await width(list)) - (await width(pane)))).toBeLessThan(2);
});

test("Ctrl+B and the palette hide the Sidebar, and the Issue list takes its room", async ({ page }) => {
  await page.setViewportSize({ width: 1200, height: 600 });
  await mockCore(page, answers("<p>It crashes</p>"));
  await page.goto("/");
  const sidebar = page.getByRole("navigation", { name: "Sidebar" });
  const edge = page.getByRole("separator", { name: "Sidebar width" });
  const list = page.locator(".list");
  const width = async () => (await list.boundingBox())?.width ?? 0;
  await expect(sidebar).toBeVisible();
  const shown = await width();

  await page.keyboard.press("ControlOrMeta+B");
  await expect(sidebar).toHaveCount(0);
  const hidden = await width();
  await expect(edge).toHaveCount(0);
  await palette(page, "Show Sidebar");
  await expect(sidebar).toBeVisible();
  const back = await width();
  await palette(page, "Hide Sidebar");
  await expect(sidebar).toHaveCount(0);
  await page.keyboard.press("ControlOrMeta+Shift+P");
  await page.keyboard.press("ControlOrMeta+B");
  await page.keyboard.press("Escape");

  expect(hidden).toBeGreaterThan(shown + 100);
  expect(back).toBe(shown);
  await expect(sidebar).toHaveCount(0);
});

test("Ctrl+Alt+B hides the Issue list, and the Detail pane takes its room and the focus", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1200, height: 600 });
  await mockCore(page, answers("<p>It crashes</p>"));
  await page.goto("/");
  await page.getByRole("button", { name: "#7 Issue 7" }).click();
  const pane = page.getByRole("region", { name: "Issue view" });
  const row = page.locator(".list").getByRole("button", { name: "#7 Issue 7" });
  const width = async () => (await pane.boundingBox())?.width ?? 0;
  await expect(pane).toBeVisible();
  const shown = await width();

  await page.keyboard.press("ControlOrMeta+Alt+B");
  await expect(row).toHaveCount(0);
  const hidden = await width();
  await expect(pane).toBeFocused();
  await page.keyboard.press("ControlOrMeta+Alt+B");

  expect(hidden).toBeGreaterThan(shown + 200);
  await expect(row).toBeFocused();
  expect(await width()).toBe(shown);
});

test("Ctrl+K Z shows only the Detail pane, and again brings back the layout", async ({ page }) => {
  await page.setViewportSize({ width: 1200, height: 600 });
  await mockCore(page, answers("<p>It crashes</p>"));
  await page.goto("/");
  await page.getByRole("button", { name: "#7 Issue 7" }).click();
  const pane = page.getByRole("region", { name: "Issue view" });
  const sidebar = page.getByRole("navigation", { name: "Sidebar" });
  const row = page.locator(".list").getByRole("button", { name: "#7 Issue 7" });
  const width = async () => (await pane.boundingBox())?.width ?? 0;
  await expect(pane).toBeVisible();
  const shown = await width();

  await page.keyboard.press("ControlOrMeta+K");
  await page.keyboard.press("Z");
  await expect(sidebar).toHaveCount(0);
  await expect(row).toHaveCount(0);
  await expect(pane).toBeFocused();
  const alone = await width();
  await page.keyboard.press("ControlOrMeta+K");
  await page.keyboard.press("Z");

  await expect(sidebar).toBeVisible();
  await expect(row).toBeFocused();
  expect(alone).toBeGreaterThan(shown + 400);
  await expect.poll(width).toBe(shown);
});

test("Reset Layout in the palette brings back both panes, with the focus on the open item's row", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1200, height: 600 });
  await mockCore(page, answers("<p>It crashes</p>"));
  await page.goto("/");
  await page.getByRole("button", { name: "#7 Issue 7" }).click();
  const sidebar = page.getByRole("navigation", { name: "Sidebar" });
  const row = page.locator(".list").getByRole("button", { name: "#7 Issue 7" });
  const list = page.locator(".list");
  const width = async () => (await list.boundingBox())?.width ?? 0;
  await expect(page.getByRole("region", { name: "Issue view" })).toBeVisible();
  const shown = await width();
  await dragEdge(page.getByRole("separator", { name: "Workbench width" }), 100);
  const dragged = await width();
  await page.keyboard.press("ControlOrMeta+B");
  await page.keyboard.press("ControlOrMeta+Alt+B");
  await expect(row).toHaveCount(0);

  await page.keyboard.press("ControlOrMeta+Shift+P");
  await page.getByRole("combobox", { name: "Command" }).fill(">Reset Layout");
  await page.keyboard.press("Enter");

  await expect(sidebar).toBeVisible();
  await expect(row).toBeFocused();
  expect(dragged).toBeGreaterThan(shown + 50);
  await expect.poll(width).toBe(shown);
});

test("the Octicons take the theme's state colours on either side", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "light" });
  await mockCore(page, { ...answers("<p>It crashes</p>"), themes: ok(themes) });
  await page.goto("/");
  await page.getByRole("button", { name: "#7 Issue 7" }).click();
  const pane = page.getByRole("region", { name: "Issue view" });
  const issue = pane.getByRole("img", { name: "Open issue" });
  const merged = pane.getByRole("img", { name: "Merged PR" }).first();
  const colors = async () => [
    await issue.evaluate((icon) => getComputedStyle(icon).color),
    await merged.evaluate((icon) => getComputedStyle(icon).color),
  ];
  await expect.poll(colors).toEqual(["rgb(26, 127, 55)", "rgb(130, 80, 223)"]);

  await page.emulateMedia({ colorScheme: "dark" });
  await expect.poll(colors).toEqual(["rgb(63, 185, 80)", "rgb(171, 125, 248)"]);
});
