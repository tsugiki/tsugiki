import { describe, expect, it, vi } from "vitest";
import type { Miss, StartupTimeline } from "$lib/data/bindings";
import { keydown } from "$lib/testing/helpers";
import { browserClock, HudState, type NavigationTiming } from "./hud.svelte";

/** The native timeline a launch reports, at `running_ms`. */
const timeline = (running_ms: number): StartupTimeline => ({
  running_ms,
  window: { start_ms: 0, duration_ms: 100 },
  core_database: { start_ms: 100, duration_ms: 150 },
});

/** A clock the test moves by hand, and frames that come only when the test draws one. */
function harness() {
  let now = 0;
  let navigation: NavigationTiming | undefined;
  const waiting = new Map<number, (time: number) => void>();
  let handles = 0;
  const clock = {
    now: () => now,
    requestFrame: vi.fn((callback: (time: number) => void) => {
      handles += 1;
      waiting.set(handles, callback);
      return handles;
    }),
    cancelFrame: vi.fn((handle: number) => {
      waiting.delete(handle);
    }),
    afterPaint: vi.fn((callback: () => void) => {
      callback();
    }),
    navigation: vi.fn(() => navigation),
  };
  const core = {
    startupTimeline: vi.fn(() => Promise.resolve<StartupTimeline | null>(timeline(640))),
    recordMeasurement: vi.fn(() => Promise.resolve("the line")),
    recordMiss: vi.fn<(miss: Miss) => Promise<string>>(() => Promise.resolve("the line")),
  };
  const hud = new HudState(clock, core);
  /** Draws a frame at `time`, if the HUD asked for one. */
  const frame = (time: number) => {
    now = time;
    const [handle, callback] = [...waiting][0] ?? [];
    if (handle === undefined || callback === undefined) return;
    waiting.delete(handle);
    callback(time);
  };
  /** Draws frames `every` ms apart up to `until`, after the last one drawn. */
  const frames = (from: number, until: number, every: number) => {
    for (let time = from; time <= until; time += every) frame(time);
  };
  return {
    hud,
    clock,
    core,
    frame,
    frames,
    waiting,
    setNow: (time: number) => {
      now = time;
    },
    setNavigation: (entry: NavigationTiming | undefined) => {
      navigation = entry;
    },
  };
}

describe("showing and hiding", () => {
  it("starts hidden, and asks for no frame until it is shown", () => {
    const { hud, clock } = harness();
    expect(hud.visible).toBe(false);
    expect(clock.requestFrame).not.toHaveBeenCalled();
  });

  it("asks for frames while it shows, and stops when hidden", () => {
    const { hud, frames, waiting } = harness();
    hud.toggle();
    expect(hud.visible).toBe(true);
    frames(0, 100, 16);
    expect(waiting.size).toBe(1);
    hud.toggle();
    expect(hud.visible).toBe(false);
    expect(waiting.size).toBe(0);
  });
});

describe("frames", () => {
  it("shows the last 10 s of frames, a few times a second", () => {
    const { hud, frames, frame } = harness();
    hud.toggle();
    frames(0, 240, 16);
    expect(hud.frames).toBeUndefined();
    frame(256);
    expect(hud.frames).toMatchObject({ latest: 16, worst: 16, overLimit: 0 });
    frame(296);
    frames(312, 12_000, 16);
    expect(hud.frames?.worst).toBe(16);
  });

  it("doesn't count the time the window was hidden as a frame", () => {
    const { hud, frames, frame } = harness();
    hud.toggle();
    frames(0, 256, 16);
    document.dispatchEvent(new Event("visibilitychange"));
    frames(5000, 5240, 16);
    frame(5300);
    expect(hud.frames?.worst).toBe(60);
  });
});

describe("keys", () => {
  it("times a key to the frame after it", () => {
    const { hud, frame, setNow } = harness();
    hud.toggle();
    frame(0);
    hud.keyPressed(3);
    setNow(12);
    hud.keyPressed(5);
    frame(16.5);
    expect(hud.key).toBe(13.5);
  });

  it("stops the clock once the key's frame has painted", () => {
    const { hud, clock, frame, setNow } = harness();
    let painted = () => {};
    clock.afterPaint.mockImplementation((callback: () => void) => {
      painted = callback;
    });
    hud.toggle();
    frame(0);
    hud.keyPressed(4);
    frame(16);
    expect(hud.key).toBeUndefined();
    setNow(30);
    painted();
    expect(hud.key).toBe(26);
  });

  it("takes no key while hidden", () => {
    const { hud, frame } = harness();
    hud.keyPressed(3);
    hud.toggle();
    frame(16);
    frame(32);
    expect(hud.key).toBeUndefined();
  });

  it("listens for keys only while it shows", () => {
    const { hud, frame } = harness();
    const press = () => window.dispatchEvent(keydown({ key: "j" }));
    press();
    hud.toggle();
    frame(0);
    expect(hud.key).toBeUndefined();
    press();
    frame(16);
    expect(hud.key).toBeTypeOf("number");
    hud.toggle();
    press();
    hud.toggle();
    frame(32);
    frame(48);
    expect(hud.key).toBeUndefined();
  });
});

