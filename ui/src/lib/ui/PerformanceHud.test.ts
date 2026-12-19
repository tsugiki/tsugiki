import { fireEvent, render, screen, within } from "@testing-library/svelte";
import { expect, it, vi } from "vitest";
import { HudState, type StartupTimeline } from "$lib/state/hud.svelte";
import { testHud } from "$lib/testing/state";
import PerformanceHud from "./PerformanceHud.svelte";

function shownHud() {
  const core = {
    startupTimeline: () => Promise.resolve(null),
    recordMeasurement: vi.fn(() => Promise.resolve("Performance of Tsugiki 0.1.0 over 1.0 s")),
    recordMiss: () => Promise.resolve("a miss"),
  };
  const hud = testHud(core);
  hud.toggle();
  return { hud, core };
}

/** The value and the budget on the line named `name`, and whether it shows as a miss. */
function line(name: string) {
  const row = screen.getByRole("row", { name: new RegExp(`^${name}`) });
  const [value, budget] = within(row).getAllByRole("cell");
  return { value: value?.textContent, budget: budget?.textContent, missed: row.classList.contains("miss") };
}

it("shows a dash for what it hasn't measured yet", () => {
  const { hud } = shownHud();
  render(PerformanceHud, { hud, refreshing: false });
  expect(line("Start-up")).toEqual({ value: "—", budget: "1 s", missed: false });
  expect(line("View query")).toEqual({ value: "—", budget: "50 ms", missed: false });
});

it("shows each number against its budget, and marks a miss", () => {
  const { hud } = shownHud();
  hud.startup = 1240;
  hud.key = 12;
  hud.viewQuery = 31.25;
  hud.lastRefresh = 3;
  hud.frames = { count: 600, latest: 16.6, p95: 18, worst: 41, overLimit: 2 };
  render(PerformanceHud, { hud, refreshing: false });

  expect(line("Start-up")).toEqual({ value: "1240 ms", budget: "1 s", missed: true });
  expect(line("Key to frame")).toEqual({ value: "12.0 ms", budget: "25.0 ms", missed: false });
  expect(line("Frame, latest")).toEqual({ value: "16.6 ms", budget: "25 ms", missed: false });
  expect(line("Frame, p95")).toEqual({ value: "18.0 ms", budget: "25 ms", missed: false });
  expect(line("Frame, worst")).toEqual({ value: "41.0 ms", budget: "25 ms", missed: true });
  expect(line("Frames over 25 ms")).toEqual({ value: "2 of 600", budget: "none", missed: true });
  expect(line("Dropped in last refresh")).toEqual({ value: "3", budget: "none", missed: true });
  expect(line("View query")).toEqual({ value: "31.3 ms", budget: "50 ms", missed: false });
});

it("expands Start-up after start-up completed while hidden, showing the retained timings", async () => {
  let now = 0;
  const core = {
    startupTimeline: () => {
      now = 210;
      return Promise.resolve<StartupTimeline>({
        running_ms: 400,
        window: { start_ms: 0, duration_ms: 100 },
        core_database: { start_ms: 100, duration_ms: 150 },
      });
    },
    recordMeasurement: vi.fn(() => Promise.resolve("Performance of Tsugiki 0.1.0 over 1.0 s")),
    recordMiss: vi.fn(() => Promise.resolve("a miss")),
  };
  const hud = new HudState(
    {
      now: () => now,
      requestFrame: () => 1,
      cancelFrame: () => {},
      afterPaint: (callback) => {
        callback();
      },
      navigation: () => ({ startTime: 0, responseEnd: 40 }),
    },
    core,
  );
  now = 10;
  hud.homeRequested();
  now = 20;
  hud.homeReplied();
  now = 25;
  hud.listenersStarted();
  now = 30;
  hud.listenersRegistered();
  now = 40;
  await hud.timedWorkbench(
    () => {
      now = 60;
      return Promise.resolve("superseded");
    },
    () => {},
  );
  now = 70;
  await hud.timedWorkbench(
    () => {
      now = 110;
      return Promise.resolve("shown");
    },
    (query) => hud.workbenchShown(query),
  );
  now = 200;
  await hud.markUsable();
  expect(hud.visible).toBe(false);

  hud.toggle();
  render(PerformanceHud, { hud, refreshing: false });
  expect(line("Start-up")).toEqual({ value: "395 ms", budget: "1 s", missed: false });
  expect(screen.queryByText(/^Webview navigation/)).toBeNull();
  await fireEvent.click(screen.getByRole("button", { name: "Start-up" }));
  const details = [
    "Window and webview setup started at 0.0 ms and took 100.0 ms",
    "Core and database readiness started at 100.0 ms and took 150.0 ms",
    "Window shown to home request started at 100.0 ms and took 105.0 ms",
    "Webview navigation started at 195.0 ms and took 40.0 ms",
    "Home request started at 205.0 ms and took 10.0 ms",
    "Home reply to Workbench listeners started at 215.0 ms and took 5.0 ms",
    "Workbench listener registration started at 220.0 ms and took 5.0 ms",
    "Workbench listeners to first request started at 225.0 ms and took 10.0 ms",
    "First Workbench request at 235.0 ms",
    "First Workbench query started at 265.0 ms and took 40.0 ms",
    "Rows to a usable Workbench started at 305.0 ms and took 90.0 ms",
  ];
  expect(screen.getAllByRole("listitem").map((item) => item.textContent)).toEqual(details);
});

