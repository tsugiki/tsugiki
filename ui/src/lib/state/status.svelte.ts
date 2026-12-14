// The app-wide status the core owns: asked for once, then kept current by its events (ADR 0008).
import {
  commands,
  events,
  type Account,
  type ActiveElapsedSnapshot,
  type Cloning,
  type EstimateScope,
  type HourPoints_Serialize as HourPoints,
  type InFlight_Serialize as InFlight,
  type LastSync,
  type MirrorProblem,
  type MirrorState_Serialize as MirrorState,
  type NewVersion,
  type OpenSyncSnapshot_Serialize as OpenSyncSnapshot,
  type PhaseEstimate,
  type PointsBack_Serialize as PointsBack,
  type RefreshScheduleSnapshot,
  type RepositoryMirror_Serialize as RepositoryMirror,
  type Status_Serialize as Status,
  type SyncActivitySnapshot_Serialize as SyncActivitySnapshot,
} from "$lib/data/bindings";

/** Round-trip ceiling (ms) below which the monotonic clock offset needs no further calibration. */
const CALIBRATION_CEILING_MS = 100;

/** A monotonic start-to-end window in `performance.now()` milliseconds. */
export type RefreshWindow = { startedAt: number; dueAt: number };

/** Monotonic active elapsed timer anchored on `performance.now()` (#1215). */
export type ActiveElapsed = { priorMs: number; sinceAt: number };

/** State of the open Repository's automatic Workbench refresh, anchored on the monotonic clock. */
export type RefreshState =
  | ({ kind: "scheduled" } & RefreshWindow)
  | { kind: "queued" }
  | { kind: "running"; elapsed: ActiveElapsed | null };

/** The open Repository's automatic Workbench refresh schedule, anchored on `performance.now()`. */
export type RefreshSchedule = {
  repository: string;
  state: RefreshState;
};

/** Progress of the open Repository's sync, with its elapsed timer projected onto `performance.now()`. */
export type OpenSync = Omit<OpenSyncSnapshot, "elapsed"> & {
  elapsed: ActiveElapsed | null;
};

/** The work under way in the queue of syncs, with monotonic timestamps anchored on `performance.now()`. */
export type SyncActivity = Omit<SyncActivitySnapshot, "open"> & {
  open: OpenSync | null;
};

function projectElapsed(
  snapshot: ActiveElapsedSnapshot | null,
  clockOffset: number | null,
): ActiveElapsed | null {
  if (snapshot === null || clockOffset === null) return null;
  return {
    priorMs: snapshot.prior_ms,
    sinceAt: snapshot.since_ms + clockOffset,
  };
}

/** Projects a wire snapshot from the core's monotonic `Started` clock onto `performance.now()` using the
 * calibrated `clockOffset` (`performance.now() - timeRunning()`), so delayed IPC delivery doesn't shift the
 * displayed deadline and macOS sleep or wall-clock drift stays aligned with the scheduler. */
export function projectRefreshSchedule(
  snapshot: RefreshScheduleSnapshot | null,
  clockOffset: number | null,
): RefreshSchedule | null {
  if (snapshot === null) return null;
  if (snapshot.state.kind === "queued") {
    return { repository: snapshot.repository, state: { kind: "queued" } };
  }
  if (snapshot.state.kind === "running") {
    return {
      repository: snapshot.repository,
      state: {
        kind: "running",
        elapsed: projectElapsed(
          { prior_ms: snapshot.state.prior_ms, since_ms: snapshot.state.since_ms },
          clockOffset,
        ),
      },
    };
  }
  if (clockOffset === null) return null;
  return {
    repository: snapshot.repository,
    state: {
      kind: "scheduled",
      startedAt: snapshot.state.started_ms + clockOffset,
      dueAt: snapshot.state.due_ms + clockOffset,
    },
  };
}

/** Projects a [`SyncActivitySnapshot`] onto `performance.now()`, keeping non-timing fields visible even
 * before the monotonic clock offset finishes calibrating (#1215). */
export function projectSyncActivity(
  snapshot: SyncActivitySnapshot | null,
  clockOffset: number | null,
): SyncActivity | null {
  if (snapshot === null) return null;
  return {
    ...snapshot,
    open:
      snapshot.open === null
        ? null
        : {
            ...snapshot.open,
            elapsed: projectElapsed(snapshot.open.elapsed, clockOffset),
          },
  };
}