describe("view queries", () => {
  it("times what the window waited for, even while hidden", async () => {
    const { hud, setNow } = harness();
    setNow(100);
    const answer = hud.timed(
      () =>
        new Promise<string>((resolve) => {
          setNow(131);
          resolve("rows");
        }),
    );
    expect(await answer).toBe("rows");
    expect(hud.viewQuery).toBe(31);
  });

  it("times a query that failed", async () => {
    const { hud, setNow } = harness();
    setNow(10);
    const failing = hud.timed(
      () =>
        new Promise((_, reject) => {
          setNow(20);
          reject(new Error("no database"));
        }),
    );
    await expect(failing).rejects.toThrow("no database");
    expect(hud.viewQuery).toBe(10);
  });
});

describe("start-up", () => {
  it("asks the core for its timeline once the Workbench is usable, and only the first time", async () => {
    const { hud, core, setNow } = harness();
    setNow(100);
    core.startupTimeline.mockImplementationOnce(() => {
      setNow(110);
      return Promise.resolve(timeline(640));
    });
    await hud.markUsable();
    expect(hud.startup).toBe(635);
    await hud.markUsable();
    expect(hud.startup).toBe(635);
    expect(core.startupTimeline).toHaveBeenCalledOnce();
  });

  it("puts the first Workbench query and render on the native timeline", async () => {
    const { hud, core, setNow } = harness();
    setNow(100);
    await hud.timedWorkbench(
      () => {
        setNow(140);
        return Promise.resolve("rows");
      },
      (query) => hud.workbenchShown(query),
    );
    await hud.timedWorkbench(
      () => {
        setNow(180);
        return Promise.resolve("rows");
      },
      (query) => hud.workbenchShown(query),
    );
    setNow(400);
    core.startupTimeline.mockImplementationOnce(() => {
      setNow(410);
      return Promise.resolve(timeline(1_000));
    });
    await hud.markUsable();
    expect(hud.startup).toBe(995);
    expect(core.recordMiss).toHaveBeenCalledExactlyOnceWith({
      kind: "startup",
      ms: 995,
      breakdown: {
        window: { start_ms: 0, duration_ms: 100 },
        core_database: { start_ms: 100, duration_ms: 150 },
        first_query: { start_ms: 695, duration_ms: 40 },
        render: { start_ms: 735, duration_ms: 260 },
      },
    });
  });

  it("leaves a Workbench query the Workbench discards out of the start-up breakdown", async () => {
    const { hud, core, setNow } = harness();
    setNow(100);
    await hud.timedWorkbench(
      () => {
        setNow(140);
        return Promise.resolve("discarded");
      },
      () => {},
    );
    setNow(160);
    await hud.timedWorkbench(
      () => {
        setNow(200);
        return Promise.resolve("shown");
      },
      (query) => hud.workbenchShown(query),
    );
    setNow(400);
    core.startupTimeline.mockImplementationOnce(() => {
      setNow(410);
      return Promise.resolve(timeline(1_000));
    });
    await hud.markUsable();
    expect(core.recordMiss).toHaveBeenCalledExactlyOnceWith({
      kind: "startup",
      ms: 995,
      breakdown: {
        window: { start_ms: 0, duration_ms: 100 },
        core_database: { start_ms: 100, duration_ms: 150 },
        first_query: { start_ms: 755, duration_ms: 40 },
        render: { start_ms: 795, duration_ms: 200 },
        first_request_ms: 695,
      },
    });
  });

  it("puts the webview's start-up spans on the native timeline, keeping overlapping offsets", async () => {
    const { hud, core, setNow, setNavigation } = harness();
    setNavigation({ startTime: 0, responseEnd: 100 });
    setNow(180);
    hud.homeRequested();
    setNow(196);
    hud.homeReplied();
    setNow(221);
    hud.listenersStarted();
    setNow(230);
    hud.listenersRegistered();
    setNow(238.5);
    await hud.timedWorkbench(
      () => {
        setNow(268.5);
        return Promise.resolve("rows");
      },
      (query) => hud.workbenchShown(query),
    );
    setNow(400);
    core.startupTimeline.mockImplementationOnce(() => {
      setNow(410);
      return Promise.resolve(timeline(455));
    });
    await hud.markUsable();

    const breakdown = {
      window: { start_ms: 0, duration_ms: 100 },
      core_database: { start_ms: 100, duration_ms: 150 },
      first_query: { start_ms: 288.5, duration_ms: 30 },
      render: { start_ms: 318.5, duration_ms: 131.5 },
      webview_navigation: { start_ms: 50, duration_ms: 100 },
      window_shown_to_home_request: { start_ms: 100, duration_ms: 130 },
      home_request: { start_ms: 230, duration_ms: 16 },
      home_reply_to_listeners: { start_ms: 246, duration_ms: 25 },
      workbench_listener_registration: { start_ms: 271, duration_ms: 9 },
      workbench_listeners_to_first_request: { start_ms: 280, duration_ms: 8.5 },
    };
    expect(hud.startup).toBe(450);
    expect(hud.startupBreakdown).toEqual(breakdown);
    expect(core.recordMiss).toHaveBeenCalledExactlyOnceWith({
      kind: "startup",
      ms: 450,
      breakdown,
    });
    expect(hud.startupBreakdown).toBe(
      (core.recordMiss.mock.calls[0]?.[0] as Extract<Miss, { kind: "startup" }>).breakdown,
    );
  });

  it("keeps the first home and listener timestamps when they are recorded again", async () => {
    const { hud, core, setNow } = harness();
    setNow(10);
    hud.homeRequested();
    setNow(15);
    hud.homeReplied();
    setNow(20);
    hud.listenersStarted();
    setNow(25);
    hud.listenersRegistered();
    setNow(30);
    hud.homeRequested();
    setNow(40);
    hud.homeReplied();
    setNow(50);
    hud.listenersStarted();
    setNow(60);
    hud.listenersRegistered();
    await hud.timedWorkbench(
      () => {
        setNow(70);
        return Promise.resolve("rows");
      },
      (query) => hud.workbenchShown(query),
    );
    setNow(100);
    core.startupTimeline.mockImplementationOnce(() => {
      setNow(110);
      return Promise.resolve(timeline(305));
    });
    await hud.markUsable();
    expect(hud.startupBreakdown?.home_request).toEqual({ start_ms: 210, duration_ms: 5 });
    expect(hud.startupBreakdown?.workbench_listener_registration).toEqual({
      start_ms: 220,
      duration_ms: 5,
    });
  });

  it("omits the spans whose endpoints it doesn't have", async () => {
    const { hud, core, setNow, setNavigation } = harness();
    setNavigation({ startTime: 0, responseEnd: 100 });
    setNow(160);
    hud.homeRequested();
    setNow(200);
    await hud.timedWorkbench(
      () => {
        setNow(210);
        return Promise.resolve("rows");
      },
      (query) => hud.workbenchShown(query),
    );
    setNow(400);
    core.startupTimeline.mockImplementationOnce(() => {
      setNow(410);
      return Promise.resolve(timeline(455));
    });
    await hud.markUsable();
    const breakdown = hud.startupBreakdown;
    expect(breakdown?.window_shown_to_home_request).toEqual({ start_ms: 100, duration_ms: 110 });
    expect(breakdown).not.toHaveProperty("home_request");
    expect(breakdown).not.toHaveProperty("home_reply_to_listeners");
    expect(breakdown).not.toHaveProperty("workbench_listener_registration");
    expect(breakdown).not.toHaveProperty("workbench_listeners_to_first_request");
    expect(breakdown).not.toHaveProperty("first_request_ms");
  });

  it("omits the navigation span when its entry or an endpoint is unavailable", async () => {
    const entries = [
      undefined,
      { startTime: 0, responseEnd: 0 },
      { startTime: Number.NaN, responseEnd: 50 },
      { startTime: 0, responseEnd: Number.NaN },
    ];
    for (const entry of entries) {
      const { hud, core, setNow, setNavigation } = harness();
      setNavigation(entry);
      setNow(100);
      await hud.timedWorkbench(
        () => {
          setNow(120);
          return Promise.resolve("rows");
        },
        (query) => hud.workbenchShown(query),
      );
      setNow(200);
      core.startupTimeline.mockImplementationOnce(() => {
        setNow(210);
        return Promise.resolve(timeline(400));
      });
      await hud.markUsable();
      expect(hud.startupBreakdown).not.toHaveProperty("webview_navigation");
    }
  });

  it("keeps the first request offset when a later query's answer is shown", async () => {
    const { hud, core, setNow } = harness();
    setNow(100);
    await hud.timedWorkbench(
      () => {
        setNow(130);
        return Promise.resolve("superseded");
      },
      () => {},
    );
    setNow(150);
    await hud.timedWorkbench(
      () => {
        setNow(190);
        return Promise.resolve("shown");
      },
      (query) => hud.workbenchShown(query),
    );
    setNow(300);
    core.startupTimeline.mockImplementationOnce(() => {
      setNow(310);
      return Promise.resolve(timeline(700));
    });
    await hud.markUsable();
    expect(core.recordMiss).toHaveBeenCalledExactlyOnceWith({
      kind: "startup",
      ms: 695,
      breakdown: {
        window: { start_ms: 0, duration_ms: 100 },
        core_database: { start_ms: 100, duration_ms: 150 },
        first_query: { start_ms: 545, duration_ms: 40 },
        render: { start_ms: 585, duration_ms: 110 },
        first_request_ms: 495,
      },
    });
  });

  it("has no start-up time when the core can't say", async () => {
    const { hud, core } = harness();
    core.startupTimeline.mockResolvedValueOnce(null);
    await hud.markUsable();
    expect(hud.startup).toBeUndefined();
  });

  it("has no start-up time for a run that opened on something else", async () => {
    const { hud, core } = harness();
    hud.skipStartup();
    await hud.markUsable();
    expect(hud.startup).toBeUndefined();
    expect(core.startupTimeline).not.toHaveBeenCalled();
  });

  it("says why it has no start-up time", async () => {
    const { hud, core } = harness();
    core.startupTimeline.mockRejectedValueOnce(new Error("no core"));
    await hud.markUsable();
    expect(hud.startup).toBeUndefined();
    expect(hud.error).toBe("Error: no core");
  });
});

