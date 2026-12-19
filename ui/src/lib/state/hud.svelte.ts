// The performance HUD (ADR 0017): what the window measures of itself against the stage 1 budgets, so the
// maintainer can measure a release build before tagging it. It starts hidden each run, and while hidden it
// runs no frame loop and hears no keys. It still times the start-up, view queries, the Issues and PRs the
// user opens and the jumps in a diff then, at the cost of reading the clock and of a frame for each part of
// an item or a jump, and logs the times that miss their budgets (#151).
import {
  commands,
  type ItemKey,
  type ItemOpenings_Deserialize as ItemOpenings,
  type Jumps,
  type Measurement_Deserialize as Measurement,
  type StartupBreakdown,
  type StartupPhase,
  type StartupTimeline,
} from "$lib/data/bindings";
export type { StartupBreakdown, StartupPhase, StartupTimeline };
import { type Cause, causeOf, type Happening } from "./frame-causes";
import { droppedFrames, type Frame, frameInterval, frameStats, type FrameStats, recent } from "./frames";
import { type MissCore, MissLog, type ObserverClass } from "./misses";

/** Whether the HUD times an Issue or a PR. */
export type ItemKind = ItemKey["kind"];

/**
 * ADR 0017's budgets, in milliseconds. A key's budget is the next frame, which `nextFrameLimit` sets, and
 * an Issue's or PR's text read from GitHub has none, since it waits on the network.
 */
export const BUDGETS = {
  startup: 1000,
  frame: 25,
  viewQuery: 50,
  itemFromDatabase: 200,
  jump: 100,
} as const;

/** The HUD clears the status bar by 8 px, or the window's edge while the bar is hidden. */
export function hudBottom(statusBarHeight: number): number {
  return statusBarHeight + 8;
}

/** The time an Issue's or PR's text from GitHub can take before the log mentions it. No budget says this. */
const SLOW_FROM_GITHUB = 2000;

/** The time a happening can still be a long frame's cause, so the HUD keeps no more than this of them. */
const CAUSES_KEPT = 1000;

/** A frame over the limit, and what came before it. */
export interface LongFrame extends Frame {
  cause: Cause | undefined;
}

/**
 * The last Issue or PR opened while the HUD showed, timed from the click: until the window showed what the
 * database held, and until its text arrived from GitHub if the database didn't hold it.
 */
export type ItemOpening =
  | { stage: "database"; kind: ItemKind; number: number }
  | { stage: "github"; kind: ItemKind; number: number; fromDatabase: number }
  | { stage: "held"; kind: ItemKind; number: number; fromDatabase: number }
  | { stage: "read"; kind: ItemKind; number: number; fromDatabase: number; fromGitHub: number };

/**
 * A jump in a PR's diff: a scroll that shows rows the window doesn't hold. The HUD times it from the scroll
 * until its rows are painted, and until their spans are, if those come after.
 */
export interface Jump {
  /** The rows are on their way to the screen, highlighted if their spans came in time. */
  rowsShown(highlighted: boolean): void;
  /** The spans of rows that showed plain are on their way to the screen. */
  spansShown(): void;
}

/** Times jumps. The Files tab asks it for a `Jump` each time it shows rows it doesn't hold. */
export interface JumpTimer {
  jumped(): Jump;
}

/** The last jump's times: until its rows were painted, and until their spans were, or null if they haven't
 * been. */
export interface JumpTimes {
  rows: number;
  spans: number | null;
}

/** One item's times in a recording. `github` is null until its text arrives, and stays null when the
 * database held it. */
interface ItemTimes {
  database: number;
  github: number | null;
}

/**
 * An Issue or PR being opened. `reading` waits for its text from GitHub, and `times` settles once the
 * database's part has been painted, which comes first.
 */
type Opening =
  | { stage: "clicked"; kind: ItemKind; number: number; start: number }
  | {
      stage: "reading";
      kind: ItemKind;
      number: number;
      start: number;
      times: Promise<ItemTimes>;
    }
  | { stage: "done"; kind: ItemKind; number: number };