it("expands Start-up with no phases before start-up and only the phases it has", async () => {
  const { hud } = shownHud();
  render(PerformanceHud, { hud, refreshing: false });
  await fireEvent.click(screen.getByRole("button", { name: "Start-up" }));
  expect(screen.queryAllByRole("listitem")).toHaveLength(0);
  hud.startupBreakdown = {
    window: { start_ms: 0, duration_ms: 100 },
    core_database: { start_ms: 100, duration_ms: 150 },
    first_query: { start_ms: 250, duration_ms: 40 },
    render: { start_ms: 290, duration_ms: 110 },
  };
  await Promise.resolve();
  expect(screen.getByText("Window and webview setup started at 0.0 ms and took 100.0 ms")).toBeTruthy();
  expect(screen.getByText("Core and database readiness started at 100.0 ms and took 150.0 ms")).toBeTruthy();
  expect(screen.getByText("First Workbench query started at 250.0 ms and took 40.0 ms")).toBeTruthy();
  expect(screen.getByText("Rows to a usable Workbench started at 290.0 ms and took 110.0 ms")).toBeTruthy();
  expect(screen.queryByText(/^Webview navigation/)).toBeNull();
  expect(screen.queryByText(/^First Workbench request/)).toBeNull();
});

it("tells the HUD when a background refresh starts and ends", async () => {
  const { hud } = shownHud();
  const refreshing = vi.spyOn(hud, "refreshing");
  const { rerender } = render(PerformanceHud, { hud, refreshing: true });
  expect(refreshing).toHaveBeenLastCalledWith(true);
  await rerender({ hud, refreshing: false });
  expect(refreshing).toHaveBeenLastCalledWith(false);
});

it("records, and shows the line it wrote to the log", async () => {
  const { hud, core } = shownHud();
  render(PerformanceHud, { hud, refreshing: false });
  await fireEvent.click(screen.getByRole("button", { name: "Start recording" }));
  await fireEvent.click(screen.getByRole("button", { name: "Stop recording" }));
  expect(core.recordMeasurement).toHaveBeenCalledOnce();
  expect((await screen.findByText(/^Written to tsugiki\.log/)).textContent).toBe(
    "Written to tsugiki.log: Performance of Tsugiki 0.1.0 over 1.0 s",
  );
});

it("says what went wrong", () => {
  const { hud } = shownHud();
  hud.error = "Error: no log";
  render(PerformanceHud, { hud, refreshing: false });
  expect(screen.getByRole("alert").textContent).toBe("Error: no log");
});

it("shows the last Issue opened, from the database and from GitHub", async () => {
  const { hud } = shownHud();
  hud.item = { stage: "github", kind: "issue", number: 1234, fromDatabase: 240 };
  render(PerformanceHud, { hud, refreshing: false });
  expect(line("Issue #1234 from the database")).toEqual({
    value: "240.0 ms",
    budget: "200 ms",
    missed: true,
  });
  expect(line("Issue #1234 from GitHub")).toEqual({
    value: "waiting",
    budget: "none set",
    missed: false,
  });
  hud.item = { stage: "read", kind: "issue", number: 1234, fromDatabase: 12, fromGitHub: 640 };
  await Promise.resolve();
  expect(line("Issue #1234 from the database")).toEqual({
    value: "12.0 ms",
    budget: "200 ms",
    missed: false,
  });
  expect(line("Issue #1234 from GitHub").value).toBe("640.0 ms");
});

it("shows the last PR opened as a PR, at both its stages", async () => {
  const { hud } = shownHud();
  hud.item = { stage: "github", kind: "pull_request", number: 12, fromDatabase: 240 };
  render(PerformanceHud, { hud, refreshing: false });
  expect(line("PR #12 from the database")).toEqual({
    value: "240.0 ms",
    budget: "200 ms",
    missed: true,
  });
  expect(line("PR #12 from GitHub")).toEqual({
    value: "waiting",
    budget: "none set",
    missed: false,
  });
});

it("says when the database held the item's text, and before one opens", async () => {
  const { hud } = shownHud();
  render(PerformanceHud, { hud, refreshing: false });
  expect(line("Item from the database").value).toBe("—");
  expect(line("Item from GitHub").value).toBe("—");
  hud.item = { stage: "database", kind: "issue", number: 1 };
  await Promise.resolve();
  expect(line("Issue #1 from the database").value).toBe("waiting");
  hud.item = { stage: "held", kind: "issue", number: 1, fromDatabase: 5 };
  await Promise.resolve();
  expect(line("Issue #1 from GitHub").value).toBe("held");
});

it("shows the last long frame, how long ago it was, and its cause", async () => {
  const { hud } = shownHud();
  render(PerformanceHud, { hud, refreshing: false });
  expect(screen.queryByText(/^Last long frame/)).toBeNull();
  hud.longFrame = { end: 1000, duration: 40.1, cause: { kind: "click" } };
  hud.now = 4400;
  await Promise.resolve();
  expect(screen.getByText(/^Last long frame/).textContent).toBe(
    "Last long frame: 40.1 ms, 3 s ago, after a click",
  );
});

it("shows the last jump in a diff, and how long its rows showed plain", async () => {
  const { hud } = shownHud();
  render(PerformanceHud, { hud, refreshing: false });
  expect(line("Jump in a diff")).toEqual({ value: "—", budget: "100 ms", missed: false });
  hud.jump = { rows: 42, spans: 42 };
  await Promise.resolve();
  expect(line("Jump in a diff")).toEqual({ value: "42.0 ms", budget: "100 ms", missed: false });
  hud.jump = { rows: 120, spans: null };
  await Promise.resolve();
  expect(line("Jump in a diff")).toEqual({ value: "120.0 ms, plain so far", budget: "100 ms", missed: true });
  hud.jump = { rows: 60, spans: 140 };
  await Promise.resolve();
  expect(line("Jump in a diff").value).toBe("60.0 ms, plain until 140.0 ms");
});