describe("background refreshes", () => {
  it("counts the frames dropped during a refresh", () => {
    const { hud, frames, frame } = harness();
    hud.toggle();
    hud.refreshing(false);
    frames(0, 320, 16);
    hud.refreshing(true);
    frame(368);
    frame(384);
    hud.refreshing(false);
    frame(400);
    frame(448);
    expect(hud.lastRefresh).toBe(2);
  });

  it("doesn't count a refresh it didn't see start", () => {
    const { hud, frames, frame } = harness();
    hud.refreshing(false);
    hud.refreshing(true);
    hud.toggle();
    hud.refreshing(true);
    frames(0, 320, 16);
    frame(368);
    hud.refreshing(false);
    expect(hud.lastRefresh).toBeUndefined();
  });

  it("doesn't count a refresh that ends after it hid", () => {
    const { hud, frames, frame } = harness();
    hud.toggle();
    hud.refreshing(false);
    hud.refreshing(true);
    frames(0, 320, 16);
    frame(368);
    hud.toggle();
    hud.refreshing(false);
    expect(hud.lastRefresh).toBeUndefined();
  });
});

describe("recording", () => {
  it("writes what it measured between Start and Stop to the log", async () => {
    const { hud, core, frames, frame, setNow } = harness();
    await hud.markUsable();
    hud.toggle();
    frames(0, 320, 16);
    hud.start();
    expect(hud.recording).toBe(true);
    frame(336);
    frame(376);
    hud.keyPressed(370);
    frame(392);
    await hud.timed(() => Promise.resolve());
    await hud.timed(() => {
      setNow(422);
      return Promise.resolve();
    });
    hud.refreshing(false);
    hud.refreshing(true);
    frame(440);
    hud.refreshing(false);
    setNow(1320);
    await hud.stop();

    expect(hud.recording).toBe(false);
    expect(core.recordMeasurement).toHaveBeenCalledWith({
      seconds: 1,
      frames: { count: 4, p95_ms: 48, worst_ms: 48, limit_ms: 25, over_limit: 2 },
      startup_ms: 640,
      keys: { count: 1, worst_ms: 22 },
      view_queries: { count: 2, worst_ms: 30 },
      refreshes: { count: 1, dropped_frames: 2 },
      issues: null,
      pull_requests: null,
      jumps: null,
      long_frames: [
        { at_s: 0.056, ms: 40, cause: null },
        { at_s: 0.12, ms: 48, cause: { kind: "view_query" } },
      ],
    });
    expect(hud.written).toBe("the line");
  });

  it("records only while it shows", async () => {
    const { hud, core } = harness();
    hud.start();
    expect(hud.recording).toBe(false);
    await hud.stop();
    expect(core.recordMeasurement).not.toHaveBeenCalled();
  });

  it("sends nothing for what it didn't see", async () => {
    const { hud, core } = harness();
    hud.toggle();
    hud.start();
    await hud.stop();
    expect(core.recordMeasurement).toHaveBeenCalledWith({
      seconds: 0,
      frames: null,
      startup_ms: null,
      keys: null,
      view_queries: null,
      refreshes: null,
      issues: null,
      pull_requests: null,
      jumps: null,
      long_frames: [],
    });
  });

  it("writes a recording to the log when hidden", async () => {
    const { hud, core } = harness();
    hud.toggle();
    hud.start();
    hud.toggle();
    expect(hud.recording).toBe(false);
    await vi.waitFor(() => {
      expect(hud.written).toBe("the line");
    });
    await hud.stop();
    expect(core.recordMeasurement).toHaveBeenCalledOnce();
  });

  it("shows nothing old when shown again", async () => {
    const { hud, frames, frame } = harness();
    hud.toggle();
    hud.refreshing(false);
    hud.refreshing(true);
    frames(0, 320, 16);
    hud.keyPressed(310);
    frame(336);
    hud.refreshing(false);
    expect([hud.frames, hud.key, hud.lastRefresh]).not.toContain(undefined);
    hud.toggle();
    await hud.timed(() => Promise.resolve());
    hud.toggle();
    expect([hud.frames, hud.key, hud.lastRefresh]).toEqual([undefined, undefined, undefined]);
    expect(hud.viewQuery).toBe(0);
  });

  it("says why the line wasn't written", async () => {
    const { hud, core } = harness();
    core.recordMeasurement.mockRejectedValueOnce(new Error("no log"));
    hud.toggle();
    hud.start();
    await hud.stop();
    expect(hud.written).toBeUndefined();
    expect(hud.error).toBe("Error: no log");
  });
});