/** The span the HUD's frame numbers cover. */
const RECENT = 10_000;

/** The gap between changes to the HUD's numbers, so drawing them costs the window little. */
const SHOW_EVERY = 250;

/** The browser's navigation timing entry: when navigation started and when the HTML response completed. */
export interface NavigationTiming {
  startTime: number;
  responseEnd: number;
}

export interface HudClock {
  now(): number;
  requestFrame(callback: (time: number) => void): number;
  cancelFrame(handle: number): void;
  /** Calls `callback` once the frame being drawn has been painted. */
  afterPaint(callback: () => void): void;
  /** The page's navigation timing entry, or nothing when the browser doesn't have one. */
  navigation(): NavigationTiming | undefined;
}

/** A Workbench query's request and answer on the window's clock. */
export interface WorkbenchQuery {
  started: number;
  answered: number;
}

/** The core's commands the HUD calls. */
export interface HudCore extends MissCore {
  startupTimeline(): Promise<StartupTimeline | null>;
  recordMeasurement(measurement: Measurement): Promise<string>;
}

/** The frames, keys, queries, refreshes and item openings a recording has seen since Start. */
interface Recording {
  started: number;
  frames: Frame[];
  longFrames: LongFrame[];
  keys: number[];
  viewQueries: number[];
  refreshes: number[];
  issues: ItemTimes[];
  pullRequests: ItemTimes[];
  jumps: { rows: number; plain: boolean }[];
}

/** The slowest of `times`, or nothing without any. */
function slowest(times: number[]) {
  return times.length === 0
    ? null
    : { count: times.length, worst_ms: times.reduce((worst, time) => Math.max(worst, time)) };
}

/** The Issues or PRs a recording opened, as the log has them. */
function openingTimes(items: readonly ItemTimes[]): ItemOpenings | null {
  const fromDatabase = slowest(items.map((item) => item.database));
  if (fromDatabase === null) return null;
  return {
    from_database: fromDatabase,
    from_github: slowest(items.flatMap((item) => (item.github === null ? [] : [item.github]))),
  };
}

/** The miss kind the log writes for opening an Issue or PR from `source`. */
const OPENING_MISS = {
  issue: { database: "issue_from_database", github: "issue_from_github" },
  pull_request: { database: "pull_request_from_database", github: "pull_request_from_github" },
} as const satisfies Record<ItemKind, Record<"database" | "github", string>>;

/** The jumps a recording saw, as the log has them. */
function jumpTimes(jumps: readonly { rows: number; plain: boolean }[]): Jumps | null {
  const rows = slowest(jumps.map((jump) => jump.rows));
  return rows === null ? null : { rows, plain: jumps.filter((jump) => jump.plain).length };
}

/** The navigation span on the native timeline, or nothing when the entry or either endpoint is
 * unavailable. */
function navigationPhase(entry: NavigationTiming | undefined, offset: number): StartupPhase | undefined {
  if (entry === undefined) return undefined;
  const { startTime, responseEnd } = entry;
  if (!Number.isFinite(startTime) || !Number.isFinite(responseEnd) || responseEnd === 0) {
    return undefined;
  }
  return phaseOn(startTime, responseEnd, offset);
}

/** The phase from `from` to `to` on the webview's clock, on the native timeline. */
function phaseOn(from: number, to: number, offset: number): StartupPhase {
  return { start_ms: from + offset, duration_ms: to - from };
}

/** The phase between two webview timestamps, or nothing when either endpoint is missing. */
function between(from: number | undefined, to: number | undefined, offset: number): StartupPhase | undefined {
  return from === undefined || to === undefined ? undefined : phaseOn(from, to, offset);
}