export type {
  Account,
  ActiveElapsedSnapshot,
  Cloning,
  EstimateScope,
  HourPoints,
  InFlight,
  LastSync,
  MirrorProblem,
  MirrorState,
  NewVersion,
  OpenSyncSnapshot,
  PhaseEstimate,
  PointsBack,
  RefreshScheduleSnapshot,
  RepositoryMirror,
  Status,
  SyncActivitySnapshot,
};

/** Whether `status`'s account says GitHub can't be reached, while Refresh asks it again too, as the core
 * judges it: a fetch then fails, so the window offers none (#981). The rate limit's gate does the same while
 * it holds, which `StatusState.pointsBack` says. */
export function isOffline(status: Status | undefined): boolean {
  switch (status?.account.state) {
    case "offline":
    case "offline_as":
    case "reconnecting":
    case "reconnecting_as":
      return true;
    case "online":
    case "connecting":
    case "connecting_as":
    case "no_token":
    case "refused":
    case "unconfirmed":
    case "unconfirmed_as":
    case "stopped":
    case undefined:
      return false;
  }
}

export class StatusState {
  status = $state<Status>();
  /** The open Repository's last sync. Nothing, until the core has a Repository open. */
  lastSync = $state<LastSync | null>(null);
  /** The queue of syncs' work. Nothing, while it's empty. */
  syncActivity = $state<SyncActivity | null>(null);
  #rawSyncActivity: SyncActivitySnapshot | null = null;
  /** An event has said, so an answer asked for before it is out of date. */
  #heardActivity = false;
  /** The open Repository's automatic Workbench refresh schedule. Nothing, while none is scheduled. */
  refreshSchedule = $state<RefreshSchedule | null>(null);
  #rawRefreshSchedule: RefreshScheduleSnapshot | null = null;
  #clockOffset: number | null = null;
  #clockUncertainty = Infinity;
  #calibrating = false;
  #heardRefreshSchedule = false;
  /**
   * The hour's GitHub points. Nothing, until GitHub's first answer of the run says, and from the hour's reset
   * until an answer of the next hour says.
   */
  hourPoints = $state<HourPoints | null>(null);
  #heardPoints = false;
  /** The time GitHub's points come back, while the rate limit's gate holds every request to GitHub. Nothing,
   * while it lets them through. */
  pointsBack = $state<PointsBack | null>(null);
  #heardBack = false;
  /** The request to GitHub in flight. Nothing, between requests. */
  inFlight = $state<InFlight | null>(null);
  #heardInFlight = false;
  /** A mirror's clone under way. Nothing, between clones. */
  cloning = $state<Cloning | null>(null);
  #heardCloning = false;
  /** The reason no mirror can be made. Nothing, while one can. */
  mirrorProblem = $state<MirrorProblem | null>(null);
  #heardProblem = false;
  /** The first Repository whose mirror waits to hear where it gets its objects. Nothing, while none waits. */
  mirrorQuestion = $state<string | null>(null);
  #heardQuestion = false;
  /** The state of each Repository's mirror the core has heard of. */
  mirrorStates = $state<RepositoryMirror[]>([]);
  #heardStates = false;
  /** A version newer than the running one. Nothing, until a check finds one, and the core never takes it
   * back. */
  newVersion = $state<NewVersion | null>(null);
  error = $state<string>();