describe("the browser's clock", () => {
  it("draws frames, can stop one, and calls back after a frame has painted", async () => {
    const drawn = await new Promise<number>((resolve) => browserClock.requestFrame(resolve));
    expect(drawn).toBeTypeOf("number");
    const never = vi.fn();
    browserClock.cancelFrame(browserClock.requestFrame(never));
    await new Promise<void>((resolve) => {
      browserClock.afterPaint(resolve);
    });
    await new Promise((resolve) => browserClock.requestFrame(resolve));
    expect(never).not.toHaveBeenCalled();
    expect(browserClock.now()).toBeGreaterThan(0);
  });

  it("reads the browser's navigation timing entry when it has one", () => {
    const original = Object.getOwnPropertyDescriptor(performance, "getEntriesByType");
    Object.defineProperty(performance, "getEntriesByType", { configurable: true, value: undefined });
    expect(browserClock.navigation()).toBeUndefined();
    Object.defineProperty(performance, "getEntriesByType", {
      configurable: true,
      value: () => [{ startTime: 0, responseEnd: 50 }],
    });
    expect(browserClock.navigation()).toEqual({ startTime: 0, responseEnd: 50 });
    Object.defineProperty(performance, "getEntriesByType", {
      configurable: true,
      value: () => [],
    });
    expect(browserClock.navigation()).toBeUndefined();
    if (original === undefined) {
      Reflect.deleteProperty(performance, "getEntriesByType");
    } else {
      Object.defineProperty(performance, "getEntriesByType", original);
    }
  });
});