export const browserClock: HudClock = {
  now: () => performance.now(),
  requestFrame: (callback) => requestAnimationFrame(callback),
  cancelFrame: (handle) => {
    cancelAnimationFrame(handle);
  },
  // A frame callback runs before the frame's style, layout and paint. A message posted from it arrives after.
  afterPaint: (callback) => {
    const channel = new MessageChannel();
    channel.port1.onmessage = () => {
      callback();
    };
    channel.port2.postMessage(undefined);
  },
  navigation: () => {
    if (typeof performance.getEntriesByType !== "function") return undefined;
    const entry = performance.getEntriesByType("navigation")[0] as PerformanceNavigationTiming | undefined;
    return entry === undefined ? undefined : { startTime: entry.startTime, responseEnd: entry.responseEnd };
  },
};

export class HudState implements JumpTimer {
  visible = $state(false);
  /** The height the HUD's panel draws at, so floating UI above it keeps clear of it (#1072). */
  height = $state(0);
  /** The last 10 s of frames, or nothing before the HUD has shown them. */
  frames = $state<FrameStats>();
  /** The display's frame, from the median of the last 10 s. */
  interval = $state(frameInterval([]));
  startup = $state<number>();
  /** The start-up phases behind `startup`, kept after start-up for the HUD and the log. */
  startupBreakdown = $state.raw<StartupBreakdown>();
  /** The last key, to the frame after it. */
  key = $state<number>();
  /** The window's wait for its last view query. */
  viewQuery = $state<number>();
  /** The frames dropped during the last background refresh the HUD saw end. */
  lastRefresh = $state<number>();
  /** The last frame over the limit since the HUD showed. */
  longFrame = $state<LongFrame>();
  /** The last Issue or PR opened, and the stages it has reached. */
  item = $state<ItemOpening>();
  /** The last jump in a PR's diff. */
  jump = $state<JumpTimes>();
  /** The time of the HUD's last update, so a line can say how long ago something was. */
  now = $state(0);
  recording = $state(false);
  /** The line the last recording wrote to `tsugiki.log`. */
  written = $state<string>();
  error = $state<string>();
  #clock: HudClock;
  #core: HudCore;
  #recent: Frame[] = [];
  #previous: number | undefined;
  #shownAt = 0;
  /** The frame asked for, while the HUD shows. */
  #handle = 0;
  /** The one frame asked for while hidden, so a paint can be timed without a frame loop. */
  #paintHandle: number | undefined;
  /** The times the window has hidden, so a query can tell whether it hid while the query ran. */
  #hidings = 0;
  #misses: MissLog;
  #pendingKey: number | undefined;
  /** The callbacks waiting for the next frame to be painted, to read the clock then. */
  #afterNextPaint: ((at: number) => void)[] = [];
  #happenings: Happening[] = [];
  #opening: Opening | undefined;
  /** The last jump's times, so a jump before it can't change what shows. */
  #lastJump: JumpTimes | undefined;
  #refreshDropped: number | undefined;
  #recording: Recording | undefined;
  #firstDispatch: number | undefined;
  #firstQuery: WorkbenchQuery | undefined;
  #homeRequest: number | undefined;
  #homeReply: number | undefined;
  #listenersStarted: number | undefined;
  #listenersRegistered: number | undefined;
  #startupSettled = false;
  /** The last answer `refreshing` heard since the HUD showed. A refresh it didn't see start isn't counted. */
  #lastHeard: boolean | undefined;

  constructor(clock: HudClock = browserClock, core: HudCore = commands) {
    this.#clock = clock;
    this.#core = core;
    this.#misses = new MissLog(clock, core);
    // Hidden or shown, the HUD times Issues, and a window that hides paints nothing until it shows again.
    document.addEventListener("visibilitychange", this.#onVisibility);
  }

  /** Logs the slow keys, clicks and long frames the browser reports, where it can. */
  watchBrowser(Observer: ObserverClass | undefined) {
    this.#misses.watch(Observer);
  }

  toggle() {
    if (this.visible) {
      this.#hide();
    } else {
      this.#show();
    }
  }

  /** Notes a key pressed at `at`, which the next frame times. The first key before a frame counts. */
  keyPressed(at: number) {
    if (!this.visible) return;
    this.#happened({ at, cause: { kind: "key" } });
    if (this.#pendingKey !== undefined) return;
    this.#pendingKey = at;
    const recording = this.#recording;
    this.#whenPainted((painted) => {
      this.#pendingKey = undefined;
      const took = painted - at;
      this.key = took;
      recording?.keys.push(took);
    });
  }