  async load() {
    try {
      await events.statusChanged.listen(({ payload }) => {
        this.status = payload;
        this.error = undefined;
      });
      await events.lastSyncChanged.listen(({ payload }) => {
        this.lastSync = payload;
      });
      await events.syncActivityChanged.listen(({ payload }) => {
        this.#rawSyncActivity = payload;
        this.#heardActivity = true;
        this.syncActivity = projectSyncActivity(payload, this.#clockOffset);
        if (payload?.open?.elapsed !== null && this.#clockUncertainty > CALIBRATION_CEILING_MS) {
          void this.#calibrateClock();
        }
      });
      await events.refreshScheduleChanged.listen(({ payload }) => {
        this.#rawRefreshSchedule = payload;
        this.#heardRefreshSchedule = true;
        this.refreshSchedule = projectRefreshSchedule(payload, this.#clockOffset);
        if (
          (payload?.state.kind === "scheduled" || payload?.state.kind === "running") &&
          this.#clockUncertainty > CALIBRATION_CEILING_MS
        ) {
          void this.#calibrateClock();
        }
      });
      await events.hourPointsChanged.listen(({ payload }) => {
        this.hourPoints = payload;
        this.#heardPoints = true;
      });
      await events.pointsBackChanged.listen(({ payload }) => {
        this.pointsBack = payload;
        this.#heardBack = true;
      });
      await events.inFlightChanged.listen(({ payload }) => {
        this.inFlight = payload;
        this.#heardInFlight = true;
      });
      await events.cloningChanged.listen(({ payload }) => {
        this.cloning = payload;
        this.#heardCloning = true;
      });
      await events.mirrorProblemChanged.listen(({ payload }) => {
        this.mirrorProblem = payload;
        this.#heardProblem = true;
      });
      await events.mirrorQuestionChanged.listen(({ payload }) => {
        this.mirrorQuestion = payload;
        this.#heardQuestion = true;
      });
      await events.mirrorStatesChanged.listen(({ payload }) => {
        this.mirrorStates = payload;
        this.#heardStates = true;
      });
      await events.newVersionFound.listen(({ payload }) => {
        this.newVersion = payload;
      });
      // Calibrate the monotonic clock offset in parallel so a slow `timeRunning()` reply doesn't hold up
      // showing the account status, last sync, or rate-limit state.
      const calibrated = this.#calibrateClock();
      const current = await commands.status();
      const lastSync = await commands.lastSync();
      const syncActivity = await commands.syncActivity();
      const refreshSchedule = await commands.refreshSchedule();
      const hourPoints = await commands.hourPoints();
      const pointsBack = await commands.pointsBack();
      const inFlight = await commands.inFlight();
      const cloning = await commands.cloning();
      const mirrorProblem = await commands.mirrorProblem();
      const mirrorQuestion = await commands.mirrorQuestion();
      const mirrorStates = await commands.mirrorStates();
      const newVersion = await commands.newVersion();
      // An event that arrived while asking is newer than these answers.
      this.status ??= current;
      this.lastSync ??= lastSync;
      if (!this.#heardActivity) {
        this.#rawSyncActivity = syncActivity;
        this.syncActivity = projectSyncActivity(syncActivity, this.#clockOffset);
      }
      if (!this.#heardRefreshSchedule) {
        this.#rawRefreshSchedule = refreshSchedule;
        this.refreshSchedule = projectRefreshSchedule(refreshSchedule, this.#clockOffset);
      }
      if (!this.#heardPoints) this.hourPoints = hourPoints;
      if (!this.#heardBack) this.pointsBack = pointsBack;
      if (!this.#heardInFlight) this.inFlight = inFlight;
      if (!this.#heardCloning) this.cloning = cloning;
      if (!this.#heardProblem) this.mirrorProblem = mirrorProblem;
      if (!this.#heardQuestion) this.mirrorQuestion = mirrorQuestion;
      if (!this.#heardStates) this.mirrorStates = mirrorStates;
      this.newVersion ??= newVersion;
      await calibrated;
      if (this.#clockUncertainty > CALIBRATION_CEILING_MS) {
        await this.#calibrateClock();
      }
    } catch (e) {
      this.error = String(e);
    }
  }

  /** Samples `timeRunning()` and keeps the offset from the narrowest round trip so a slow startup IPC reply
   * doesn't skew every subsequent refresh countdown. */
  async #calibrateClock() {
    if (this.#calibrating) return;
    this.#calibrating = true;
    try {
      const before = performance.now();
      const running = await commands.timeRunning();
      const after = performance.now();
      const rtt = after - before;
      if (running !== null && rtt < this.#clockUncertainty) {
        this.#clockOffset = (before + after) / 2 - running;
        this.#clockUncertainty = rtt;
        this.refreshSchedule = projectRefreshSchedule(this.#rawRefreshSchedule, this.#clockOffset);
        this.syncActivity = projectSyncActivity(this.#rawSyncActivity, this.#clockOffset);
      }
    } catch {
      // Keep the best offset sampled so far rather than surfacing calibration failures over live status.
    } finally {
      this.#calibrating = false;
    }
  }

  /** Asks the core to refresh the open Repository now, and to read the token at once after a read that found
   * none. The answers come as events. */
  async refresh() {
    try {
      await commands.refresh();
    } catch (e) {
      this.error = String(e);
    }
  }

  /** Asks the core to look at git and the disk again. The answer comes as an event. */
  async checkMirrorsAgain() {
    try {
      await commands.checkMirrorsAgain();
    } catch (e) {
      this.error = String(e);
    }
  }
}