/** Clicks the window at `at` on the HUD's clock, which a real click gets from the browser. */
function clickAt(at: number) {
  const click = new MouseEvent("click");
  Object.defineProperty(click, "timeStamp", { value: at });
  window.dispatchEvent(click);
}

describe("long frames", () => {
  it("shows the last frame over 25 ms with what came before it, after 10 s have passed", async () => {
    const { hud, frames, frame, setNow } = harness();
    hud.toggle();
    frames(0, 320, 16);
    setNow(330);
    await hud.timed(() => Promise.resolve());
    frame(360);
    expect(hud.longFrame).toEqual({ end: 360, duration: 40, cause: { kind: "view_query" } });
    frames(376, 12_000, 16);
    expect(hud.frames?.worst).toBe(16);
    expect(hud.longFrame?.end).toBe(360);
    expect(hud.now).toBeGreaterThan(11_700);
  });

  it("takes a key or a click as a cause, and a frame with neither has none", () => {
    const { hud, frames, frame } = harness();
    hud.toggle();
    frames(0, 320, 16);
    hud.keyPressed(330);
    frame(360);
    expect(hud.longFrame?.cause).toEqual({ kind: "key" });
    frames(376, 2000, 16);
    clickAt(2010);
    frame(2040);
    expect(hud.longFrame?.cause).toEqual({ kind: "click" });
    frames(2056, 4000, 16);
    frame(4040);
    expect(hud.longFrame?.cause).toBeUndefined();
  });

  it("hears clicks only while it shows", () => {
    const { hud, frame } = harness();
    clickAt(1010);
    hud.toggle();
    hud.toggle();
    clickAt(1020);
    hud.toggle();
    frame(1000);
    frame(1040);
    expect(hud.longFrame).toEqual({ end: 1040, duration: 40, cause: undefined });
  });
});