  /** Starts timing the opening of the Issue or PR at `number`, which the user has clicked. */
  itemOpened(kind: ItemKind, number: number) {
    this.#opening = { stage: "clicked", kind, number, start: this.#clock.now() };
    this.item = { stage: "database", kind, number };
  }

  /** Says the window now shows the Issue or PR at `number`, and whether that includes its text. */
  itemShown(kind: ItemKind, number: number, hasText: boolean) {
    const opening = this.#opening;
    if (opening?.kind !== kind || opening.number !== number) return;
    if (opening.stage === "clicked") {
      const recording = this.#recording;
      // A recording holds the item from here, so one still waiting for its text counts.
      const times = new Promise<ItemTimes>((resolve) => {
        this.#whenPainted((painted) => {
          const fromDatabase = painted - opening.start;
          if (fromDatabase > BUDGETS.itemFromDatabase) {
            this.#misses.missed({
              kind: OPENING_MISS[kind].database,
              number,
              ms: fromDatabase,
            });
          }
          this.item = { stage: hasText ? "held" : "github", kind, number, fromDatabase };
          const shown = { database: fromDatabase, github: null };
          const openings = kind === "issue" ? recording?.issues : recording?.pullRequests;
          openings?.push(shown);
          resolve(shown);
        });
      });
      this.#opening = hasText
        ? { stage: "done", kind, number }
        : { stage: "reading", kind, number, start: opening.start, times };
    } else if (opening.stage === "reading" && hasText) {
      this.#opening = { stage: "done", kind, number };
      this.#happened({
        at: this.#clock.now(),
        cause: kind === "issue" ? { kind: "issue_text", number } : { kind: "pull_request_text", number },
      });
      this.#whenPainted((painted) => {
        void opening.times.then((times) => {
          times.github = painted - opening.start;
          if (times.github > SLOW_FROM_GITHUB) {
            this.#misses.missed({
              kind: OPENING_MISS[kind].github,
              number,
              ms: times.github,
            });
          }
          this.item = {
            stage: "read",
            kind,
            number,
            fromDatabase: times.database,
            fromGitHub: times.github,
          };
        });
      });
    }
  }

  /** Starts timing a jump in a PR's diff, hidden or shown. A jump the window hid during isn't timed, as its
   * time would hold the time it was hidden. */
  jumped(): Jump {
    const start = this.#clock.now();
    const hidings = this.#hidings;
    const recording = this.#recording;
    const times: JumpTimes = { rows: 0, spans: null };
    this.#lastJump = times;
    const show = () => {
      if (this.#lastJump === times) this.jump = { ...times };
    };
    const whenPainted = (callback: (painted: number) => void) => {
      this.#whenPainted((painted) => {
        if (this.#hidings === hidings) callback(painted);
      });
    };
    return {
      rowsShown: (highlighted) => {
        whenPainted((painted) => {
          times.rows = painted - start;
          if (highlighted) times.spans = times.rows;
          if (times.rows > BUDGETS.jump) this.#misses.missed({ kind: "jump", ms: times.rows });
          recording?.jumps.push({ rows: times.rows, plain: !highlighted });
          show();
        });
      },
      spansShown: () => {
        whenPainted((painted) => {
          times.spans = painted - start;
          show();
        });
      },
    };
  }

  /** Waits for a view query, and times it. */
  timed<T>(ask: () => Promise<T>): Promise<T> {
    return this.#timed(ask);
  }

  /**
   * Waits for a Workbench query and times it as a view query, telling `settled` when it was sent and
   * answered so the Workbench can record the launch's first query once it puts that answer on show.
   */
  timedWorkbench<T>(ask: () => Promise<T>, settled: (query: WorkbenchQuery) => void): Promise<T> {
    return this.#timed(ask, settled, true);
  }

  /** Notes immediately before the initial `home` request, before it is sent. */
  homeRequested() {
    this.#homeRequest ??= this.#clock.now();
  }

  /** Notes when the initial `home` request resolved, before the window publishes its answer. */
  homeReplied() {
    this.#homeReply ??= this.#clock.now();
  }

  /** Notes immediately before the Workbench starts registering its event listeners. */
  listenersStarted() {
    this.#listenersStarted ??= this.#clock.now();
  }

  /** Notes once all three Workbench listeners have registered. */
  listenersRegistered() {
    this.#listenersRegistered ??= this.#clock.now();
  }

  async #timed<T>(
    ask: () => Promise<T>,
    settled?: (query: WorkbenchQuery) => void,
    recordDispatch = false,
  ): Promise<T> {
    const start = this.#clock.now();
    if (recordDispatch) this.#firstDispatch ??= start;
    const hidings = this.#hidings;
    try {
      return await ask();
    } finally {
      const answered = this.#clock.now();
      this.viewQuery = answered - start;
      // A hidden window's answers wait on the browser, so their time isn't the query's.
      const shown = !document.hidden && this.#hidings === hidings;
      if (shown && answered - start > BUDGETS.viewQuery) {
        this.#misses.missed({ kind: "view_query", ms: answered - start });
      }
      this.#recording?.viewQueries.push(answered - start);
      settled?.({ started: start, answered });
      this.#happened({ at: answered, cause: { kind: "view_query" } });
    }
  }

  /** Records the first Workbench query whose answer the Workbench puts on show. */
  workbenchShown(query: WorkbenchQuery) {
    this.#firstQuery ??= query;
  }

  /** Asks the core for the launch's native timeline, the first time a Workbench is usable. */
  async markUsable() {
    if (this.#startupSettled) return;
    this.#startupSettled = true;
    const usable = this.#clock.now();
    try {
      const timeline = await this.#core.startupTimeline();
      const after = this.#clock.now();
      if (timeline === null) {
        this.startup = undefined;
        this.startupBreakdown = undefined;
        return;
      }
      // The core read its clock somewhere between the question and the answer, and the middle stands for it.
      const offset = timeline.running_ms - (usable + after) / 2;
      this.startup = timeline.running_ms - (after - usable) / 2;
      const query = this.#firstQuery;
      const breakdown = query && this.#buildBreakdown(timeline, query, usable, offset);
      this.startupBreakdown = breakdown;
      this.#misses.startup(this.startup, breakdown);
    } catch (e) {
      this.error = String(e);
    }
  }

  /** The launch's phases on the native timeline, keeping the actual offsets when they overlap. */
  #buildBreakdown(
    timeline: StartupTimeline,
    query: WorkbenchQuery,
    usable: number,
    offset: number,
  ): StartupBreakdown {
    const windowEnd = timeline.window.start_ms + timeline.window.duration_ms;
    const windowToHome =
      this.#homeRequest === undefined
        ? undefined
        : { start_ms: windowEnd, duration_ms: this.#homeRequest + offset - windowEnd };
    const firstRequest =
      this.#firstDispatch !== undefined && this.#firstDispatch !== query.started
        ? this.#firstDispatch + offset
        : undefined;
    const navigation = navigationPhase(this.#clock.navigation(), offset);
    const homeRequest = between(this.#homeRequest, this.#homeReply, offset);
    const homeToListeners = between(this.#homeReply, this.#listenersStarted, offset);
    const listenerRegistration = between(this.#listenersStarted, this.#listenersRegistered, offset);
    const listenersToFirstRequest = between(this.#listenersRegistered, this.#firstDispatch, offset);
    return {
      window: timeline.window,
      core_database: timeline.core_database,
      first_query: phaseOn(query.started, query.answered, offset),
      render: {
        start_ms: query.answered + offset,
        duration_ms: usable - query.answered,
      },
      ...(navigation === undefined ? {} : { webview_navigation: navigation }),
      ...(windowToHome === undefined ? {} : { window_shown_to_home_request: windowToHome }),
      ...(homeRequest === undefined ? {} : { home_request: homeRequest }),
      ...(homeToListeners === undefined ? {} : { home_reply_to_listeners: homeToListeners }),
      ...(listenerRegistration === undefined
        ? {}
        : { workbench_listener_registration: listenerRegistration }),
      ...(listenersToFirstRequest === undefined
        ? {}
        : { workbench_listeners_to_first_request: listenersToFirstRequest }),
      ...(firstRequest === undefined ? {} : { first_request_ms: firstRequest }),
    };
  }

  /** Leaves this run without a start-up time, because it opened on something other than a Workbench. */
  skipStartup() {
    this.#startupSettled = true;
  }

  /**
   * Says whether a background refresh is running. The HUD counts the frames dropped during a refresh it saw
   * start while it showed.
   */
  refreshing(active: boolean) {
    if (active && this.#lastHeard === false) {
      this.#refreshDropped ??= 0;
    } else if (!active && this.#refreshDropped !== undefined) {
      this.lastRefresh = this.#refreshDropped;
      this.#recording?.refreshes.push(this.#refreshDropped);
      this.#refreshDropped = undefined;
    }
    if (this.visible) this.#lastHeard = active;
  }

  start() {
    if (!this.visible) return;
    this.#recording = {
      started: this.#clock.now(),
      frames: [],
      longFrames: [],
      keys: [],
      viewQueries: [],
      refreshes: [],
      issues: [],
      pullRequests: [],
      jumps: [],
    };
    this.recording = true;
    this.written = undefined;
    this.error = undefined;
  }

  /** Ends the recording, and writes what it saw to the log. */
  async stop() {
    const recording = this.#recording;
    if (!recording) return;
    this.#recording = undefined;
    this.recording = false;
    try {
      this.written = await this.#core.recordMeasurement(this.#measurement(recording));
      this.error = undefined;
    } catch (e) {
      this.error = String(e);
    }
  }

  #measurement(recording: Recording): Measurement {
    const frames = frameStats(recording.frames, BUDGETS.frame);
    return {
      seconds: (this.#clock.now() - recording.started) / 1000,
      frames: frames
        ? {
            count: frames.count,
            p95_ms: frames.p95,
            worst_ms: frames.worst,
            limit_ms: BUDGETS.frame,
            over_limit: frames.overLimit,
          }
        : null,
      startup_ms: this.startup ?? null,
      keys: slowest(recording.keys),
      view_queries: slowest(recording.viewQueries),
      refreshes:
        recording.refreshes.length === 0
          ? null
          : {
              count: recording.refreshes.length,
              dropped_frames: recording.refreshes.reduce((sum, dropped) => sum + dropped, 0),
            },
      issues: openingTimes(recording.issues),
      pull_requests: openingTimes(recording.pullRequests),
      jumps: jumpTimes(recording.jumps),
      long_frames: recording.longFrames.map((frame) => ({
        at_s: (frame.end - recording.started) / 1000,
        ms: frame.duration,
        cause: frame.cause ?? null,
      })),
    };
  }

  #show() {
    this.visible = true;
    // The numbers from the last time it showed are old now.
    this.frames = undefined;
    this.key = undefined;
    this.lastRefresh = undefined;
    this.longFrame = undefined;
    this.item = undefined;
    this.jump = undefined;
    this.#recent = [];
    this.#previous = undefined;
    window.addEventListener("keydown", this.#onKey, { capture: true });
    window.addEventListener("click", this.#onClick, { capture: true });
    this.#cancelPaintFrame();
    this.#handle = this.#clock.requestFrame(this.#onFrame);
  }

  /**
   * Hiding the HUD ends a recording, which still reaches the log. An Issue being opened is still timed, with
   * the one frame a hidden HUD asks for.
   */
  #hide() {
    if (this.#recording) void this.stop();
    this.visible = false;
    window.removeEventListener("keydown", this.#onKey, { capture: true });
    window.removeEventListener("click", this.#onClick, { capture: true });
    this.#clock.cancelFrame(this.#handle);
    this.#happenings = [];
    this.#refreshDropped = undefined;
    this.#lastHeard = undefined;
    this.#askForPaint();
  }

  #onKey = (e: KeyboardEvent) => {
    this.keyPressed(e.timeStamp);
  };

  #onClick = (e: MouseEvent) => {
    this.#happened({ at: e.timeStamp, cause: { kind: "click" } });
  };

  /** Notes what the window did, while the HUD shows, as a cause for a long frame after it. */
  #happened(happening: Happening) {
    if (this.visible) this.#happenings.push(happening);
  }

  /** Calls `callback` with the time once the next frame has been painted. */
  #whenPainted(callback: (at: number) => void) {
    this.#afterNextPaint.push(callback);
    this.#askForPaint();
  }

  /** A hidden HUD runs no frame loop, so it asks for the one frame that what waits for a paint needs. */
  #askForPaint() {
    if (this.visible || this.#paintHandle !== undefined || this.#afterNextPaint.length === 0) return;
    this.#paintHandle = this.#clock.requestFrame(() => {
      this.#paintHandle = undefined;
      this.#timePaint();
    });
  }

  #cancelPaintFrame() {
    if (this.#paintHandle === undefined) return;
    this.#clock.cancelFrame(this.#paintHandle);
    this.#paintHandle = undefined;
  }

  /** Has what waits for this frame's paint read the clock once it has been painted. */
  #timePaint() {
    const waiting = this.#afterNextPaint;
    if (waiting.length === 0) return;
    this.#afterNextPaint = [];
    this.#clock.afterPaint(() => {
      const painted = this.#clock.now();
      for (const callback of waiting) callback(painted);
    });
  }

  /** A hidden window draws no frames, so the gap until it shows again isn't one. */
  #onVisibility = () => {
    this.#previous = undefined;
    // A hidden window paints nothing, so whatever waits for a paint would count the time it was hidden.
    if (document.hidden) {
      this.#hidings += 1;
      this.#cancelPaintFrame();
      this.#afterNextPaint = [];
      this.#pendingKey = undefined;
      if (this.#opening?.stage !== "done") this.item = undefined;
      this.#opening = undefined;
    }
  };

  #onFrame = (time: number) => {
    if (this.#previous === undefined) {
      this.#shownAt = time;
    } else {
      this.#addFrame({ end: time, duration: time - this.#previous });
    }
    this.#previous = time;
    this.#timePaint();
    if (time - this.#shownAt >= SHOW_EVERY) {
      this.#recent = recent(this.#recent, time, RECENT);
      this.#happenings = this.#happenings.filter((happening) => happening.at > time - CAUSES_KEPT);
      this.frames = frameStats(this.#recent, BUDGETS.frame);
      this.interval = frameInterval(this.#recent);
      this.#shownAt = time;
      this.now = time;
    }
    this.#handle = this.#clock.requestFrame(this.#onFrame);
  };

  #addFrame(frame: Frame) {
    this.#recent.push(frame);
    this.#recording?.frames.push(frame);
    if (frame.duration > BUDGETS.frame) {
      const long = { ...frame, cause: causeOf(frame, this.#happenings) };
      this.longFrame = long;
      this.#recording?.longFrames.push(long);
    }
    if (this.#refreshDropped !== undefined) {
      this.#refreshDropped += droppedFrames(frame.duration, this.interval);
    }
  }
}

/** The window's one HUD. */
export const hud = new HudState();
