import { beforeEach, describe, expect, it, vi } from "vitest";
import { commands, events } from "$lib/data/bindings";
import { HOUR_POINTS, OCTOCAT_ONLINE, statusOf } from "$lib/testing/fixtures";
import {
  isOffline,
  projectRefreshSchedule,
  projectSyncActivity,
  StatusState,
  type RefreshScheduleSnapshot,
  type RepositoryMirror,
  type Status,
  type SyncActivitySnapshot,
} from "./status.svelte";

vi.mock("$lib/data/bindings", () => ({
  commands: {
    status: vi.fn(),
    lastSync: vi.fn(),
    syncActivity: vi.fn(),
    refreshSchedule: vi.fn(),
    timeRunning: vi.fn(),
    hourPoints: vi.fn(),
    pointsBack: vi.fn(),
    inFlight: vi.fn(),
    cloning: vi.fn(),
    mirrorProblem: vi.fn(),
    mirrorQuestion: vi.fn(),
    mirrorStates: vi.fn(),
    newVersion: vi.fn(),
    refresh: vi.fn(),
    checkMirrorsAgain: vi.fn(),
  },
  events: {
    statusChanged: { listen: vi.fn() },
    lastSyncChanged: { listen: vi.fn() },
    syncActivityChanged: { listen: vi.fn() },
    refreshScheduleChanged: { listen: vi.fn() },
    hourPointsChanged: { listen: vi.fn() },
    pointsBackChanged: { listen: vi.fn() },
    inFlightChanged: { listen: vi.fn() },
    cloningChanged: { listen: vi.fn() },
    mirrorProblemChanged: { listen: vi.fn() },
    mirrorQuestionChanged: { listen: vi.fn() },
    mirrorStatesChanged: { listen: vi.fn() },
    newVersionFound: { listen: vi.fn() },
  },
}));

const online: Status = OCTOCAT_ONLINE;
const offline: Status = statusOf({ state: "offline" });

/** Catches the listener StatusState registers, so a test can send it events as the core would. */
const catchListener = () => {
  const listener = vi.fn();
  vi.mocked(events.statusChanged.listen).mockImplementation(async (callback) => {
    listener.mockImplementation((payload: Status) => {
      callback({ event: "status-changed", id: 1, payload });
    });
    return () => {};
  });
  return listener;
};

const synced = { repository: "python/cpython", at: "2026-11-05T12:00:00Z" };

/** Catches the listener for the last sync, as `catchListener` does for the status. */
const catchLastSync = () => {
  const listener = vi.fn();
  vi.mocked(events.lastSyncChanged.listen).mockImplementation(async (callback) => {
    listener.mockImplementation((payload: typeof synced) => {
      callback({ event: "last-sync-changed", id: 1, payload });
    });
    return () => {};
  });
  return listener;
};