describe("opening an Issue or PR", () => {
  it("times an Issue the database holds from the click to its painted frame", () => {
    const { hud, frame, setNow } = harness();
    hud.toggle();
    frame(0);
    setNow(5);
    hud.itemOpened("issue", 1234);
    expect(hud.item).toEqual({ stage: "database", kind: "issue", number: 1234 });
    hud.itemShown("issue", 1234, true);
    frame(16);
    expect(hud.item).toEqual({ stage: "held", kind: "issue", number: 1234, fromDatabase: 11 });
  });

  it("times the text that had to come from GitHub, and names it as a cause", async () => {
    const { hud, frame, frames, setNow } = harness();
    hud.toggle();
    frames(0, 320, 16);
    setNow(330);
    hud.itemOpened("issue", 1234);
    hud.itemShown("issue", 1234, false);
    frame(336);
    expect(hud.item).toEqual({ stage: "github", kind: "issue", number: 1234, fromDatabase: 6 });
    hud.itemShown("issue", 1234, false);
    setNow(900);
    hud.itemShown("issue", 1234, true);
    frame(940);
    await Promise.resolve();
    const read = { stage: "read", kind: "issue", number: 1234, fromDatabase: 6, fromGitHub: 610 };
    expect(hud.item).toEqual(read);
    expect(hud.longFrame?.cause).toEqual({ kind: "issue_text", number: 1234 });
    hud.itemShown("issue", 1234, true);
    frame(956);
    await Promise.resolve();
    expect(hud.item).toEqual(read);
  });

  it("leaves out another Issue's answer", () => {
    const { hud, frame } = harness();
    hud.toggle();
    frame(0);
    hud.itemOpened("issue", 2);
    hud.itemShown("issue", 1, true);
    frame(16);
    expect(hud.item).toEqual({ stage: "database", kind: "issue", number: 2 });
  });

  it("leaves out an answer for the other kind at the same number", () => {
    const { hud, frame } = harness();
    hud.toggle();
    frame(0);
    hud.itemOpened("issue", 7);
    hud.itemShown("pull_request", 7, true);
    frame(16);
    expect(hud.item).toEqual({ stage: "database", kind: "issue", number: 7 });
  });

  it("times a PR's text from GitHub and names it as a PR's cause", async () => {
    const { hud, frame, frames, setNow } = harness();
    hud.toggle();
    frames(0, 320, 16);
    setNow(330);
    hud.itemOpened("pull_request", 12);
    hud.itemShown("pull_request", 12, false);
    frame(336);
    expect(hud.item).toEqual({
      stage: "github",
      kind: "pull_request",
      number: 12,
      fromDatabase: 6,
    });
    setNow(900);
    hud.itemShown("pull_request", 12, true);
    frame(940);
    await Promise.resolve();
    expect(hud.item).toEqual({
      stage: "read",
      kind: "pull_request",
      number: 12,
      fromDatabase: 6,
      fromGitHub: 610,
    });
    expect(hud.longFrame?.cause).toEqual({ kind: "pull_request_text", number: 12 });
  });

  it("says in a recording the slowest Issue and PR, apart from each other", async () => {
    const { hud, core, frame, setNow } = harness();
    hud.toggle();
    frame(0);
    hud.start();
    hud.itemOpened("issue", 1);
    hud.itemShown("issue", 1, true);
    frame(16);
    hud.itemOpened("issue", 2);
    hud.itemShown("issue", 2, false);
    frame(48);
    setNow(500);
    hud.itemShown("issue", 2, true);
    frame(512);
    await Promise.resolve();
    hud.itemOpened("pull_request", 3);
    hud.itemShown("pull_request", 3, true);
    frame(528);
    await hud.stop();
    expect(core.recordMeasurement).toHaveBeenCalledWith(
      expect.objectContaining({
        issues: { from_database: { count: 2, worst_ms: 32 }, from_github: { count: 1, worst_ms: 496 } },
        pull_requests: { from_database: { count: 1, worst_ms: 16 }, from_github: null },
      }),
    );
  });

  it("still counts an Issue whose text never arrived", async () => {
    const { hud, core, frame } = harness();
    hud.toggle();
    frame(0);
    hud.start();
    hud.itemOpened("issue", 1);
    hud.itemShown("issue", 1, false);
    frame(250);
    await hud.stop();
    expect(core.recordMeasurement).toHaveBeenCalledWith(
      expect.objectContaining({
        issues: { from_database: { count: 1, worst_ms: 250 }, from_github: null },
        pull_requests: null,
      }),
    );
  });

  it("drops what waits for a paint when the window hides, so the hidden time doesn't count", () => {
    const { hud, frame, frames } = harness();
    const hidden = vi.spyOn(document, "hidden", "get");
    hud.toggle();
    frame(0);
    hud.itemOpened("issue", 1);
    hud.itemShown("issue", 1, false);
    hud.keyPressed(1);
    hidden.mockReturnValue(true);
    document.dispatchEvent(new Event("visibilitychange"));
    hidden.mockReturnValue(false);
    document.dispatchEvent(new Event("visibilitychange"));
    frames(60_000, 60_016, 16);
    expect(hud.item).toBeUndefined();
    expect(hud.key).toBeUndefined();
    hud.itemShown("issue", 1, true);
    frame(60_032);
    expect(hud.item).toBeUndefined();
    hidden.mockRestore();
  });

  it("keeps the last Issue's times when the window hides after it opened", () => {
    const { hud, frame } = harness();
    const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
    hud.toggle();
    frame(0);
    hud.itemOpened("issue", 1);
    hud.itemShown("issue", 1, true);
    frame(16);
    document.dispatchEvent(new Event("visibilitychange"));
    expect(hud.item).toEqual({ stage: "held", kind: "issue", number: 1, fromDatabase: 16 });
    hidden.mockRestore();
  });
});

