import { expect, type Page, test } from "@playwright/test";
import type { IssueView_Serialize as IssueView } from "../src/lib/data/bindings.ts";
import {
  done,
  listedIssue,
  loadedSettings,
  OCTOCAT_ONLINE,
  ok,
  workbenchPage,
} from "../src/lib/testing/fixtures.ts";
import { home, issueView, repository } from "./fixtures.ts";
import { changeAnswer, type CoreAnswers, emitFromCore, mockCore } from "./mock-core.ts";

const core: CoreAnswers = {
  home,
  workbench: workbenchPage([]),
  timeRunning: 640,
  startupTimeline: {
    running_ms: 640,
    window: { start_ms: 0, duration_ms: 100 },
    core_database: { start_ms: 100, duration_ms: 150 },
  },
  recordMeasurement: "Performance of Tsugiki 0.1.0 over 1.0 s: frame p95 16.7 ms",
};

const hud = (page: Page) => page.getByRole("complementary", { name: "Performance HUD" });

/** The value on the HUD's line named `name`. */
const value = (page: Page, name: string) =>
  hud(page)
    .getByRole("row", { name: new RegExp(`^${name}`) })
    .getByRole("cell")
    .first();

async function openApp(page: Page): Promise<void> {
  await mockCore(page, core);
  await page.goto("/");
  await expect(page.getByText(/Nothing here yet/)).toBeVisible();
}

test("Ctrl+Shift+H shows the performance HUD, and its numbers move", async ({ page }) => {
  await openApp(page);
  await expect(hud(page)).toHaveCount(0);

  await page.keyboard.press("ControlOrMeta+Shift+H");

  await expect(hud(page)).toBeVisible();
  // The HUD takes half the round trip of the startup_timeline call off the core's 640 ms, and on a slow
  // runner that call takes a few ms.
  await expect(value(page, "Start-up")).toHaveText(/^(6[0-3]\d|640) ms$/);
  await expect(value(page, "View query")).toHaveText(/^\d+\.\d ms$/);
  await expect(value(page, "Frame, latest")).toHaveText(/^\d+\.\d ms$/);
  const frames = value(page, "Frames over");
  const counted = await frames.textContent();
  await expect(frames).not.toHaveText(counted ?? "");
  await page.keyboard.press("j");
  await expect(value(page, "Key to frame")).toHaveText(/^\d+\.\d ms$/);

  await page.keyboard.press("ControlOrMeta+Shift+H");
  await expect(hud(page)).toHaveCount(0);
});

test("the palette shows and hides the performance HUD", async ({ page }) => {
  await openApp(page);
  await page.keyboard.press("ControlOrMeta+Shift+P");
  // The box opens with `>` typed, which marks the commands, and `fill` replaces it.
  await page.getByRole("combobox", { name: "Command" }).fill(">hud");
  await page.keyboard.press("Enter");
  await expect(hud(page)).toBeVisible();

  await page.keyboard.press("ControlOrMeta+Shift+P");
  await page.getByRole("option", { name: "Hide performance HUD" }).click();
  await expect(hud(page)).toHaveCount(0);
});

test("the HUD follows a status bar that wraps as the window narrows", async ({ page }) => {
  const message =
    "settings.toml, line 3: expected a value for the path of the directory that holds the local mirrors";
  await page.setViewportSize({ width: 1000, height: 720 });
  await mockCore(page, {
    ...core,
    status: OCTOCAT_ONLINE,
    settings: { ...loadedSettings(), problems: [message] },
  });
  await page.goto("/");
  const status = page.getByRole("status").filter({ hasText: message });
  await expect(status).toBeVisible();
  await page.keyboard.press("ControlOrMeta+Shift+H");
  await expect(hud(page)).toBeVisible();
  // One line at 1000px: the number of distinct line tops the text occupies. One range box comes back per
  // text run, so rect count alone reads several on one line. The count needs no height bound, which a
  // system font's line-height could exceed.
  const lines = await status.evaluate((element) => {
    const range = document.createRange();
    range.selectNodeContents(element);
    return new Set([...range.getClientRects()].map((rect) => Math.round(rect.top))).size;
  });
  expect(lines, "the status is one line at 1000px").toBe(1);
  const singleLine = await status.evaluate((element) => element.getBoundingClientRect().height);

  // The width at which the status wraps to a second line depends on the system font's widths, and the
  // narrowest font in CI needed a narrower window than this test's 560px (#1419). So narrow step by
  // step until the bar does wrap, and require that it does. The floor keeps the 360px HUD panel, pinned
  // 8px from the right edge, inside the window, where its y-only position poll below reads it.
  const floor = 368;
  let wrapped = false;
  let lastWidth = 560;
  let lastHeight = singleLine;
  for (let width = 560; width >= floor && !wrapped; width -= 20) {
    lastWidth = width;
    await page.setViewportSize({ width, height: 720 });
    lastHeight = await status.evaluate((element) => element.getBoundingClientRect().height);
    wrapped = lastHeight > singleLine + 10;
  }
  if (!wrapped) {
    // A resize can land after the read above in WebKit, so poll once more at the floor. The poll tests
    // the same reading it records: the height that clears the threshold is the height reported below.
    wrapped = await expect
      .poll(async () => {
        lastHeight = await status.evaluate((element) => element.getBoundingClientRect().height);
        return lastHeight > singleLine + 10;
      })
      .toBe(true)
      .then(() => true);
  }
  expect(
    wrapped,
    `the status wrapped by ${lastWidth}px (${singleLine}px one line, ${lastHeight}px after)`,
  ).toBe(true);
  await expect
    .poll(async () => {
      // The bar the HUD sits above, whose top the status line sits below its divider and padding (#1317).
      const barTop = (await page.locator(".bar").boundingBox())?.y;
      const panel = await hud(page).boundingBox();
      return barTop !== undefined && panel ? Math.abs(barTop - panel.y - panel.height - 8) : Infinity;
    })
    .toBeLessThanOrEqual(0.5);
});