describe("StatusState's last sync", () => {
  beforeEach(() => {
    vi.resetAllMocks();
    catchListener();
    vi.mocked(commands.status).mockResolvedValue(online);
    vi.mocked(commands.syncActivity).mockResolvedValue(null);
    vi.mocked(commands.refreshSchedule).mockResolvedValue(null);
    vi.mocked(commands.timeRunning).mockResolvedValue(0);
  });

  describe("the sync under way", () => {
    const activity: SyncActivitySnapshot = {
      open: {
        repository: "python/cpython",
        part: "window",
        pages: 3,
        load: null,
        elapsed: null,
        estimate: null,
      },
      paused_until: null,
      elsewhere: [],
    };
    const catchActivity = () => {
      const listener = vi.fn<(payload: SyncActivitySnapshot | null) => void>();
      vi.mocked(events.syncActivityChanged.listen).mockImplementation(async (callback) => {
        listener.mockImplementation((payload) => {
          callback({ event: "sync-activity-changed", id: 1, payload });
        });
        return () => {};
      });
      return listener;
    };

    it("holds what the core says when the window loads", async () => {
      catchLastSync();
      catchActivity();
      vi.mocked(commands.syncActivity).mockResolvedValue(activity);
      const state = new StatusState();
      await state.load();
      expect(state.syncActivity).toEqual(activity);
    });

    it("projects first-sync elapsed timers onto performance.now() and re-projects after calibration", async () => {
      const now = vi
        .spyOn(performance, "now")
        // Initial calibration: 200 ms round trip (above ceiling), midpoint 200 - 700 = -500.
        .mockReturnValueOnce(100)
        .mockReturnValueOnce(300)
        // Follow-up at end of load(): 300 ms (worse), ignored.
        .mockReturnValueOnce(400)
        .mockReturnValueOnce(700)
        // Recalibration triggered by sync-activity event with elapsed: 2 ms round trip, offset = -600.
        .mockReturnValueOnce(1_000)
        .mockReturnValueOnce(1_002);
      try {
        catchLastSync();
        const activityChanged = catchActivity();
        vi.mocked(commands.timeRunning)
          .mockResolvedValueOnce(700)
          .mockResolvedValueOnce(1_000)
          .mockResolvedValueOnce(1_601);
        const withTiming: SyncActivitySnapshot = {
          open: {
            repository: "python/cpython",
            part: "window",
            pages: 3,
            load: null,
            elapsed: { prior_ms: 4_000, since_ms: 10_000 },
            estimate: { scope: "recent_issues", remaining_ms: 60_000 },
          },
          paused_until: null,
          elsewhere: [],
        };
        vi.mocked(commands.syncActivity).mockResolvedValue(withTiming);
        const state = new StatusState();
        await state.load();
        expect(state.syncActivity?.open?.elapsed).toEqual({ priorMs: 4_000, sinceAt: 9_500 });
        expect(state.syncActivity?.open?.estimate).toEqual({ scope: "recent_issues", remaining_ms: 60_000 });

        // Event with elapsed triggers recalibration and re-projects onto the tighter offset (-600).
        activityChanged(withTiming);
        await vi.waitFor(() => {
          expect(state.syncActivity?.open?.elapsed).toEqual({ priorMs: 4_000, sinceAt: 9_400 });
        });
      } finally {
        now.mockRestore();
      }
    });

    it("handles null snapshots and null offsets in projectSyncActivity", () => {
      expect(projectSyncActivity(null, -500)).toBeNull();
      expect(projectSyncActivity({ open: null, paused_until: null, elsewhere: ["a/b"] }, null)).toEqual({
        open: null,
        paused_until: null,
        elsewhere: ["a/b"],
      });
      const running: SyncActivitySnapshot = {
        open: {
          repository: "python/cpython",
          part: "window",
          pages: 3,
          load: null,
          elapsed: { prior_ms: 1_000, since_ms: 5_000 },
          estimate: { scope: "recent_issues", remaining_ms: 90_000 },
        },
        paused_until: null,
        elsewhere: [],
      };
      expect(projectSyncActivity(running, null)?.open).toEqual({
        ...running.open,
        elapsed: null,
      });
      expect(projectSyncActivity(running, -500)?.open?.elapsed).toEqual({
        priorMs: 1_000,
        sinceAt: 4_500,
      });
    });

    it("follows the core, down to nothing", async () => {
      catchLastSync();
      const activityChanged = catchActivity();
      vi.mocked(commands.syncActivity).mockResolvedValue(activity);
      const state = new StatusState();
      await state.load();
      activityChanged(null);
      expect(state.syncActivity).toBeNull();
    });

    it("lets an event that arrives while asking win, even one that says nothing", async () => {
      catchLastSync();
      const activityChanged = catchActivity();
      vi.mocked(commands.syncActivity).mockImplementation(async () => {
        activityChanged(null);
        return activity;
      });
      const state = new StatusState();
      await state.load();
      expect(state.syncActivity).toBeNull();
    });
  });

  describe("the refresh schedule", () => {
    const schedule = {
      repository: "python/cpython",
      state: {
        kind: "scheduled",
        started_ms: 10_000,
        due_ms: 190_000,
      },
    } as const;
    const catchSchedule = () => {
      const listener = vi.fn<(payload: RefreshScheduleSnapshot | null) => void>();
      vi.mocked(events.refreshScheduleChanged.listen).mockImplementation(async (callback) => {
        listener.mockImplementation((payload) => {
          callback({ event: "refresh-schedule-changed", id: 1, payload });
        });
        return () => {};
      });
      return listener;
    };

    it("projects snapshots onto performance.now() with the calibrated offset regardless of IPC delay", async () => {
      const now = vi.spyOn(performance, "now").mockReturnValueOnce(100).mockReturnValueOnce(104);
      try {
        catchLastSync();
        const changed = catchSchedule();
        // At performance.now() midpoint 102 ms, the core's Started clock is at 602 ms -> offset = -500 ms.
        vi.mocked(commands.timeRunning).mockResolvedValue(602);
        vi.mocked(commands.refreshSchedule).mockResolvedValue(schedule);
        const state = new StatusState();
        await state.load();
        expect(state.refreshSchedule).toEqual({
          repository: "python/cpython",
          state: { kind: "scheduled", startedAt: 9_500, dueAt: 189_500 },
        });

        // A delayed event handled 5 seconds later keeps the exact same deadline instead of shifting +5s.
        now.mockReturnValue(5_102);
        changed(schedule);
        expect(state.refreshSchedule).toEqual({
          repository: "python/cpython",
          state: { kind: "scheduled", startedAt: 9_500, dueAt: 189_500 },
        });
      } finally {
        now.mockRestore();
      }
    });

    it("re-projects a schedule event that arrived before timeRunning calibrated the clock offset", async () => {
      const now = vi.spyOn(performance, "now").mockReturnValue(200);
      try {
        catchLastSync();
        const changed = catchSchedule();
        vi.mocked(commands.timeRunning).mockImplementation(async () => {
          changed(schedule);
          return 700;
        });
        const state = new StatusState();
        await state.load();
        // offset = 200 - 700 = -500 ms.
        expect(state.refreshSchedule).toEqual({
          repository: "python/cpython",
          state: { kind: "scheduled", startedAt: 9_500, dueAt: 189_500 },
        });
      } finally {
        now.mockRestore();
      }
    });

    it("re-calibrates after a slow startup round trip and keeps the narrowest sample", async () => {
      const now = vi
        .spyOn(performance, "now")
        // 1st sample during load(): 5000 ms round trip -> skewed offset (+2000 ms instead of -500 ms).
        .mockReturnValueOnce(100)
        .mockReturnValueOnce(5_100)
        // 2nd sample at end of load(): 6000 ms (worse) -> ignored; keeps previous offset and stays > 100 ms.
        .mockReturnValueOnce(5_200)
        .mockReturnValueOnce(11_200)
        // 3rd sample triggered by a later scheduled event: rejects -> keeps previous offset.
        .mockReturnValueOnce(11_300)
        // 4th sample triggered by the next scheduled event: 2 ms round trip -> snaps to -500 ms and stops.
        .mockReturnValueOnce(12_000)
        .mockReturnValueOnce(12_002);
      try {
        catchLastSync();
        const changed = catchSchedule();
        vi.mocked(commands.timeRunning)
          .mockResolvedValueOnce(600)
          .mockResolvedValueOnce(5_700)
          .mockRejectedValueOnce(new Error("busy"))
          .mockResolvedValueOnce(12_501);
        vi.mocked(commands.refreshSchedule).mockResolvedValue(schedule);
        const state = new StatusState();
        await state.load();
        // Still holding the initial skewed offset (midpoint 2600 - 600 = +2000) after the worse 2nd sample.
        expect(state.refreshSchedule).toEqual({
          repository: "python/cpython",
          state: { kind: "scheduled", startedAt: 12_000, dueAt: 192_000 },
        });
        expect(state.error).toBeUndefined();

        // A failing background recalibration leaves the previous offset intact without setting an error.
        changed(schedule);
        await Promise.resolve();
        await Promise.resolve();
        expect(state.refreshSchedule).toEqual({
          repository: "python/cpython",
          state: { kind: "scheduled", startedAt: 12_000, dueAt: 192_000 },
        });
        expect(state.error).toBeUndefined();

        // Next scheduled event gets a tight 2 ms round trip (midpoint 12001 - 12501 = -500) and stops
        // retrying.
        changed(schedule);
        await vi.waitFor(() => {
          expect(state.refreshSchedule).toEqual({
            repository: "python/cpython",
            state: { kind: "scheduled", startedAt: 9_500, dueAt: 189_500 },
          });
        });
        const callsAfterTight = vi.mocked(commands.timeRunning).mock.calls.length;
        changed(schedule);
        await Promise.resolve();
        expect(vi.mocked(commands.timeRunning).mock.calls.length).toBe(callsAfterTight);
      } finally {
        now.mockRestore();
      }
    });

    it("loads account status and last sync without waiting for timeRunning(), then projects the schedule", async () => {
      const now = vi.spyOn(performance, "now").mockReturnValue(200);
      try {
        catchLastSync();
        catchSchedule();
        let finishCalibration!: (running: number) => void;
        vi.mocked(commands.timeRunning).mockImplementation(
          () =>
            new Promise<number>((resolve) => {
              finishCalibration = resolve;
            }),
        );
        vi.mocked(commands.lastSync).mockResolvedValue(synced);
        vi.mocked(commands.refreshSchedule).mockResolvedValue(schedule);

        const state = new StatusState();
        const loading = state.load();
        await vi.waitFor(() => {
          expect(state.status).toEqual(online);
          expect(state.lastSync).toEqual(synced);
        });
        expect(state.refreshSchedule).toBeNull();

        finishCalibration(700);
        await loading;
        expect(state.refreshSchedule).toEqual({
          repository: "python/cpython",
          state: { kind: "scheduled", startedAt: 9_500, dueAt: 189_500 },
        });
      } finally {
        now.mockRestore();
      }
    });

    it("handles null clock offsets and passes through queued and running snapshots", async () => {
      expect(projectRefreshSchedule(null, -500)).toBeNull();
      expect(projectRefreshSchedule(schedule, null)).toBeNull();
      expect(
        projectRefreshSchedule({ repository: "python/cpython", state: { kind: "queued" } }, null),
      ).toEqual({ repository: "python/cpython", state: { kind: "queued" } });
      expect(
        projectRefreshSchedule(
          { repository: "python/cpython", state: { kind: "running", prior_ms: 2_000, since_ms: 10_000 } },
          null,
        ),
      ).toEqual({ repository: "python/cpython", state: { kind: "running", elapsed: null } });
      expect(
        projectRefreshSchedule(
          { repository: "python/cpython", state: { kind: "running", prior_ms: 2_000, since_ms: 10_000 } },
          -500,
        ),
      ).toEqual({
        repository: "python/cpython",
        state: { kind: "running", elapsed: { priorMs: 2_000, sinceAt: 9_500 } },
      });

      catchLastSync();
      catchSchedule();
      vi.mocked(commands.timeRunning).mockResolvedValue(null);
      vi.mocked(commands.refreshSchedule).mockResolvedValue(schedule);
      const state = new StatusState();
      await state.load();
      expect(state.refreshSchedule).toBeNull();
    });

    it("follows the core, down to nothing", async () => {
      catchLastSync();
      const changed = catchSchedule();
      vi.mocked(commands.refreshSchedule).mockResolvedValue(schedule);
      const state = new StatusState();
      await state.load();
      changed(null);
      expect(state.refreshSchedule).toBeNull();
    });

    it("lets an event that arrives while asking win, even one that says nothing", async () => {
      catchLastSync();
      const changed = catchSchedule();
      vi.mocked(commands.refreshSchedule).mockImplementation(async () => {
        changed(null);
        return schedule;
      });
      const state = new StatusState();
      await state.load();
      expect(state.refreshSchedule).toBeNull();
    });
  });

  describe("the hour's points", () => {
    const points = HOUR_POINTS;
    const catchPoints = () => {
      const listener = vi.fn<(payload: typeof points | null) => void>();
      vi.mocked(events.hourPointsChanged.listen).mockImplementation(async (callback) => {
        listener.mockImplementation((payload) => {
          callback({ event: "hour-points-changed", id: 1, payload });
        });
        return () => {};
      });
      return listener;
    };

    it("holds nothing until GitHub's first answer says", async () => {
      catchLastSync();
      catchPoints();
      vi.mocked(commands.hourPoints).mockResolvedValue(null);
      const state = new StatusState();
      await state.load();
      expect(state.hourPoints).toBeNull();
    });

    it("holds what the core says when the window loads, then follows each answer", async () => {
      catchLastSync();
      const pointsChanged = catchPoints();
      vi.mocked(commands.hourPoints).mockResolvedValue(points);
      const state = new StatusState();
      await state.load();
      expect(state.hourPoints).toEqual(points);
      const later = { ...points, used: 3761, remaining: 1239, spent: 3611 };
      pointsChanged(later);
      expect(state.hourPoints).toEqual(later);
      pointsChanged(null);
      expect(state.hourPoints).toBeNull();
    });

    it("lets points that arrive while asking win", async () => {
      catchLastSync();
      const pointsChanged = catchPoints();
      const later = { ...points, spent: 3611 };
      vi.mocked(commands.hourPoints).mockImplementation(async () => {
        pointsChanged(later);
        return points;
      });
      const state = new StatusState();
      await state.load();
      expect(state.hourPoints).toEqual(later);
    });

    it("lets a reset that arrives while asking win", async () => {
      catchLastSync();
      const pointsChanged = catchPoints();
      vi.mocked(commands.hourPoints).mockImplementation(async () => {
        pointsChanged(null);
        return points;
      });
      const state = new StatusState();
      await state.load();
      expect(state.hourPoints).toBeNull();
    });
  });

  describe("the time GitHub's points come back", () => {
    const back = { at: "2026-11-21T14:00:00Z" };
    const catchBack = () => {
      const listener = vi.fn<(payload: typeof back | null) => void>();
      vi.mocked(events.pointsBackChanged.listen).mockImplementation(async (callback) => {
        listener.mockImplementation((payload) => {
          callback({ event: "points-back-changed", id: 1, payload });
        });
        return () => {};
      });
      return listener;
    };

    it("holds what the core says when the window loads, then follows the gate", async () => {
      catchLastSync();
      const backChanged = catchBack();
      vi.mocked(commands.pointsBack).mockResolvedValue(null);
      const state = new StatusState();
      await state.load();
      expect(state.pointsBack).toBeNull();
      backChanged(back);
      expect(state.pointsBack).toEqual(back);
      backChanged(null);
      expect(state.pointsBack).toBeNull();
    });

    it("lets a gate that opens while asking win", async () => {
      catchLastSync();
      const backChanged = catchBack();
      vi.mocked(commands.pointsBack).mockImplementation(async () => {
        backChanged(null);
        return back;
      });
      const state = new StatusState();
      await state.load();
      expect(state.pointsBack).toBeNull();
    });
  });

  describe("the request to GitHub in flight", () => {
    const inFlight = {
      asked: { kind: "refresh" as const, repository: "python/cpython" },
      since: "2026-11-22T10:00:00Z",
    };
    const catchInFlight = () => {
      const listener = vi.fn<(payload: typeof inFlight | null) => void>();
      vi.mocked(events.inFlightChanged.listen).mockImplementation(async (callback) => {
        listener.mockImplementation((payload) => {
          callback({ event: "in-flight-changed", id: 1, payload });
        });
        return () => {};
      });
      return listener;
    };

    it("holds the request out when the window loads, then follows each one", async () => {
      catchLastSync();
      const inFlightChanged = catchInFlight();
      vi.mocked(commands.inFlight).mockResolvedValue(inFlight);
      const state = new StatusState();
      await state.load();
      expect(state.inFlight).toEqual(inFlight);
      inFlightChanged(null);
      expect(state.inFlight).toBeNull();
    });

    it("lets a request that ends while asking win", async () => {
      catchLastSync();
      const inFlightChanged = catchInFlight();
      vi.mocked(commands.inFlight).mockImplementation(async () => {
        inFlightChanged(null);
        return inFlight;
      });
      const state = new StatusState();
      await state.load();
      expect(state.inFlight).toBeNull();
    });
  });

  describe("a mirror's clone under way", () => {
    const cloning = { repository: "python/cpython", progress: { stage: "receiving", percent: 42 } } as const;
    const catchCloning = () => {
      const listener = vi.fn<(payload: typeof cloning | null) => void>();
      vi.mocked(events.cloningChanged.listen).mockImplementation(async (callback) => {
        listener.mockImplementation((payload) => {
          callback({ event: "cloning-changed", id: 1, payload });
        });
        return () => {};
      });
      return listener;
    };

    it("holds what the core says when the window loads", async () => {
      catchLastSync();
      catchCloning();
      vi.mocked(commands.cloning).mockResolvedValue(cloning);
      const state = new StatusState();
      await state.load();
      expect(state.cloning).toEqual(cloning);
    });

    it("follows the core, down to nothing", async () => {
      catchLastSync();
      const cloningChanged = catchCloning();
      vi.mocked(commands.cloning).mockResolvedValue(cloning);
      const state = new StatusState();
      await state.load();
      cloningChanged(null);
      expect(state.cloning).toBeNull();
    });

    it("lets an event that arrives while asking win, even one that says nothing", async () => {
      catchLastSync();
      const cloningChanged = catchCloning();
      vi.mocked(commands.cloning).mockImplementation(async () => {
        cloningChanged(null);
        return cloning;
      });
      const state = new StatusState();
      await state.load();
      expect(state.cloning).toBeNull();
    });
  });

  describe("the question of where a mirror gets its objects", () => {
    const catchQuestion = () => {
      const listener = vi.fn<(payload: string | null) => void>();
      vi.mocked(events.mirrorQuestionChanged.listen).mockImplementation(async (callback) => {
        listener.mockImplementation((payload) => {
          callback({ event: "mirror-question-changed", id: 1, payload });
        });
        return () => {};
      });
      return listener;
    };

    it("holds what the core says when the window loads", async () => {
      catchLastSync();
      catchQuestion();
      vi.mocked(commands.mirrorQuestion).mockResolvedValue("python/cpython");
      const state = new StatusState();
      await state.load();
      expect(state.mirrorQuestion).toBe("python/cpython");
    });

    it("follows the core, down to nothing", async () => {
      catchLastSync();
      const questionChanged = catchQuestion();
      vi.mocked(commands.mirrorQuestion).mockResolvedValue("python/cpython");
      const state = new StatusState();
      await state.load();
      questionChanged(null);
      expect(state.mirrorQuestion).toBeNull();
    });

    it("lets an event that arrives while asking win, even one that says nothing", async () => {
      catchLastSync();
      const questionChanged = catchQuestion();
      vi.mocked(commands.mirrorQuestion).mockImplementation(async () => {
        questionChanged(null);
        return "python/cpython";
      });
      const state = new StatusState();
      await state.load();
      expect(state.mirrorQuestion).toBeNull();
    });
  });

  describe("a newer version", () => {
    const newVersion = {
      version: "0.3.0",
      page: "https://github.com/tsugiki/tsugiki/releases/tag/v0.3.0",
    };
    const newer = { ...newVersion, version: "0.4.0" };
    const catchNewVersion = () => {
      const listener = vi.fn<(payload: typeof newVersion) => void>();
      vi.mocked(events.newVersionFound.listen).mockImplementation(async (callback) => {
        listener.mockImplementation((payload) => {
          callback({ event: "new-version-found", id: 1, payload });
        });
        return () => {};
      });
      return listener;
    };

    it("is nothing until a check finds one", async () => {
      catchLastSync();
      catchNewVersion();
      vi.mocked(commands.newVersion).mockResolvedValue(null);
      const state = new StatusState();
      await state.load();
      expect(state.newVersion).toBeNull();
    });

    it("holds what the core found before the window loaded, then follows it", async () => {
      catchLastSync();
      const found = catchNewVersion();
      vi.mocked(commands.newVersion).mockResolvedValue(newVersion);
      const state = new StatusState();
      await state.load();
      expect(state.newVersion).toEqual(newVersion);
      found(newer);
      expect(state.newVersion).toEqual(newer);
    });

    it("lets an event that arrives while asking win", async () => {
      catchLastSync();
      const found = catchNewVersion();
      vi.mocked(commands.newVersion).mockImplementation(async () => {
        found(newer);
        return newVersion;
      });
      const state = new StatusState();
      await state.load();
      expect(state.newVersion).toEqual(newer);
    });
  });

  describe("each Repository's mirror", () => {
    const cloning: RepositoryMirror[] = [
      { repository: "python/cpython", state: { state: "cloning", progress: { stage: "starting" } } },
      { repository: "python/peps", state: { state: "waiting", behind: "python/cpython" } },
    ];
    const ready: RepositoryMirror[] = [{ repository: "python/cpython", state: { state: "ready" } }];
    const catchStates = () => {
      const listener = vi.fn<(payload: RepositoryMirror[]) => void>();
      vi.mocked(events.mirrorStatesChanged.listen).mockImplementation(async (callback) => {
        listener.mockImplementation((payload) => {
          callback({ event: "mirror-states-changed", id: 1, payload });
        });
        return () => {};
      });
      return listener;
    };

    it("holds what the core says when the window loads", async () => {
      catchLastSync();
      catchStates();
      vi.mocked(commands.mirrorStates).mockResolvedValue(cloning);
      const state = new StatusState();
      await state.load();
      expect(state.mirrorStates).toEqual(cloning);
    });

    it("follows the core as a mirror changes", async () => {
      catchLastSync();
      const statesChanged = catchStates();
      vi.mocked(commands.mirrorStates).mockResolvedValue(cloning);
      const state = new StatusState();
      await state.load();
      statesChanged(ready);
      expect(state.mirrorStates).toEqual(ready);
    });

    it("lets an event that arrives while asking win", async () => {
      catchLastSync();
      const statesChanged = catchStates();
      vi.mocked(commands.mirrorStates).mockImplementation(async () => {
        statesChanged(ready);
        return cloning;
      });
      const state = new StatusState();
      await state.load();
      expect(state.mirrorStates).toEqual(ready);
    });
  });

  describe("why no mirror can be made", () => {
    const short = {
      kind: "disk_short",
      repository: "python/cpython",
      folder: "D:\\Tsugiki",
      needed_mb: 6144,
      free_mb: 1024,
    } as const;
    const catchProblem = () => {
      const listener = vi.fn<(payload: typeof short | null) => void>();
      vi.mocked(events.mirrorProblemChanged.listen).mockImplementation(async (callback) => {
        listener.mockImplementation((payload) => {
          callback({ event: "mirror-problem-changed", id: 1, payload });
        });
        return () => {};
      });
      return listener;
    };

    it("holds what the core says when the window loads", async () => {
      catchLastSync();
      catchProblem();
      vi.mocked(commands.mirrorProblem).mockResolvedValue(short);
      const state = new StatusState();
      await state.load();
      expect(state.mirrorProblem).toEqual(short);
    });

    it("follows the core, down to nothing", async () => {
      catchLastSync();
      const problemChanged = catchProblem();
      vi.mocked(commands.mirrorProblem).mockResolvedValue(short);
      const state = new StatusState();
      await state.load();
      problemChanged(null);
      expect(state.mirrorProblem).toBeNull();
    });

    it("lets an event that arrives while asking win, even one that says nothing", async () => {
      catchLastSync();
      const problemChanged = catchProblem();
      vi.mocked(commands.mirrorProblem).mockImplementation(async () => {
        problemChanged(null);
        return short;
      });
      const state = new StatusState();
      await state.load();
      expect(state.mirrorProblem).toBeNull();
    });

    it("asks the core to look again", async () => {
      vi.mocked(commands.checkMirrorsAgain).mockResolvedValue(undefined);
      const state = new StatusState();
      await state.checkMirrorsAgain();
      expect(commands.checkMirrorsAgain).toHaveBeenCalledOnce();
      expect(state.error).toBeUndefined();
    });

    it("says when it can't ask to look again", async () => {
      vi.mocked(commands.checkMirrorsAgain).mockRejectedValue(new Error("no IPC"));
      const state = new StatusState();
      await state.checkMirrorsAgain();
      expect(state.error).toBe("Error: no IPC");
    });
  });

  it("holds what the core says when the window loads", async () => {
    catchLastSync();
    vi.mocked(commands.lastSync).mockResolvedValue(synced);
    const state = new StatusState();
    expect(state.lastSync).toBeNull();
    await state.load();
    expect(state.lastSync).toEqual(synced);
  });

  it("follows the core's events", async () => {
    const send = catchLastSync();
    vi.mocked(commands.lastSync).mockResolvedValue(null);
    const state = new StatusState();
    await state.load();
    expect(state.lastSync).toBeNull();
    send(synced);
    expect(state.lastSync).toEqual(synced);
  });

  it("keeps an event that arrives while it is still asking", async () => {
    const send = catchLastSync();
    vi.mocked(commands.lastSync).mockImplementation(async () => {
      send(synced);
      return { repository: "python/cpython", at: null };
    });
    const state = new StatusState();
    await state.load();
    expect(state.lastSync).toEqual(synced);
  });

  it("asks the core to refresh", async () => {
    vi.mocked(commands.refresh).mockResolvedValue(undefined);
    const state = new StatusState();
    await state.refresh();
    expect(commands.refresh).toHaveBeenCalledOnce();
    expect(state.error).toBeUndefined();
  });

  it("says when it can't ask", async () => {
    vi.mocked(commands.refresh).mockRejectedValue(new Error("no IPC"));
    const state = new StatusState();
    await state.refresh();
    expect(state.error).toBe("Error: no IPC");
  });
});