describe("the misses it logs, shown or not", () => {
  it("logs a view query over its budget", async () => {
    const { hud, core, setNow } = harness();
    const query = (ms: number) =>
      hud.timed(() => {
        setNow(ms);
        return Promise.resolve();
      });
    setNow(0);
    await query(50);
    expect(core.recordMiss).not.toHaveBeenCalled();
    setNow(0);
    await query(73);
    expect(core.recordMiss).toHaveBeenCalledExactlyOnceWith({ kind: "view_query", ms: 73 });
  });

  it("gives a query's answer over its budget when the core throws on logging the miss", async () => {
    const { hud, core, setNow } = harness();
    // A bindings mock without `recordMiss` throws a TypeError where the call would start.
    core.recordMiss.mockImplementation(() => {
      throw new TypeError("recordMiss is not a function");
    });
    setNow(0);
    const answer = hud.timed(() => {
      setNow(73);
      return Promise.resolve("rows");
    });
    expect(await answer).toBe("rows");
    expect(core.recordMiss).toHaveBeenCalledExactlyOnceWith({ kind: "view_query", ms: 73 });
  });

  it("logs the start-up, fast or slow", async () => {
    const { hud, core } = harness();
    await hud.markUsable();
    expect(core.recordMiss).toHaveBeenCalledExactlyOnceWith({ kind: "startup", ms: 640 });
  });

  it("logs no start-up the core can't say", async () => {
    const { hud, core } = harness();
    core.startupTimeline.mockResolvedValueOnce(null);
    await hud.markUsable();
    expect(core.recordMiss).not.toHaveBeenCalled();
  });

  it("times an Issue opened while hidden with one frame for each part, and logs the slow parts", async () => {
    const { hud, core, clock, frame, waiting, setNow } = harness();
    setNow(0);
    hud.itemOpened("issue", 7);
    hud.itemShown("issue", 7, false);
    expect(clock.requestFrame).toHaveBeenCalledOnce();
    frame(250);
    expect(core.recordMiss).toHaveBeenCalledExactlyOnceWith({
      kind: "issue_from_database",
      number: 7,
      ms: 250,
    });
    expect(waiting.size).toBe(0);
    setNow(2600);
    hud.itemShown("issue", 7, true);
    frame(2610);
    await Promise.resolve();
    expect(core.recordMiss).toHaveBeenLastCalledWith({ kind: "issue_from_github", number: 7, ms: 2610 });
    expect(waiting.size).toBe(0);
  });

  it("logs a PR's slow openings as PR misses, apart from Issues", async () => {
    const { hud, core, frame, setNow } = harness();
    setNow(0);
    hud.itemOpened("pull_request", 12);
    hud.itemShown("pull_request", 12, false);
    frame(250);
    expect(core.recordMiss).toHaveBeenCalledExactlyOnceWith({
      kind: "pull_request_from_database",
      number: 12,
      ms: 250,
    });
    setNow(2600);
    hud.itemShown("pull_request", 12, true);
    frame(2610);
    await Promise.resolve();
    expect(core.recordMiss).toHaveBeenLastCalledWith({
      kind: "pull_request_from_github",
      number: 12,
      ms: 2610,
    });
  });

  it("drops an Issue waiting for GitHub when the window hides", () => {
    const { hud, core, frame, waiting } = harness();
    const hidden = vi.spyOn(document, "hidden", "get");
    hud.itemOpened("issue", 7);
    hud.itemShown("issue", 7, false);
    frame(100);
    hidden.mockReturnValue(true);
    document.dispatchEvent(new Event("visibilitychange"));
    hidden.mockReturnValue(false);
    document.dispatchEvent(new Event("visibilitychange"));
    hud.itemShown("issue", 7, true);
    expect(waiting.size).toBe(0);
    expect(core.recordMiss).not.toHaveBeenCalled();
    hidden.mockRestore();
  });

  it("keeps timing an Issue when the HUD hides", () => {
    const { hud, core, frame, setNow } = harness();
    hud.toggle();
    frame(0);
    hud.itemOpened("issue", 7);
    hud.itemShown("issue", 7, true);
    hud.toggle();
    setNow(300);
    frame(300);
    expect(core.recordMiss).toHaveBeenCalledExactlyOnceWith({
      kind: "issue_from_database",
      number: 7,
      ms: 300,
    });
  });

  it("logs no view query the window hid during", async () => {
    const { hud, core, setNow } = harness();
    const hidden = vi.spyOn(document, "hidden", "get");
    setNow(0);
    await hud.timed(() => {
      setNow(400);
      hidden.mockReturnValue(true);
      document.dispatchEvent(new Event("visibilitychange"));
      hidden.mockReturnValue(false);
      return Promise.resolve();
    });
    setNow(0);
    hidden.mockReturnValue(true);
    await hud.timed(() => {
      setNow(400);
      return Promise.resolve();
    });
    expect(core.recordMiss).not.toHaveBeenCalled();
    hidden.mockRestore();
  });

  it("hands an Issue's paint to the frame loop when it shows", () => {
    const { hud, clock, frame, setNow } = harness();
    setNow(0);
    hud.itemOpened("issue", 7);
    hud.itemShown("issue", 7, true);
    hud.toggle();
    expect(clock.cancelFrame).toHaveBeenCalledExactlyOnceWith(1);
    frame(16);
    expect(hud.item).toEqual({ stage: "held", kind: "issue", number: 7, fromDatabase: 16 });
  });

  it("logs nothing for an Issue opened in time", async () => {
    const { hud, core, frame, setNow } = harness();
    setNow(0);
    hud.itemOpened("issue", 7);
    hud.itemShown("issue", 7, false);
    frame(200);
    setNow(1990);
    hud.itemShown("issue", 7, true);
    frame(2000);
    await Promise.resolve();
    expect(core.recordMiss).not.toHaveBeenCalled();
  });

  it("drops the frame it asked for while hidden when the window hides", () => {
    const { hud, core, waiting } = harness();
    const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
    hud.itemOpened("issue", 7);
    hud.itemShown("issue", 7, true);
    document.dispatchEvent(new Event("visibilitychange"));
    expect(waiting.size).toBe(0);
    hidden.mockRestore();
    document.dispatchEvent(new Event("visibilitychange"));
    hud.itemShown("issue", 7, true);
    expect(waiting.size).toBe(0);
    expect(core.recordMiss).not.toHaveBeenCalled();
  });
});