test("a recording says the line it wrote to the log", async ({ page }) => {
  await openApp(page);
  await page.keyboard.press("ControlOrMeta+Shift+H");
  const start = hud(page).getByRole("button", { name: "Start recording" });
  await start.click();
  const clicked = await hud(page).getByRole("button", { name: "Stop recording" }).boundingBox();
  await hud(page).getByRole("button", { name: "Stop recording" }).click();
  await expect(hud(page).getByText(/^Written to tsugiki\.log/)).toHaveText(
    "Written to tsugiki.log: Performance of Tsugiki 0.1.0 over 1.0 s: frame p95 16.7 ms",
  );
  // The line goes above the button, so the next click finds the button where the last one did. Its label is a
  // letter longer than Stop's.
  expect(await start.boundingBox()).toMatchObject({ x: clicked?.x, y: clicked?.y });
});

test("the recording button stays put when a line about a long frame shows", async ({ page }) => {
  await openApp(page);
  await page.keyboard.press("ControlOrMeta+Shift+H");
  const button = hud(page).getByRole("button", { name: "Start recording" });
  await expect(button).toBeVisible();
  const before = await button.boundingBox();

  // A frame of 150 ms is over the budget, so the HUD adds a line that names it. A HUD that widened for that
  // line moved the button out from under a click (#232). Chromium measures the frame in whole vsyncs, so
  // shorter, and the HUD's own first frame is long too, but not this long. A later long frame can take over
  // the line.
  await page.evaluate(
    () =>
      new Promise<void>((resolve) => {
        requestAnimationFrame(() => {
          const end = performance.now() + 150;
          while (performance.now() < end);
          resolve();
        });
      }),
  );
  await expect(value(page, "Frame, worst")).toHaveText(/^\d{3,}\.\d ms$/);
  await expect(hud(page).getByText(/^Last long frame/)).toBeVisible();
  expect(await button.boundingBox()).toEqual(before);
});

test("the HUD times an Issue whose text comes from GitHub", async ({ page }) => {
  const listed = listedIssue(7, { people: ["issue-author"] });
  const unread: IssueView = issueView;
  await mockCore(page, {
    ...core,
    workbench: workbenchPage([listed]),
    openIssue: done,
    issue: ok(unread),
  });
  await page.goto("/");
  const listedButton = page.getByRole("button", { name: "#7 Issue 7" });
  await expect(listedButton).toBeVisible();
  await page.keyboard.press("ControlOrMeta+Shift+H");
  await listedButton.click();

  await expect(value(page, "Issue #7 from the database")).toHaveText(/^\d+\.\d ms$/);
  await expect(value(page, "Issue #7 from GitHub")).toHaveText("waiting");

  const content = {
    body: "",
    can_edit: false,
    body_html: "<p>It crashes</p>",
    comments: [],
    earlier_comments: 0,
    events: [],
    earlier_events: 0,
    opened_at: null,
  };
  await changeAnswer(page, "issue", ok({ ...unread, content }));
  await emitFromCore(page, "changed", { repository: repository.name, items: [7] });
  await expect(value(page, "Issue #7 from GitHub")).toHaveText(/^\d+\.\d ms$/);
});