describe("StatusState", () => {
  beforeEach(() => {
    vi.resetAllMocks();
    vi.mocked(commands.syncActivity).mockResolvedValue(null);
    vi.mocked(commands.refreshSchedule).mockResolvedValue(null);
    vi.mocked(commands.timeRunning).mockResolvedValue(0);
  });

  it("holds what the core says when the window loads", async () => {
    catchListener();
    vi.mocked(commands.status).mockResolvedValue(online);
    const state = new StatusState();
    expect(state.status).toBeUndefined();
    await state.load();
    expect(state.status).toEqual(online);
    expect(state.error).toBeUndefined();
  });

  it("follows the core's events", async () => {
    const send = catchListener();
    vi.mocked(commands.status).mockResolvedValue(online);
    const state = new StatusState();
    await state.load();
    send(offline);
    expect(state.status).toEqual(offline);
  });

  it("keeps an event that arrives while it is still asking, since that is newer", async () => {
    const send = catchListener();
    vi.mocked(commands.status).mockImplementation(async () => {
      send(online);
      return offline;
    });
    const state = new StatusState();
    await state.load();
    expect(state.status).toEqual(online);
  });

  it("listens before it asks, so no change is lost in between", async () => {
    catchListener();
    vi.mocked(commands.status).mockResolvedValue(online);
    await new StatusState().load();
    const listened = vi.mocked(events.statusChanged.listen).mock.invocationCallOrder[0];
    const asked = vi.mocked(commands.status).mock.invocationCallOrder[0];
    expect(listened).toBeLessThan(asked as number);
  });

  it("forgets a failed question when the core's next event arrives", async () => {
    const send = catchListener();
    vi.mocked(commands.status).mockRejectedValue(new Error("not yet"));
    const state = new StatusState();
    await state.load();
    expect(state.error).toBe("Error: not yet");
    send(online);
    expect(state.status).toEqual(online);
    expect(state.error).toBeUndefined();
  });

  it("holds the error when the core can't be reached", async () => {
    vi.mocked(events.statusChanged.listen).mockRejectedValue(new Error("no IPC outside Tauri"));
    const state = new StatusState();
    await state.load();
    expect(state.status).toBeUndefined();
    expect(state.error).toBe("Error: no IPC outside Tauri");
  });
});

it("says GitHub can't be reached while the account says offline, and while Refresh asks it again", () => {
  const login = "octocat";
  const broken = { kind: "internal", message: "Broken." } as const;
  const statuses: Status[] = [
    statusOf({ state: "offline" }),
    statusOf({ state: "offline_as", last_login: login }),
    statusOf({ state: "reconnecting" }),
    statusOf({ state: "reconnecting_as", last_login: login }, broken),
    statusOf({ state: "online", login }),
    statusOf({ state: "connecting" }),
    statusOf({ state: "connecting_as", last_login: login }),
    statusOf({ state: "no_token", message: "Install gh." }),
    statusOf({ state: "refused", message: "Sign in." }),
    statusOf({ state: "online", login }, broken),
    statusOf({ state: "unconfirmed" }, broken),
    statusOf({ state: "unconfirmed_as", last_login: login }, broken),
    statusOf({ state: "stopped" }, broken),
  ];

  const offline = [...statuses.map(isOffline), isOffline(undefined)];

  expect(offline).toEqual([true, true, true, true, ...Array<boolean>(10).fill(false)]);
});