describe("jumps in a diff", () => {
  it("times a jump until its rows are painted, highlighted at once or plain until their spans are", () => {
    const { hud, frame, setNow } = harness();
    hud.toggle();
    frame(0);
    setNow(4);
    const highlighted = hud.jumped();
    highlighted.rowsShown(true);
    frame(16);
    expect(hud.jump).toEqual({ rows: 12, spans: 12 });

    const plain = hud.jumped();
    setNow(80);
    plain.rowsShown(false);
    frame(96);
    expect(hud.jump).toEqual({ rows: 80, spans: null });
    setNow(130);
    plain.spansShown();
    frame(144);
    expect(hud.jump).toEqual({ rows: 80, spans: 128 });
  });

  it("shows only the last jump, whatever comes of one before it", () => {
    const { hud, frame } = harness();
    hud.toggle();
    frame(0);
    const older = hud.jumped();
    older.rowsShown(false);
    frame(16);
    const newer = hud.jumped();
    older.spansShown();
    frame(32);
    expect(hud.jump).toEqual({ rows: 16, spans: null });
    newer.rowsShown(true);
    frame(48);
    expect(hud.jump).toEqual({ rows: 32, spans: 32 });
  });

  it("logs a jump over 100 ms, and a recording says the slowest and how many showed plain", async () => {
    const { hud, core, frame } = harness();
    hud.toggle();
    frame(0);
    hud.start();
    hud.jumped().rowsShown(true);
    frame(30);
    const slow = hud.jumped();
    slow.rowsShown(false);
    frame(150);
    await hud.stop();

    expect(core.recordMiss).toHaveBeenCalledExactlyOnceWith({ kind: "jump", ms: 120 });
    expect(core.recordMeasurement).toHaveBeenCalledWith(
      expect.objectContaining({ jumps: { rows: { count: 2, worst_ms: 120 }, plain: 1 } }),
    );
  });

  it("doesn't time a jump the window hid during", () => {
    const { hud, frame, core } = harness();
    const hidden = vi.spyOn(document, "hidden", "get");
    const jump = hud.jumped();
    hidden.mockReturnValue(true);
    document.dispatchEvent(new Event("visibilitychange"));
    hidden.mockReturnValue(false);
    document.dispatchEvent(new Event("visibilitychange"));
    jump.rowsShown(true);
    frame(30_000);
    expect(hud.jump).toBeUndefined();
    expect(core.recordMiss).not.toHaveBeenCalled();
    hidden.mockRestore();
  });

  it("times a jump while hidden, without a frame loop", () => {
    const { hud, frame } = harness();
    hud.jumped().rowsShown(true);
    frame(20);
    expect(hud.jump).toEqual({ rows: 20, spans: 20 });
  });
});
