import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Answer, DefinitionLookup, DiffLine, Hit, LineInDiff, Waiting } from "$lib/data/bindings";
import {
  diffFile,
  diffThread,
  foundText,
  newsTarget,
  ok,
  readyFiles,
  refused,
  reviewComment,
  saved,
  strandedGone,
  type ReadyFiles,
} from "$lib/testing/fixtures";
import { nextTask } from "$lib/testing/helpers";
import { bareDetail } from "$lib/testing/state";
import normalizationCases from "$lib/testing/markdown-normalization.json";
import {
  CHUNK,
  COMPOSER_ID,
  DiffViewChoice,
  EXPAND,
  NOTICE_MS,
  PrFilesState,
  SPANS_WAIT,
  newThreadKey,
  normalizedDraft,
  strandedId,
  type DiffFile,
  type DiffRow,
  type DiffThread,
  type PrFiles,
} from "./pr-files.svelte";
import { FileView, type DiffSpot, type HistoryMove, type HistoryPlace } from "./file-view.svelte";
import { hud } from "./hud.svelte";
import type { HitCode } from "./hit-code.svelte";
import { remapKeys } from "./keymap.svelte";
import { PanesState } from "./panes.svelte";
import { PEEK_ID, PEEK_ROWS, type IndexNews, type Peek, type PeekLayout } from "./peek";
import type { YourReview } from "./workbench.svelte";

type Heard = (event: { payload: unknown }) => void;

/** The channel a lookup hears what it waits for on, which a test speaks into as the core would. */
interface FakeChannel {
  onmessage: (message: Waiting) => void;
}

/** The channel a lookup hears how the index of the server that answered goes on (#680). */
interface IndexChannel {
  onmessage: (message: IndexNews) => void;
}

vi.mock("$lib/data/channel", () => ({
  Channel: class {
    onmessage: (message: Waiting) => void = () => {};
  },
}));

/** Each hit's code the tab has made, in order, so a test can tell one made twice. */
const codes = vi.hoisted((): unknown[] => []);
vi.mock("./hit-code.svelte", async (original) => {
  const real = await original<typeof import("./hit-code.svelte")>();
  return {
    ...real,
    HitCode: class extends real.HitCode {
      constructor(...args: ConstructorParameters<typeof real.HitCode>) {
        super(...args);
        codes.push(this);
      }
    },
  };
});

const core = vi.hoisted(() => {
  const core = {
    pullRequestFiles: vi.fn(),
    acceptDiff: vi.fn(),
    pullRequestRows: vi.fn<(chunk: { start: number }) => Promise<unknown>>(),
    pullRequestSpans: vi.fn<(chunk: { start: number }, opened?: number[]) => Promise<unknown>>(),
    pullRequestLines: vi.fn<(lines: { file: number; start: number; end: number }) => Promise<unknown>>(),
    pullRequestFind: vi.fn<(search: { query: string }) => Promise<unknown>>(),
    definitions:
      vi.fn<(lookup: DefinitionLookup, waiting: FakeChannel, index: IndexChannel) => Promise<unknown>>(),
    cancelDefinitions: vi.fn(() => Promise.resolve()),
    documentHighlights: vi.fn<(lookup: DefinitionLookup) => Promise<unknown>>(),
    cancelHighlights: vi.fn<(ticket: number) => Promise<void>>(),
    pullRequestRow: vi.fn<(line: DiffLine) => Promise<unknown>>(),
    setFileViewed: vi.fn(),
    // Models the Store's conditional save (#1400): per place, a save applies only from the base
    // the Store holds; any other base comes back kept with the stored state. A pending check at
    // the place refuses every save and is what `read` reports, at the greater of its revision and
    // the saved row's. `hold` seeds the stored state a test's move leaves behind.
    saveUnsentText: vi.fn(),
    stored: new Map<
      string,
      { revision: number; body: string | null; check?: { revision: number; body: string } }
    >(),
    hold: (key: unknown, revision: number, body: string | null) => {
      const held = core.stored.get(JSON.stringify(key));
      core.stored.set(JSON.stringify(key), {
        revision,
        body,
        ...(held?.check !== undefined ? { check: held.check } : {}),
      });
    },
    check: (key: unknown, revision: number, body: string) => {
      const held = core.stored.get(JSON.stringify(key)) ?? { revision: 0, body: null };
      core.stored.set(JSON.stringify(key), { ...held, check: { revision, body } });
    },
    moveUnsentText: vi.fn(),
    cloning: vi.fn(),
    mirrorStates: vi.fn(),
    mirrorsHeld: vi.fn(),
    heard: {} as Record<string, Heard>,
    stopped: [] as string[],
    /** An event whose listener lands in `heard`, and whose stop lands in `stopped`. */
    listener: (name: string) => ({
      listen: (heard: Heard) => {
        core.heard[name] = heard;
        return Promise.resolve(() => core.stopped.push(name));
      },
    }),
  };
  return core;
});

vi.mock("$lib/data/bindings", async () => {
  const { prFilesEvents } = await import("$lib/testing/fixtures");
  return {
    commands: {
      pullRequestFiles: core.pullRequestFiles,
      pullRequestRows: core.pullRequestRows,
      pullRequestSpans: core.pullRequestSpans,
      pullRequestLines: core.pullRequestLines,
      pullRequestFind: core.pullRequestFind,
      definitions: core.definitions,
      cancelDefinitions: core.cancelDefinitions,
      documentHighlights: core.documentHighlights,
      cancelHighlights: core.cancelHighlights,
      pullRequestRow: core.pullRequestRow,
      setFileViewed: core.setFileViewed,
      saveUnsentText: core.saveUnsentText,
      moveUnsentText: core.moveUnsentText,
      acceptDiff: core.acceptDiff,
      cloning: core.cloning,
      mirrorStates: core.mirrorStates,
      mirrorsHeld: core.mirrorsHeld,
    },
    events: prFilesEvents((name) => core.listener(name).listen),
  };
});

/** A diff from `base` to `head`. */
const ready = (head: string, rows: number, files = [diffFile("NEWS", 0)], base = "base"): ReadyFiles =>
  readyFiles(rows, { head, base, files });

/** A file, a Generated one from row 10 to the third chunk, and a file in the third chunk. */
const withGenerated = (head: string) =>
  ready(head, 3 * CHUNK, [
    diffFile("Lib/ast.py", 0),
    diffFile("Python/generated_cases.c.h", 10, { generated: true }),
    diffFile("Lib/os.py", 2 * CHUNK),
  ]);

/** Where each chunk asked for starts. */
const starts = () => core.pullRequestRows.mock.calls.map(([chunk]) => chunk.start);

const added = (text: string): DiffRow => ({ kind: "added", new: 1, text });
/** The spans the fake core sends for the first row of the chunk at `start`. */
const keyword = (start: number) => [{ start: 0, end: start + 1, highlight: "keyword" as const }];
const cloning = { repository: "python/cpython", progress: { stage: "receiving", percent: 40 } } as const;

/** A HUD that notes what each jump it times says, numbered from 1. */
const timer = () => {
  const seen: string[] = [];
  const jumped = vi.fn(() => {
    const jump = String(jumped.mock.calls.length);
    return {
      rowsShown: (highlighted: boolean) =>
        seen.push(`${jump}: rows ${highlighted ? "highlighted" : "plain"}`),
      spansShown: () => seen.push(`${jump}: spans`),
    };
  });
  return { jumped, seen };
};

/** A bare Files tab for #`number` with a real DetailState owning its submitted-edit text (#1347),
 * as production's PrViewState owns its tab with itself. The owner is required by the constructor,
 * so no test state runs ownerless. Omitting an argument the tab has a default for passes the
 * default through. */
const bareFiles = (
  number: number,
  jumps: ConstructorParameters<typeof PrFilesState>[4] = hud,
  choice: DiffViewChoice | undefined = undefined,
  mode: "all" | "one" | undefined = undefined,
  historyMoved: ((move: HistoryMove) => void) | undefined = undefined,
  peekLayout: (() => PeekLayout) | undefined = undefined,
) =>
  new PrFilesState(
    "python/cpython",
    number,
    new PanesState(),
    bareDetail("python/cpython", number),
    jumps,
    choice,
    mode,
    historyMoved,
    peekLayout,
  );

const bare = async (
  answer: PrFiles | null = { state: "fetching" },
  jumps = timer(),
  choice = new DiffViewChoice(),
  number = 11,
) => {
  core.pullRequestFiles.mockResolvedValue(ok(answer));
  const files = bareFiles(number, jumps, choice);
  await files.load();
  return files;
};

/** The destination the #1401 move tests place stranded text on, and its composer's save key. */
const movedTo = { kind: "line", path: "NEWS", side: "RIGHT", line: 2, start: null, head: "abc" } as const;
const movedToKey = {
  repository: "python/cpython",
  kind: "new_thread",
  number: 11,
  target: movedTo,
} as const;

/** The line placement tests move stranded text to when it isn't the stranded draft's own. */
const elsewhere = { kind: "line", path: "NEWS", side: "RIGHT", line: 2, start: null, head: "abc" } as const;

/** A move the test releases when the flight is over: `placing` runs it, `land(landed)` answers it. */
const flight = (files: PrFilesState) => {
  let land!: (answer: { status: "ok"; data: number }) => void;
  core.moveUnsentText.mockReturnValueOnce(new Promise((resolve) => (land = resolve)));
  const placing = files.placeStranded(files.stranded[0]!, movedTo, 0);
  return { placing, land };
};

/** A Files tab for PR 11 that has loaded, with the core answering `answer`. */
const loaded = async (
  answer: PrFiles | null = { state: "fetching" },
  jumps = timer(),
  choice = new DiffViewChoice(),
) => bare(answer, jumps, choice);

/** Rows that come only when the test answers them. */
const heldRows = () => {
  let answer: (answer: unknown) => void = () => {};
  core.pullRequestRows.mockReturnValueOnce(
    new Promise((resolve) => {
      answer = resolve;
    }),
  );
  return (rows: unknown) => {
    answer(rows);
  };
};

/** Spans that come only when the test answers them. */
const heldSpans = () => {
  let answer: (answer: unknown) => void = () => {};
  core.pullRequestSpans.mockReturnValueOnce(
    new Promise((resolve) => {
      answer = resolve;
    }),
  );
  return (spans: unknown) => {
    answer(spans);
  };
};

beforeEach(() => {
  vi.resetAllMocks();
  codes.length = 0;
  core.heard = {};
  core.stopped = [];
  core.cloning.mockResolvedValue(null);
  core.mirrorStates.mockResolvedValue([]);
  core.mirrorsHeld.mockResolvedValue(false);
  core.pullRequestRows.mockImplementation(({ start }: { start: number }) =>
    Promise.resolve(ok([added(`row ${String(start)}`)])),
  );
  core.pullRequestSpans.mockImplementation(({ start }: { start: number }) =>
    Promise.resolve(ok([keyword(start)])),
  );
  core.pullRequestLines.mockImplementation(({ start, end }) => Promise.resolve(ok(headLines(start, end))));
  core.documentHighlights.mockResolvedValue(ok([]));
  core.cancelHighlights.mockResolvedValue();
  core.setFileViewed.mockResolvedValue(ok(null));
  core.stored.clear();
  core.saveUnsentText.mockImplementation(
    async (key: unknown, body: string | null, revision: number, basedOn: number) => {
      const held = core.stored.get(JSON.stringify(key)) ?? { revision: 0, body: null };
      // A pending check stands over the saved row: no save lands while it stands, and the kept
      // answer is the check at the greater revision, as the Store's `read` would report it.
      if (held.check !== undefined) {
        const at = Math.max(held.check.revision, held.revision);
        return ok({
          kind: "kept" as const,
          revision: at,
          state:
            held.check.revision >= held.revision
              ? { kind: "checking" as const, body: held.check.body }
              : held.body === null
                ? { kind: "empty" as const }
                : { kind: "draft" as const, body: held.body, not_sent: false },
        });
      }
      if (basedOn === held.revision && revision > held.revision) {
        core.stored.set(JSON.stringify(key), { revision, body });
        return saved;
      }
      return ok({
        kind: "kept" as const,
        revision: held.revision,
        state:
          held.body === null
            ? { kind: "empty" as const }
            : { kind: "draft" as const, body: held.body, not_sent: false },
      });
    },
  );
});

afterEach(() => {
  vi.useRealTimers();
  remapKeys({});
});

it("shows a chunk's rows with their spans when the spans come in time, and times one jump", async () => {
  const jumps = timer();
  const files = await loaded(ready("abc", 3 * CHUNK), jumps);

  files.need(0, 9);
  await vi.waitFor(() => {
    expect(files.row(CHUNK)).toBeDefined();
  });

  expect(files.row(0)).toEqual(added("row 0"));
  expect(files.spans(0)).toEqual(keyword(0));
  expect(files.spans(1)).toBeUndefined();
  expect(core.pullRequestSpans).toHaveBeenCalledWith(
    { repository: "python/cpython", number: 11, head: "abc", base: "base", start: 0, end: CHUNK },
    [],
  );
  // The chunk after only comes near, so it isn't a jump.
  expect(jumps.seen).toEqual(["1: rows highlighted"]);
  files.need(5, 20);
  files.need(2 * CHUNK, 2 * CHUNK + 9);
  expect(jumps.jumped).toHaveBeenCalledTimes(2);
});

it("waits 50 ms for a chunk's spans, then shows its rows plain and the spans when they come", async () => {
  const jumps = timer();
  const files = await loaded(ready("abc", 2 * CHUNK), jumps);
  vi.useFakeTimers();
  const [first, after] = [heldSpans(), heldSpans()];

  files.need(0, 9);
  await vi.advanceTimersByTimeAsync(SPANS_WAIT - 1);
  expect(files.row(0)).toBeUndefined();
  await vi.advanceTimersByTimeAsync(1);
  expect(files.row(0)).toEqual(added("row 0"));
  expect(files.spans(0)).toBeUndefined();
  first(ok([keyword(0)]));
  await vi.advanceTimersByTimeAsync(0);
  expect(files.spans(0)).toEqual(keyword(0));

  // The chunk after waits for those that show, and then for its own spans.
  expect(core.pullRequestRows).toHaveBeenCalledTimes(2);
  await vi.advanceTimersByTimeAsync(SPANS_WAIT);
  expect(files.row(CHUNK)).toEqual(added(`row ${String(CHUNK)}`));
  after(ok([keyword(CHUNK)]));
  await vi.advanceTimersByTimeAsync(0);
  expect(files.spans(CHUNK)).toEqual(keyword(CHUNK));
  expect(jumps.seen).toEqual(["1: rows plain", "1: spans"]);
});

it("asks for the chunk after those that show once their spans have come", async () => {
  const files = await loaded(ready("abc", 2 * CHUNK));
  const answer = heldSpans();

  files.need(0, 9);
  await vi.waitFor(() => {
    expect(files.row(0)).toBeDefined();
  });
  expect(core.pullRequestRows).toHaveBeenCalledOnce();
  answer(ok([keyword(0)]));

  await vi.waitFor(() => {
    expect(files.row(CHUNK)).toBeDefined();
  });
});

it("lets go of a chunk's spans with its rows, and drops those that come once it's gone", async () => {
  const files = await loaded(ready("abc", 20 * CHUNK));
  files.need(0, 10);
  await vi.waitFor(() => {
    expect(files.spans(0)).toEqual(keyword(0));
  });
  const answerLate = heldSpans();
  files.need(5 * CHUNK, 5 * CHUNK + 10);
  await vi.waitFor(() => {
    expect(files.row(5 * CHUNK)).toBeDefined();
  });
  files.need(10 * CHUNK, 10 * CHUNK + 10);
  answerLate(ok([keyword(5 * CHUNK)]));

  await vi.waitFor(() => {
    expect(files.spans(10 * CHUNK)).toEqual(keyword(10 * CHUNK));
  });
  expect(files.spans(0)).toBeUndefined();
  expect(files.spans(5 * CHUNK)).toBeUndefined();
  core.pullRequestFiles.mockResolvedValue(ok(ready("new", 10)));
  await files.ask();
  expect(files.spans(10 * CHUNK)).toBeUndefined();
});

it("shows a chunk whose spans don't come plain, and leaves its rows to say what went wrong", async () => {
  const files = await loaded(ready("abc", 2 * CHUNK));
  core.pullRequestSpans.mockResolvedValueOnce({
    status: "error",
    error: { message: '"abc" isn\'t a commit.' },
  });
  core.pullRequestSpans.mockRejectedValueOnce(new Error("gone"));

  files.need(0, 9);

  await vi.waitFor(() => {
    expect(files.row(CHUNK)).toEqual(added(`row ${String(CHUNK)}`));
  });
  expect(files.spans(0)).toBeUndefined();
  expect(files.spans(CHUNK)).toBeUndefined();
  expect(files.error).toBeUndefined();
});

it("asks the core for the PR's files and the clone under way", async () => {
  core.cloning.mockResolvedValue(cloning);

  const files = await loaded();

  expect(core.pullRequestFiles).toHaveBeenCalledExactlyOnceWith("python/cpython", 11);
  expect(files.view).toEqual({ state: "fetching" });
  expect(files.cloning).toEqual(cloning);
  expect(files.error).toBeUndefined();
});

it("holds null for a PR Tsugiki doesn't hold", async () => {
  const files = await loaded(null);

  expect(files.view).toBeNull();
});

it("asks again when the PR's head arrives or a sync changes the PR, and not for other PRs", async () => {
  const files = await loaded();
  core.pullRequestFiles.mockResolvedValue(ok(ready("abc", 3)));

  core.heard.headsFetched?.({ payload: { repository: "python/cpython", items: [12] } });
  core.heard.changed?.({ payload: { repository: "python/peps", items: [11] } });
  await vi.waitFor(() => {
    expect(core.pullRequestFiles).toHaveBeenCalledTimes(1);
  });
  core.heard.headsFetched?.({ payload: { repository: "python/cpython", items: [11, 12] } });
  await vi.waitFor(() => {
    expect(files.view).toEqual(ready("abc", 3));
  });
  core.heard.changed?.({ payload: { repository: "python/cpython", items: [11] } });

  await vi.waitFor(() => {
    expect(core.pullRequestFiles).toHaveBeenCalledTimes(3);
  });
});

it("follows the clone, and asks again once it ends", async () => {
  const files = await loaded({ state: "cloning" });

  core.heard.cloningChanged?.({ payload: cloning });
  expect(files.cloning).toEqual(cloning);
  expect(core.pullRequestFiles).toHaveBeenCalledTimes(1);
  core.pullRequestFiles.mockResolvedValue(ok({ state: "fetching" }));
  core.heard.cloningChanged?.({ payload: null });

  expect(files.cloning).toBeNull();
  await vi.waitFor(() => {
    expect(files.view).toEqual({ state: "fetching" });
  });
});

/** The mirror states the core tells of, with python/cpython's in `state` beside another Repository's. */
const states = (state: "asking" | "waiting") => ({
  payload: [
    { repository: "octo-org/hello", state: { state: "asking" } },
    { repository: "python/cpython", state: state === "asking" ? { state } : { state, behind: null } },
  ],
});

it("asks again once the user answers where the mirror gets its objects", async () => {
  const files = await loaded({ state: "asking" });
  expect(files.repository).toBe("python/cpython");

  core.heard.mirrorStatesChanged?.(states("asking"));
  expect(core.pullRequestFiles).toHaveBeenCalledTimes(1);
  core.pullRequestFiles.mockResolvedValue(ok({ state: "cloning" }));
  core.heard.mirrorStatesChanged?.(states("waiting"));

  await vi.waitFor(() => {
    expect(files.view).toEqual({ state: "cloning" });
  });
});

it("asks again when the clone it waits for comes to wait for an answer", async () => {
  const files = await loaded({ state: "cloning" });

  core.heard.mirrorStatesChanged?.(states("waiting"));
  expect(core.pullRequestFiles).toHaveBeenCalledTimes(1);
  core.pullRequestFiles.mockResolvedValue(ok({ state: "asking" }));
  core.heard.mirrorStatesChanged?.(states("asking"));

  await vi.waitFor(() => {
    expect(files.view).toEqual({ state: "asking" });
  });
});

it("asks again when the clone comes to wait for an answer while the core answers", async () => {
  let answer: (answer: unknown) => void = () => {};
  core.pullRequestFiles.mockReturnValueOnce(
    new Promise((resolve) => {
      answer = resolve;
    }),
  );
  core.pullRequestFiles.mockResolvedValue(ok({ state: "asking" }));
  const files = bareFiles(11);
  const loading = files.load();
  await vi.waitFor(() => {
    expect(core.pullRequestFiles).toHaveBeenCalledOnce();
  });

  core.heard.mirrorStatesChanged?.(states("asking"));
  answer(ok({ state: "cloning" }));
  await loading;

  await vi.waitFor(() => {
    expect(files.view).toEqual({ state: "asking" });
  });
  expect(core.pullRequestFiles).toHaveBeenCalledTimes(2);
});

it("finds its Repository's mirror by its name in any case", async () => {
  const files = await loaded({ state: "asking" });

  const told = states("asking");
  told.payload[1] = { repository: "Python/CPython", state: { state: "asking" } };
  core.heard.mirrorStatesChanged?.(told);

  expect(core.pullRequestFiles).toHaveBeenCalledTimes(1);
  expect(files.view).toEqual({ state: "asking" });
});

it("keeps its Repository's mirror state, as the core answers and then tells of it", async () => {
  core.mirrorStates.mockResolvedValue([{ repository: "Python/CPython", state: { state: "offline" } }]);
  const files = await loaded({ state: "cloning" });
  expect(files.mirror).toEqual({ state: "offline" });

  core.heard.mirrorStatesChanged?.({
    payload: [{ repository: "python/cpython", state: { state: "cloning", progress: { stage: "starting" } } }],
  });

  expect(files.mirror).toEqual({ state: "cloning", progress: { stage: "starting" } });
  expect(core.pullRequestFiles).toHaveBeenCalledOnce();
});

it("keeps mirror states and a hold it heard of while asking over the older answers", async () => {
  core.pullRequestFiles.mockResolvedValue(ok({ state: "cloning" }));
  core.mirrorStates.mockImplementation(() => {
    core.heard.mirrorStatesChanged?.(states("waiting"));
    return Promise.resolve([{ repository: "python/cpython", state: { state: "offline" } }]);
  });
  core.mirrorsHeld.mockImplementation(() => {
    core.heard.mirrorsHeldChanged?.({ payload: true });
    return Promise.resolve(false);
  });
  const files = bareFiles(11);

  await files.load();

  expect(files.mirror).toEqual({ state: "waiting", behind: null });
  expect(files.held).toBe(true);
});

it("hears that the worker holds back git, and asks again once it goes on", async () => {
  core.mirrorsHeld.mockResolvedValue(true);
  const files = await loaded({ state: "fetching" });
  expect(files.held).toBe(true);
  core.heard.mirrorsHeldChanged?.({ payload: true });
  expect(core.pullRequestFiles).toHaveBeenCalledOnce();

  core.pullRequestFiles.mockResolvedValue(ok(ready("abc", 3)));
  core.heard.mirrorsHeldChanged?.({ payload: false });

  expect(files.held).toBe(false);
  await vi.waitFor(() => {
    expect(files.view).toEqual(ready("abc", 3));
  });
});

it("back online, asks again for a newer head it waits for, and not for a diff it has", async () => {
  const before = { ...ready("older", 3), threads: { kind: "held_back" as const, newer: "newer", count: 0 } };
  const files = await loaded(before);
  core.heard.mirrorsHeldChanged?.({ payload: true });
  core.pullRequestFiles.mockResolvedValue(ok(ready("newer", 3)));
  core.heard.mirrorsHeldChanged?.({ payload: false });
  await vi.waitFor(() => {
    expect(files.view).toEqual(ready("newer", 3));
  });

  core.heard.mirrorsHeldChanged?.({ payload: true });
  core.heard.mirrorsHeldChanged?.({ payload: false });

  expect(core.pullRequestFiles).toHaveBeenCalledTimes(2);
});

it("keeps a clone it heard of while asking over the older answer", async () => {
  core.pullRequestFiles.mockResolvedValue(ok({ state: "cloning" }));
  core.cloning.mockImplementation(() => {
    core.heard.cloningChanged?.({ payload: cloning });
    return Promise.resolve(null);
  });
  const files = bareFiles(11);

  await files.load();

  expect(files.cloning).toEqual(cloning);
});

it("stops listening, even when it stops before it started", async () => {
  const files = await loaded();
  files.stop();
  expect(core.stopped.toSorted()).toEqual([
    "changed",
    "cloningChanged",
    "headsFetchFailed",
    "headsFetched",
    "mirrorStatesChanged",
    "mirrorsHeldChanged",
    "readFailed",
  ]);

  core.stopped = [];
  const early = bareFiles(11);
  const loading = early.load();
  early.stop();
  await loading;

  expect(core.stopped).toHaveLength(7);
  expect(core.cloning).toHaveBeenCalledTimes(1);
});

it("names no stranded text before the first read", () => {
  const files = bareFiles(11);

  expect(files.stranded).toEqual([]);
  expect(files.orphanStranded).toEqual([]);
});

it("skips a locally noted stranded text with no target in the read or a local stranding", async () => {
  const target = newsTarget;
  const files = await loaded(readyFiles(1, { files: [diffFile("NEWS", 0)] }));
  files.noteLineUnsent(target, {
    revision: 1,
    state: { kind: "stranded", body: "Words", not_sent: false },
  });

  expect(files.stranded).toEqual([]);
});

it("skips a stranded draft a later read drops, and shows it again when a read brings its target back (#1336)", async () => {
  const target = newsTarget;
  const saved = { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } as const;
  const files = await loaded(readyFiles(1, { files: [diffFile("NEWS", 0)], unsent: [{ target, saved }] }));
  expect(files.stranded).toEqual([{ target, saved, file: 0 }]);
  expect(files.layout.threadAt(strandedId(newThreadKey(target)))).toBeDefined();
  expect(files.layout.count).toBe(1 + 12);

  // The composer edits the text locally, so the tab holds a stranded note of its own.
  files.noteLineUnsent(target, {
    revision: 2,
    state: { kind: "stranded", body: "Edited words", not_sent: false },
  });
  const edited = { revision: 2, state: { kind: "stranded", body: "Edited words", not_sent: false } } as const;
  expect(files.stranded).toEqual([{ target, saved: edited, file: 0 }]);

  // A push moves the head and a later read drops the entry: nothing names the target any more,
  // so the getter skips the place instead of throwing on its missing target. The layout keeps
  // the diff's rows and drops the stranded block that anchored to the dropped entry.
  core.pullRequestFiles.mockResolvedValue(ok(readyFiles(1, { head: "def", files: [diffFile("NEWS", 0)] })));
  await files.ask();
  expect(files.stranded).toEqual([]);
  expect(files.layout.threadAt(strandedId(newThreadKey(target)))).toBeUndefined();
  expect(files.layout.count).toBe(1);

  // The text stays saved here and reappears if a later read brings the target back.
  core.pullRequestFiles.mockResolvedValue(
    ok(readyFiles(1, { head: "def", files: [diffFile("NEWS", 0)], unsent: [{ target, saved }] })),
  );
  await files.ask();
  expect(files.stranded).toEqual([{ target, saved: edited, file: 0 }]);
  expect(files.layout.threadAt(strandedId(newThreadKey(target)))).toBeDefined();
});

it("keeps a locally stranded draft when a later read drops its entry (#1336)", async () => {
  const target = newsTarget;
  const saved = { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } as const;
  const files = await loaded(readyFiles(1, { files: [diffFile("NEWS", 0)] }));

  // The changed-lines refusal strands the text locally, before any read carries it.
  files.strandLocally(target, saved);
  expect(files.stranded).toEqual([{ target, saved, file: 0 }]);

  // A later read without the entry does not skip it: the local stranding still names its target.
  core.pullRequestFiles.mockResolvedValue(ok(readyFiles(1, { head: "def", files: [diffFile("NEWS", 0)] })));
  await files.ask();
  expect(files.stranded).toEqual([{ target, saved, file: 0 }]);
  expect(files.layout.threadAt(strandedId(newThreadKey(target)))).toBeDefined();

  // The same holds when the dropping read also takes the target's file out of the diff: the
  // local stranding still names it, now as an orphan above the diff.
  core.pullRequestFiles.mockResolvedValue(ok(readyFiles(1, { head: "ghi", files: [] })));
  await files.ask();
  expect(files.stranded).toEqual([{ target, saved, file: undefined }]);
  expect(files.orphanStranded).toEqual([{ target, saved }]);
});

it("names a stranded draft on a file that left the diff as an orphan, with its locally edited text (#1336)", async () => {
  const { target, saved } = strandedGone;
  const files = await loaded(readyFiles(1, { files: [diffFile("NEWS", 0)], unsent: [{ target, saved }] }));

  // The read still carries the target, so the entry is named; its file is gone from the diff,
  // so it is an orphan. The layout loop skips file-less entries, so orphanStranded's shape is
  // what pins it here; FilesTab.test.ts pins that it shows above the diff.
  expect(files.stranded).toEqual([{ target, saved, file: undefined }]);
  expect(files.orphanStranded).toEqual([{ target, saved }]);

  // A local edit wins over the read's revision, in the orphan too.
  files.noteLineUnsent(target, {
    revision: 2,
    state: { kind: "stranded", body: "Recovered, edited", not_sent: false },
  });
  const edited = {
    revision: 2,
    state: { kind: "stranded", body: "Recovered, edited", not_sent: false },
  } as const;
  expect(files.stranded).toEqual([{ target, saved: edited, file: undefined }]);
  expect(files.orphanStranded).toEqual([{ target, saved: edited }]);
});

// canOpenLine on a row that takes no comment offers nothing (#1379): the line target is undefined
// before the diff's rows come, and on a row past the loaded ones.
it("offers no composer on a row with no line target", async () => {
  const files = await loaded(ready("abc", 3 * CHUNK));

  expect(files.canOpenLine(1, false)).toBe(false);
  files.need(0, 9);
  await vi.waitFor(() => {
    expect(files.row(0)).toBeDefined();
  });
  // Row 0 is the file header here, so it still takes no comment; a row past the loaded chunk has
  // no target either, while a loaded added row below the header is commentable.
  expect(files.canOpenLine(0, false)).toBe(false);
  expect(files.canOpenLine(3 * CHUNK + 1, false)).toBe(false);
});

// With stranded text waiting, canOpenLine asks the layout for the row's place (#1366). A row the
// layout hasn't laid out has no place, so neither half can be a touched pair, and the number stays
// a button while stranded text waits (#1379).
it("offers a place for stranded text on a row the layout has not laid out", async () => {
  const target = newsTarget;
  const saved = { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } as const;
  const files = await loaded(
    readyFiles(2 * CHUNK, {
      files: [diffFile("NEWS", 0)],
      unsent: [{ target, saved }],
    }),
  );
  core.pullRequestRows.mockResolvedValue(
    ok([
      { kind: "file", path: "NEWS", old_path: null, change: { kind: "lines", added: 1, removed: 0 } },
      { kind: "added", new: 1, text: "row 0" },
      { kind: "added", new: 2, text: "row 1" },
    ]),
  );
  files.need(0, 2);
  await vi.waitFor(() => {
    expect(files.row(2)).toBeDefined();
  });
  expect(files.stranded).toEqual([{ target, saved, file: 0 }]);

  // The stranded draft's own line offers nothing.
  expect(files.canOpenLine(1, false)).toBe(false);

  // Collapsing the file drops its rows from the layout but keeps the loaded rows, so the next
  // line keeps its target with no place to show it in: no pair can be touched there, and the
  // number stays a button while stranded text waits (#1379).
  files.toggle(0);
  expect(files.layout.placeOfRow(2)).toBeUndefined();
  expect(files.canOpenLine(2, false)).toBe(true);
  // In a Read-only Repository the `!readOnly` term is false, so only the stranded text waiting
  // keeps the number a button there: this assertion is what breaks if that handling goes.
  expect(files.canOpenLine(2, true)).toBe(true);
});

it("keeps a dismissed stranded draft's own line plain text, and opens no composer there (#1385)", async () => {
  const target = newsTarget;
  const saved = { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } as const;
  const files = await loaded(
    readyFiles(CHUNK, {
      files: [diffFile("NEWS", 0)],
      unsent: [{ target, saved }],
    }),
  );
  core.pullRequestRows.mockResolvedValue(
    ok([
      { kind: "file", path: "NEWS", old_path: null, change: { kind: "lines", added: 2, removed: 0 } },
      { kind: "added", new: 1, text: "row 0" },
      { kind: "added", new: 2, text: "row 1" },
    ]),
  );
  files.need(0, 1);
  await vi.waitFor(() => expect(files.row(1)).toBeDefined());
  files.dismissStranded(target);
  // Dismissal hides the stranded composer for this tab; the text stays stranded in the Store.
  expect(files.stranded).toEqual([]);
  expect(files.orphanStranded).toEqual([]);

  // Its own line still offers nothing: the number renders plain text, and a click there opens no
  // second composer on the stranded Unsent place (#1385).
  expect(files.canOpenLine(1, false)).toBe(false);
  files.openLine(1);
  expect(files.composer).toBeUndefined();
  // In a Read-only Repository a dismissed draft places nothing, so a neutral line offers nothing
  // either: no button that does nothing (#1385).
  expect(files.canOpenLine(2, true)).toBe(false);
});

it("keeps both halves of a side-by-side pair plain when a dismissed draft touches one (#1385)", async () => {
  const choice = new DiffViewChoice();
  choice.toggle();
  // The dismissed draft strands on the removed (left) half, old line 4; the pair's added (right)
  // half is new line 5. Neither number offers a composer, dismissed or not (#1385, #1366).
  const target = { kind: "line", path: "NEWS", side: "LEFT", line: 4, start: null, head: "abc" } as const;
  const files = await loaded(
    readyFiles(CHUNK, {
      files: [diffFile("NEWS", 0, { pairs: [{ row: 1, removed: 1, added: 1 }] })],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
      ],
    }),
    timer(),
    choice,
  );
  core.pullRequestRows.mockResolvedValue(
    ok([
      { kind: "file", path: "NEWS", old_path: null, change: { kind: "lines", added: 1, removed: 1 } },
      { kind: "removed", old: 4, text: "row 0" },
      { kind: "added", new: 5, text: "row 1" },
    ]),
  );
  files.need(0, 1);
  await vi.waitFor(() => expect(files.row(1)).toBeDefined());
  files.dismissStranded(target);
  expect(files.stranded).toEqual([]);

  // The pair shares one place: a waiting entry on either half touches the whole place, so the
  // removed half's number and the added half's number both stay plain text.
  expect(files.canOpenLine(1, false, "left")).toBe(false);
  expect(files.canOpenLine(1, false, "right")).toBe(false);
});

it("places the only waiting draft on a neutral line while another stands dismissed (#1385)", async () => {
  const first = newsTarget;
  const second = { kind: "line", path: "NEWS", side: "RIGHT", line: 3, start: null, head: "abc" } as const;
  const files = await loaded(
    readyFiles(CHUNK, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        {
          target: first,
          saved: { revision: 1, state: { kind: "stranded", body: "First", not_sent: false } },
        },
        {
          target: second,
          saved: { revision: 1, state: { kind: "stranded", body: "Second", not_sent: false } },
        },
      ],
    }),
  );
  core.pullRequestRows.mockResolvedValue(
    ok([
      { kind: "file", path: "NEWS", old_path: null, change: { kind: "lines", added: 2, removed: 0 } },
      { kind: "added", new: 1, text: "row 0" },
      { kind: "added", new: 2, text: "row 1" },
      { kind: "added", new: 3, text: "row 2" },
    ]),
  );
  files.need(0, 2);
  await vi.waitFor(() => expect(files.row(2)).toBeDefined());
  files.dismissStranded(first);
  expect(files.stranded.map((entry) => entry.target)).toEqual([second]);

  // A click on a neutral line places the one waiting draft there, as before: dismissal removed the
  // first from the placing list without freeing the second's own line or the dismissed one's (#1385).
  core.moveUnsentText.mockResolvedValue(ok(2));
  files.openLine(2);
  await vi.waitFor(() => expect(core.moveUnsentText).toHaveBeenCalledTimes(1));
  expect(core.moveUnsentText).toHaveBeenCalledWith(
    { repository: "python/cpython", kind: "new_thread", number: 11, target: second },
    {
      repository: "python/cpython",
      kind: "new_thread",
      number: 11,
      target: { kind: "line", path: "NEWS", side: "RIGHT", line: 2, start: null, head: "abc" },
    },
    1,
  );
});

it("refuses a range touching a dismissed stranded draft's line, as it refuses one touching any waiting line (#1385)", async () => {
  const target = { kind: "line", path: "NEWS", side: "RIGHT", line: 2, start: null, head: "abc" } as const;
  const files = await loaded(
    readyFiles(CHUNK, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
      ],
    }),
  );
  core.pullRequestRows.mockResolvedValue(
    ok([
      { kind: "file", path: "NEWS", old_path: null, change: { kind: "lines", added: 3, removed: 0 } },
      { kind: "added", new: 1, text: "row 0" },
      { kind: "added", new: 2, text: "row 1" },
      { kind: "added", new: 3, text: "row 2" },
    ]),
  );
  files.need(0, 2);
  await vi.waitFor(() => expect(files.row(2)).toBeDefined());
  files.dismissStranded(target);

  // A Shift-click ranges from line 1 to the dismissed line 2: the range touches a waiting line, so
  // no composer opens for it, exactly as for an undismissed stranded draft (#1385). The anchor
  // click itself opens line 1's composer first; close it before the range click.
  files.openLine(1, false, undefined, true);
  files.closeComposer();
  files.openLine(2, false, undefined, true);
  await nextTask();
  expect(files.composer).toBeUndefined();
  expect(core.moveUnsentText).not.toHaveBeenCalled();

  // A drag from line 1 to line 2 touches it too, and is refused the same way.
  files.dragLines(1, undefined, 2, undefined);
  await nextTask();
  expect(files.composer).toBeUndefined();
  expect(core.moveUnsentText).not.toHaveBeenCalled();
});

it("ends a dismissal when a note or a read ends the stranding, so a later stranding shows its composer (#1385)", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
      ],
    }),
  );
  files.dismissStranded(target);
  expect(files.stranded).toEqual([]);

  // A note ends the stranding: the dismissal goes with it. A later stranding of the place shows its
  // composer again instead of inheriting the old Cancel (#1385).
  files.noteLineUnsent(target, {
    revision: 2,
    state: { kind: "draft", body: "Words", not_sent: false },
  });
  files.strandLocally(target, {
    revision: 3,
    state: { kind: "stranded", body: "Words again", not_sent: false },
  });
  expect(files.stranded.map((entry) => entry.target)).toEqual([target]);

  // A read that ends the stranding ends the dismissal the same way (#1385).
  files.dismissStranded(target);
  core.pullRequestFiles.mockResolvedValue(
    ok(
      readyFiles(1, {
        files: [diffFile("NEWS", 0)],
        unsent: [
          { target, saved: { revision: 4, state: { kind: "draft", body: "Words again", not_sent: false } } },
        ],
      }),
    ),
  );
  await files.ask();
  core.pullRequestFiles.mockResolvedValue(
    ok(
      readyFiles(1, {
        files: [diffFile("NEWS", 0)],
        unsent: [
          {
            target,
            saved: { revision: 5, state: { kind: "stranded", body: "Words once more", not_sent: false } },
          },
        ],
      }),
    ),
  );
  await files.ask();
  expect(files.stranded.map((entry) => entry.target)).toEqual([target]);
});

it("keeps a dismissal through a ready read that still strands its place (#1385)", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
      ],
    }),
  );
  files.dismissStranded(target);
  expect(files.stranded).toEqual([]);

  // A ready read still carrying the stranded mark keeps the dismissal: the cancelled composer
  // stays hidden for this tab (#1385).
  core.pullRequestFiles.mockResolvedValue(
    ok(
      readyFiles(1, {
        files: [diffFile("NEWS", 0)],
        unsent: [
          { target, saved: { revision: 2, state: { kind: "stranded", body: "Words", not_sent: false } } },
        ],
      }),
    ),
  );
  await files.ask();
  expect(files.stranded).toEqual([]);
});

it("ends a dismissal when a ready read holds the place absent, even over a local stranded note (#1385)", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
      ],
    }),
  );
  // A local stranding stands at revision 6; the user cancels the stranded composer showing it.
  files.strandLocally(target, {
    revision: 6,
    state: { kind: "stranded", body: "Edited words", not_sent: false },
  });
  files.dismissStranded(target);
  expect(files.stranded).toEqual([]);

  // A ready read holding the place absent ends the wait, as #1334 documents for refusals: absence
  // carries no revision, and the read issued after the note means the Store no longer holds the
  // place. A later stranding shows its composer again rather than inheriting the Cancel (#1385).
  core.pullRequestFiles.mockResolvedValue(ok(readyFiles(1, { files: [diffFile("NEWS", 0)], unsent: [] })));
  await files.ask();
  files.strandLocally(target, {
    revision: 7,
    state: { kind: "stranded", body: "Stranded again", not_sent: false },
  });
  expect(files.stranded.map((entry) => entry.target)).toEqual([target]);
});

it("keeps a dismissal over a stale draft in the read while a local stranded note stands (#1385)", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
      ],
    }),
  );
  // A local stranding stands at revision 6; the user cancels the stranded composer showing it.
  files.strandLocally(target, {
    revision: 6,
    state: { kind: "stranded", body: "Edited words", not_sent: false },
  });
  files.dismissStranded(target);
  expect(files.stranded).toEqual([]);

  // A ready read issued before that note still carries the place as an older draft. The merged
  // state still waits on the local note, so the dismissal stands and the cancelled composer stays
  // hidden (#1385).
  core.pullRequestFiles.mockResolvedValue(
    ok(
      readyFiles(1, {
        files: [diffFile("NEWS", 0)],
        unsent: [
          { target, saved: { revision: 2, state: { kind: "draft", body: "Words", not_sent: false } } },
        ],
      }),
    ),
  );
  await files.ask();
  expect(files.stranded).toEqual([]);
  expect(files.unsentFor(target)).toEqual({
    revision: 6,
    state: { kind: "stranded", body: "Edited words", not_sent: false },
  });
});

it("keeps a dismissed read-origin draft's line plain after a read omits its entry (#1385)", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(CHUNK, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
      ],
    }),
  );
  core.pullRequestRows.mockResolvedValue(
    ok([
      { kind: "file", path: "NEWS", old_path: null, change: { kind: "lines", added: 2, removed: 0 } },
      { kind: "added", new: 1, text: "row 0" },
      { kind: "added", new: 2, text: "row 1" },
    ]),
  );
  files.need(0, 1);
  await vi.waitFor(() => expect(files.row(1)).toBeDefined());
  // The composer edits the read-origin draft locally, by note alone, then the user cancels it.
  files.noteLineUnsent(target, {
    revision: 2,
    state: { kind: "stranded", body: "Edited words", not_sent: false },
  });
  files.dismissStranded(target);
  expect(files.stranded).toEqual([]);

  // A read that omits the entry still leaves the local stranded note waiting, and its line plain:
  // dismissal keeps the target beside the mark, so the guard resolves the place (#1385).
  core.pullRequestFiles.mockResolvedValue(
    ok(readyFiles(CHUNK, { files: [diffFile("NEWS", 0)], unsent: [] })),
  );
  await files.ask();
  expect(files.canOpenLine(1, false)).toBe(false);
  files.openLine(1);
  expect(files.composer).toBeUndefined();
});

it("places nothing when the flush finds the stranded text cleared, and flushes only its own composer", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        {
          target,
          saved: {
            revision: 1,
            state: { kind: "stranded", body: "Words", not_sent: false },
          },
        },
      ],
    }),
  );
  const staleFlush = vi.fn(async () => {});
  const flush = vi.fn(async () => {
    files.noteLineUnsent(target, { revision: 2, state: { kind: "empty" } });
  });
  const dropStale = files.registerStrandedFlush(target, staleFlush);
  files.registerStrandedFlush(target, flush);
  dropStale();

  await files.placeStranded(files.stranded[0]!, elsewhere, 0);

  expect(staleFlush).not.toHaveBeenCalled();
  expect(flush).toHaveBeenCalledTimes(1);
  expect(files.composer).toBeUndefined();
});

it("places nothing when a read drops the stranded place while the flush runs", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        {
          target,
          saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } },
        },
      ],
    }),
  );
  files.registerStrandedFlush(target, async () => {
    files.view = readyFiles(0);
  });

  await files.placeStranded(files.stranded[0]!, elsewhere, 0);

  expect(core.moveUnsentText).not.toHaveBeenCalled();
  expect(files.composer).toBeUndefined();
});

it("keys a refused placement's reason to the stranded composer it refused, and clears it with that composer (#1334)", async () => {
  const first = newsTarget;
  const second = { kind: "line", path: "NEWS", side: "RIGHT", line: 2, start: null, head: "abc" } as const;
  const otherLine = { kind: "line", path: "NEWS", side: "RIGHT", line: 5, start: null, head: "abc" } as const;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        {
          target: first,
          saved: { revision: 1, state: { kind: "stranded", body: "First", not_sent: false } },
        },
        {
          target: second,
          saved: { revision: 1, state: { kind: "stranded", body: "Second", not_sent: false } },
        },
      ],
    }),
  );
  core.moveUnsentText.mockResolvedValue(refused("That line already holds a draft."));

  await files.placeStranded(files.stranded[0]!, otherLine, 0);

  // The refusal belongs to the first stranded composer alone; the second's shows none.
  expect(core.moveUnsentText).toHaveBeenCalledTimes(1);
  expect(files.placementProblem(first)).toBe("That line already holds a draft.");
  expect(files.placementProblem(second)).toBeUndefined();

  // Dismissing that composer clears its stored problem, so no stale reason greets the next draft.
  files.dismissStranded(first);
  expect(files.placementProblem(first)).toBeUndefined();

  // A fresh stranding clears that stored problem (#1334). The second entry stays on show, so its
  // placement runs.
  core.moveUnsentText.mockResolvedValue(refused("That line already holds a draft."));
  await files.placeStranded(
    { target: second, saved: { revision: 1, state: { kind: "stranded", body: "Second", not_sent: false } } },
    otherLine,
    0,
  );
  expect(files.placementProblem(second)).toBe("That line already holds a draft.");
  files.strandLocally(second, {
    revision: 2,
    state: { kind: "stranded", body: "Second, stranded again", not_sent: false },
  });
  expect(files.placementProblem(second)).toBeUndefined();
});

it("leaves the held state, the stranded list and the open composer alone when a stale stranding is dropped (#1372)", async () => {
  const fresh = {
    kind: "line",
    path: "NEWS",
    side: "RIGHT",
    line: 3,
    start: null,
    head: "abc",
  } as const;
  const held = {
    revision: 3,
    state: { kind: "draft", body: "Fresh, held", not_sent: false },
  } as const;
  const files = await loaded(
    readyFiles(1, { files: [diffFile("NEWS", 0)], unsent: [{ target: fresh, saved: held }] }),
  );
  files.composer = { row: 0, target: fresh };
  expect(files.composer?.target).toEqual(fresh);
  expect(files.stranded).toEqual([]);

  files.strandLocally(fresh, {
    revision: 2,
    state: { kind: "stranded", body: "Fresh, stale", not_sent: false },
  });

  expect(files.unsentFor(fresh)).toEqual(held);
  expect(files.stranded).toEqual([]);
  expect(files.composer?.target).toEqual(fresh);
});

it("holds no placement refusal for no new-thread composer at all", async () => {
  const files = await loaded(readyFiles(1, { files: [diffFile("NEWS", 0)] }));
  expect(files.placementProblem(undefined)).toBeUndefined();
});

it("places nothing when its flush is overtaken by an edit past the saved revision", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
      ],
    }),
  );
  // The flush saves a newer stranded edit at a higher revision: the place moved under it, so the
  // move is sent against the text as it now stands, on the next click.
  files.registerStrandedFlush(target, async () => {
    files.noteLineUnsent(target, {
      revision: 2,
      state: { kind: "stranded", body: "Edited while flushing", not_sent: false },
    });
  });
  core.moveUnsentText.mockResolvedValue(ok(2));

  await files.placeStranded(files.stranded[0]!, elsewhere, 0);

  expect(core.moveUnsentText).not.toHaveBeenCalled();
  expect(files.composer).toBeUndefined();
  expect(files.unsentFor(target)?.state).toEqual({
    kind: "stranded",
    body: "Edited while flushing",
    not_sent: false,
  });
});

it("opens no inline composer for a target a read strands under the open composer (#1333)", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(CHUNK, {
      files: [diffFile("NEWS", 0)],
      unsent: [{ target, saved: { revision: 1, state: { kind: "draft", body: "Words", not_sent: false } } }],
    }),
  );
  core.pullRequestRows.mockResolvedValue(
    ok([
      { kind: "file", path: "NEWS", old_path: null, change: { kind: "lines", added: 1, removed: 0 } },
      { kind: "added", new: 1, text: "row 0" },
      { kind: "added", new: 2, text: "row 1" },
    ]),
  );
  files.need(0, 2);
  await vi.waitFor(() => expect(files.row(2)).toBeDefined());

  // Open the inline composer on the line, then a read strands its very place: no inline composer
  // stands over stranded text, so the open one closes as the read lands.
  files.openLine(1);
  expect(files.composer?.target).toEqual(target);
  core.pullRequestFiles.mockResolvedValue(
    ok(
      readyFiles(CHUNK, {
        files: [diffFile("NEWS", 0)],
        unsent: [
          { target, saved: { revision: 2, state: { kind: "stranded", body: "Words", not_sent: false } } },
        ],
      }),
    ),
  );
  await files.ask();
  expect(files.stranded).toHaveLength(1);
  expect(files.composer).toBeUndefined();

  // Placing the text on the line below lands it there and opens its composer: the destination is
  // no longer stranded once the move strands nothing, so the inline composer may stand (#1333).
  core.moveUnsentText.mockResolvedValue(ok(3));
  await files.placeStranded(files.stranded[0]!, elsewhere, 2);
  expect(files.unsentFor(elsewhere)?.state).toEqual({ kind: "draft", body: "Words", not_sent: false });
  expect(files.composer).toEqual({ row: 2, target: elsewhere });
});

it("takes the move's text over a destination a read stranded during the move (#1401)", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
      ],
    }),
  );
  const { placing, land } = flight(files);
  await vi.waitFor(() => expect(core.moveUnsentText).toHaveBeenCalledTimes(1));

  // A read lands while the move is out and strands the destination, at a newer revision than the
  // move will land, with text of its own: the moved text is not the text the read brought.
  core.pullRequestFiles.mockResolvedValue(
    ok(
      readyFiles(1, {
        files: [diffFile("NEWS", 0)],
        unsent: [
          { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
          {
            target: movedTo,
            saved: { revision: 3, state: { kind: "stranded", body: "Other words", not_sent: false } },
          },
        ],
      }),
    ),
  );
  await files.ask();
  // The move's confirmed landing outranks the read's stranded text: the destination shows the
  // moved text as an ordinary draft, at the landing, and its inline composer opens (#1401).
  land(ok(3));
  await placing;

  expect(files.composer).toEqual({ row: 0, target: movedTo });
  expect(files.unsentFor(movedTo)).toEqual({
    revision: 3,
    state: { kind: "draft", body: "Words", not_sent: false },
  });
});

it("takes the moved text over a destination draft edited during the move (#1401)", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
        {
          target: movedTo,
          saved: { revision: 1, state: { kind: "draft", body: "Other", not_sent: false } },
        },
      ],
    }),
  );
  const { placing, land } = flight(files);
  await vi.waitFor(() => expect(core.moveUnsentText).toHaveBeenCalledTimes(1));

  // A during-flight edit at the destination puts its local note above the revision the move will
  // land at: the confirmed landing outranks it, as it does at the source (#1384, #1401).
  files.noteLineUnsent(movedTo, {
    revision: 3,
    state: { kind: "draft", body: "Other, edited twice", not_sent: false },
  });
  land(ok(2));
  await placing;

  expect(files.unsentFor(movedTo)).toEqual({
    revision: 2,
    state: { kind: "draft", body: "Words", not_sent: false },
  });
});

it("settles a destination draft edited during the move, and bases the next edit on the moved text (#1401)", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
        {
          target: movedTo,
          saved: { revision: 1, state: { kind: "draft", body: "Other", not_sent: false } },
        },
      ],
    }),
  );
  // The destination's still-open composer, as ReviewComposer wires it: its edits hand over
  // through noteLineUnsent, and it registers to settle on a confirmed move's landing.
  const { UnsentDraft } = await import("./unsent-draft.svelte");
  const draft = new UnsentDraft("destination-during-flight", movedToKey, files.unsentFor(movedTo), (saved) =>
    files.noteLineUnsent(movedTo, saved),
  );
  const settled = files.registerLandedSettle(movedTo, (state) => draft.adoptLanded(state));

  const { placing, land } = flight(files);
  await vi.waitFor(() => expect(core.moveUnsentText).toHaveBeenCalledTimes(1));

  // One edit during the flight puts the draft at revision 2, the revision the move will land at.
  // The destination note at that revision lands, the draft never follows it, and its pending save
  // survives to overwrite the moved copy, unless the move settles the draft onto the landing
  // (#1401). The Store now holds the moved text there, at that revision (#1400).
  draft.edited();
  draft.follow(files.unsentFor(movedTo));
  core.hold(movedToKey, 2, "Words");

  land(ok(2));
  await placing;
  draft.follow(files.unsentFor(movedTo));

  // The draft took the moved text at the landing and dropped its pending save. A fresh edit bases
  // itself on the landing, so the modelled Store — which requires that exact base — takes it.
  expect(draft.body).toBe("Words");
  expect(draft.revision).toBe(2);
  expect(files.unsentFor(movedTo)).toEqual({
    revision: 2,
    state: { kind: "draft", body: "Words", not_sent: false },
  });
  draft.edited();
  await draft.flushSave();
  expect(draft.body).toBe("Words");
  expect(core.stored.get(JSON.stringify(movedToKey))).toEqual({ revision: 3, body: "Words" });
  settled();
  draft.destroy();

  // The next read brings the move's own landing back, and the draft's save stands over it.
  core.pullRequestFiles.mockResolvedValue(
    ok(
      readyFiles(1, {
        files: [diffFile("NEWS", 0)],
        unsent: [
          {
            target: movedTo,
            saved: { revision: 2, state: { kind: "draft", body: "Words", not_sent: false } },
          },
        ],
      }),
    ),
  );
  await files.ask();
  expect(files.unsentFor(movedTo)?.state).toEqual({ kind: "draft", body: "Words", not_sent: false });
});

it("leaves a checking state held above the landing at the destination unsuperseded by the moved text (#1401)", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
      ],
    }),
  );
  const { placing, land } = flight(files);
  await vi.waitFor(() => expect(core.moveUnsentText).toHaveBeenCalledTimes(1));

  // A read-back lands during the flight over a later revision's uncertain send. It is not an edit
  // at the destination, and it stands above the landing, so the move leaves it held (#1401).
  files.noteLineUnsent(movedTo, { revision: 3, state: { kind: "checking", body: "Words" } });

  land(ok(2));
  await placing;

  expect(files.unsentFor(movedTo)).toEqual({ revision: 3, state: { kind: "checking", body: "Words" } });
  expect(files.unsentFor(target)?.state).toEqual({ kind: "empty" });
});

it("takes the moved text over a checking state at the landing at the destination (#1401)", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
        {
          target: movedTo,
          saved: { revision: 1, state: { kind: "draft", body: "Other", not_sent: false } },
        },
      ],
    }),
  );
  // The destination's still-open composer, as ReviewComposer wires it.
  const { UnsentDraft } = await import("./unsent-draft.svelte");
  const draft = new UnsentDraft("destination-checking", movedToKey, files.unsentFor(movedTo), (saved) =>
    files.noteLineUnsent(movedTo, saved),
  );
  const settled = files.registerLandedSettle(movedTo, (state) => draft.adoptLanded(state));

  const { placing, land } = flight(files);
  await vi.waitFor(() => expect(core.moveUnsentText).toHaveBeenCalledTimes(1));

  // A read during the flight brings a checking note at the landing's own revision — a check the
  // Store has since cleared, so the note is stale-local. The guarded note would land there
  // without settling the draft, whose `follow` no-ops at its own revision, leaving the checking
  // text showing over the moved copy (#1401). The modelled Store holds a pending check there.
  files.noteLineUnsent(movedTo, { revision: 2, state: { kind: "checking", body: "Other" } });
  core.hold(movedToKey, 2, "Words");
  core.check(movedToKey, 2, "Other");

  // While the check stands, the modelled Store refuses the draft's pending save kept-checking:
  // the draft's flush settles onto the checking state, never onto its own text.
  draft.edited();
  await draft.flushSave();
  expect(draft.body).toBe("Other");
  expect(files.unsentFor(movedTo)?.state).toEqual({ kind: "checking", body: "Other" });

  land(ok(2));
  await placing;
  draft.follow(files.unsentFor(movedTo));

  // The draft settled on the moved text at the landing, its refusal cleared with the adoption.
  expect(draft.body).toBe("Words");
  expect(draft.revision).toBe(2);
  expect(files.unsentFor(movedTo)).toEqual({
    revision: 2,
    state: { kind: "draft", body: "Words", not_sent: false },
  });
  settled();
  draft.destroy();
});

it("takes the tombstone over a checking state at its revision at the source (#1401)", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
      ],
    }),
  );
  const { UnsentDraft } = await import("./unsent-draft.svelte");
  const draft = new UnsentDraft(
    "source-checking",
    { repository: "python/cpython", kind: "new_thread", number: 11, target },
    files.unsentFor(target),
    (saved) => files.noteLineUnsent(target, saved),
  );
  const settled = files.registerLandedSettle(target, (state) => draft.adoptLanded(state));

  let release!: (answer: { status: "ok"; data: number }) => void;
  core.moveUnsentText.mockReturnValueOnce(new Promise((resolve) => (release = resolve)));
  const placing = files.placeStranded(files.stranded[0]!, elsewhere, 0);
  await vi.waitFor(() => expect(core.moveUnsentText).toHaveBeenCalledTimes(1));

  // A read during the flight brings a checking note at the tombstone's own revision — a check the
  // Store has since cleared, so the note is stale-local. The draft follows it there: the guarded
  // tombstone would land at that revision without settling the draft (`follow` no-ops at its own
  // revision), leaving the checking text showing beside its moved copy (#1401).
  files.noteLineUnsent(target, { revision: 2, state: { kind: "checking", body: "Words" } });
  draft.follow(files.unsentFor(target));

  release(ok(2));
  await placing;
  draft.follow(files.unsentFor(target));

  expect(draft.body).toBe("");
  expect(draft.revision).toBe(2);
  expect(files.unsentFor(target)).toEqual({ revision: 2, state: { kind: "empty" } });
  expect(files.unsentFor(elsewhere)?.state).toEqual({ kind: "draft", body: "Words", not_sent: false });
  settled();
  draft.destroy();
});

it("takes the move's tombstone over an edit handed over during the flight (#1384)", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
      ],
    }),
  );
  let release!: (answer: { status: "ok"; data: number }) => void;
  core.moveUnsentText.mockReturnValueOnce(new Promise((resolve) => (release = resolve)));
  const placing = files.placeStranded(files.stranded[0]!, elsewhere, 0);
  await vi.waitFor(() => expect(core.moveUnsentText).toHaveBeenCalledTimes(1));

  // Two edits to the still-mounted stranded composer land while the move is out, at a revision
  // above the tombstone the move will note: the guard would drop that tombstone and leave the
  // text showing at the source beside its moved copy (#1384).
  files.noteLineUnsent(target, {
    revision: 2,
    state: { kind: "stranded", body: "Edited once", not_sent: false },
  });
  files.noteLineUnsent(target, {
    revision: 3,
    state: { kind: "stranded", body: "Edited twice", not_sent: false },
  });
  release(ok(2));
  await placing;

  // The Store's confirmed move wins at the source, at the tombstone's own revision: empty there,
  // the moved text at the destination, and no stranded entry left standing beside it.
  expect(files.unsentFor(target)).toEqual({ revision: 2, state: { kind: "empty" } });
  expect(files.unsentFor(elsewhere)?.state).toEqual({ kind: "draft", body: "Words", not_sent: false });
  expect(files.stranded).toEqual([]);
});

it("keeps a later landed settle standing when an earlier settle unregisters (#1401)", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
        {
          target: movedTo,
          saved: { revision: 1, state: { kind: "draft", body: "Other", not_sent: false } },
        },
      ],
    }),
  );
  // Two composers settle at the destination in turn; the second registration replaces the first.
  // Unregistering the first must not remove the second: it removes only its own registration.
  const first = vi.fn();
  const second = vi.fn();
  const unregisterFirst = files.registerLandedSettle(movedTo, first);
  const unregisterSecond = files.registerLandedSettle(movedTo, second);
  unregisterFirst();

  const { placing, land } = flight(files);
  await vi.waitFor(() => expect(core.moveUnsentText).toHaveBeenCalledTimes(1));
  // An edit handed over during the flight puts the destination at the landing, so the move forces
  // its text there and settles whichever draft stands registered.
  files.noteLineUnsent(movedTo, { revision: 2, state: { kind: "draft", body: "Other", not_sent: false } });

  land(ok(2));
  await placing;

  expect(first).not.toHaveBeenCalled();
  expect(second).toHaveBeenCalledExactlyOnceWith({
    revision: 2,
    state: { kind: "draft", body: "Words", not_sent: false },
  });
  unregisterSecond();
});

it("opens no inline composer at a destination a newer read still strands (#1401)", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
        {
          target: movedTo,
          saved: { revision: 5, state: { kind: "stranded", body: "Waiting there", not_sent: false } },
        },
      ],
    }),
  );

  const { placing, land } = flight(files);
  await vi.waitFor(() => expect(core.moveUnsentText).toHaveBeenCalledTimes(1));

  land(ok(2));
  await placing;

  // The destination's own stranded text at revision 5 outranks the landing at 2 in the merged
  // read, so the place still waits: the moved text is forced there but no inline composer opens
  // over the stranded one above the file (#1333).
  expect(files.unsentFor(movedTo)).toEqual({
    revision: 5,
    state: { kind: "stranded", body: "Waiting there", not_sent: false },
  });
  expect(files.composer?.target).not.toEqual(movedTo);
  expect(files.stranded.map((entry) => entry.target)).toContainEqual(movedTo);
});

it("settles a stranded draft edited once during the flight, and saves nothing back (#1384)", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
      ],
    }),
  );
  // The still-mounted stranded composer, as ReviewComposer wires it: its edits hand over through
  // noteLineUnsent, and it registers to settle on a confirmed move's tombstone.
  const { UnsentDraft } = await import("./unsent-draft.svelte");
  const draft = new UnsentDraft(
    "stranded-during-flight",
    { repository: "python/cpython", kind: "new_thread", number: 11, target },
    files.unsentFor(target),
    (saved) => files.noteLineUnsent(target, saved),
  );
  const settled = files.registerLandedSettle(target, (state) => draft.adoptLanded(state));

  let release!: (answer: { status: "ok"; data: number }) => void;
  core.moveUnsentText.mockReturnValueOnce(new Promise((resolve) => (release = resolve)));
  const placing = files.placeStranded(files.stranded[0]!, elsewhere, 0);
  await vi.waitFor(() => expect(core.moveUnsentText).toHaveBeenCalledTimes(1));

  // One edit during the flight puts the draft at revision 2, the tombstone's own revision. The
  // tombstone note lands, the draft never follows it, and its pending save survives to write its
  // text back over the cleared source, unless the move settles the draft onto the tombstone
  // (#1384). The Store now holds that tombstone there, at revision 2 (#1400).
  draft.edited();
  draft.follow(files.unsentFor(target));
  core.hold({ repository: "python/cpython", kind: "new_thread", number: 11, target }, 2, null);

  release(ok(2));
  await placing;
  draft.follow(files.unsentFor(target));

  // The draft took the tombstone at its own revision and stands empty, its pending save dropped.
  // Neither a flush nor any later edit saves the source's text back: a fresh edit bases itself on
  // the tombstone, so the modelled Store takes it.
  expect(draft.body).toBe("");
  expect(draft.revision).toBe(2);
  expect(files.unsentFor(target)?.state).toEqual({ kind: "empty" });
  expect(files.stranded).toEqual([]);
  expect(core.saveUnsentText).not.toHaveBeenCalled();
  draft.edited();
  await draft.flushSave();
  expect(
    core.stored.get(JSON.stringify({ repository: "python/cpython", kind: "new_thread", number: 11, target })),
  ).toEqual({
    revision: 3,
    body: null,
  });
  settled();
  draft.destroy();

  // And the source stays empty when the next read brings the move's own tombstone back.
  core.pullRequestFiles.mockResolvedValue(
    ok(
      readyFiles(1, {
        files: [diffFile("NEWS", 0)],
        unsent: [{ target, saved: { revision: 2, state: { kind: "empty" } } }],
      }),
    ),
  );
  await files.ask();
  expect(files.unsentFor(target)?.state).toEqual({ kind: "empty" });
});

it("leaves a checking state held at the source unsuperseded by the move's tombstone (#1384)", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
      ],
    }),
  );
  let release!: (answer: { status: "ok"; data: number }) => void;
  core.moveUnsentText.mockReturnValueOnce(new Promise((resolve) => (release = resolve)));
  const placing = files.placeStranded(files.stranded[0]!, elsewhere, 0);
  await vi.waitFor(() => expect(core.moveUnsentText).toHaveBeenCalledTimes(1));

  // A read-back lands during the flight over a later revision's uncertain send. It is not an edit
  // of the stranded composer, and it stands above the tombstone, so the move leaves it held (#1384).
  files.noteLineUnsent(target, { revision: 3, state: { kind: "checking", body: "Words" } });

  release(ok(2));
  await placing;

  expect(files.unsentFor(target)).toEqual({ revision: 3, state: { kind: "checking", body: "Words" } });
  expect(files.unsentFor(elsewhere)?.state).toEqual({ kind: "draft", body: "Words", not_sent: false });
});

it("keeps a stored placement refusal when a ready read still strands its place (#1334)", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
      ],
    }),
  );
  core.moveUnsentText.mockResolvedValue(refused("That line already holds a draft."));
  await files.placeStranded(files.stranded[0]!, elsewhere, 0);
  expect(files.placementProblem(target)).toBe("That line already holds a draft.");

  // The next ready read still strands the place, so its refusal stands and is judged again.
  core.pullRequestFiles.mockResolvedValue(
    ok(
      readyFiles(1, {
        files: [diffFile("NEWS", 0)],
        unsent: [
          { target, saved: { revision: 2, state: { kind: "stranded", body: "Words", not_sent: false } } },
        ],
      }),
    ),
  );
  await files.ask();

  expect(files.placementProblem(target)).toBe("That line already holds a draft.");
});

it("drops a stored placement refusal when a ready read no longer holds its place at all (#1334)", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
      ],
    }),
  );
  core.moveUnsentText.mockResolvedValue(refused("That line already holds a draft."));
  await files.placeStranded(files.stranded[0]!, elsewhere, 0);
  expect(files.placementProblem(target)).toBe("That line already holds a draft.");

  // The next ready read holds nothing for the place: its refusal goes with the wait it judged.
  core.pullRequestFiles.mockResolvedValue(ok(readyFiles(1, { files: [diffFile("NEWS", 0)], unsent: [] })));
  await files.ask();

  expect(files.placementProblem(target)).toBeUndefined();
  expect(files.stranded).toEqual([]);
});

it("clears a refused placement's reason on a successful placement, and opens the composer at the new place (#1334)", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
      ],
    }),
  );
  core.moveUnsentText.mockResolvedValueOnce(refused("That line already holds a draft."));
  await files.placeStranded(files.stranded[0]!, elsewhere, 0);
  expect(files.placementProblem(target)).toBe("That line already holds a draft.");

  core.moveUnsentText.mockResolvedValue(ok(2));
  await files.placeStranded(files.stranded[0]!, elsewhere, 0);

  expect(files.placementProblem(target)).toBeUndefined();
  expect(files.composer?.target).toEqual(elsewhere);
});

it("drops a placement's answer when its composer is dismissed while the move is in flight (#1334)", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
      ],
    }),
  );
  let release!: (answer: { status: "error"; error: { kind: "internal"; message: string } }) => void;
  core.moveUnsentText.mockReturnValueOnce(new Promise((resolve) => (release = resolve)));
  const placing = files.placeStranded(files.stranded[0]!, elsewhere, 0);
  await vi.waitFor(() => expect(core.moveUnsentText).toHaveBeenCalledTimes(1));

  // The user dismisses the stranded composer while the Store's answer is still out.
  files.dismissStranded(target);
  release(refused("That line already holds a draft."));
  await placing;

  // The late refusal resurrects nothing, and no destination composer opens.
  expect(files.placementProblem(target)).toBeUndefined();
  expect(files.composer).toBeUndefined();
  expect(files.stranded).toEqual([]);
});

it("syncs the tab after a dismissal during the move, but opens no destination composer (#1334)", async () => {
  const target = newsTarget;
  const files = await loaded(
    readyFiles(1, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        { target, saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } },
      ],
    }),
  );
  let release!: (answer: { status: "ok"; data: number }) => void;
  core.moveUnsentText.mockReturnValueOnce(new Promise((resolve) => (release = resolve)));
  const placing = files.placeStranded(files.stranded[0]!, elsewhere, 0);
  await vi.waitFor(() => expect(core.moveUnsentText).toHaveBeenCalledTimes(1));

  // Dismissed while the move is out, but the Store still moves the text and answers ok.
  files.dismissStranded(target);
  release(ok(2));
  await placing;

  // The tab takes the move's notes, so it agrees with the Store, and the dismissal mark is cleared;
  // only the destination composer stays shut.
  expect(files.unsentFor(target)).toEqual({ revision: 2, state: { kind: "empty" } });
  expect(files.unsentFor(elsewhere)).toEqual({
    revision: 2,
    state: { kind: "draft", body: "Words", not_sent: false },
  });
  expect(files.placementProblem(target)).toBeUndefined();
  expect(files.composer).toBeUndefined();
  expect(files.stranded).toEqual([]);
});

it("inherits no placement refusal once a read or a cleared note ends the stranding (#1334)", async () => {
  const target = newsTarget;
  const saved = { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } } as const;
  const files = await loaded(readyFiles(1, { files: [diffFile("NEWS", 0)], unsent: [{ target, saved }] }));
  core.moveUnsentText.mockResolvedValue(refused("That line already holds a draft."));

  // A refused placement stores its reason, then a read brings the same target back as an ordinary
  // draft: the stranding ended, so no stale entry survives for a later stranding to inherit.
  await files.placeStranded(files.stranded[0]!, elsewhere, 0);
  expect(files.placementProblem(target)).toBe("That line already holds a draft.");
  core.pullRequestFiles.mockResolvedValue(
    ok(
      readyFiles(1, {
        files: [diffFile("NEWS", 0)],
        unsent: [
          {
            target,
            saved: { revision: 2, state: { kind: "draft", body: "Words", not_sent: false } },
          },
        ],
      }),
    ),
  );
  await files.ask();
  expect(files.placementProblem(target)).toBeUndefined();

  // Refuse again at the stranded entry the read left, fresh-strand it by hand, and clear it with a
  // note: same story.
  core.pullRequestFiles.mockResolvedValue(
    ok(readyFiles(1, { files: [diffFile("NEWS", 0)], unsent: [{ target, saved }] })),
  );
  await files.ask();
  await files.placeStranded(files.stranded[0]!, elsewhere, 0);
  expect(files.placementProblem(target)).toBe("That line already holds a draft.");
  files.noteLineUnsent(target, { revision: 3, state: { kind: "empty" } });
  expect(files.placementProblem(target)).toBeUndefined();

  // A stale non-stranded note the guard drops does not clear the refusal either (#1372).
  const strandedAgain = {
    revision: 4,
    state: { kind: "stranded", body: "Words again", not_sent: false },
  } as const;
  core.pullRequestFiles.mockResolvedValue(
    ok(readyFiles(1, { files: [diffFile("NEWS", 0)], unsent: [{ target, saved: strandedAgain }] })),
  );
  await files.ask();
  await files.placeStranded(files.stranded[0]!, elsewhere, 0);
  expect(files.placementProblem(target)).toBe("That line already holds a draft.");
  files.noteLineUnsent(target, {
    revision: 1,
    state: { kind: "draft", body: "Stale words", not_sent: false },
  });
  expect(files.placementProblem(target)).toBe("That line already holds a draft.");
});

it("places nothing for a claim its composer left with, once the claimed composer unmounts", async () => {
  const first = {
    kind: "line",
    path: "NEWS",
    side: "RIGHT",
    line: 1,
    start: null,
    head: "abc",
  } as const;
  const second = {
    kind: "line",
    path: "NEWS",
    side: "RIGHT",
    line: 2,
    start: null,
    head: "abc",
  } as const;
  const files = await loaded(
    readyFiles(CHUNK, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        {
          target: first,
          saved: { revision: 1, state: { kind: "stranded", body: "First", not_sent: false } },
        },
        {
          target: second,
          saved: { revision: 1, state: { kind: "stranded", body: "Second", not_sent: false } },
        },
      ],
    }),
  );
  core.pullRequestRows.mockResolvedValue(
    ok([
      { kind: "file", path: "NEWS", old_path: null, change: { kind: "lines", added: 1, removed: 0 } },
      { kind: "added", new: 5, text: "row 0" },
    ]),
  );
  files.need(0, 1);
  await vi.waitFor(() => expect(files.row(1)).toBeDefined());
  core.moveUnsentText.mockResolvedValue(ok(2));

  // The first composer claims itself by use after the second mounted, then unmounts.
  files.registerStrandedFlush(second, async () => {});
  const dropFirst = files.registerStrandedFlush(first, async () => {
    files.noteLineUnsent(first, {
      revision: 2,
      state: { kind: "stranded", body: "First edited", not_sent: false },
    });
  });
  files.noteStrandedEdit(first);
  dropFirst();

  // With the claimed composer gone and two waiting, the click places nothing.
  await vi.waitFor(() => expect(files.row(1)).toEqual({ kind: "added", new: 5, text: "row 0" }));
  expect(files.lineTarget(1)).toEqual({
    kind: "line",
    path: "NEWS",
    side: "RIGHT",
    line: 5,
    start: null,
    head: "abc",
  });
  files.openLine(1);
  await nextTask();
  expect(core.moveUnsentText).not.toHaveBeenCalled();
  expect(files.stranded.map((entry) => entry.target)).toEqual([first, second]);
});

it("keeps the claim when another composer claimed after it unmounted", async () => {
  const first = {
    kind: "line",
    path: "NEWS",
    side: "RIGHT",
    line: 1,
    start: null,
    head: "abc",
  } as const;
  const second = {
    kind: "line",
    path: "NEWS",
    side: "RIGHT",
    line: 2,
    start: null,
    head: "abc",
  } as const;
  const files = await loaded(
    readyFiles(CHUNK, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        {
          target: first,
          saved: { revision: 1, state: { kind: "stranded", body: "First", not_sent: false } },
        },
        {
          target: second,
          saved: { revision: 1, state: { kind: "stranded", body: "Second", not_sent: false } },
        },
      ],
    }),
  );
  core.pullRequestRows.mockResolvedValue(
    ok([
      { kind: "file", path: "NEWS", old_path: null, change: { kind: "lines", added: 1, removed: 0 } },
      { kind: "added", new: 5, text: "row 0" },
    ]),
  );
  files.need(0, 1);
  await vi.waitFor(() => expect(files.row(1)).toBeDefined());
  core.moveUnsentText.mockResolvedValue(ok(2));

  const dropFirst = files.registerStrandedFlush(first, async () => {});
  files.registerStrandedFlush(second, async () => {});
  files.noteStrandedEdit(first);
  files.noteStrandedEdit(second);
  dropFirst();

  // The second composer claimed after the first, so the click still places the second's text.
  await vi.waitFor(() => expect(files.row(1)).toEqual({ kind: "added", new: 5, text: "row 0" }));
  expect(files.lineTarget(1)).toEqual({
    kind: "line",
    path: "NEWS",
    side: "RIGHT",
    line: 5,
    start: null,
    head: "abc",
  });
  files.openLine(1);
  await vi.waitFor(() => expect(core.moveUnsentText).toHaveBeenCalledTimes(1));
  expect(core.moveUnsentText).toHaveBeenCalledWith(
    { repository: "python/cpython", kind: "new_thread", number: 11, target: second },
    {
      repository: "python/cpython",
      kind: "new_thread",
      number: 11,
      target: { kind: "line", path: "NEWS", side: "RIGHT", line: 5, start: null, head: "abc" },
    },
    1,
  );
});

it("places a waiting draft on a Read-only click when no composer has claimed, stepping past the clicked line", async () => {
  const first = {
    kind: "line",
    path: "NEWS",
    side: "RIGHT",
    line: 5,
    start: null,
    head: "abc",
  } as const;
  const second = {
    kind: "line",
    path: "NEWS",
    side: "RIGHT",
    line: 2,
    start: null,
    head: "abc",
  } as const;
  const files = await loaded(
    readyFiles(CHUNK, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        {
          target: first,
          saved: { revision: 1, state: { kind: "stranded", body: "First", not_sent: false } },
        },
        {
          target: second,
          saved: { revision: 1, state: { kind: "stranded", body: "Second", not_sent: false } },
        },
      ],
    }),
  );
  core.pullRequestRows.mockResolvedValue(
    ok([
      { kind: "file", path: "NEWS", old_path: null, change: { kind: "lines", added: 1, removed: 0 } },
      { kind: "added", new: 5, text: "row 0" },
    ]),
  );
  files.need(0, 1);
  await vi.waitFor(() => expect(files.row(1)).toBeDefined());
  core.moveUnsentText.mockResolvedValue(ok(2));

  // No stranded composer here claimed itself, so the Read-only click steps past the clicked line's own
  // draft and places the other waiting one (#1331).
  files.openLine(1, true);
  await vi.waitFor(() => expect(core.moveUnsentText).toHaveBeenCalledTimes(1));
  expect(core.moveUnsentText).toHaveBeenCalledWith(
    { repository: "python/cpython", kind: "new_thread", number: 11, target: second },
    { repository: "python/cpython", kind: "new_thread", number: 11, target: first },
    1,
  );
});

it("places the only waiting draft on a click away from its line when nothing is claimed", async () => {
  const away = {
    kind: "line",
    path: "NEWS",
    side: "RIGHT",
    line: 2,
    start: null,
    head: "abc",
  } as const;
  const files = await loaded(
    readyFiles(CHUNK, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        {
          target: away,
          saved: { revision: 1, state: { kind: "stranded", body: "Away", not_sent: false } },
        },
      ],
    }),
  );
  core.pullRequestRows.mockResolvedValue(
    ok([
      { kind: "file", path: "NEWS", old_path: null, change: { kind: "lines", added: 1, removed: 0 } },
      { kind: "added", new: 5, text: "row 0" },
    ]),
  );
  files.need(0, 1);
  await vi.waitFor(() => expect(files.row(1)).toBeDefined());
  core.moveUnsentText.mockResolvedValue(ok(2));

  // One draft waits, on another line; the click places it at the clicked line (#1331).
  files.openLine(1);
  await vi.waitFor(() => expect(core.moveUnsentText).toHaveBeenCalledTimes(1));
  expect(core.moveUnsentText).toHaveBeenCalledWith(
    { repository: "python/cpython", kind: "new_thread", number: 11, target: away },
    {
      repository: "python/cpython",
      kind: "new_thread",
      number: 11,
      target: { kind: "line", path: "NEWS", side: "RIGHT", line: 5, start: null, head: "abc" },
    },
    1,
  );
});

it("places nothing when the only waiting draft already sits at the clicked line and nothing is claimed", async () => {
  const here = {
    kind: "line",
    path: "NEWS",
    side: "RIGHT",
    line: 5,
    start: null,
    head: "abc",
  } as const;
  const files = await loaded(
    readyFiles(CHUNK, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        {
          target: here,
          saved: { revision: 1, state: { kind: "stranded", body: "Here", not_sent: false } },
        },
      ],
    }),
  );
  core.pullRequestRows.mockResolvedValue(
    ok([
      { kind: "file", path: "NEWS", old_path: null, change: { kind: "lines", added: 1, removed: 0 } },
      { kind: "added", new: 5, text: "row 0" },
    ]),
  );
  files.need(0, 1);
  await vi.waitFor(() => expect(files.row(1)).toBeDefined());
  core.moveUnsentText.mockResolvedValue(ok(2));

  // The one waiting draft sits at the clicked line, so the click places nothing, and no second inline
  // composer opens there beside the stranded one above the file (#1333).
  files.openLine(1);
  await nextTask();
  expect(core.moveUnsentText).not.toHaveBeenCalled();
  expect(files.composer).toBeUndefined();
  expect(files.stranded).toHaveLength(1);
});

it("opens no inline composer for a stranded draft's own line on a Shift-range or a drag (#1333)", async () => {
  const here = {
    kind: "line",
    path: "NEWS",
    side: "RIGHT",
    line: 5,
    start: null,
    head: "abc",
  } as const;
  const files = await loaded(
    readyFiles(CHUNK, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        {
          target: here,
          saved: { revision: 1, state: { kind: "stranded", body: "Here", not_sent: false } },
        },
      ],
    }),
  );
  core.pullRequestRows.mockResolvedValue(
    ok([
      { kind: "file", path: "NEWS", old_path: null, change: { kind: "lines", added: 1, removed: 0 } },
      { kind: "added", new: 5, text: "row 0" },
    ]),
  );
  files.need(0, 1);
  await vi.waitFor(() => expect(files.row(1)).toBeDefined());
  core.moveUnsentText.mockResolvedValue(ok(2));

  // A Shift-click on the same line, and a drag that stays on it, make no range of their own: each is
  // the stranded draft's own target, so no inline composer opens beside the stranded one.
  files.openLine(1, false, undefined, true);
  await nextTask();
  expect(files.composer).toBeUndefined();
  files.dragLines(1, undefined, 1, undefined);
  await nextTask();
  expect(files.composer).toBeUndefined();
  expect(core.moveUnsentText).not.toHaveBeenCalled();
  expect(files.stranded).toHaveLength(1);
});

it("refuses a Shift-range and a drag ending on a stranded range's endpoint at an old head (#1366)", async () => {
  // The stranded range runs from line 10 to line 11 at its former head; the rows below are at the
  // view's "abc". The endpoint test is head-aside on the refusal side too, not only in the render guard.
  const rangeTarget = {
    kind: "line",
    path: "NEWS",
    side: "RIGHT",
    line: 11,
    start: { side: "RIGHT", line: 10 },
    head: "def5678",
  } as const;
  const files = await loaded(
    readyFiles(CHUNK, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        {
          target: rangeTarget,
          saved: { revision: 1, state: { kind: "stranded", body: "Range", not_sent: false } },
        },
      ],
    }),
  );
  core.pullRequestRows.mockResolvedValue(
    ok([
      { kind: "file", path: "NEWS", old_path: null, change: { kind: "lines", added: 3, removed: 0 } },
      { kind: "added", new: 10, text: "row 0" },
      { kind: "added", new: 11, text: "row 1" },
      { kind: "added", new: 12, text: "row 2" },
    ]),
  );
  files.need(0, 10);
  await vi.waitFor(() => expect(files.row(3)).toBeDefined());
  core.moveUnsentText.mockResolvedValue(ok(2));

  // A Shift-click on line 11, the range's end row, with no anchor yet: it ranges from itself, so it
  // ends on the stranded endpoint and is refused. The old head plays no part.
  files.openLine(2, false, undefined, true);
  await nextTask();
  expect(files.composer).toBeUndefined();
  expect(core.moveUnsentText).not.toHaveBeenCalled();
  expect(files.stranded).toHaveLength(1);

  // The blocked Shift-click above moved the anchor to line 11. A drag from line 11 to line 12 starts
  // on the endpoint: the dragged range starts there, refused the same way.
  files.dragLines(2, undefined, 3, undefined);
  await nextTask();
  expect(files.composer).toBeUndefined();
  expect(core.moveUnsentText).not.toHaveBeenCalled();
  expect(files.stranded).toHaveLength(1);

  // Anchored at 11 by that drag, a Shift-click on line 12 ranges 11–12: its start end is the stranded
  // endpoint line, so it too is refused.
  files.openLine(3, false, undefined, true);
  await nextTask();
  expect(files.composer).toBeUndefined();
  expect(core.moveUnsentText).not.toHaveBeenCalled();
});

it("moves the range anchor to a blocked stranded line, and refuses a range touching it (#1333)", async () => {
  const strandedHere = {
    kind: "line",
    path: "NEWS",
    side: "RIGHT",
    line: 11,
    start: null,
    head: "abc",
  } as const;
  const files = await loaded(
    readyFiles(CHUNK, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        {
          target: strandedHere,
          saved: { revision: 1, state: { kind: "stranded", body: "Here", not_sent: false } },
        },
      ],
    }),
  );
  core.pullRequestRows.mockResolvedValue(
    ok([
      { kind: "file", path: "NEWS", old_path: null, change: { kind: "lines", added: 3, removed: 0 } },
      { kind: "added", new: 10, text: "row 0" },
      { kind: "added", new: 11, text: "row 1" },
      { kind: "added", new: 12, text: "row 2" },
    ]),
  );
  files.need(0, 10);
  await vi.waitFor(() => expect(files.row(3)).toBeDefined());
  core.moveUnsentText.mockResolvedValue(ok(2));

  // Click 10 by Shift, so the waiting draft is not placed there, then click the stranded line 11:
  // the blocked click opens nothing, but moves the anchor there.
  files.openLine(1, false, undefined, true);
  expect(files.composer?.target).toEqual({
    kind: "line",
    path: "NEWS",
    side: "RIGHT",
    line: 10,
    start: null,
    head: "abc",
  });
  files.openLine(2);
  await nextTask();
  expect(core.moveUnsentText).not.toHaveBeenCalled();
  // The composer at 10 stays open, as a blocked click elsewhere leaves it; no second one opens.
  expect(files.composer?.target).toEqual({
    kind: "line",
    path: "NEWS",
    side: "RIGHT",
    line: 10,
    start: null,
    head: "abc",
  });

  // Shift-click 12 ranges from the stranded line, so the range opens no inline composer either.
  files.closeComposer();
  files.openLine(3, false, undefined, true);
  await nextTask();
  expect(files.composer).toBeUndefined();
  expect(files.stranded).toHaveLength(1);

  // A drag from the stranded line to 12 is a range touching it: refused the same way.
  files.dragLines(2, undefined, 3, undefined);
  await nextTask();
  expect(files.composer).toBeUndefined();
  expect(core.moveUnsentText).not.toHaveBeenCalled();

  // Anchored at 11 by the blocked drag, a Shift-click on 10 also ranges from the stranded line.
  files.openLine(1, false, undefined, true);
  await nextTask();
  expect(files.composer).toBeUndefined();
  expect(files.stranded).toHaveLength(1);
});

it("closes an inline composer already open when its target becomes stranded (#1333)", async () => {
  const target = {
    kind: "line",
    path: "NEWS",
    side: "RIGHT",
    line: 5,
    start: null,
    head: "abc",
  } as const;
  const files = await loaded(
    readyFiles(CHUNK, {
      files: [diffFile("NEWS", 0)],
      unsent: [],
    }),
  );
  core.pullRequestRows.mockResolvedValue(
    ok([
      { kind: "file", path: "NEWS", old_path: null, change: { kind: "lines", added: 1, removed: 0 } },
      { kind: "added", new: 5, text: "row 0" },
    ]),
  );
  files.need(0, 1);
  await vi.waitFor(() => expect(files.row(1)).toBeDefined());
  files.openLine(1);
  expect(files.composer).toEqual({ row: 1, target });
  expect(files.layout.threadAt(COMPOSER_ID)).toBeDefined();

  // A read strands the target, with no local stranding to close the composer for it: the tab settles
  // the composer itself, so none stays set to resurrect beside the stranded one.
  core.pullRequestFiles.mockResolvedValueOnce(
    ok(
      readyFiles(CHUNK, {
        files: [diffFile("NEWS", 0)],
        unsent: [
          {
            target,
            saved: { revision: 1, state: { kind: "stranded", body: "Stranded", not_sent: false } },
          },
        ],
      }),
    ),
  );
  await files.ask();
  await nextTask();
  expect(files.composer).toBeUndefined();
  expect(files.layout.threadAt(COMPOSER_ID)).toBeUndefined();
  expect(files.layout.threadAt(strandedId(newThreadKey(target)))).toBeDefined();
});

it("still opens an inline composer for a different line while stranded text waits (#1333)", async () => {
  const strandedTarget = {
    kind: "line",
    path: "NEWS",
    side: "RIGHT",
    line: 2,
    start: null,
    head: "abc",
  } as const;
  const files = await loaded(
    readyFiles(CHUNK, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        {
          target: strandedTarget,
          saved: { revision: 1, state: { kind: "stranded", body: "Away", not_sent: false } },
        },
      ],
    }),
  );
  core.pullRequestRows.mockResolvedValue(
    ok([
      { kind: "file", path: "NEWS", old_path: null, change: { kind: "lines", added: 1, removed: 0 } },
      { kind: "added", new: 5, text: "row 0" },
    ]),
  );
  files.need(0, 1);
  await vi.waitFor(() => expect(files.row(1)).toBeDefined());

  // A Shift-click away from the stranded draft's line is another target: it opens its inline composer,
  // and the stranded text stays waiting for a plain click to place it (#1333).
  files.openLine(1, false, undefined, true);
  await nextTask();
  expect(files.composer).toEqual({
    row: 1,
    target: { kind: "line", path: "NEWS", side: "RIGHT", line: 5, start: null, head: "abc" },
  });
  expect(files.stranded).toHaveLength(1);
});

it("places nothing on a line click when no stranded text waits and nothing is claimed", async () => {
  const files = await loaded(
    readyFiles(CHUNK, {
      files: [diffFile("NEWS", 0)],
      unsent: [],
    }),
  );
  core.pullRequestRows.mockResolvedValue(
    ok([
      { kind: "file", path: "NEWS", old_path: null, change: { kind: "lines", added: 1, removed: 0 } },
      { kind: "added", new: 5, text: "row 0" },
    ]),
  );
  files.need(0, 1);
  await vi.waitFor(() => expect(files.row(1)).toBeDefined());
  core.moveUnsentText.mockResolvedValue(ok(2));

  // Nothing waits, so the picker finds no single entry and the click opens a fresh composer (#1331).
  files.openLine(1);
  await nextTask();
  expect(core.moveUnsentText).not.toHaveBeenCalled();
  expect(files.composer).toEqual({
    row: 1,
    target: { kind: "line", path: "NEWS", side: "RIGHT", line: 5, start: null, head: "abc" },
  });
});

it("places nothing when the claimed composer already sits at the clicked line", async () => {
  const here = {
    kind: "line",
    path: "NEWS",
    side: "RIGHT",
    line: 5,
    start: null,
    head: "abc",
  } as const;
  const files = await loaded(
    readyFiles(CHUNK, {
      files: [diffFile("NEWS", 0)],
      unsent: [
        {
          target: here,
          saved: { revision: 1, state: { kind: "stranded", body: "Here", not_sent: false } },
        },
      ],
    }),
  );
  core.pullRequestRows.mockResolvedValue(
    ok([
      { kind: "file", path: "NEWS", old_path: null, change: { kind: "lines", added: 1, removed: 0 } },
      { kind: "added", new: 5, text: "row 0" },
    ]),
  );
  files.need(0, 1);
  await vi.waitFor(() => expect(files.row(1)).toBeDefined());
  core.moveUnsentText.mockResolvedValue(ok(2));

  // The claimed composer's own line: it already sits there, so the click places nothing, and no second
  // inline composer opens beside it (#1333).
  files.registerStrandedFlush(here, async () => {});
  files.noteStrandedEdit(here);
  files.openLine(1);
  await nextTask();
  expect(core.moveUnsentText).not.toHaveBeenCalled();
  expect(files.composer).toBeUndefined();
});

it("says why it can't listen", async () => {
  core.pullRequestFiles.mockResolvedValue(ok(null));
  core.cloning.mockRejectedValue(new Error("no core"));
  const files = bareFiles(11);

  await files.load();

  expect(files.error).toBe("Error: no core");
});

it("says why the core couldn't answer, and forgets it once the core answers", async () => {
  core.pullRequestFiles.mockResolvedValue({ status: "error", error: { message: "The mirror has no main" } });
  const files = bareFiles(11);
  await files.load();
  expect(files.error).toBe("The mirror has no main");
  expect(files.view).toBeUndefined();

  core.pullRequestFiles.mockRejectedValue("gone");
  await files.ask();
  expect(files.error).toBe("gone");

  core.pullRequestFiles.mockResolvedValue(ok({ state: "fetching" }));
  await files.ask();
  expect(files.error).toBeUndefined();
});

it("drops an older answer that arrives after a newer one", async () => {
  const files = await loaded();
  let answerOlder: (answer: unknown) => void = () => {};
  core.pullRequestFiles.mockReturnValueOnce(
    new Promise((resolve) => {
      answerOlder = resolve;
    }),
  );
  core.pullRequestFiles.mockResolvedValueOnce(ok(ready("new", 3)));

  const older = files.ask();
  await files.ask();
  answerOlder(ok(ready("old", 3)));
  await older;

  expect(files.view).toEqual(ready("new", 3));
});

it("publishes only the newer of two reads when the older answers late", async () => {
  const files = await loaded();
  const newer = ready("new", 3, [diffFile("Lib/new.py", 0)], "new-base");
  let answerOlder: (answer: unknown) => void = () => {};
  core.pullRequestFiles.mockReturnValueOnce(
    new Promise((resolve) => {
      answerOlder = resolve;
    }),
  );
  core.pullRequestFiles.mockResolvedValueOnce(ok(newer));

  const older = files.ask();
  await files.ask();

  expect(files.view).toEqual(newer);
  expect(core.acceptDiff).toHaveBeenCalledExactlyOnceWith({
    repository: "python/cpython",
    sequence: expect.any(Number),
    base: "new-base",
    head: "new",
    files: ["Lib/new.py"],
  });

  answerOlder(ok(ready("old", 3, [diffFile("Lib/old.py", 0)], "old-base")));
  await older;

  expect(files.view).toEqual(newer);
  expect(core.acceptDiff).toHaveBeenCalledTimes(1);
});

it("publishes the diff it still shows while a newer head is fetched", async () => {
  const before = {
    ...ready("older", 3, [diffFile("Lib/old.py", 0)], "old-base"),
    threads: { kind: "held_back" as const, newer: "newer", count: 2 },
  };
  const files = await loaded(before);

  expect(files.heldBack).toEqual({ newer: "newer", count: 2 });
  expect(core.acceptDiff).toHaveBeenCalledExactlyOnceWith({
    repository: "python/cpython",
    sequence: expect.any(Number),
    base: "old-base",
    head: "older",
    files: ["Lib/old.py"],
  });
});

it("publishes no diff for a view the user left while its read finished", async () => {
  const files = bareFiles(11);
  let answer: (answer: unknown) => void = () => {};
  core.pullRequestFiles.mockReturnValueOnce(
    new Promise((resolve) => {
      answer = resolve;
    }),
  );
  const loading = files.load();
  await vi.waitFor(() => expect(core.pullRequestFiles).toHaveBeenCalledOnce());
  files.stop();
  answer(ok(ready("abc", 3, [diffFile("Lib/ast.py", 0)])));
  await loading;

  expect(core.acceptDiff).not.toHaveBeenCalled();
});

it("publishes the diff on screen when a read of a PR the user left finishes late", async () => {
  let answerOld: (answer: unknown) => void = () => {};
  core.pullRequestFiles.mockReturnValueOnce(
    new Promise((resolve) => {
      answerOld = resolve;
    }),
  );
  const old = bareFiles(11);
  const loadingOld = old.load();
  await vi.waitFor(() => expect(core.pullRequestFiles).toHaveBeenCalledOnce());

  core.pullRequestFiles.mockResolvedValue(ok(ready("new", 3, [diffFile("Lib/new.py", 0)], "new-base")));
  const shown = bareFiles(12);
  await shown.load();
  old.stop();
  answerOld(ok(ready("old", 3, [diffFile("Lib/old.py", 0)], "old-base")));
  await loadingOld;

  expect(core.acceptDiff).toHaveBeenCalledExactlyOnceWith({
    repository: "python/cpython",
    sequence: expect.any(Number),
    base: "new-base",
    head: "new",
    files: ["Lib/new.py"],
  });
});

it("gives accepted diffs across Files views one window-wide sequence", async () => {
  core.pullRequestFiles.mockResolvedValueOnce(ok(ready("one", 3, [diffFile("Lib/one.py", 0)])));
  const first = bareFiles(11);
  await first.load();
  core.pullRequestFiles.mockResolvedValueOnce(ok(ready("two", 3, [diffFile("Lib/two.py", 0)])));
  const second = bareFiles(12);
  await second.load();

  const sequences = core.acceptDiff.mock.calls.map(([diff]) => (diff as { sequence: number }).sequence);
  expect(sequences).toHaveLength(2);
  expect(sequences[1]).toBeGreaterThan(sequences[0]!);
});

it("waits for the core to accept the diff before the read finishes", async () => {
  let accepted: () => void = () => {};
  core.pullRequestFiles.mockResolvedValueOnce(ok(ready("abc", 3)));
  core.acceptDiff.mockReturnValueOnce(
    new Promise<void>((resolve) => {
      accepted = () => resolve();
    }),
  );
  const files = bareFiles(11);
  let finished = false;
  const asking = files.ask().then(() => {
    finished = true;
  });
  await vi.waitFor(() => expect(core.acceptDiff).toHaveBeenCalledOnce());
  await Promise.resolve();
  expect(finished).toBe(false);

  accepted();
  await asking;
  expect(finished).toBe(true);
});

it("finishes the read when the core rejects the accepted diff", async () => {
  core.pullRequestFiles.mockResolvedValueOnce(ok(ready("abc", 3)));
  core.acceptDiff.mockRejectedValueOnce(new Error("gone"));
  const files = bareFiles(11);

  await files.ask();

  expect(files.view).toEqual(ready("abc", 3));
});

it("asks for the chunks near what shows, and the one after, once each", async () => {
  const files = await loaded(ready("abc", 3 * CHUNK + 10));

  files.need(0, 10);
  files.need(5, 20);
  await vi.waitFor(() => {
    expect(files.row(CHUNK)).toEqual(added(`row ${String(CHUNK)}`));
  });

  expect(core.pullRequestRows.mock.calls).toEqual([
    [{ repository: "python/cpython", number: 11, head: "abc", base: "base", start: 0, end: CHUNK }],
    [{ repository: "python/cpython", number: 11, head: "abc", base: "base", start: CHUNK, end: 2 * CHUNK }],
  ]);
  expect(files.row(0)).toEqual(added("row 0"));
  expect(files.row(1)).toBeUndefined();
  expect(files.row(2 * CHUNK)).toBeUndefined();
});

it("asks for no chunk past the last", async () => {
  const files = await loaded(ready("abc", CHUNK + 1));

  files.need(CHUNK - 5, CHUNK);

  expect(core.pullRequestRows.mock.calls.map(([chunk]) => chunk.start)).toEqual([0, CHUNK]);
});

it("asks for no rows until the diff is ready", async () => {
  const files = await loaded();

  files.need(0, 10);

  expect(core.pullRequestRows).not.toHaveBeenCalled();
  expect(files.layout.count).toBe(0);
  expect(files.collapsed(0)).toBe(false);
  files.toggle(0);
  expect(core.pullRequestSpans).not.toHaveBeenCalled();
});

it("starts a Generated file collapsed, asks for none of its rows, and opens it on a toggle", async () => {
  const files = await loaded(withGenerated("abc"));

  const collapsed = [0, 1, 2].map((at) => files.collapsed(at));
  const shown = files.layout.count;
  files.need(0, 20);
  await vi.waitFor(() => {
    expect(core.pullRequestRows).toHaveBeenCalledTimes(2);
  });
  const asked = starts();
  files.toggle(1);
  files.need(0, 20);
  await vi.waitFor(() => {
    expect(core.pullRequestRows).toHaveBeenCalledTimes(3);
  });

  expect(collapsed).toEqual([false, true, false]);
  expect(shown).toBe(11 + CHUNK);
  expect(asked).toEqual([0, 2 * CHUNK]);
  expect(starts()).toEqual([0, 2 * CHUNK, CHUNK]);
  expect(files.layout.count).toBe(3 * CHUNK);
  files.toggle(1);
  expect(files.collapsed(1)).toBe(true);
});

it("starts Viewed files collapsed, opens Changed since viewed, and summarizes the Viewed files", async () => {
  const files = [
    diffFile("Lib/ast.py", 0),
    diffFile("Lib/os.py", 10),
    diffFile("Python/generated_cases.c.h", 20, { generated: true }),
    diffFile("Lib/news.py", 30),
  ];
  const answer = readyFiles(60, {
    head: "abc",
    base: "base",
    files,
    viewed: ["viewed", "changed_since_viewed", "changed_since_viewed", "unviewed"],
  });
  const state = await loaded(answer);

  expect([0, 1, 2, 3].map((at) => state.collapsed(at))).toEqual([true, false, true, false]);
  expect([0, 1, 2, 3].map((at) => state.viewedOf(at))).toEqual([
    "viewed",
    "changed_since_viewed",
    "changed_since_viewed",
    "unviewed",
  ]);
  expect(state.viewedSummary).toEqual({ viewed: 1, total: 4 });

  state.toggle(0);
  expect(state.collapsed(0)).toBe(false);
  state.toggle(1);
  expect(state.collapsed(1)).toBe(true);
});

it("counts a Generated file GitHub marks Viewed, and leaves Viewed unknown while held back", async () => {
  const files = [diffFile("Lib/ast.py", 0, { generated: true }), diffFile("Lib/os.py", 10)];
  const state = await loaded(
    readyFiles(20, { head: "abc", base: "base", files, viewed: ["viewed", "unviewed"] }),
  );
  expect(state.viewedSummary).toEqual({ viewed: 1, total: 2 });
  expect(state.collapsed(0)).toBe(true);

  const olderFiles = [diffFile("Lib/ast.py", 0), diffFile("Lib/os.py", 10)];
  const older = await loaded(
    readyFiles(20, {
      head: "abc",
      base: "base",
      files: olderFiles,
      viewed: ["viewed", "unviewed"],
      threads: { kind: "held_back", newer: "def", count: 0 },
    }),
  );
  expect(older.viewedOf(0)).toBeUndefined();
  expect(older.viewedSummary).toBeUndefined();
  expect(older.collapsed(0)).toBe(false);
  expect(older.collapsed(1)).toBe(false);
});

it("leaves Viewed unknown for a cache without a snapshot", async () => {
  const state = await loaded(ready("abc", 20, [diffFile("Lib/ast.py", 0)]));

  expect(state.viewedOf(0)).toBeUndefined();
  expect(state.viewedSummary).toBeUndefined();
  expect(state.collapsed(0)).toBe(false);
});

it("marks a file Viewed at once, collapsing it and counting it before GitHub answers", async () => {
  const files = [diffFile("Lib/ast.py", 0), diffFile("Lib/os.py", 10)];
  const state = await loaded(readyFiles(20, { files, viewed: ["unviewed", "unviewed"] }));
  let answer: (value: unknown) => void = () => {};
  core.setFileViewed.mockReturnValueOnce(
    new Promise((resolve) => {
      answer = resolve;
    }),
  );

  state.toggleViewed(0);

  expect(state.viewedOf(0)).toBe("viewed");
  expect(state.collapsed(0)).toBe(true);
  expect(state.viewedSummary).toEqual({ viewed: 1, total: 2 });
  expect(state.viewedPending(0)).toBe(true);
  expect(core.setFileViewed).toHaveBeenCalledExactlyOnceWith(
    { repository: "python/cpython", number: 11, path: "Lib/ast.py", action: "mark" },
    expect.anything(),
  );
  const checking = core.setFileViewed.mock.calls[0]?.[1] as
    { onmessage?: (value: boolean) => void } | undefined;
  checking?.onmessage?.(true);
  // Another toggle while the first is being sent does nothing.
  state.toggleViewed(0);
  expect(core.setFileViewed).toHaveBeenCalledTimes(1);

  answer(ok(null));
  await vi.waitFor(() => {
    expect(state.viewedPending(0)).toBe(false);
  });
  expect(state.viewedOf(0)).toBe("viewed");
  expect(state.collapsed(0)).toBe(true);

  // A newer core answer takes the mark it kept.
  core.pullRequestFiles.mockResolvedValue(ok(readyFiles(20, { files, viewed: ["viewed", "unviewed"] })));
  await state.ask();
  expect(state.viewedOf(0)).toBe("viewed");
  expect(state.viewedSummary).toEqual({ viewed: 1, total: 2 });
});

it("unmarks a Viewed file and opens it at once", async () => {
  const files = [diffFile("Lib/ast.py", 0), diffFile("Lib/os.py", 10)];
  const state = await loaded(readyFiles(20, { files, viewed: ["viewed", "unviewed"] }));

  state.toggleViewed(0);

  expect(state.viewedOf(0)).toBe("unviewed");
  expect(state.collapsed(0)).toBe(false);
  expect(state.viewedSummary).toEqual({ viewed: 0, total: 2 });
  expect(core.setFileViewed).toHaveBeenCalledExactlyOnceWith(
    { repository: "python/cpython", number: 11, path: "Lib/ast.py", action: "unmark" },
    expect.anything(),
  );
  await vi.waitFor(() => {
    expect(state.viewedPending(0)).toBe(false);
  });
});

it("takes back a mark GitHub refuses and opens the file again", async () => {
  const files = [diffFile("Lib/ast.py", 0), diffFile("Lib/os.py", 10)];
  const state = await loaded(readyFiles(20, { files, viewed: ["unviewed", "unviewed"] }));
  core.setFileViewed.mockResolvedValueOnce(refused("Resource not accessible"));

  state.toggleViewed(0);

  expect(state.viewedOf(0)).toBe("viewed");
  expect(state.collapsed(0)).toBe(true);
  await vi.waitFor(() => {
    expect(state.viewedPending(0)).toBe(false);
  });
  expect(state.viewedOf(0)).toBe("unviewed");
  expect(state.collapsed(0)).toBe(false);
  expect(state.viewedSummary).toEqual({ viewed: 0, total: 2 });
});

it("scrolls to the header of a file that collapses when its header sat above the viewport", async () => {
  const files = [diffFile("a.py", 0), diffFile("b.py", 10), diffFile("c.py", 20)];
  const state = await loaded(readyFiles(30, { files, viewed: ["unviewed", "unviewed", "unviewed"] }));
  const header = state.layout.headerOf({ kind: "file", file: 1 }) ?? 0;

  state.scrolled(header + 5);
  state.toggleViewed(1);

  expect(state.collapsed(1)).toBe(true);
  expect(state.jump).toEqual({ page: { kind: "file", file: 1 } });

  // A header at the top of the viewport stays where it is.
  state.scrolled(header);
  state.jump = undefined;
  state.toggleViewed(2);
  expect(state.jump).toBeUndefined();
});

it("toggles the Viewed mark of the file at the top of the viewport", async () => {
  const files = [diffFile("a.py", 0), diffFile("b.py", 10), diffFile("c.py", 20)];
  const state = await loaded(readyFiles(30, { files, viewed: ["unviewed", "unviewed", "unviewed"] }));
  const header = state.layout.headerOf({ kind: "file", file: 1 }) ?? 0;
  state.scrolled(header + 2);

  state.toggleViewedAtTop();

  expect(core.setFileViewed).toHaveBeenCalledExactlyOnceWith(
    { repository: "python/cpython", number: 11, path: "b.py", action: "mark" },
    expect.anything(),
  );
});

it("leaves the Viewed mark alone offline or on a Read-only Repository", async () => {
  const files = [diffFile("Lib/ast.py", 0)];
  const state = await loaded(readyFiles(20, { files, viewed: ["unviewed"] }));

  state.toggleViewed(0, { read_only: ["token"], connection: "online" });
  state.toggleViewed(0, { read_only: [], connection: "offline" });

  expect(core.setFileViewed).not.toHaveBeenCalled();
  expect(state.viewedOf(0)).toBe("unviewed");
  expect(state.collapsed(0)).toBe(false);
});

it("leaves a Viewed change alone when the view or file has no known mark", async () => {
  const fetching = await loaded({ state: "fetching" });
  expect(fetching.viewedOf(0)).toBeUndefined();
  expect(fetching.viewedPending(0)).toBe(false);
  fetching.toggleViewed(0);
  fetching.toggleViewedAtTop();
  expect(core.setFileViewed).not.toHaveBeenCalled();

  const noSnapshot = await loaded(ready("abc", 20, [diffFile("Lib/ast.py", 0)]));
  expect(noSnapshot.viewedOf(99)).toBeUndefined();
  expect(noSnapshot.viewedPending(99)).toBe(false);
  noSnapshot.toggleViewed(99);
  noSnapshot.toggleViewed(0);
  expect(core.setFileViewed).not.toHaveBeenCalled();
});

it("knows whether its new review thread composers hold Unsent text", async () => {
  const target = newsTarget;
  const empty = {
    revision: 1,
    state: { kind: "draft", body: "", not_sent: false },
  } as const;
  const draft = {
    revision: 2,
    state: { kind: "draft", body: "Waiting", not_sent: false },
  } as const;
  const checking = { revision: 3, state: { kind: "checking", body: "" } } as const;
  const fresh = bareFiles(11, timer());
  const files = await loaded(readyFiles(0));
  const remote = async (saved: typeof empty | typeof draft | typeof checking) =>
    (await loaded(readyFiles(0, { unsent: [{ target, saved }] }))).hasUnsentText;

  const before = files.hasUnsentText;
  const saved = [empty, draft, checking].map((saved) => {
    files.noteLineUnsent(target, saved);
    return files.hasUnsentText;
  });
  const cleared = await loaded(
    readyFiles(0, {
      unsent: [
        {
          target,
          saved: { revision: 4, state: { kind: "draft", body: "", not_sent: false } },
        },
      ],
    }),
  );
  cleared.noteLineUnsent(target, draft);
  const staleLocal = cleared.hasUnsentText;
  cleared.noteLineUnsent(target, { ...draft, revision: 4 });
  const newerLocal = cleared.hasUnsentText;

  expect([
    fresh.hasUnsentText,
    before,
    saved,
    await remote(empty),
    await remote(draft),
    await remote(checking),
    staleLocal,
    newerLocal,
  ]).toEqual([false, false, [false, true, true], false, true, true, false, true]);

  // With no remote entry to outrank it, a stale note still loses to the newer local one (#1372).
  const offline = await loaded(readyFiles(0));
  offline.noteLineUnsent(target, checking);
  offline.noteLineUnsent(target, draft);
  expect(offline.unsentFor(target)).toEqual(checking);
  expect(offline.hasUnsentText).toBe(true);
  offline.view = { state: "fetching" };
  offline.noteLineUnsent(target, empty);
  expect(offline.unsentFor(target)).toEqual(checking);
});

it("keeps reply Unsent text keyed by thread and counts it among the tab's Unsent text", async () => {
  const draft = {
    revision: 2,
    state: { kind: "draft", body: "Reply", not_sent: false },
  } as const;
  const empty = {
    revision: 3,
    state: { kind: "draft", body: "", not_sent: false },
  } as const;
  const files = await loaded(readyFiles(0));
  expect(files.hasUnsentText).toBe(false);

  files.noteReplyUnsent("T1", draft);
  expect(files.unsentReply("T1")).toEqual(draft);
  expect(files.unsentReply("T2")).toBeUndefined();
  expect(files.hasUnsentText).toBe(true);

  const remote = async (
    saved: typeof draft | { revision: number; state: { kind: "checking"; body: string } },
  ) => (await loaded(readyFiles(0, { unsent_replies: [{ thread: "T1", saved }] }))).hasUnsentText;
  expect(await remote(draft)).toBe(true);
  expect(await remote({ revision: 2, state: { kind: "checking", body: "" } })).toBe(true);
  files.noteReplyUnsent("T1", empty);
  expect(files.hasUnsentText).toBe(false);

  const remoteLater = await loaded(readyFiles(0, { unsent_replies: [{ thread: "T1", saved: empty }] }));
  remoteLater.noteReplyUnsent("T1", draft);
  expect(remoteLater.unsentReply("T1")).toEqual(empty);

  const offline = await loaded(readyFiles(0, { unsent_replies: [{ thread: "T1", saved: empty }] }));
  offline.view = { state: "fetching" };
  expect(offline.unsentReply("T1")).toBeUndefined();
  offline.noteReplyUnsent("T1", draft);
  expect(offline.unsentReply("T1")).toEqual(draft);

  // With no remote entry to outrank it, a stale note still loses to the newer local one (#1372).
  const bare = await loaded(readyFiles(0));
  bare.noteReplyUnsent("T1", empty);
  bare.noteReplyUnsent("T1", draft);
  expect(bare.unsentReply("T1")).toEqual(empty);
  expect(bare.hasUnsentText).toBe(false);
  bare.view = { state: "fetching" };
  bare.noteReplyUnsent("T1", { ...draft, revision: 1 });
  expect(bare.unsentReply("T1")).toEqual(empty);
});

it("offers Reply in a Read-only Repository only for a thread with saved reply Unsent text", async () => {
  const files = await loaded(readyFiles(0));
  files.openReply("T1", true);
  expect(files.replyThread).toBeUndefined();
  files.openReply("T1");
  expect(files.replyThread).toBe("T1");
  files.openReply("T1");
  expect(files.replyThread).toBe("T1");
  files.closeReply();
  expect(files.replyThread).toBeUndefined();

  const saved = {
    revision: 1,
    state: { kind: "draft", body: "Saved", not_sent: false },
  } as const;
  const withReply = await loaded(readyFiles(0, { unsent_replies: [{ thread: "T1", saved }] }));
  expect(withReply.canOpenReply("T1", true)).toBe(true);
  withReply.openReply("T1", true);
  expect(withReply.replyThread).toBe("T1");
});

/** A thread under row 4 with one comment: a pending draft `draft` with `body`, or a submitted comment. */
const draftThread = (
  id: string,
  draft: string,
  body: string,
  submission: "pending" | "submitted" = "pending",
): DiffThread => ({
  ...diffThread(id, 4),
  comments: [
    reviewComment({
      id: 91,
      author: "octocat",
      body,
      body_html: `<p>${body}</p>`,
      submission,
      draft,
    }),
  ],
});

it("keeps draft-edit Unsent text keyed by draft and counts it among the tab's Unsent text", async () => {
  const draft = {
    revision: 2,
    state: { kind: "draft", body: "Edited draft", not_sent: false },
  } as const;
  const empty = {
    revision: 3,
    state: { kind: "draft", body: "", not_sent: false },
  } as const;
  const files = await loaded(readyFiles(0));
  expect(files.hasUnsentText).toBe(false);

  files.noteEditUnsent("PRRC_1", draft);
  expect(files.unsentEdit("PRRC_1")).toEqual(draft);
  expect(files.unsentEdit("PRRC_2")).toBeUndefined();
  expect(files.hasUnsentText).toBe(true);

  const remote = async (
    saved: typeof draft | { revision: number; state: { kind: "checking"; body: string } },
  ) => (await loaded(readyFiles(0, { unsent_edits: [{ draft: "PRRC_1", saved }] }))).hasUnsentText;
  expect(await remote(draft)).toBe(true);
  expect(await remote({ revision: 2, state: { kind: "checking", body: "" } })).toBe(true);
  files.noteEditUnsent("PRRC_1", empty);
  expect(files.hasUnsentText).toBe(false);

  const remoteLater = await loaded(readyFiles(0, { unsent_edits: [{ draft: "PRRC_1", saved: empty }] }));
  remoteLater.noteEditUnsent("PRRC_1", draft);
  expect(remoteLater.unsentEdit("PRRC_1")).toEqual(empty);

  const older = {
    revision: 1,
    state: { kind: "draft", body: "Older", not_sent: false },
  } as const;
  const localLater = await loaded(readyFiles(0, { unsent_edits: [{ draft: "PRRC_1", saved: older }] }));
  localLater.noteEditUnsent("PRRC_1", draft);
  expect(localLater.unsentEdit("PRRC_1")).toEqual(draft);

  const offline = await loaded(readyFiles(0, { unsent_edits: [{ draft: "PRRC_1", saved: empty }] }));
  offline.view = { state: "fetching" };
  expect(offline.unsentEdit("PRRC_1")).toBeUndefined();
  offline.noteEditUnsent("PRRC_1", draft);
  expect(offline.unsentEdit("PRRC_1")).toEqual(draft);

  // With no remote entry to outrank it, a stale note still loses to the newer local one (#1372).
  const bare = await loaded(readyFiles(0));
  bare.noteEditUnsent("PRRC_1", empty);
  bare.noteEditUnsent("PRRC_1", draft);
  expect(bare.unsentEdit("PRRC_1")).toEqual(empty);
  expect(bare.hasUnsentText).toBe(false);
  bare.view = { state: "fetching" };
  bare.noteEditUnsent("PRRC_1", { ...draft, revision: 1 });
  expect(bare.unsentEdit("PRRC_1")).toEqual(empty);
});

it("retires a line-composer note stored before any read when a later read drops the entry that outranked it", () => {
  const target = newsTarget;
  const at = (revision: number, body: string) =>
    ({ revision, state: { kind: "draft", body, not_sent: false } }) as const;
  const files = bareFiles(11, timer());
  files.noteLineUnsent(target, at(2, "Before any read"));
  expect(files.unsentFor(target)).toEqual(at(2, "Before any read"));
  expect(files.hasUnsentText).toBe(true);

  // A read carrying a newer entry outranks it; the note stays stored but outranked.
  files.view = readyFiles(0, { unsent: [{ target, saved: at(5, "From the read") }] });
  expect(files.unsentFor(target)).toEqual(at(5, "From the read"));
  expect(files.hasUnsentText).toBe(true);
  // A read still carrying the entry leaves the outranked note stored.
  files.view = readyFiles(0, { unsent: [{ target, saved: at(5, "From the read") }] });
  expect(files.unsentFor(target)).toEqual(at(5, "From the read"));

  // A still later read drops that entry: the outranked note goes with it, and stays gone even
  // for a note at the dropped entry's own revision (#1425).
  files.view = readyFiles(0);
  expect(files.unsentFor(target)).toBeUndefined();
  expect(files.hasUnsentText).toBe(false);
  files.noteLineUnsent(target, at(5, "Resurrection attempt"));
  expect(files.unsentFor(target)).toBeUndefined();

  // A genuinely newer edit after the drop saves normally.
  files.noteLineUnsent(target, at(6, "Edited after the drop"));
  expect(files.unsentFor(target)).toEqual(at(6, "Edited after the drop"));
  expect(files.hasUnsentText).toBe(true);
});

it("retires a reply note stored before any read when a later read drops the entry that outranked it", () => {
  const at = (revision: number, body: string) =>
    ({ revision, state: { kind: "draft", body, not_sent: false } }) as const;
  const files = bareFiles(11, timer());
  files.noteReplyUnsent("T1", at(2, "Before any read"));
  expect(files.unsentReply("T1")).toEqual(at(2, "Before any read"));
  expect(files.hasUnsentText).toBe(true);

  files.view = readyFiles(0, { unsent_replies: [{ thread: "T1", saved: at(5, "From the read") }] });
  expect(files.unsentReply("T1")).toEqual(at(5, "From the read"));
  expect(files.hasUnsentText).toBe(true);
  files.view = readyFiles(0, { unsent_replies: [{ thread: "T1", saved: at(5, "From the read") }] });
  expect(files.unsentReply("T1")).toEqual(at(5, "From the read"));

  files.view = readyFiles(0);
  expect(files.unsentReply("T1")).toBeUndefined();
  expect(files.hasUnsentText).toBe(false);
  files.noteReplyUnsent("T1", at(5, "Resurrection attempt"));
  expect(files.unsentReply("T1")).toBeUndefined();

  files.noteReplyUnsent("T1", at(6, "Edited after the drop"));
  expect(files.unsentReply("T1")).toEqual(at(6, "Edited after the drop"));
  expect(files.hasUnsentText).toBe(true);
});

it("retires a draft-edit note stored before any read when a later read drops the entry that outranked it", () => {
  const at = (revision: number, body: string) =>
    ({ revision, state: { kind: "draft", body, not_sent: false } }) as const;
  const files = bareFiles(11, timer());
  files.noteEditUnsent("PRRC_1", at(2, "Before any read"));
  expect(files.unsentEdit("PRRC_1")).toEqual(at(2, "Before any read"));
  expect(files.hasUnsentText).toBe(true);

  files.view = readyFiles(0, { unsent_edits: [{ draft: "PRRC_1", saved: at(5, "From the read") }] });
  expect(files.unsentEdit("PRRC_1")).toEqual(at(5, "From the read"));
  expect(files.hasUnsentText).toBe(true);
  files.view = readyFiles(0, { unsent_edits: [{ draft: "PRRC_1", saved: at(5, "From the read") }] });
  expect(files.unsentEdit("PRRC_1")).toEqual(at(5, "From the read"));

  files.view = readyFiles(0);
  expect(files.unsentEdit("PRRC_1")).toBeUndefined();
  expect(files.hasUnsentText).toBe(false);
  files.noteEditUnsent("PRRC_1", at(5, "Resurrection attempt"));
  expect(files.unsentEdit("PRRC_1")).toBeUndefined();

  files.noteEditUnsent("PRRC_1", at(6, "Edited after the drop"));
  expect(files.unsentEdit("PRRC_1")).toEqual(at(6, "Edited after the drop"));
  expect(files.hasUnsentText).toBe(true);
});

it("keeps submitted-edit Unsent text keyed by comment and counts it among the tab's Unsent text", async () => {
  const draft = {
    revision: 2,
    state: { kind: "draft", body: "Edited comment", not_sent: false },
  } as const;
  const empty = {
    revision: 3,
    state: { kind: "draft", body: "", not_sent: false },
  } as const;
  const files = await loaded(readyFiles(0));
  expect(files.hasUnsentText).toBe(false);

  files.noteSubmittedUnsent("PRRC_9", draft);
  expect(files.unsentSubmitted("PRRC_9")).toEqual(draft);
  expect(files.unsentSubmitted("PRRC_10")).toBeUndefined();
  expect(files.hasUnsentText).toBe(true);

  const remote = async (
    saved: typeof draft | { revision: number; state: { kind: "checking"; body: string } },
  ) =>
    (await loaded(readyFiles(0, { unsent_submitted_edits: [{ comment: "PRRC_9", saved }] }))).hasUnsentText;
  expect(await remote(draft)).toBe(true);
  expect(await remote({ revision: 2, state: { kind: "checking", body: "" } })).toBe(true);
  files.noteSubmittedUnsent("PRRC_9", empty);
  expect(files.hasUnsentText).toBe(false);

  const remoteLater = await loaded(
    readyFiles(0, { unsent_submitted_edits: [{ comment: "PRRC_9", saved: empty }] }),
  );
  remoteLater.noteSubmittedUnsent("PRRC_9", draft);
  expect(remoteLater.unsentSubmitted("PRRC_9")).toEqual(empty);

  const localLater = await loaded(
    readyFiles(0, {
      unsent_submitted_edits: [
        {
          comment: "PRRC_9",
          saved: {
            revision: 1,
            state: { kind: "draft", body: "Older", not_sent: false },
          },
        },
      ],
    }),
  );
  localLater.noteSubmittedUnsent("PRRC_9", draft);
  expect(localLater.unsentSubmitted("PRRC_9")).toEqual(draft);

  const offline = await loaded(
    readyFiles(0, { unsent_submitted_edits: [{ comment: "PRRC_9", saved: empty }] }),
  );
  offline.view = { state: "fetching" };
  // The read fed the owner when it landed, so the owner still holds it while the tab shows no diff.
  expect(offline.unsentSubmitted("PRRC_9")).toEqual(empty);
  offline.noteSubmittedUnsent("PRRC_9", draft);
  expect(offline.unsentSubmitted("PRRC_9")).toEqual(empty);
  // An older note loses to the one held here, as on the PR view.
  offline.noteSubmittedUnsent("PRRC_9", {
    revision: 1,
    state: { kind: "draft", body: "Stale", not_sent: false },
  });
  expect(offline.unsentSubmitted("PRRC_9")).toEqual(empty);
  // A newer note still lands while the tab shows no diff.
  offline.noteSubmittedUnsent("PRRC_9", {
    revision: 4,
    state: { kind: "draft", body: "Fresh", not_sent: false },
  });
  expect(offline.unsentSubmitted("PRRC_9")).toEqual({
    revision: 4,
    state: { kind: "draft", body: "Fresh", not_sent: false },
  });
});

it("lets the owner answer a composed Files tab's submitted-edit reads, newer revision winning", async () => {
  const empty = { revision: 2, state: { kind: "empty" } } as const;
  const draft = {
    revision: 3,
    state: { kind: "draft", body: "Local edit", not_sent: false },
  } as const;
  const files = await loaded(readyFiles(0));
  // The owner holds the note a composer handed it; the next read holds the newer draft. Each read
  // feeds the owner, so the draft wins in the tab's reader and the tab counts the text.
  files.noteSubmittedUnsent("PRRC_9", empty);
  core.pullRequestFiles.mockResolvedValue(
    ok(readyFiles(0, { unsent_submitted_edits: [{ comment: "PRRC_9", saved: draft }] })),
  );
  await files.ask();
  expect(files.unsentSubmitted("PRRC_9")).toEqual(draft);
  expect(files.hasUnsentText).toBe(true);
});

it("answers a composed Files tab's submitted-edit reads from the owner alone once the draft is held there", async () => {
  const draft = {
    revision: 3,
    state: { kind: "draft", body: "Local edit", not_sent: false },
  } as const;
  const files = await loaded(readyFiles(0));
  files.noteSubmittedUnsent("PRRC_9", draft);
  // The next read holds an older empty tombstone. The owner holds the newer draft, and its guard
  // drops the older feed, so the draft wins in the tab's reader.
  core.pullRequestFiles.mockResolvedValue(
    ok(
      readyFiles(0, {
        unsent_submitted_edits: [{ comment: "PRRC_9", saved: { revision: 2, state: { kind: "empty" } } }],
      }),
    ),
  );
  await files.ask();
  expect(files.unsentSubmitted("PRRC_9")).toEqual(draft);
  expect(files.hasUnsentText).toBe(true);
});

it("normalizes draft Markdown as the shared cases say", () => {
  for (const [text, expected] of normalizationCases as [string, string][]) {
    expect(normalizedDraft(text)).toBe(expected);
  }
});

it("offers Edit in a Read-only Repository only for a draft with saved edit Unsent text", async () => {
  const answer = (saved?: {
    revision: number;
    state: { kind: "draft"; body: string; not_sent: boolean };
  }) => ({
    ...readyFiles(0),
    threads: { kind: "shown" as const, threads: [draftThread("T1", "PRRC_1", "Old draft")] },
    unsent_edits: saved === undefined ? [] : [{ draft: "PRRC_1", saved }],
  });
  const files = await loaded(answer());
  expect(files.canOpenEdit("PRRC_1", true)).toBe(false);
  expect(files.canOpenEdit("PRRC_1", false)).toBe(true);
  expect(files.orphanEdit).toBeUndefined();
  files.openEdit("PRRC_1", "Old draft", true);
  expect(files.editDraft).toBeUndefined();
  files.openEdit("PRRC_1", "Old draft");
  expect(files.editDraft).toEqual({ draft: "PRRC_1", original: "Old draft" });
  expect(files.orphanEdit).toBeUndefined();
  files.openEdit("PRRC_1", "Changed draft");
  expect(files.editDraft).toEqual({ draft: "PRRC_1", original: "Old draft" });
  files.closeEdit();
  expect(files.editDraft).toBeUndefined();

  const noThread = await loaded(readyFiles(0));
  noThread.openEdit("PRRC_1", "Old draft");
  expect(noThread.orphanEdit).toEqual({ draft: "PRRC_1", original: "Old draft" });
  const lost = await loaded({
    ...readyFiles(0),
    threads: { kind: "shown", threads: [diffThread("T2", 4)] },
  });
  lost.openEdit("PRRC_1", "Old draft", false, { thread: "T1", at: 0 });
  expect(lost.orphanEdit).toEqual({
    draft: "PRRC_1",
    original: "Old draft",
    where: { thread: "T1", at: 0 },
  });

  const saved = {
    revision: 1,
    state: { kind: "draft" as const, body: "Saved edit", not_sent: false },
  };
  const withEdit = await loaded(answer(saved));
  expect(withEdit.canOpenEdit("PRRC_1", true)).toBe(true);
  withEdit.openEdit("PRRC_1", "Old draft", true);
  expect(withEdit.editDraft).toEqual({ draft: "PRRC_1", original: "Old draft" });
});

it("reports a draft gone, submitted or changed elsewhere before an edit saves", async () => {
  const original = "Line\r\nNext  ";
  const files = await loaded({
    ...readyFiles(0),
    threads: { kind: "shown", threads: [draftThread("T1", "PRRC_1", "Line\nNext")] },
  });
  expect(files.editProblem("PRRC_1", original)).toBeUndefined();
  expect(files.editProblem("PRRC_2", original)).toBe(
    "This draft is no longer in your Pending review. Your edit is kept; reopen the PR to see your drafts.",
  );
  const submitted = await loaded({
    ...readyFiles(0),
    threads: {
      kind: "shown",
      threads: [draftThread("T1", "PRRC_1", "Line\nNext", "submitted")],
    },
  });
  expect(submitted.editProblem("PRRC_1", original)).toBe(
    "This draft is no longer in your Pending review. Your edit is kept; reopen the PR to see your drafts.",
  );
  const changed = await loaded({
    ...readyFiles(0),
    threads: { kind: "shown", threads: [draftThread("T1", "PRRC_1", "Other")] },
  });
  expect(changed.editProblem("PRRC_1", original)).toBe(
    "This draft has changed on GitHub since you opened it. Your edit is kept; reopen the PR to see the change.",
  );
  files.view = { state: "fetching" };
  expect(files.editProblem("PRRC_1", original)).toBeUndefined();
  const held = await loaded({
    ...readyFiles(0),
    threads: { kind: "held_back", newer: "def", count: 0 },
  });
  expect(held.editProblem("PRRC_1", original)).toBeUndefined();
});

it("offers Edit on the viewer's own submitted comment, in a writable Repository or with saved edit text", async () => {
  const own = reviewComment({ author: "octocat", posted: "PRRC_9", body: "Old text" });
  const other = reviewComment({ author: "some-reviewer", posted: "PRRC_10", body: "Not yours" });
  const files = await loaded({
    ...readyFiles(0),
    threads: {
      kind: "shown",
      threads: [{ ...diffThread("T1", 4), comments: [own, other] }],
    },
  });
  files.viewer = "OctoCat";
  expect(files.isOwnSubmitted(own)).toBe(true);
  expect(files.isOwnSubmitted(other)).toBe(false);
  expect(files.isOwnSubmitted({ ...own, submission: "pending" })).toBe(false);
  files.viewer = null;
  expect(files.isOwnSubmitted(own)).toBe(false);
  files.viewer = "octocat";

  expect(files.canOpenSubmittedEdit("PRRC_9", false)).toBe(true);
  expect(files.canOpenSubmittedEdit("PRRC_9", true)).toBe(false);
  files.openSubmittedEdit("PRRC_9", "Old text", true);
  expect(files.editSubmitted).toBeUndefined();
  files.openSubmittedEdit("PRRC_9", "Old text");
  expect(files.editSubmitted).toEqual({ comment: "PRRC_9", original: "Old text" });
  expect(files.orphanSubmittedEdit).toBeUndefined();
  files.openSubmittedEdit("PRRC_9", "Changed text");
  expect(files.editSubmitted).toEqual({ comment: "PRRC_9", original: "Old text" });
  files.closeSubmittedEdit();
  expect(files.editSubmitted).toBeUndefined();

  const saved = {
    revision: 1,
    state: { kind: "draft" as const, body: "Saved edit", not_sent: false },
  };
  const readOnly = await loaded({
    ...readyFiles(0),
    unsent_submitted_edits: [{ comment: "PRRC_9", saved }],
    threads: { kind: "shown", threads: [{ ...diffThread("T1", 4), comments: [own] }] },
  });
  expect(readOnly.canOpenSubmittedEdit("PRRC_9", true)).toBe(true);
  readOnly.openSubmittedEdit("PRRC_9", "Old text", true);
  expect(readOnly.editSubmitted).toEqual({ comment: "PRRC_9", original: "Old text" });

  const shown = await loaded({
    ...readyFiles(0),
    threads: {
      kind: "shown",
      threads: [{ ...diffThread("T1", 4), comments: [own] }, diffThread("T2", 8)],
    },
  });
  shown.openSubmittedEdit("PRRC_9", "Old text");
  shown.openReply("T2");
  expect(shown.editSubmitted).toBeUndefined();
  shown.openSubmittedEdit("PRRC_9", "Old text");
  shown.openEdit("PRRC_1", "Old draft");
  expect(shown.editSubmitted).toBeUndefined();

  // A resolved thread holding the open submitted edit does not fold, so its composer stays at the
  // comment's place instead of dropping to the tab's own orphan slot (#1348).
  const resolved = await loaded({
    ...readyFiles(0),
    threads: {
      kind: "shown",
      threads: [{ ...diffThread("T1", 4), resolution: "resolved", comments: [own] }],
    },
  });
  expect(resolved.folded(0)).toBe(true);
  resolved.openSubmittedEdit("PRRC_9", "Old text");
  expect(resolved.folded(0)).toBe(false);
  expect(resolved.orphanSubmittedEdit).toBeUndefined();
  // The chevron does not toggle a thread the edit holds, and no flip is recorded for later.
  resolved.toggleThread(0);
  expect(resolved.folded(0)).toBe(false);
  resolved.closeSubmittedEdit();
  expect(resolved.folded(0)).toBe(true);
  resolved.toggleThread(0);
  expect(resolved.folded(0)).toBe(false);

  // An edit past the thread's loaded comments (GitHub sends the first 100) still holds the thread
  // unfolded when Conversation carried its thread id into the open (#1348).
  const long = await loaded({
    ...readyFiles(0),
    threads: {
      kind: "shown",
      threads: [
        {
          ...diffThread("T1", 4),
          resolution: "resolved",
          comments: [],
          later_comments: 101,
        },
      ],
    },
  });
  long.openSubmittedEdit("PRRC_9", "Old text", false, { thread: "T1" });
  expect(long.submittedEditThread(long.threads[0]!)).toBe(true);
  expect(long.folded(0)).toBe(false);
  expect(long.orphanSubmittedEdit).toBeUndefined();

  // Opening the edit where its thread already shows moves nothing: no jump, and its file stays
  // as it was (#1348).
  const here = await loaded({
    ...readyFiles(3, { files: [diffFile("a.py", 0)] }),
    threads: { kind: "shown", threads: [{ ...diffThread("T1", 2), comments: [own] }] },
  });
  expect(here.collapsed(0)).toBe(false);
  here.jump = undefined;
  here.openSubmittedEdit("PRRC_9", "Old text");
  expect(here.jump).toBeUndefined();
  expect(here.collapsed(0)).toBe(false);

  // The file holding the open edit does not collapse, by its chevron or a recorded choice (#1348).
  here.toggle(0);
  expect(here.collapsed(0)).toBe(false);
  here.closeSubmittedEdit();
  here.toggle(0);
  expect(here.collapsed(0)).toBe(true);

  // An edit closed before the diff comes settles its waiting reveal: the read landing later opens
  // nothing and jumps nowhere (#1348).
  const waiting = await loaded({ state: "fetching" });
  waiting.openSubmittedEdit("PRRC_9", "Old text", false, { thread: "T1" });
  waiting.closeSubmittedEdit();
  core.pullRequestFiles.mockResolvedValue(
    ok({
      ...readyFiles(3, { files: [diffFile("a.py", 0, { generated: true })] }),
      threads: {
        kind: "shown",
        threads: [{ ...diffThread("T1", 2), resolution: "resolved", comments: [own] }],
      },
    }),
  );
  await waiting.ask();
  expect(waiting.jump).toBeUndefined();
  expect(waiting.collapsed(0)).toBe(true);
  expect(waiting.folded(0)).toBe(true);

  // Opening the edit on a collapsed file records the open durably (#1348): the file stays open
  // after the edit closes, instead of folding again under the user.
  const durable = await loaded({
    ...readyFiles(3, { files: [diffFile("a.py", 0, { generated: true })] }),
    threads: {
      kind: "shown",
      threads: [{ ...diffThread("T1", 2), resolution: "resolved", comments: [own] }],
    },
  });
  expect(durable.collapsed(0)).toBe(true);
  durable.openSubmittedEdit("PRRC_9", "Old text");
  expect(durable.collapsed(0)).toBe(false);
  durable.closeSubmittedEdit();
  expect(durable.collapsed(0)).toBe(false);

  // One file at a time, the edit is the tab's orphan while another page shows (#1348), and the
  // thread's own thread again once its page returns.
  const paged = await loaded({
    ...readyFiles(6, { files: [diffFile("a.py", 0), diffFile("b.py", 3)] }),
    threads: { kind: "shown", threads: [{ ...diffThread("T1", 2), comments: [own] }] },
  });
  paged.openSubmittedEdit("PRRC_9", "Old text");
  expect(paged.orphanSubmittedEdit).toBeUndefined();
  paged.showMode("one");
  expect(paged.shown).toEqual({ kind: "file", file: 0 });
  expect(paged.orphanSubmittedEdit).toBeUndefined();
  paged.nextFile(1);
  expect(paged.shown).toEqual({ kind: "file", file: 1 });
  expect(paged.orphanSubmittedEdit).toEqual({ comment: "PRRC_9", original: "Old text" });
  paged.nextFile(-1);
  expect(paged.orphanSubmittedEdit).toBeUndefined();

  // Marking the edit's file Viewed records its collapse (#1348): the file stays open while the
  // edit is open, then folds on the recorded choice when it closes.
  const viewedFiles = [diffFile("a.py", 0), diffFile("b.py", 3)];
  const viewed = await loaded({
    ...readyFiles(6, { files: viewedFiles, viewed: ["unviewed", "unviewed"] }),
    threads: { kind: "shown", threads: [{ ...diffThread("T1", 2), comments: [own] }] },
  });
  core.setFileViewed.mockResolvedValue(ok(null));
  viewed.openSubmittedEdit("PRRC_9", "Old text");
  viewed.toggleViewed(0);
  expect(viewed.viewedOf(0)).toBe("viewed");
  expect(viewed.collapsed(0)).toBe(false);
  viewed.closeSubmittedEdit();
  expect(viewed.collapsed(0)).toBe(true);

  // The thread Conversation named is gone from the loaded view (#1348): opening the edit there
  // reveals nothing and leaves the edit as the tab's orphan, still open.
  const missing = await loaded({
    ...readyFiles(3, { files: [diffFile("a.py", 0)] }),
    threads: { kind: "shown", threads: [diffThread("T2", 2)] },
  });
  missing.openSubmittedEdit("PRRC_9", "Old text", false, { thread: "T1" });
  expect(missing.editSubmitted?.comment).toBe("PRRC_9");
  expect(missing.orphanSubmittedEdit).toEqual({
    comment: "PRRC_9",
    original: "Old text",
    where: { thread: "T1" },
  });

  // The holding thread is on a file no longer in the diff (#1348): no file is held open for the
  // edit, and with all files shown the thread's own place is the orphan-free one.
  const gone = await loaded({
    ...readyFiles(3, { files: [diffFile("a.py", 0)] }),
    threads: {
      kind: "shown",
      threads: [
        {
          ...diffThread("T1", { kind: "gone", path: "Lib/old.py", code: null }),
          comments: [own],
        },
      ],
    },
  });
  gone.openSubmittedEdit("PRRC_9", "Old text");
  expect(gone.collapsed(0)).toBe(false);
  expect(gone.orphanSubmittedEdit).toBeUndefined();
});

it("reports a submitted comment gone or changed elsewhere before its edit saves", async () => {
  const own = reviewComment({ author: "octocat", posted: "PRRC_9", body: "Line\nNext" });
  const files = await loaded({
    ...readyFiles(0),
    threads: { kind: "shown", threads: [{ ...diffThread("T1", 4), comments: [own] }] },
  });
  expect(files.submittedEditProblem("PRRC_9", "Line\r\nNext  ")).toBeUndefined();
  expect(files.submittedEditProblem("PRRC_2", "Line\nNext")).toBe(
    "This comment is no longer in the PR. Your edit is kept; reopen the PR to see it.",
  );
  const changed = await loaded({
    ...readyFiles(0),
    threads: {
      kind: "shown",
      threads: [{ ...diffThread("T1", 4), comments: [{ ...own, body: "Other" }] }],
    },
  });
  expect(changed.submittedEditProblem("PRRC_9", "Line\nNext")).toBe(
    "This comment has changed on GitHub since you opened it. Your edit is kept; reopen the PR to see the change.",
  );
  const pending = await loaded({
    ...readyFiles(0),
    threads: {
      kind: "shown",
      threads: [{ ...diffThread("T1", 4), comments: [{ ...own, submission: "pending" }] }],
    },
  });
  expect(pending.submittedEditProblem("PRRC_9", "Line\nNext")).toBe(
    "This comment is no longer in the PR. Your edit is kept; reopen the PR to see it.",
  );
  files.view = { state: "fetching" };
  expect(files.submittedEditProblem("PRRC_9", "Line\nNext")).toBeUndefined();
  const held = await loaded({
    ...readyFiles(0),
    threads: { kind: "held_back", newer: "def", count: 0 },
  });
  expect(held.submittedEditProblem("PRRC_9", "Line\nNext")).toBeUndefined();
});

it("refuses a submitted edit from the bare owner view before the Files diff answers", async () => {
  const own = reviewComment({ author: "octocat", posted: "PRRC_9", body: "Line\nNext" });
  const owner = bareDetail("python/cpython", 11);
  // Loading the bare owner runs its open and read, as a shown PR's view would.
  await owner.load();
  // The owner's Conversation holds another body for the comment than the Files diff holds the
  // captured text, so the owner refuses first and the Files side is never asked (#1347).
  owner.view = {
    content: {
      reviews: [
        {
          threads: [{ opening_comment: { posted: "PRRC_9", body: "Other", submission: "submitted" } }],
        },
      ],
    },
  } as never;
  const files = new PrFilesState("python/cpython", 11, new PanesState(), owner, timer());
  files.view = {
    ...readyFiles(0),
    threads: { kind: "shown", threads: [{ ...diffThread("T1", 4), comments: [own] }] },
  };
  expect(files.submittedEditProblem("PRRC_9", "Line\nNext")).toBe(
    "This comment has changed on GitHub since you opened it. Your edit is kept; reopen the PR to see the change.",
  );
});

it("keeps one composer open at a time between a reply and a draft edit", async () => {
  const files = await loaded({
    ...readyFiles(0),
    threads: {
      kind: "shown",
      threads: [draftThread("T1", "PRRC_1", "Old draft"), diffThread("T2", 4)],
    },
  });
  files.openReply("T2");
  expect(files.replyThread).toBe("T2");
  files.openEdit("PRRC_1", "Old draft");
  expect(files.editDraft).toEqual({ draft: "PRRC_1", original: "Old draft" });
  expect(files.replyThread).toBeUndefined();
  files.openReply("T2");
  expect(files.replyThread).toBe("T2");
  expect(files.editDraft).toBeUndefined();
});

it("keeps an unsent Viewed mark through a newer or equal answer and lets a later one replace it", async () => {
  const files = [diffFile("Lib/ast.py", 0), diffFile("Lib/os.py", 10)];
  const state = await loaded(readyFiles(20, { files, viewed: ["unviewed", "unviewed"] }));
  let answer: (value: unknown) => void = () => {};
  core.setFileViewed.mockReturnValueOnce(
    new Promise((resolve) => {
      answer = resolve;
    }),
  );

  state.toggleViewed(0);
  core.pullRequestFiles.mockResolvedValueOnce(
    ok(readyFiles(20, { files, viewed: ["unviewed", "unviewed"] })),
  );
  await state.ask();
  expect(state.viewedOf(0)).toBe("viewed");

  let equalAnswer: (value: unknown) => void = () => {};
  core.pullRequestFiles.mockReturnValueOnce(
    new Promise((resolve) => {
      equalAnswer = resolve;
    }),
  );
  const equalAsk = state.ask();
  answer(ok(null));
  await vi.waitFor(() => {
    expect(state.viewedPending(0)).toBe(false);
  });
  equalAnswer(ok(readyFiles(20, { files, viewed: ["unviewed", "unviewed"] })));
  await equalAsk;
  expect(state.viewedOf(0)).toBe("viewed");

  core.pullRequestFiles.mockResolvedValueOnce(
    ok(readyFiles(20, { files, viewed: ["unviewed", "unviewed"] })),
  );
  await state.ask();
  expect(state.viewedOf(0)).toBe("unviewed");
});

it("ignores a Viewed answer that arrives after the diff changed", async () => {
  const files = [diffFile("Lib/ast.py", 0), diffFile("Lib/os.py", 10)];
  const state = await loaded(readyFiles(20, { files, viewed: ["unviewed", "unviewed"] }));
  let answer: (value: unknown) => void = () => {};
  core.setFileViewed.mockReturnValueOnce(
    new Promise((resolve) => {
      answer = resolve;
    }),
  );

  state.toggleViewed(0);
  core.pullRequestFiles.mockResolvedValueOnce(
    ok(readyFiles(20, { head: "def", files, viewed: ["unviewed", "unviewed"] })),
  );
  await state.ask();
  answer(ok(null));
  await vi.waitFor(() => {
    expect(state.viewedPending(0)).toBe(false);
  });
  expect(state.viewedOf(0)).toBe("unviewed");
});

it("drops a refused Viewed change only on the view that sent it", async () => {
  const files = [diffFile("Lib/ast.py", 0), diffFile("Lib/os.py", 10)];

  const changed = await loaded(readyFiles(20, { files, viewed: ["unviewed", "unviewed"] }));
  let changedAnswer: (value: unknown) => void = () => {};
  core.setFileViewed.mockReturnValueOnce(
    new Promise((resolve) => {
      changedAnswer = resolve;
    }),
  );
  changed.toggleViewed(0);
  core.pullRequestFiles.mockResolvedValueOnce(
    ok(readyFiles(20, { head: "def", files, viewed: ["unviewed", "unviewed"] })),
  );
  await changed.ask();
  changedAnswer(refused("Resource not accessible"));
  await vi.waitFor(() => {
    expect(changed.viewedPending(0)).toBe(false);
  });
  expect(changed.viewedOf(0)).toBe("unviewed");

  const unready = await loaded(readyFiles(20, { files, viewed: ["unviewed", "unviewed"] }));
  let unreadyAnswer: (value: unknown) => void = () => {};
  core.setFileViewed.mockReturnValueOnce(
    new Promise((resolve) => {
      unreadyAnswer = resolve;
    }),
  );
  unready.toggleViewed(0);
  unready.view = { state: "fetching" };
  unreadyAnswer(refused("Resource not accessible"));
  await vi.waitFor(() => {
    expect(unready.viewedPending(0)).toBe(false);
  });

  const gone = await loaded(readyFiles(20, { files, viewed: ["unviewed", "unviewed"] }));
  let goneAnswer: (value: unknown) => void = () => {};
  core.setFileViewed.mockReturnValueOnce(
    new Promise((resolve) => {
      goneAnswer = resolve;
    }),
  );
  gone.toggleViewed(0);
  core.pullRequestFiles.mockResolvedValueOnce(
    ok(readyFiles(20, { files: [diffFile("Lib/os.py", 10)], viewed: ["unviewed"] })),
  );
  await gone.ask();
  goneAnswer(refused("Resource not accessible"));
  await vi.waitFor(() => {
    expect(gone.viewedPending(0)).toBe(false);
  });
  expect(gone.viewedOf(0)).toBe("unviewed");
});

it("keeps a file Changed since viewed open even when it is unchanged since a Stale review", async () => {
  const files = [
    diffFile("Lib/ast.py", 0),
    diffFile("Lib/os.py", 10),
    diffFile("Python/generated_cases.c.h", 20, { generated: true }),
  ];
  const answer = readyFiles(30, {
    head: "abc",
    base: "base",
    files,
    viewed: ["changed_since_viewed", "unviewed", "changed_since_viewed"],
  });
  const state = await reviewed(answer, staleReview());

  expect([0, 1, 2].map((at) => state.collapsed(at))).toEqual([false, true, true]);
});

it("collapses any file on a toggle, names it when asking for spans, and opens it on another", async () => {
  const files = await loaded(withGenerated("abc"));

  files.toggle(0);
  const collapsed = [0, 1, 2].map((at) => files.collapsed(at));
  const shown = files.layout.count;
  files.need(0, 20);
  await vi.waitFor(() => {
    expect(core.pullRequestSpans).toHaveBeenCalledTimes(2);
  });
  files.toggle(0);

  expect(collapsed).toEqual([true, true, false]);
  // Two headers and the last file's rows.
  expect(shown).toBe(2 + CHUNK);
  // Opening the file asks again for the spans of the chunk that holds its rows.
  expect(core.pullRequestSpans.mock.calls.map(([chunk, collapsed]) => [chunk.start, collapsed])).toEqual([
    [0, [0, 1]],
    [2 * CHUNK, [0, 1]],
    [0, [1]],
  ]);
  expect(files.collapsed(0)).toBe(false);
  expect(files.layout.count).toBe(11 + CHUNK);
});

it("starts each file afresh when the PR opens again, whatever the user collapsed or opened before", async () => {
  const before = await loaded(withGenerated("abc"));
  before.toggle(0);
  before.toggle(1);

  const again = await loaded(withGenerated("abc"));

  expect([0, 1, 2].map((at) => again.collapsed(at))).toEqual([false, true, false]);
});

it("collapses nothing on a toggle of a file the diff lacks", async () => {
  const files = await loaded(withGenerated("abc"));

  files.toggle(3);

  expect(files.collapsed(3)).toBe(false);
});

const REVIEWED = "1".repeat(40);

/** A Stale review whose check of head `abc` named `paths` as changed, those after a `~` only in
 * whitespace. */
const staleReview = (...paths: string[]): YourReview => staleAt("abc", ...paths);

/** The same, from a check of head `head`. */
const staleAt = (head: string, ...paths: string[]): YourReview => ({
  kind: "stale_review",
  reviewed: REVIEWED,
  head,
  files: paths.map((path) => ({ path: path.replace(/^~/, ""), whitespace_only: path.startsWith("~") })),
});

/** Five files and a Generated one: `Lib/ast.py` changed since the Review, `Lib/os.py` only in
 * whitespace, and `Lib/new.py`, renamed from `Lib/old.py`, changed under its old name. */
const reviewedDiff = () => {
  const renamed = diffFile("Lib/new.py", 40, { old_path: "Lib/old.py" });
  return ready("abc", 60, [
    diffFile("Doc/whatsnew.rst", 0),
    diffFile("Lib/ast.py", 10),
    diffFile("Python/generated_cases.c.h", 20, { generated: true }),
    diffFile("Lib/os.py", 30),
    renamed,
    diffFile("Lib/re.py", 50),
  ]);
};

/** A Files tab for PR 11 that has loaded `answer`, whose PR view says the user's Review is `review`. */
const reviewed = async (answer: PrFiles, review: YourReview | undefined) => {
  core.pullRequestFiles.mockResolvedValue(ok(answer));
  const files = bareFiles(11, timer());
  files.followReview(review);
  await files.load();
  return files;
};

const ALL = [0, 1, 2, 3, 4, 5];

it("starts the files unchanged since a Stale review folded, and says how each changed one did", async () => {
  const files = await reviewed(reviewedDiff(), staleReview("Lib/ast.py", "~Lib/os.py", "Lib/old.py"));

  expect(ALL.map((at) => files.collapsed(at))).toEqual([true, false, true, false, false, true]);
  expect(ALL.map((at) => files.sinceReview(at))).toEqual([
    "unchanged",
    "changed",
    // The check leaves Generated files out, and so does the tab.
    undefined,
    "whitespace_only",
    "changed",
    "unchanged",
  ]);
});

it.each<[string, YourReview | undefined]>([
  ["Unreviewed", { kind: "unreviewed" }],
  ["Reviewed", { kind: "reviewed" }],
  ["a check that can't run", { kind: "cant_check", reviewed: REVIEWED, reason: { kind: "cloning" } }],
  ["a PR view that hasn't come", undefined],
  // While a newer head waits for its check, the last verdict read an older one, which may miss a change.
  ["a check of another head", staleAt("older", "Lib/ast.py")],
])("folds nothing but Generated files for %s", async (_, review) => {
  const files = await reviewed(reviewedDiff(), review);

  expect(ALL.map((at) => files.collapsed(at))).toEqual([false, false, true, false, false, false]);
  expect(ALL.map((at) => files.sinceReview(at))).toEqual(ALL.map(() => undefined));
  expect(files.foldedUnchanged).toBe(0);
});

it("unfolds every folded unchanged file at once, and leaves Generated files and changed ones the user folded", async () => {
  const files = await reviewed(withGenerated("abc"), staleReview("Lib/ast.py"));
  files.toggle(0);
  files.need(0, 20);
  await vi.waitFor(() => {
    expect(core.pullRequestSpans).toHaveBeenCalledTimes(2);
  });
  const folded = files.foldedUnchanged;

  files.unfoldUnchanged();

  expect(folded).toBe(1);
  expect(files.foldedUnchanged).toBe(0);
  expect([0, 1, 2].map((at) => files.collapsed(at))).toEqual([true, true, false]);
  // Opening Lib/os.py asks again for the spans of the chunk that holds its rows, and names the files still
  // collapsed.
  expect(core.pullRequestSpans.mock.calls.map(([chunk, collapsed]) => [chunk.start, collapsed])).toEqual([
    [0, [0, 1, 2]],
    [2 * CHUNK, [0, 1, 2]],
    [2 * CHUNK, [0, 1]],
  ]);
});

it("keeps what the user folded or opened when a newer check names other files", async () => {
  const files = await reviewed(reviewedDiff(), staleReview("Lib/ast.py"));
  files.toggle(5);
  files.toggle(1);

  files.followReview(staleReview("Lib/re.py", "Lib/os.py"));

  expect(ALL.map((at) => files.collapsed(at))).toEqual([true, true, true, false, true, false]);
});

it("asks again for the spans of the chunks it holds when a new verdict opens files, and not for the same one", async () => {
  const files = await reviewed(withGenerated("abc"), staleReview("Lib/ast.py"));
  files.need(0, 20);
  await vi.waitFor(() => {
    expect(core.pullRequestSpans).toHaveBeenCalledTimes(2);
  });

  files.followReview(staleReview("Lib/ast.py"));
  const same = core.pullRequestSpans.mock.calls.length;
  files.followReview({ kind: "reviewed" });

  expect(same).toBe(2);
  expect(files.collapsed(2)).toBe(false);
  expect(core.pullRequestSpans.mock.calls.map(([chunk, collapsed]) => [chunk.start, collapsed])).toEqual([
    [0, [1, 2]],
    [2 * CHUNK, [1, 2]],
    [0, [1]],
    [2 * CHUNK, [1]],
  ]);
});

it("moves to whichever of a thread and the changes was asked for last before the diff came", async () => {
  let answer: (answer: unknown) => void = () => {};
  core.pullRequestFiles.mockReturnValue(
    new Promise((resolve) => {
      answer = resolve;
    }),
  );
  const files = bareFiles(11, timer());
  files.followReview(staleReview("Lib/ast.py"));
  const loading = files.load();
  await nextTask();

  files.showChanges();
  files.reveal("T5");
  answer(ok(threaded()));
  await loading;

  expect(files.jump).toEqual({ id: "T5" });
  core.pullRequestFiles.mockResolvedValue(ok({ state: "fetching" }));
  await files.ask();
  files.reveal("T5");
  files.showChanges();
  core.pullRequestFiles.mockResolvedValue(ok(threaded()));
  await files.ask();
  expect(files.jump).toEqual({ page: { kind: "file", file: 0 } });
});

it("shows the first changed file, opened, and one asked for before the diff came once it does", async () => {
  let answer: (answer: unknown) => void = () => {};
  core.pullRequestFiles.mockReturnValue(
    new Promise((resolve) => {
      answer = resolve;
    }),
  );
  const files = bareFiles(11, timer());
  files.followReview(staleReview("Lib/re.py", "~Lib/os.py"));
  const loading = files.load();
  await nextTask();

  files.showChanges();
  files.unfoldUnchanged();
  const before = [files.jump, files.sinceReview(0), files.foldedUnchanged];
  answer(ok(reviewedDiff()));
  await loading;

  expect(before).toEqual([undefined, undefined, 0]);
  expect(files.jump).toEqual({ page: { kind: "file", file: 3 } });
  expect(files.sinceReview(6)).toBeUndefined();
  files.toggle(3);
  files.showChanges();
  expect(files.collapsed(3)).toBe(false);
  core.pullRequestFiles.mockResolvedValue(ok(reviewedDiff()));
  const moved = files.jump;
  await files.ask();
  expect(files.jump).toBe(moved);
});

it("shows the top of the diff when no file it holds changed since the Review", async () => {
  const files = await reviewed(reviewedDiff(), staleReview("Lib/gone.py"));
  const empty = await reviewed(ready("abc", 0, []), staleReview("Lib/gone.py"));

  files.showChanges();
  empty.showChanges();

  expect(files.jump).toEqual({ page: { kind: "file", file: 0 } });
  expect(empty.jump).toBeUndefined();
});

it("paints the answer to the latest ask for a chunk's spans, whichever comes last", async () => {
  const files = await loaded(withGenerated("abc"));
  files.toggle(0);
  files.need(0, 20);
  await vi.waitFor(() => {
    expect(files.spans(0)).toEqual(keyword(0));
  });
  const answerOlder = heldSpans();

  // Each asks again for the first chunk's spans: the first while Lib/ast.py is still collapsed.
  files.toggle(1);
  files.toggle(0);
  await vi.waitFor(() => {
    expect(core.pullRequestSpans).toHaveBeenCalledTimes(4);
  });
  answerOlder(ok([keyword(99)]));
  await nextTask();

  expect(files.spans(0)).toEqual(keyword(0));
});

it("asks again for the spans of the chunks that hold a collapsed file's rows once it opens, naming those still collapsed", async () => {
  // Spans that count the files the window shows collapsed, so the test can tell an answer to a later ask.
  core.pullRequestSpans.mockImplementation(({ start }, collapsed = []) =>
    Promise.resolve(ok([keyword(start + collapsed.length)])),
  );
  const files = await loaded(withGenerated("abc"));
  files.need(0, 20);
  await vi.waitFor(() => {
    expect(files.spans(2 * CHUNK)).toEqual(keyword(2 * CHUNK + 1));
  });

  files.toggle(1);
  files.need(0, 20);

  await vi.waitFor(() => {
    expect(core.pullRequestSpans).toHaveBeenCalledTimes(4);
  });
  // The last file's chunk holds none of the Generated file's rows, so its spans stand.
  const asked = core.pullRequestSpans.mock.calls.map(([chunk, collapsed]) => [chunk.start, collapsed]);
  expect(asked).toEqual([
    [0, [1]],
    [2 * CHUNK, [1]],
    [0, []],
    [CHUNK, []],
  ]);
  await vi.waitFor(() => {
    expect(files.spans(0)).toEqual(keyword(0));
  });
});

it("keeps a chunk's spans when asking again fails, and drops those that come once it's gone", async () => {
  // The Generated file's rows reach into the last file's first chunk.
  const diff = (head: string) =>
    ready(head, 3 * CHUNK, [
      diffFile("Lib/ast.py", 0),
      diffFile("Python/generated_cases.c.h", 10, { generated: true }),
      diffFile("Lib/os.py", 2 * CHUNK + 10),
    ]);
  const files = await loaded(diff("abc"));
  files.need(0, 5);
  await vi.waitFor(() => {
    expect(files.spans(2 * CHUNK)).toEqual(keyword(2 * CHUNK));
  });
  core.pullRequestSpans.mockResolvedValueOnce({ status: "error", error: { message: "No tree" } });
  const answerLate = heldSpans();

  files.toggle(1);
  core.pullRequestFiles.mockResolvedValue(ok(diff("def")));
  const failed = files.spans(0);
  await files.ask();
  answerLate(ok([keyword(99)]));

  await vi.waitFor(() => {
    expect(core.pullRequestSpans).toHaveBeenCalledTimes(4);
  });
  expect(failed).toEqual(keyword(0));
  expect(files.spans(2 * CHUNK)).toBeUndefined();
});

it("collapses the Generated files of a new head again", async () => {
  const files = await loaded(withGenerated("abc"));
  files.toggle(1);
  core.pullRequestFiles.mockResolvedValue(ok(withGenerated("def")));

  await files.ask();

  expect(files.collapsed(1)).toBe(true);
});

it("starts over when the PR moves to another branch with the same head, and drops the old rows late", async () => {
  const diff = (base: string) =>
    ready("abc", 10, [diffFile("NEWS", 0), diffFile("Lib/generated.py", 5, { generated: true })], base);
  const files = await loaded(diff("on-main"));
  files.toggle(1);
  files.need(0, 9);
  await vi.waitFor(() => {
    expect(files.row(0)).toEqual(added("row 0"));
  });
  const answerLate = heldRows();
  core.pullRequestFiles.mockResolvedValue(ok(diff("on-3.14")));
  await files.ask();
  files.need(0, 9);
  core.pullRequestFiles.mockResolvedValue(ok(diff("on-3.13")));
  await files.ask();
  const answerNew = heldRows();
  files.need(0, 9);
  answerLate(ok([added("from 3.14")]));
  await nextTask();

  expect(files.row(0)).toBeUndefined();
  expect(files.collapsed(1)).toBe(true);
  const bases = core.pullRequestRows.mock.calls.map(([chunk]) => (chunk as { base?: string }).base);
  expect(bases).toEqual(["on-main", "on-3.14", "on-3.13"]);
  answerNew(ok([added("from 3.13")]));
  await vi.waitFor(() => {
    expect(files.row(0)).toEqual(added("from 3.13"));
  });
});

it("lets go of the chunks far from what shows, and of those that arrive once far", async () => {
  const files = await loaded(ready("abc", 20 * CHUNK));
  files.need(0, 10);
  await vi.waitFor(() => {
    expect(files.row(CHUNK)).toBeDefined();
  });
  let answerLate: (answer: unknown) => void = () => {};
  core.pullRequestRows.mockReturnValueOnce(
    new Promise((resolve) => {
      answerLate = resolve;
    }),
  );
  files.need(5 * CHUNK, 5 * CHUNK + 10);

  // The chunk before what shows, and the one after the next, stay.
  files.need(10 * CHUNK, 10 * CHUNK + 10);
  answerLate(ok([added("late")]));
  await vi.waitFor(() => {
    expect(files.row(11 * CHUNK)).toBeDefined();
  });
  expect(files.row(0)).toBeUndefined();
  expect(files.row(CHUNK)).toBeUndefined();
  expect(files.row(5 * CHUNK)).toBeUndefined();

  files.need(0, 10);
  await vi.waitFor(() => {
    expect(files.row(0)).toEqual(added("row 0"));
  });
  files.need(CHUNK + 10, CHUNK + 20);
  await vi.waitFor(() => {
    expect(core.pullRequestRows).toHaveBeenCalledTimes(9);
  });
});

it("keeps asking for a chunk of the newer diff when the same chunk of the older one fails", async () => {
  const diff = (base: string) => ready("abc", 10, [diffFile("NEWS", 0)], base);
  const files = await loaded(diff("on-main"));
  const failOld = heldRows();
  files.need(0, 9);
  core.pullRequestFiles.mockResolvedValue(ok(diff("on-3.14")));
  await files.ask();
  const answerNew = heldRows();
  files.need(0, 9);

  failOld({ status: "error", error: { message: "gone" } });
  await nextTask();
  answerNew(ok([added("on 3.14")]));

  await vi.waitFor(() => {
    expect(files.row(0)).toEqual(added("on 3.14"));
  });
});

it("asks for a chunk again after it failed", async () => {
  const files = await loaded(ready("abc", 10));
  core.pullRequestRows.mockResolvedValueOnce({
    status: "error",
    error: { message: '"abc" isn\'t a commit.' },
  });

  files.need(0, 9);
  await vi.waitFor(() => {
    expect(files.error).toBe('"abc" isn\'t a commit.');
  });
  files.need(0, 9);

  await vi.waitFor(() => {
    expect(files.row(0)).toEqual(added("row 0"));
  });
});

it("forgets the rows of an older head, and drops them if they arrive late", async () => {
  const files = await loaded(ready("old", 10));
  files.need(0, 9);
  await vi.waitFor(() => {
    expect(files.row(0)).toEqual(added("row 0"));
  });
  let answerLate: (answer: unknown) => void = () => {};
  core.pullRequestRows.mockReturnValueOnce(
    new Promise((resolve) => {
      answerLate = resolve;
    }),
  );
  core.pullRequestFiles.mockResolvedValue(ok(ready("old", 20)));
  await files.ask();
  // The same head keeps its rows.
  expect(files.row(0)).toEqual(added("row 0"));

  core.pullRequestFiles.mockResolvedValue(ok(ready("new", 10)));
  await files.ask();
  expect(files.row(0)).toBeUndefined();
  files.need(0, 9);
  core.pullRequestFiles.mockResolvedValue(ok(ready("newer", 10)));
  await files.ask();
  answerLate(ok([added("from new")]));

  await vi.waitFor(() => {
    expect(core.pullRequestRows).toHaveBeenCalledTimes(2);
  });
  expect(files.row(0)).toBeUndefined();
});

/** How many lines the fake core's files have at the head. */
const LENGTH = 70;

/** The lines from `start` up to `end` of a file `LENGTH` lines long, as the fake core sends them. */
const headLines = (start: number, end: number) =>
  Array.from({ length: Math.max(0, Math.min(end, LENGTH + 1) - start) }, (_, at) => ({
    text: `line ${String(start + at)}`,
    spans: [],
  }));

/** A diff of one file, whose hunks start at rows 1 and 6: 5 lines left out above the first and 45 above
 * the second, which sit 2 lines further down at the head. Lines may follow the last hunk. A second file,
 * from row 20, ends with its only hunk. */
const gapped = (base = "base") =>
  ready(
    "abc",
    30,
    [
      diffFile("a.py", 0, {
        gaps: [
          { row: 1, old: 1, new: 1, lines: 5 },
          { row: 6, old: 10, new: 12, lines: 45 },
        ],
        rest: { old: 60, new: 62 },
      }),
      diffFile("b.py", 20),
    ],
    base,
  );
const [small, large] = [
  { file: 0, old: 1, new: 1, lines: 5 },
  { file: 0, old: 10, new: 12, lines: 45 },
];

/** The lines the gap above the hunk at row `row` still hides nearest it, which its buttons show. */
const hiddenAt = (files: PrFilesState, row: number) => files.layout.gapAt(row) ?? large;

/** Where each ask for lines started and ended. */
const asked = () => core.pullRequestLines.mock.calls.map(([lines]) => [lines.start, lines.end]);

it("shows 20 more lines above a hunk or below the one before, and then the rest of a short gap", async () => {
  const files = await loaded(gapped());

  files.expandAbove(hiddenAt(files, 6));
  await vi.waitFor(() => {
    expect(files.line(0, 56)).toEqual({ text: "line 56", spans: [] });
  });
  files.expandBelow(hiddenAt(files, 6));
  await vi.waitFor(() => {
    expect(files.layout.gapAt(6)?.lines).toBe(45 - 2 * EXPAND);
  });
  files.expandGap(hiddenAt(files, 6));
  await vi.waitFor(() => {
    expect(files.layout.gapAt(6)).toBeUndefined();
  });

  expect(asked()).toEqual([
    [37, 57],
    [12, 32],
    [32, 37],
  ]);
  // The hunk's row goes, and the gap's 45 lines show.
  expect(files.layout.count).toBe(30 + 1 - 1 + 45);
  expect(files.layout.at(6)).toEqual({ kind: "line", file: 0, old: 10, new: 12 });
  expect(files.columns).toBe("line 56".length);
});

it("stops a gap's lines at its ends, and asks for none once it shows them all", async () => {
  const files = await loaded(gapped());

  files.expandBelow(small);
  await vi.waitFor(() => {
    expect(files.layout.gapAt(1)).toBeUndefined();
  });
  files.expandAbove(small);
  files.expandGap(small);

  expect(asked()).toEqual([[1, 6]]);
});

it("shows 20 more lines after a file's last hunk, and drops the button once the file ends", async () => {
  const files = await loaded(gapped());
  core.pullRequestLines.mockResolvedValueOnce(ok(headLines(1, 1 + EXPAND)));

  await files.expandRest(0);
  expect(files.layout.at(20 + EXPAND)).toEqual({ kind: "more", file: 0 });
  await files.expandRest(0);

  expect(asked()).toEqual([
    [62, 82],
    [82, 102],
  ]);
  // The second ask came back empty, so the file ends after the first 20.
  expect(files.layout.count).toBe(30 + EXPAND);
  expect(files.layout.at(20 + EXPAND)).toEqual({ kind: "row", row: 20 });
});

it("shows a whole file in one ask, every gap and the lines after its last hunk", async () => {
  const files = await loaded(gapped());

  await files.expandFile(0);
  await files.expandFile(1);

  expect(asked()).toEqual([
    [1, 2 ** 32 - 1],
    [1, 2 ** 32 - 1],
  ]);
  // Both hunk rows go, and the 5 and 45 lines of the gaps and the 9 to line 70 show.
  expect(files.layout.count).toBe(30 - 2 + 5 + 45 + (LENGTH - 62 + 1));
  expect(files.line(0, 70)).toEqual({ text: "line 70", spans: [] });
});

it("forgets what it expanded on a new diff, and drops lines that come for an older one", async () => {
  const files = await loaded(gapped("on-main"));
  files.expandAbove(large);
  await vi.waitFor(() => {
    expect(files.line(0, 56)).toEqual({ text: "line 56", spans: [] });
  });
  let answerLate: (answer: unknown) => void = () => {};
  core.pullRequestLines.mockReturnValueOnce(
    new Promise((resolve) => {
      answerLate = resolve;
    }),
  );
  const late = files.expandRest(0);
  core.pullRequestFiles.mockResolvedValue(ok(gapped("on-3.14")));
  await files.ask();
  answerLate(ok(headLines(62, 82)));
  await late;

  expect(files.line(0, 56)).toEqual({ text: "", spans: [] });
  expect(files.line(0, 62)).toEqual({ text: "", spans: [] });
  expect(files.layout.gapAt(6)?.lines).toBe(45);
  expect(files.layout.at(20)).toEqual({ kind: "more", file: 0 });
});

it("keeps the button when the core can't send lines, and says why", async () => {
  const files = await loaded(gapped());
  const failed = { status: "error", error: { message: "gone" } };
  core.pullRequestLines.mockResolvedValue(failed);

  files.expandAbove(large);
  await files.expandRest(0);
  await files.expandFile(0);

  expect(files.error).toBe("gone");
  expect(files.layout.at(20)).toEqual({ kind: "more", file: 0 });
  expect(files.layout.gapAt(6)?.lines).toBe(45);
});

it("expands nothing until the diff is ready, nor after a file that ends with its last hunk", async () => {
  const files = await loaded();

  files.expandAbove(large);
  await files.expandRest(0);
  await files.expandFile(0);
  core.pullRequestFiles.mockResolvedValue(ok(gapped()));
  await files.ask();
  await files.expandRest(1);

  expect(asked()).toEqual([]);
});

it("lays the diff out in the view the window chose, which one choice holds for every PR", async () => {
  const choice = new DiffViewChoice();
  const changed = diffFile("a.py", 0, { pairs: [{ row: 2, removed: 2, added: 1 }] });
  core.pullRequestFiles.mockResolvedValue(ok(ready("abc", 6, [changed])));
  const one = bareFiles(11, timer(), choice);
  const other = bareFiles(12, timer(), choice);
  await Promise.all([one.load(), other.load()]);
  const unified = one.layout.count;

  choice.toggle();

  expect([unified, one.layout.count, other.layout.count]).toEqual([6, 5, 5]);
  expect([one.shownAs, other.shownAs]).toEqual(["side-by-side", "side-by-side"]);
  choice.toggle();
  expect(one.shownAs).toBe("unified");
});

/** The threads `threads`, as the core sends them with a diff. */
const shown = (...threads: DiffThread[]) => ({ kind: "shown" as const, threads });

/** A diff of 40 rows: a file, a Generated one from row 20, and threads under rows 2, 5, 9 and 25, the
 * second resolved. */
const threaded = (): ReadyFiles => ({
  ...ready("abc", 40, [diffFile("Lib/ast.py", 0), diffFile("Python/generated.c.h", 20, { generated: true })]),
  threads: shown(
    diffThread("T2", 2, "open", 2),
    diffThread("T5", 5, "resolved"),
    diffThread("T9", 9),
    diffThread("T25", 25),
  ),
});

/** The places each thread takes, by its id, and `-` for one that doesn't show. */
const threadPlaces = (files: PrFilesState) =>
  files.threads.map((shown) => {
    const place = files.layout.threadAt(shown.id);
    return place === undefined ? `${shown.id} -` : `${shown.id} ${String(place)}`;
  });

it("folds a resolved thread to a line and leaves an open one open, as the user turns either", async () => {
  const files = await loaded(threaded());

  expect([0, 1, 2, 4].map((at) => files.folded(at))).toEqual([false, true, false, false]);
  // A guess until the tab measures it: a header, and three places for each comment.
  expect(files.layout.threadsIn(0, 99).map((placed) => placed.length)).toEqual([7, 1, 4]);
  files.toggleThread(0);
  files.toggleThread(1);
  files.toggleThread(9);
  expect([0, 1].map((at) => files.folded(at))).toEqual([true, false]);
  files.measured("T5", 3);
  files.measured("T5", 3);
  files.measured("T2", 9);
  expect(files.layout.threadsIn(0, 99).map((placed) => placed.length)).toEqual([1, 3, 4]);
  files.toggleThread(0);
  expect(files.layout.threadsIn(0, 99).map((placed) => placed.length)).toEqual([9, 3, 4]);
});

it("measures a thread apart in each view, as side by side it wraps in half the width", async () => {
  const choice = new DiffViewChoice();
  core.pullRequestFiles.mockResolvedValue(ok(threaded()));
  const files = bareFiles(11, timer(), choice);
  await files.load();
  const lengths = () => files.layout.threadsIn(0, 99).map((placed) => placed.length);

  files.measured("T2", 9);
  expect(lengths()).toEqual([9, 1, 4]);
  // The other view keeps its own measurement, and guesses until it has one.
  choice.toggle();
  expect(lengths()).toEqual([7, 1, 4]);
  files.measured("T2", 12);
  expect(lengths()).toEqual([12, 1, 4]);
  choice.toggle();
  expect(lengths()).toEqual([9, 1, 4]);
});

it("moves through the open threads with F8 and back with Shift+F8, round from either end", async () => {
  const files = await loaded(threaded());
  const visited: string[] = [];
  const press = (step: 1 | -1) => {
    files.nextThread(step);
    const jump = files.jump;
    visited.push(jump !== undefined && "id" in jump ? jump.id : "none");
  };

  press(1);
  press(1);
  press(1);
  press(1);
  press(-1);
  expect(visited).toEqual(["T2", "T9", "T25", "T2", "T25"]);
  // The thread under row 25 is in the Generated file, which the move opened.
  expect(files.collapsed(1)).toBe(false);
  expect(threadPlaces(files).at(-1)).toBe("T25 38");
});

it("starts from the last thread going back, and goes nowhere without an open thread", async () => {
  const files = await loaded(threaded());
  files.nextThread(-1);
  expect(files.jump).toEqual({ id: "T25" });
  // A new diff without the thread starts from the end again.
  core.pullRequestFiles.mockResolvedValue(
    ok({ ...threaded(), threads: shown(diffThread("T2", 2), diffThread("T9", 9)) }),
  );
  await files.ask();
  files.nextThread(1);
  expect(files.jump).toEqual({ id: "T2" });

  const none = await loaded({ ...threaded(), threads: shown(diffThread("T5", 5, "resolved")) });
  none.nextThread(1);
  expect(none.jump).toBeUndefined();
});

it("reveals a thread open, even a resolved one, and one asked for before the diff came once it does", async () => {
  let answer: (answer: unknown) => void = () => {};
  core.pullRequestFiles.mockReturnValue(
    new Promise((resolve) => {
      answer = resolve;
    }),
  );
  const files = bareFiles(11, timer());
  const loading = files.load();
  await nextTask();

  files.reveal("T5");
  expect(files.jump).toBeUndefined();
  answer(ok(threaded()));
  await loading;

  expect(files.jump).toEqual({ id: "T5" });
  expect(files.folded(1)).toBe(false);
  files.reveal("T2");
  const moved = files.jump;
  files.reveal("gone");
  expect(files.jump).toBe(moved);
  core.pullRequestFiles.mockResolvedValue(ok(threaded()));
  await files.ask();
  expect(files.jump).toBe(moved);
});

it("has no threads before the diff comes", async () => {
  const files = await loaded();

  expect(files.threads).toEqual([]);
  expect(files.folded(0)).toBe(false);
  expect(files.heldBack).toBeUndefined();
});

/** The code an Outdated thread was written against, `rows` rows of it. */
const code = (rows: number) => ({
  rows: Array.from({ length: rows }, (_, at) => ({ kind: "context" as const, old: at, new: at, text: "x" })),
  spans: Array.from({ length: rows }, () => []),
});

it("puts a file's own threads at its top, its Outdated ones after them, and threads on no file at the end", async () => {
  const files = await loaded({
    ...threaded(),
    threads: shown(
      diffThread("whole", { kind: "file", file: 1 }),
      diffThread("outdated", { kind: "outdated", file: 1, code: code(9) }),
      diffThread("bare", { kind: "outdated", file: 1, code: null }),
      diffThread("in it", 25),
      diffThread("gone", { kind: "gone", path: "Lib/old.py", code: null }),
    ),
  });
  files.toggle(1);

  // Row 20 heads the Generated file, and the heading of the threads on no file follows the last row.
  expect(threadPlaces(files)).toEqual(["whole 21", "outdated 25", "bare 34", "in it 43", "gone 62"]);
  expect(files.layout.at(61)).toEqual({ kind: "gone" });
  // A guess until the tab measures it: a header, the last rows of its code and a line above them, and three
  // places for each comment.
  expect(files.layout.threadsIn(0, 99).map((placed) => placed.length)).toEqual([4, 9, 4, 4, 4]);
});

it("puts a thread on a file the diff doesn't have at the top, should a payload name one", async () => {
  const files = await loaded({
    ...threaded(),
    threads: shown(diffThread("lost", { kind: "file", file: 9 })),
  });

  expect(threadPlaces(files)).toEqual(["lost 1"]);
});

it("reveals a thread at the top of a collapsed file, opening the file, and one on no file", async () => {
  const files = await loaded({
    ...threaded(),
    threads: shown(
      diffThread("outdated", { kind: "outdated", file: 1, code: null }),
      diffThread("gone", { kind: "gone", path: "Lib/old.py", code: null }),
    ),
  });

  files.reveal("outdated");
  expect([files.jump, files.collapsed(1)]).toEqual([{ id: "outdated" }, false]);
  files.reveal("gone");
  expect(files.jump).toEqual({ id: "gone" });
});

it("opens the lines around a thread on a line no hunk shows, once, and its thread sits under the line", async () => {
  const outside = diffThread("outside", {
    kind: "outside",
    file: 0,
    line: 28,
    head_line: 30,
    side: "RIGHT",
  });
  const files = await loaded({ ...gapped(), threads: shown(outside) });
  await vi.waitFor(() => {
    expect(files.line(0, 33)).toEqual({ text: "line 33", spans: [] });
  });
  await files.ask();
  core.pullRequestFiles.mockResolvedValue(
    ok({
      ...gapped(),
      threads: shown(
        outside,
        diffThread("near", { kind: "outside", file: 0, line: 1, head_line: 2, side: "RIGHT" }),
      ),
    }),
  );
  await files.ask();

  expect(asked()).toEqual([
    [27, 34],
    [1, 6],
  ]);
  // Lines 12 to 26 hide above the window, under their buttons, and the rest of the gap below it.
  expect(files.layout.at(6)).toEqual({ kind: "hidden", file: 0, old: 10, new: 12, lines: 15 });
  expect(files.layout.at(10)).toEqual({ kind: "line", file: 0, old: 28, new: 30 });
  expect(files.layout.at(11)).toEqual({ kind: "thread", id: "outside", into: 0 });
});

it("shows the diff before a moved head with its threads held back, then the newer diff at the same lines", async () => {
  const before = { ...gapped("older"), threads: { kind: "held_back" as const, newer: "newer", count: 3 } };
  const files = await loaded(before);

  expect([files.threads, files.heldBack]).toEqual([[], { newer: "newer", count: 3 }]);
  core.pullRequestFiles.mockResolvedValue(ok(gapped("newer")));
  await files.ask();
  expect([files.heldBack, files.layout.diff]).toEqual([undefined, "newer..abc"]);
});

it("says why the fetch of a moved head failed until it asks again, which fetches it once more", async () => {
  const before = { ...gapped("older"), threads: { kind: "held_back" as const, newer: "newer", count: 3 } };
  const files = await loaded(before);
  const unreachable = {
    kind: "git" as const,
    words: "fatal: unable to access 'https://github.com/python/cpython.git/': Could not resolve host",
  };
  const other = { kind: "git" as const, words: "other" };

  core.heard.headsFetchFailed?.({ payload: { repository: "python/peps", items: [11], why: other } });
  core.heard.headsFetchFailed?.({ payload: { repository: "python/cpython", items: [12], why: other } });
  expect(files.unfetched).toBeUndefined();
  core.heard.headsFetchFailed?.({
    payload: { repository: "python/cpython", items: [11, 12], why: unreachable },
  });
  expect([files.unfetched, files.heldBack]).toEqual([unreachable, { newer: "newer", count: 3 }]);
  const asking = files.ask();
  // The core hands the head to the mirror again as it answers.
  expect(files.unfetched).toBeUndefined();
  await asking;
  expect(core.pullRequestFiles).toHaveBeenCalledTimes(2);
  core.pullRequestFiles.mockResolvedValue(ok(gapped("newer")));
  core.heard.headsFetched?.({ payload: { repository: "python/cpython", items: [11] } });
  await vi.waitFor(() => {
    expect([files.heldBack, files.layout.diff]).toEqual([undefined, "newer..abc"]);
  });
});

it("hears that GitHub's ref for the PR is elsewhere without asking again, so no fetch follows", async () => {
  const files = await loaded({ state: "fetching" });

  core.heard.headsFetchFailed?.({
    payload: { repository: "python/cpython", items: [11], why: { kind: "behind" } },
  });

  expect(files.unfetched).toEqual({ kind: "behind" });
  expect(core.pullRequestFiles).toHaveBeenCalledTimes(1);
});

it("asks again when the Conversation read that names the PR's head fails, and the core says why", async () => {
  const files = await loaded({ state: "finding_head" });
  core.pullRequestFiles.mockResolvedValue(ok({ state: "unread", why: "not_on_github" }));

  core.heard.readFailed?.({ payload: { repository: "python/peps", number: 11, why: "other" } });
  core.heard.readFailed?.({ payload: { repository: "python/cpython", number: 12, why: "other" } });
  // A failure for all of GitHub leaves the tab waiting, and asking would queue the read again.
  core.heard.readFailed?.({ payload: { repository: "python/cpython", number: 11, why: "waits_on_github" } });
  expect(core.pullRequestFiles).toHaveBeenCalledTimes(1);
  core.heard.readFailed?.({ payload: { repository: "python/cpython", number: 11, why: "not_on_github" } });

  await vi.waitFor(() => {
    expect(files.view).toEqual({ state: "unread", why: "not_on_github" });
  });
});

it("asks again when the read its first question queued fails before the answer lands", async () => {
  let answer: (answer: unknown) => void = () => {};
  core.pullRequestFiles.mockReturnValueOnce(
    new Promise((resolve) => {
      answer = resolve;
    }),
  );
  const files = bareFiles(11);
  const loading = files.load();
  await vi.waitFor(() => {
    expect(core.pullRequestFiles).toHaveBeenCalledTimes(1);
  });
  core.pullRequestFiles.mockResolvedValue(ok({ state: "unread", why: "other" }));

  core.heard.readFailed?.({ payload: { repository: "python/cpython", number: 11, why: "other" } });
  answer(ok({ state: "finding_head" }));
  await loading;

  await vi.waitFor(() => {
    expect(files.view).toEqual({ state: "unread", why: "other" });
  });
});

it("asks again when a later read fails for another reason, and not for the same one", async () => {
  const files = await loaded({ state: "unread", why: "other" });

  core.heard.readFailed?.({ payload: { repository: "python/cpython", number: 11, why: "other" } });
  expect(core.pullRequestFiles).toHaveBeenCalledTimes(1);
  core.pullRequestFiles.mockResolvedValue(ok({ state: "unread", why: "not_on_github" }));
  core.heard.readFailed?.({ payload: { repository: "python/cpython", number: 11, why: "not_on_github" } });

  await vi.waitFor(() => {
    expect(files.view).toEqual({ state: "unread", why: "not_on_github" });
  });
});

it("leaves a tab that fetches a head it knows as it is when the PR's Conversation read fails", async () => {
  const files = await loaded({ state: "fetching" });

  core.heard.readFailed?.({ payload: { repository: "python/cpython", number: 11, why: "other" } });

  expect(core.pullRequestFiles).toHaveBeenCalledTimes(1);
  expect(files.view).toEqual({ state: "fetching" });
});

it("leaves a tab with a diff as it is when the PR's Conversation read fails", async () => {
  const files = await loaded(gapped("older"));

  core.heard.readFailed?.({ payload: { repository: "python/cpython", number: 11, why: "other" } });

  expect(core.pullRequestFiles).toHaveBeenCalledTimes(1);
  expect(files.layout.diff).toBe("older..abc");
});

it("reveals a thread asked for while the older diff holds its threads back, once the newer diff comes", async () => {
  const files = await loaded({ ...threaded(), threads: { kind: "held_back", newer: "newer", count: 4 } });

  files.reveal("T9");
  expect(files.jump).toBeUndefined();
  core.pullRequestFiles.mockResolvedValue(ok(threaded()));
  await files.ask();
  expect(files.jump).toEqual({ id: "T9" });
});

/** A diff of 40 rows: `Lib/ast.py` with changes from rows 2 and 6, and a Generated file from row 20 with one
 * from row 23. */
const changed = () =>
  ready("abc", 40, [
    diffFile("Lib/ast.py", 0, {
      pairs: [
        { row: 2, removed: 1, added: 1 },
        { row: 6, removed: 0, added: 2 },
      ],
    }),
    diffFile("Python/generated.c.h", 20, { generated: true, pairs: [{ row: 23, removed: 1, added: 0 }] }),
  ]);

/** Where the tab moves on each of `times` presses of F7, or of Shift+F7 for `step` -1. */
const changes = (files: PrFilesState, step: 1 | -1, times: number) =>
  Array.from({ length: times }, () => {
    files.nextChange(step);
    return files.jump;
  });

it("moves to the next change across files with F7, opening a Generated file, and round from the end", async () => {
  const files = await loaded(changed());

  expect(changes(files, 1, 4)).toEqual([{ row: 2 }, { row: 6 }, { row: 23 }, { row: 2 }]);
  expect(files.collapsed(1)).toBe(false);
  expect(changes(files, -1, 2)).toEqual([{ row: 23 }, { row: 6 }]);
});

it("opens a file the user collapsed when F7 moves into it", async () => {
  const files = await loaded(changed());
  files.toggle(0);

  expect(changes(files, 1, 1)).toEqual([{ row: 2 }]);
  expect(files.collapsed(0)).toBe(false);
});

it("moves to the last change first with Shift+F7, and nowhere in a diff without changes or before it comes", async () => {
  expect(changes(await loaded(changed()), -1, 1)).toEqual([{ row: 23 }]);
  expect(changes(await loaded(ready("abc", 3)), 1, 1)).toEqual([undefined]);
  expect(changes(await loaded(), 1, 1)).toEqual([undefined]);
});

it("finds text in every row through the core, moves to the first match, and goes round the matches", async () => {
  const files = await loaded(changed());
  core.pullRequestFind.mockResolvedValue(
    foundText([
      [3, 0, 2],
      [3, 4, 6],
      [24, 1, 3],
    ]),
  );

  files.openSearch();
  await files.find("ab");

  expect(core.pullRequestFind).toHaveBeenCalledExactlyOnceWith({
    repository: "python/cpython",
    number: 11,
    head: "abc",
    base: "base",
    query: "ab",
  });
  expect([files.searching, files.query, files.search, files.jump]).toEqual([
    true,
    "ab",
    { at: 0, count: 3, more: false },
    { row: 3 },
  ]);
  expect([files.foundIn(3), files.foundIn(4)]).toEqual([
    [
      { start: 0, end: 2, current: true },
      { start: 4, end: 6, current: false },
    ],
    [],
  ]);
  files.nextMatch(1);
  files.nextMatch(1);
  expect([files.search?.at, files.jump, files.collapsed(1)]).toEqual([2, { row: 24 }, false]);
  files.nextMatch(1);
  expect(files.search?.at).toBe(0);
  files.nextMatch(-1);
  expect(files.search?.at).toBe(2);
});

it("keeps to the match it was on, or the first after it, as the query grows", async () => {
  const files = await loaded(changed());
  core.pullRequestFind.mockResolvedValueOnce(
    foundText([
      [3, 0, 1],
      [9, 0, 1],
      [24, 0, 1],
    ]),
  );
  await files.find("a");
  files.nextMatch(1);

  core.pullRequestFind.mockResolvedValueOnce(
    foundText([
      [3, 0, 2],
      [12, 0, 2],
    ]),
  );
  await files.find("ab");

  expect([files.search?.at, files.jump]).toEqual([1, { row: 12 }]);
});

it("says when it finds nothing or more than the core sends, and an empty query asks nothing", async () => {
  const files = await loaded(changed());
  core.pullRequestFind.mockResolvedValueOnce(foundText([]));
  await files.find("zz");
  const none = files.search;
  // Nowhere to move to.
  files.nextMatch(1);
  expect(files.jump).toBeUndefined();
  core.pullRequestFind.mockResolvedValueOnce(foundText([[3, 0, 1]], true));
  await files.find("z");
  const more = files.search;

  await files.find("");
  files.nextMatch(1);

  expect([none, more, files.search]).toEqual([
    { at: undefined, count: 0, more: false },
    { at: 0, count: 1, more: true },
    undefined,
  ]);
  expect(core.pullRequestFind).toHaveBeenCalledTimes(2);
});

it("drops the answer to an older query that comes after a newer one", async () => {
  const files = await loaded(changed());
  let answer: (answer: unknown) => void = () => {};
  core.pullRequestFind.mockReturnValueOnce(
    new Promise((resolve) => {
      answer = resolve;
    }),
  );
  const older = files.find("a");
  core.pullRequestFind.mockResolvedValueOnce(foundText([[9, 0, 2]]));
  await files.find("ab");

  answer(foundText([[3, 0, 1]]));
  await older;

  expect([files.query, files.search?.count, files.jump]).toEqual(["ab", 1, { row: 9 }]);
});

it("searches the newer diff again for the same text, and asks nothing before a diff comes", async () => {
  const files = await loaded();
  await files.find("ab");
  expect(core.pullRequestFind).not.toHaveBeenCalled();

  core.pullRequestFind.mockResolvedValue(foundText([[3, 0, 2]]));
  core.pullRequestFiles.mockResolvedValue(ok(changed()));
  await files.ask();
  await vi.waitFor(() => {
    expect(files.search?.count).toBe(1);
  });
  await files.ask();
  expect(core.pullRequestFind).toHaveBeenCalledTimes(1);
});

it("says in the search why it failed, and leaves the tab's error to the diff", async () => {
  const files = await loaded(changed());
  core.pullRequestFind.mockResolvedValueOnce({
    status: "error",
    error: { kind: "internal", message: "gone" },
  });
  await files.find("ab");
  const failed = [files.error, files.searchProblem, files.search];
  core.pullRequestFind.mockRejectedValueOnce(new Error("no core"));
  await files.find("abc");
  const rejected = files.searchProblem;

  core.pullRequestFind.mockResolvedValueOnce(foundText([[3, 0, 2]]));
  await files.find("ab");

  expect(failed).toEqual([undefined, "gone", undefined]);
  expect(rejected).toBe("Error: no core");
  expect([files.searchProblem, files.search?.count]).toEqual([undefined, 1]);
});

it("searches a new diff again without moving, and drops the matches of the diff before at once", async () => {
  const files = await loaded(changed());
  core.pullRequestFind.mockResolvedValueOnce(foundText([[24, 0, 2]]));
  await files.find("ab");
  files.jump = undefined;
  let answer: (answer: unknown) => void = () => {};
  core.pullRequestFind.mockReturnValueOnce(
    new Promise((resolve) => {
      answer = resolve;
    }),
  );

  core.pullRequestFiles.mockResolvedValue(ok({ ...changed(), head: "def" }));
  await files.ask();
  const meanwhile = [files.search, files.foundIn(24)];
  answer(foundText([[3, 0, 2]]));
  await vi.waitFor(() => {
    expect(files.search?.count).toBe(1);
  });

  expect(meanwhile).toEqual([undefined, []]);
  expect([files.search?.at, files.foundIn(3), files.jump]).toEqual([
    0,
    [{ start: 0, end: 2, current: true }],
    undefined,
  ]);
});

it("closes the search, forgetting its text and its matches", async () => {
  const files = await loaded(changed());
  core.pullRequestFind.mockResolvedValue(foundText([[3, 0, 2]]));
  files.openSearch();
  await files.find("ab");

  files.closeSearch();

  expect([files.searching, files.query, files.search, files.foundIn(3)]).toEqual([false, "", undefined, []]);
  expect(files.diffWantsFocus).toBe(true);
});

/** A Files tab for PR 11 that shows one file at a time, as `[diff] files = "one"` opens it. */
const oneAtATime = async (answer: PrFiles) => {
  core.pullRequestFiles.mockResolvedValue(ok(answer));
  const files = bareFiles(11, timer(), new DiffViewChoice(), "one");
  await files.load();
  return files;
};

/** A NEWS entry added at `path`. */
const newsEntry = (path: string) => ({ path, section: "Library", issue: null, blocks: [] });

/** The layout's places: a row by its number, a thread once by its id, and anything else by its kind. */
const placesOf = (files: PrFilesState) =>
  Array.from({ length: files.layout.count }, (_, place) => files.layout.at(place)).flatMap(
    (at): (string | number)[] => {
      if (at.kind === "thread") return at.into === 0 ? [at.id] : [];
      return [at.kind === "row" ? at.row : at.kind];
    },
  );

it("opens on all the files unless the settings say one at a time", async () => {
  const files = await loaded(changed());

  expect([files.mode, files.shown]).toEqual(["all", undefined]);
});

it("opens one file at a time on the NEWS entries, then walks the files in order and stops at either end", async () => {
  const files = await oneAtATime({
    ...ready("abc", 6, [diffFile("Lib/ast.py", 0), diffFile("Misc/NEWS.d/next/x.rst", 3)]),
    news: [newsEntry("Misc/NEWS.d/next/x.rst")],
  });

  expect([files.mode, files.shown, files.layout.count]).toEqual(["one", { kind: "news" }, 0]);
  files.nextFile(-1);
  expect([files.shown, files.jump]).toEqual([{ kind: "news" }, undefined]);
  files.nextFile(1);
  expect([files.shown, files.jump, placesOf(files)]).toEqual([
    { kind: "file", file: 0 },
    { page: { kind: "file", file: 0 } },
    [0, 1, 2],
  ]);
  files.nextFile(1);
  files.nextFile(1);
  expect([files.shown, placesOf(files)]).toEqual([{ kind: "file", file: 1 }, [3, 4, 5]]);
  files.nextFile(-1);
  expect(files.shown).toEqual({ kind: "file", file: 0 });
});

it("gives a Generated file its turn, collapsed to its header", async () => {
  const files = await oneAtATime(changed());

  files.nextFile(1);

  expect([files.shown, placesOf(files)]).toEqual([{ kind: "file", file: 1 }, [20]]);
});

it("shows the threads on files the PR no longer changes on a last page of their own", async () => {
  const files = await oneAtATime({
    ...threaded(),
    threads: shown(diffThread("T2", 2), diffThread("gone", { kind: "gone", path: "Lib/old.py", code: null })),
  });

  files.nextFile(1);
  files.nextFile(1);

  expect([files.shown, placesOf(files)]).toEqual([{ kind: "gone" }, ["gone", "gone"]]);
  files.reveal("T2");
  expect([files.shown, placesOf(files)]).toEqual([
    { kind: "file", file: 0 },
    [0, 1, 2, "T2", ...range(3, 20)],
  ]);
  files.reveal("gone");
  expect(files.shown).toEqual({ kind: "gone" });
});

/** The numbers from `start` up to `end`. */
const range = (start: number, end: number) => Array.from({ length: end - start }, (_, at) => start + at);

it("goes to the header of the page after the one the tab is at in all files, and back to the NEWS entries", async () => {
  const files = await loaded({ ...changed(), news: [newsEntry("Misc/NEWS.d/next/x.rst")] });

  files.scrolled(-2);
  files.nextFile(-1);
  expect(files.jump).toBeUndefined();
  files.nextFile(1);
  expect(files.jump).toEqual({ page: { kind: "file", file: 0 } });
  // The tab lands on the file's header, and the user scrolls on into it.
  files.scrolled(files.layout.headerOf({ kind: "file", file: 0 }) ?? -1, { landing: true });
  files.scrolled(files.layout.placeOfRow(7) ?? -1);
  files.nextFile(1);
  expect(files.jump).toEqual({ page: { kind: "file", file: 1 } });
  files.nextFile(-1);
  expect(files.jump).toEqual({ page: { kind: "file", file: 0 } });
  files.nextFile(-1);
  expect(files.jump).toEqual({ page: { kind: "news" } });
  // Past the last place, as a scroll can land while the layout shrinks, it starts from the first page.
  files.scrolled(-2, { landing: true });
  files.scrolled(999);
  files.nextFile(1);
  expect(files.jump).toEqual({ page: { kind: "file", file: 0 } });
});

it("goes on from the first page before the tab has said where it is, the NEWS entries when there are some", async () => {
  const news = { ...changed(), news: [newsEntry("Misc/NEWS.d/next/x.rst")] };
  const files = await loaded(news);
  const other = await loaded(news);

  files.nextFile(1);
  other.toggleMode();

  expect([files.jump, other.shown]).toEqual([{ page: { kind: "file", file: 0 } }, { kind: "news" }]);
});

it("switches to one file at a time on the file at the top, and back, for as long as the PR stays open", async () => {
  const files = await loaded(changed());
  files.scrolled(files.layout.placeOfRow(20) ?? -1);

  files.toggleMode();
  expect([files.mode, files.shown, placesOf(files)]).toEqual(["one", { kind: "file", file: 1 }, [20]]);
  files.toggleMode();
  expect([files.mode, files.shown, files.layout.count]).toEqual(["all", undefined, 21]);
});

it("says which file is on screen, as the rail's tree marks it: at the top of all files, or the one on show", async () => {
  const files = await loaded({ ...changed(), news: [newsEntry("Misc/NEWS.d/next/x.rst")] });

  files.scrolled(-2);
  expect(files.onScreen).toBeUndefined();
  files.scrolled(files.layout.placeOfRow(20) ?? -1);
  expect(files.onScreen).toBe(1);
  files.toggleMode();
  files.nextFile(-1);
  expect(files.onScreen).toBe(0);
  files.nextFile(-1);
  expect(files.onScreen).toBeUndefined();
});

it("is at the page a move went to while the top stays where the tab landed, though a short file can't reach the top", async () => {
  const files = await loaded(changed());
  // Before the tab says where it is, as before it was ever drawn, no file is on screen.
  const unseen = files.onScreen;
  files.goToFile(1);
  // A report before the tab has moved, as it scrolls on, leaves the move as it is.
  files.scrolled(3);
  const moved = files.onScreen;
  const header = files.layout.headerOf({ kind: "file", file: 1 }) ?? -1;

  // A short file at the end of the diff leaves the top of the tab in the file before it.
  files.scrolled(header - 5, { landing: true });
  files.scrolled(header - 5);
  const landed = files.onScreen;
  files.scrolled(header - 6);
  const left = files.onScreen;
  // Back at the place it landed on, the tab is at the page at the top.
  files.scrolled(header - 5);

  expect([unseen, moved, landed, left, files.onScreen]).toEqual([undefined, 1, 1, 0, 0]);
});

it("stays at a short last file the tab moved to while the tab stays at its end, as the layout changes", async () => {
  const files = await loaded(changed());
  files.goToFile(1);
  const header = files.layout.headerOf({ kind: "file", file: 1 }) ?? -1;
  files.scrolled(header - 5, { landing: true, end: true });

  // A layout that changes as a thread measures, a comment comes or the view switches leaves the tab at its
  // end, with another place at the top, or keeps the row at the top, which lands again.
  files.scrolled(header - 7, { end: true });
  const atEnd = files.onScreen;
  files.scrolled(header - 3, { landing: true });
  files.scrolled(header - 3);
  const kept = files.onScreen;
  // Once it lands short of the end, the end doesn't keep it.
  files.scrolled(header - 4, { end: true });

  expect([atEnd, kept, files.onScreen]).toEqual([1, 1, 0]);
});

it("counts the changes of the file on screen by its path, which a newer diff can list elsewhere", async () => {
  const files = await loaded(changed());
  const counts = [files.screenChanges];
  const count = () => counts.push(files.screenChanges);

  files.scrolled(0);
  count();
  files.scrolled(5);
  count();
  files.goToFile(0);
  files.scrolled(0, { landing: true });
  count();
  files.scrolled(files.layout.placeOfRow(20) ?? -1);
  count();
  files.toggleMode();
  files.toggleMode();
  count();
  core.pullRequestFiles.mockResolvedValue(
    ok(ready("def", 30, [diffFile("Lib/new.py", 0), diffFile("Python/generated.c.h", 10)])),
  );
  await files.ask();
  count();
  files.scrolled(0);
  count();

  expect(counts.map((at) => at - (counts[0] ?? 0))).toEqual([0, 1, 1, 1, 2, 2, 2, 3]);
});

it("goes on with F7 and Shift+F7 from the page the tab moved to, though its header can't reach the top", async () => {
  const files = await loaded({
    ...changed(),
    threads: shown(diffThread("gone", { kind: "gone", path: "Lib/old.py", code: null })),
  });
  files.scrolled(0);
  files.nextFile(1);
  const header = files.layout.headerOf({ kind: "file", file: 1 }) ?? -1;
  files.scrolled(header - 5, { landing: true });

  files.nextFile(1);
  const onward = files.jump;
  // The heading of the threads on files no longer in the diff can't reach the top either.
  files.scrolled(header - 5, { landing: true });
  files.nextFile(-1);
  const back = files.jump;
  files.scrolled(header - 5, { landing: true });
  files.toggleMode();

  expect([onward, back, files.shown]).toEqual([
    { page: { kind: "gone" } },
    { page: { kind: "file", file: 1 } },
    { kind: "file", file: 1 },
  ]);
});

it("forgets the page a move went to as a newer diff comes, and keeps it past a move it can't make", async () => {
  const files = await loaded(changed());
  files.goToFile(1);
  const header = files.layout.headerOf({ kind: "file", file: 1 }) ?? -1;
  files.scrolled(header - 5, { landing: true });

  // A file the diff doesn't hold moves nothing.
  files.goToFile(9);
  const kept = files.onScreen;
  core.pullRequestFiles.mockResolvedValue(
    ok(ready("def", 30, [diffFile("Lib/new.py", 0), diffFile("Lib/ast.py", 5), diffFile("Lib/os.py", 10)])),
  );
  await files.ask();
  // The tab keeps its place at the top, which the newer diff fills with another file.
  files.scrolled(header - 5);

  expect([kept, files.onScreen]).toEqual([1, 2]);
});

it("goes to a file from the rail's tree from its top, opened, and leaves the focus where it is", async () => {
  const files = await oneAtATime(changed());
  const all = await loaded(changed());
  all.openFileView(
    new FileView({ kind: "repository", path: "Lib/eggs.py", side: "head", commit: "abc" }, 4, {
      retry: () => {},
      clearHighlights: () => {},
      cancelPendingPick: () => {},
    } as unknown as HitCode),
  );

  files.goToFile(1);
  all.goToFile(0);

  expect([files.shown, files.jump, files.collapsed(1), files.onScreen]).toEqual([
    { kind: "file", file: 1 },
    { page: { kind: "file", file: 1 } },
    false,
    1,
  ]);
  expect(files.diffWantsFocus).toBe(false);
  expect([all.fileView, all.jump]).toEqual([undefined, { page: { kind: "file", file: 0 } }]);
});

it("shows the mode it is asked for, keeping the place, and leaves the mode on show as it is", async () => {
  const files = await loaded(changed());
  files.scrolled(files.layout.placeOfRow(20) ?? -1);

  files.showMode("all");
  expect([files.mode, files.shown]).toEqual(["all", undefined]);
  files.showMode("one");
  expect([files.mode, files.shown, placesOf(files)]).toEqual(["one", { kind: "file", file: 1 }, [20]]);
  files.showMode("one");
  expect([files.mode, files.shown]).toEqual(["one", { kind: "file", file: 1 }]);
  files.showMode("all");
  expect([files.mode, files.shown, files.layout.count]).toEqual(["all", undefined, 21]);
});

it("carries F7 on into the next file, showing it, and goes on from a file a move shows", async () => {
  const files = await oneAtATime(changed());

  expect(changes(files, 1, 3)).toEqual([{ row: 2 }, { row: 6 }, { row: 23 }]);
  expect([files.shown, files.collapsed(1)]).toEqual([{ kind: "file", file: 1 }, false]);
  files.nextFile(-1);
  expect(changes(files, 1, 1)).toEqual([{ row: 2 }]);
  files.showFile(1);
  expect(changes(files, -1, 1)).toEqual([{ row: 6 }]);
  expect(files.shown).toEqual({ kind: "file", file: 0 });
});

it("carries F8 on into the next file, and goes on from a file a move shows", async () => {
  const files = await oneAtATime(threaded());

  files.nextThread(1);
  files.nextThread(1);
  files.nextThread(1);
  expect([files.jump, files.shown]).toEqual([{ id: "T25" }, { kind: "file", file: 1 }]);
  files.showFile(1);
  files.nextThread(-1);
  expect([files.jump, files.shown]).toEqual([{ id: "T9" }, { kind: "file", file: 0 }]);
  files.showFile(1);
  files.nextThread(1);
  expect(files.jump).toEqual({ id: "T25" });
});

it("keeps the layout as F7 moves within the file on show", async () => {
  const files = await oneAtATime(changed());
  files.nextChange(1);
  const layout = files.layout;

  files.nextChange(1);

  expect(files.jump).toEqual({ row: 6 });
  expect(files.layout).toBe(layout);
});

it("starts F8 from the first thread of a newer diff, not from the page of the one before", async () => {
  const files = await oneAtATime(threaded());
  files.showFile(1);

  core.pullRequestFiles.mockResolvedValue(ok({ ...threaded(), head: "def" }));
  await files.ask();
  files.nextThread(1);

  expect(files.jump).toEqual({ id: "T2" });
});

it("starts F8 from the first thread after a move to the NEWS entries", async () => {
  const files = await oneAtATime({ ...threaded(), news: [newsEntry("Misc/NEWS.d/next/x.rst")] });
  files.reveal("T25");

  files.nextFile(-1);
  files.nextFile(-1);
  files.nextThread(1);

  expect([files.jump, files.shown]).toEqual([{ id: "T2" }, { kind: "file", file: 0 }]);
});

it("finds text across the whole PR, showing the file of each match", async () => {
  const files = await oneAtATime(changed());
  core.pullRequestFind.mockResolvedValue(
    foundText([
      [3, 0, 2],
      [24, 1, 3],
    ]),
  );

  await files.find("ab");
  expect(files.shown).toEqual({ kind: "file", file: 0 });
  files.nextMatch(1);
  expect([files.shown, files.jump]).toEqual([{ kind: "file", file: 1 }, { row: 24 }]);
});

it("shows a file by its path, as a NEWS entry asks, and nothing for a path the diff doesn't change", async () => {
  const files = await oneAtATime(changed());

  files.showPath("Python/generated.c.h");
  expect([files.shown, files.jump]).toEqual([{ kind: "file", file: 1 }, { page: { kind: "file", file: 1 } }]);
  files.jump = undefined;
  files.showPath("Lib/old.py");
  files.showFile(7);
  expect([files.shown, files.jump]).toEqual([{ kind: "file", file: 1 }, undefined]);
});

it("opens a file by its path, as quick open asks, showing it from its top, opened, with the focus", async () => {
  const files = await oneAtATime(changed());
  const before = files.paths;

  files.openPath("Python/generated.c.h");

  expect(before).toEqual(["Lib/ast.py", "Python/generated.c.h"]);
  expect([files.shown, files.jump, files.collapsed(1)]).toEqual([
    { kind: "file", file: 1 },
    { page: { kind: "file", file: 1 } },
    false,
  ]);
  expect(files.diffWantsFocus).toBe(true);
  // F7 goes on from the top of the file it opened.
  expect(changes(files, 1, 1)).toEqual([{ row: 23 }]);
});

it("scrolls to the header of a file it opens with all the files, and closes the file view over them", async () => {
  const files = await loaded(changed());
  const view = new FileView({ kind: "repository", path: "Lib/eggs.py", side: "head", commit: "abc" }, 4, {
    retry: () => {},
    clearHighlights: () => {},
    cancelPendingPick: () => {},
  } as unknown as HitCode);
  files.openFileView(view);

  files.openPath("Lib/ast.py");

  expect([files.fileView, files.jump]).toEqual([undefined, { page: { kind: "file", file: 0 } }]);
});

it("opens nothing for a path the diff doesn't change, which it says, nor before the diff is ready", async () => {
  const waiting = await loaded();
  const files = await loaded(changed());
  waiting.openFileView(
    new FileView({ kind: "repository", path: "Lib/eggs.py", side: "head", commit: "abc" }, 4, {
      retry: () => {},
      clearHighlights: () => {},
      cancelPendingPick: () => {},
    } as unknown as HitCode),
  );
  vi.useFakeTimers();

  waiting.openPath("Lib/ast.py");
  // The file view closes all the same, so the tab under it says why it has no diff.
  expect(waiting.fileView).toBeUndefined();
  files.openPath("Lib/old.py");
  const said = [waiting.notice, files.notice];
  vi.advanceTimersByTime(NOTICE_MS);

  expect([waiting.paths, waiting.jump, files.jump, files.diffWantsFocus]).toEqual([
    [],
    undefined,
    undefined,
    false,
  ]);
  // The tab says itself why it has no diff yet.
  expect(said).toEqual([undefined, "The diff on show doesn't change Lib/old.py."]);
  expect(files.notice).toBeUndefined();
});

it("has no paths until the core first answers, and none once it fails to", async () => {
  const unread = bareFiles(11, timer());
  core.pullRequestFiles.mockResolvedValue({ status: "error", error: { message: "The mirror has no main" } });
  const failed = bareFiles(11, timer());
  await failed.load();

  expect([unread.paths, failed.paths, failed.view]).toEqual([undefined, [], undefined]);
});

it("keeps the file on show when a newer diff comes, wherever that one lists it", async () => {
  const files = await oneAtATime(changed());
  files.showFile(1);

  core.pullRequestFiles.mockResolvedValue(
    ok(
      ready("def", 30, [
        diffFile("Lib/new.py", 0),
        diffFile("Lib/os.py", 5),
        diffFile("Python/generated.c.h", 10, { generated: true }),
      ]),
    ),
  );
  await files.ask();

  expect(files.shown).toEqual({ kind: "file", file: 2 });
});

/** A file whose hunk has a line of context, a removed line and an added one, with rows 2 to 4. */
const picking: DiffRow[] = [
  { kind: "file", path: "a.py", old_path: null, change: { kind: "lines", added: 1, removed: 1 } },
  { kind: "hunk", text: "@@ -7,2 +7,2 @@" },
  { kind: "context", old: 7, new: 8, text: "def area(width):" },
  { kind: "removed", old: 8, text: "    return width * 2" },
  { kind: "added", new: 9, text: "    return width ** 2" },
];

/** The Files tab of `picking`'s diff at `head`, once its rows came. The diff also changes the files `more`
 * names, past its rows. */
const pickable = async (head = "abc", more: DiffFile[] = [], choice = new DiffViewChoice()) => {
  core.pullRequestRows.mockResolvedValue(ok(picking));
  const files = await loaded(ready(head, picking.length, [diffFile("a.py", 0), ...more]), timer(), choice);
  files.need(0, picking.length - 1);
  await vi.waitFor(() => {
    expect(files.row(4)).toBeDefined();
  });
  return files;
};

it("picks the word at a click, at the base for a removed line and at the head for the rest", async () => {
  const files = await pickable();
  const where = (row: number, offset: number) => {
    const pick = files.pickWord({ kind: "row", row }, null, offset, false);
    return pick && [pick.word, pick.side, pick.file, pick.line, pick.start, pick.end, pick.caret];
  };

  expect(where(2, 6)).toEqual(["area", "head", 0, 8, 4, 8, 6]);
  expect(where(3, 13)).toEqual(["width", "base", 0, 8, 11, 16, 13]);
  expect(where(4, 16)).toEqual(["width", "head", 0, 9, 11, 16, 16]);
  expect(files.picked?.word).toBe("width");
});

it("drops the pick on a click on no word, on a row that isn't code, and on a row that hasn't come", async () => {
  const files = await pickable();
  const pick = (row: number, offset: number) => {
    files.pickWord({ kind: "row", row: 2 }, null, 6, false);
    files.pickWord({ kind: "row", row }, null, offset, false);
    return files.picked;
  };

  expect(pick(4, 2)).toBeUndefined();
  expect(pick(1, 4)).toBeUndefined();
  expect(pick(0, 1)).toBeUndefined();
  expect(pick(9, 1)).toBeUndefined();
});

it("picks nothing before the diff comes", async () => {
  const files = await loaded();

  expect(files.pickWord({ kind: "row", row: 2 }, null, 6, false)).toBeUndefined();
});

it("selects the word on a double-click, with no caret drawn", async () => {
  const files = await pickable();

  files.pickWord({ kind: "row", row: 4 }, null, 12, true);

  expect(files.picked).toMatchObject({ word: "width", start: 11, end: 16, caret: null });
  expect(files.pickedIn({ kind: "row", row: 4 }, null)).toEqual({ start: 11, end: 16, caret: null });
});

it("shows the pick on its line alone, and on the half of a line of context it was made on", async () => {
  const files = await pickable();

  files.pickWord({ kind: "row", row: 2 }, "left", 5, false);

  expect(files.pickedIn({ kind: "row", row: 2 }, "left")).toEqual({ start: 4, end: 8, caret: 5 });
  expect(files.pickedIn({ kind: "row", row: 2 }, "right")).toBeUndefined();
  expect(files.pickedIn({ kind: "row", row: 2 }, null)).toEqual({ start: 4, end: 8, caret: 5 });
  expect(files.pickedIn({ kind: "row", row: 3 }, "left")).toBeUndefined();
  expect(files.pickedIn({ kind: "line", file: 0, line: 2 }, null)).toBeUndefined();
  files.pickWord({ kind: "row", row: 2 }, null, 5, false);
  expect(files.pickedIn({ kind: "row", row: 2 }, "right")).toEqual({ start: 4, end: 8, caret: 5 });
});

it("tints the caret's code line without a picked word, on the caret's side alone (#1257)", async () => {
  const sideBySide = new DiffViewChoice();
  sideBySide.toggle();
  const split = await pickable("abc", [], sideBySide);

  split.pickWord({ kind: "row", row: 2 }, "left", 5, false);
  expect(split.tintedIn({ kind: "row", row: 2 }, "left")).toBe(true);
  expect(split.tintedIn({ kind: "row", row: 2 }, "right")).toBe(false);

  // A double-click selection clears the caret, and its line stays tinted on its side alone.
  split.pickWord({ kind: "row", row: 4 }, "right", 12, true);
  expect(split.caret).toBeUndefined();
  expect(split.tintedIn({ kind: "row", row: 4 }, "right")).toBe(true);
  expect(split.tintedIn({ kind: "row", row: 4 }, "left")).toBe(false);

  const files = await pickable();
  // Stepping off the word clears the pick while the caret keeps the line tinted.
  files.pickWord({ kind: "row", row: 2 }, null, 13, false);
  expect(files.picked).toMatchObject({ word: "width" });
  files.moveCaret("right", { first: 0, last: 10 });
  files.moveCaret("right", { first: 0, last: 10 });
  expect(files.caret).toMatchObject({ at: { kind: "row", row: 2 }, offset: 15 });
  expect(files.picked).toBeUndefined();
  expect(files.tintedIn({ kind: "row", row: 2 }, null)).toBe(true);
  expect(files.tintedIn({ kind: "row", row: 3 }, null)).toBe(false);

  // A unified caret or double-click pick maps to its side once the view turns side by side.
  const choice = new DiffViewChoice();
  const switching = await pickable("abc", [], choice);
  switching.pickWord({ kind: "row", row: 2 }, null, 5, false);
  choice.toggle();
  expect(switching.tintedIn({ kind: "row", row: 2 }, "right")).toBe(true);
  expect(switching.tintedIn({ kind: "row", row: 2 }, "left")).toBe(false);
  choice.toggle();
  switching.pickWord({ kind: "row", row: 2 }, null, 6, true);
  choice.toggle();
  expect(switching.tintedIn({ kind: "row", row: 2 }, "right")).toBe(true);
  expect(switching.tintedIn({ kind: "row", row: 2 }, "left")).toBe(false);

  // Dropping the pick clears the tint.
  switching.dropPick();
  expect(switching.tintedIn({ kind: "row", row: 2 }, "right")).toBe(false);
});

it("picks a word on a line an expanded gap shows, at the head", async () => {
  core.pullRequestLines.mockImplementation(({ start, end }) => Promise.resolve(ok(headLines(start, end))));
  const files = await loaded(gapped());
  files.expandAbove(small);
  await vi.waitFor(() => {
    expect(files.line(0, 3).text).toBe("line 3");
  });

  const pick = files.pickWord({ kind: "line", file: 0, line: 3 }, null, 2, false);

  expect(pick).toMatchObject({ word: "line", side: "head", file: 0, line: 3 });
  expect(files.pickedIn({ kind: "line", file: 0, line: 3 }, null)).toEqual({ start: 0, end: 4, caret: 2 });
  expect(files.pickWord({ kind: "line", file: 0, line: 40 }, null, 2, false)).toBeUndefined();
});

it("lets go of the pick when a newer diff comes, as its rows are other lines", async () => {
  const files = await pickable();
  files.pickWord({ kind: "row", row: 4 }, null, 12, false);

  core.pullRequestFiles.mockResolvedValue(ok(ready("def", picking.length, [diffFile("a.py", 0)])));
  await files.ask();

  expect(files.picked).toBeUndefined();
});

/** An answer of a lookup with a hit in `path` at line `line` at the PR's base, or with none. */
const answerWith = (path?: string, line = 1): Answer => ({
  state: "found",
  hits:
    path === undefined
      ? []
      : [
          {
            place: { kind: "repository", path, side: "base", commit: "base" },
            line,
            column: 4,
            text: "def area(width):",
          },
        ],
});

/** The lookup of the word at `column` of line `line` of `path` at `side`, in `picking`'s diff at `head`. */
const lookupOf = (side: "base" | "head", path: string, line: number, column: number, head = "abc") => ({
  repository: "python/cpython",
  base: "base",
  head,
  path,
  side,
  line,
  column,
  // The window numbers its lookups across PRs, so the tests before this one took tickets too.
  ticket: expect.any(Number) as number,
});

/** The ticket of the `index`th lookup the test asked. */
const ticketOf = (index: number) => core.definitions.mock.calls[index]?.[0].ticket;

/** A lookup that answers only when the test answers it. */
const heldLookup = () => {
  let answer: (answer: unknown) => void = () => {};
  core.definitions.mockReturnValueOnce(
    new Promise((resolve) => {
      answer = resolve;
    }),
  );
  return (answered: unknown) => {
    answer(answered);
  };
};

it("looks up the picked word at the head, and at the base for a removed line", async () => {
  core.definitions.mockResolvedValue(ok(answerWith("Lib/shapes.py", 3)));
  const files = await pickable("abc");

  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.peekDefinition();
  files.pickWord({ kind: "row", row: 3 }, null, 13, false);
  await files.peekDefinition();

  expect(core.definitions.mock.calls.map(([lookup]) => lookup)).toEqual([
    lookupOf("head", "a.py", 8, 4),
    lookupOf("base", "a.py", 8, 11),
  ]);
  expect(files.peek).toMatchObject({
    at: { kind: "row", row: 3 },
    symbol: "width",
    side: "base",
    commit: "base",
    lookup: { state: "answered", answer: answerWith("Lib/shapes.py", 3) },
  });
});

it("looks up a removed line of a renamed file at its old path", async () => {
  core.definitions.mockResolvedValue(ok(answerWith()));
  core.pullRequestRows.mockResolvedValue(ok(picking));
  const files = await loaded(ready("abc", picking.length, [diffFile("b.py", 0, { old_path: "a.py" })]));
  files.need(0, picking.length - 1);
  await vi.waitFor(() => {
    expect(files.row(4)).toBeDefined();
  });

  files.pickWord({ kind: "row", row: 3 }, null, 13, false);
  await files.peekDefinition();
  files.pickWord({ kind: "row", row: 4 }, null, 13, false);
  await files.peekDefinition();

  expect(core.definitions.mock.calls.map(([lookup]) => lookup)).toEqual([
    lookupOf("base", "a.py", 8, 11),
    lookupOf("head", "b.py", 9, 11),
  ]);
});

it("looks up at the commit the diff shows while a newer head is fetched", async () => {
  core.definitions.mockResolvedValue(ok(answerWith()));
  core.pullRequestRows.mockResolvedValue(ok(picking));
  const before = ready("older", picking.length, [diffFile("a.py", 0)]);
  const files = await loaded({ ...before, threads: { kind: "held_back", newer: "newer", count: 1 } });
  files.need(0, picking.length - 1);
  await vi.waitFor(() => {
    expect(files.row(4)).toBeDefined();
  });

  files.pickWord({ kind: "row", row: 4 }, null, 12, false);
  await files.peekDefinition();

  expect(core.definitions.mock.calls[0]?.[0]).toEqual(lookupOf("head", "a.py", 9, 11, "older"));
});

it("opens the peek under the picked line while the lookup runs, and pushes the rows after it down", async () => {
  const answer = heldLookup();
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  const peekAt = (rows: number) => [
    { kind: "row", row: 2 },
    { kind: "thread", id: PEEK_ID, into: 0 },
    { kind: "thread", id: PEEK_ID, into: rows - 1 },
    { kind: "row", row: 3 },
  ];
  const placesAt = (rows: number) => [2, 3, 2 + rows, 3 + rows].map((place) => files.layout.at(place));

  const looking = files.peekDefinition();

  expect(files.peek?.lookup).toEqual({ state: "looking" });
  expect(placesAt(PEEK_ROWS)).toEqual(peekAt(PEEK_ROWS));
  answer(ok(answerWith("Lib/shapes.py", 3)));
  await looking;
  expect(files.peek?.lookup).toEqual({ state: "answered", answer: answerWith("Lib/shapes.py", 3) });
  expect(placesAt(PEEK_ROWS)).toEqual(peekAt(PEEK_ROWS));
});

it("shrinks the peek to its header and a line when it has no code to show", async () => {
  core.definitions.mockResolvedValue(ok(answerWith()));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);

  await files.peekDefinition();

  expect([3, 4, 5].map((place) => files.layout.at(place))).toEqual([
    { kind: "thread", id: PEEK_ID, into: 0 },
    { kind: "thread", id: PEEK_ID, into: 1 },
    { kind: "row", row: 3 },
  ]);
});

it("opens no peek with no word picked", async () => {
  const files = await pickable();

  await files.peekDefinition();

  expect(files.peek).toBeUndefined();
  expect(core.definitions).not.toHaveBeenCalled();
});

it("opens no peek before the diff comes", async () => {
  const files = await loaded();

  await files.peekDefinition();

  expect(files.peek).toBeUndefined();
  expect(core.definitions).not.toHaveBeenCalled();
});

it("closes the peek and hands the diff its focus, and a lookup that answers later opens nothing", async () => {
  const answer = heldLookup();
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  const looking = files.peekDefinition();

  files.closePeek();
  answer(ok(answerWith("Lib/shapes.py", 3)));
  await looking;

  expect(files.peek).toBeUndefined();
  expect(files.diffWantsFocus).toBe(true);
  expect(files.layout.at(3)).toEqual({ kind: "row", row: 3 });
  // The lookup was still running, so the core cancels it.
  expect(core.cancelDefinitions.mock.calls).toEqual([[ticketOf(0)]]);
});

it("shows the hit picked in the peek, and nothing past either end", async () => {
  const hits = ["a", "b", "c"].map((name, at): Hit => ({
    place: { kind: "repository", path: `Lib/${name}.py`, side: "base", commit: "base" },
    line: 3 + at,
    column: 4,
    text: "def area(width):",
  }));
  core.definitions.mockResolvedValue(ok({ state: "found", hits }));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.peekDefinition();
  const shown = () => files.peek?.code?.index;

  expect(shown()).toBe(0);
  files.showHit(2);
  expect(shown()).toBe(2);
  files.showHit(3);
  files.showHit(-1);
  expect(shown()).toBe(2);
  expect(files.peek?.lookup).toEqual({ state: "answered", answer: { state: "found", hits } });
});

it("picks no hit while there is no peek, or no hit in it", async () => {
  const answer = heldLookup();
  core.definitions.mockResolvedValue(ok({ state: "not_set_up", server: "ty" }));
  const files = await pickable();
  files.showHit(0);
  expect(files.peek).toBeUndefined();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  const looking = files.peekDefinition();
  files.showHit(0);
  expect(files.peek?.lookup).toEqual({ state: "looking" });
  answer(ok(answerWith()));
  await looking;
  files.showHit(0);
  expect(files.peek?.code).toBeUndefined();
  await files.peekDefinition();

  files.showHit(0);

  expect(files.peek).toMatchObject({ lookup: { state: "answered", answer: { state: "not_set_up" } } });
  expect(files.peek?.code).toBeUndefined();
});

it("keeps the hit's code when the hit shown is picked again, so its scroll stays", async () => {
  core.definitions.mockResolvedValue(ok(answerWith("Lib/shapes.py", 3)));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.peekDefinition();
  const code = files.peek?.code;

  files.showHit(0);

  expect(files.peek?.code).toBe(code);
});

it("reads a hit's file again when the hit shown is picked after its read failed", async () => {
  core.definitions.mockResolvedValue(ok(answerWith("Lib/shapes.py", 3)));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.peekDefinition();
  const failed = files.peek?.code;
  if (failed) failed.problem = "Tsugiki couldn't read Lib/shapes.py";

  files.showHit(0);

  expect(files.peek?.code).not.toBe(failed);
  expect(files.peek?.code).toMatchObject({ index: 0, problem: undefined });
});

it("gives each lookup a ticket of its own, so a cancel names the lookup it means", async () => {
  core.definitions.mockResolvedValue(ok(answerWith()));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);

  await files.peekDefinition();
  await files.peekDefinition();
  const again = await pickable();
  again.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await again.peekDefinition();

  const tickets = [0, 1, 2].map(ticketOf);
  expect(new Set(tickets).size).toBe(3);
});

it("cancels the lookup that waits when a newer diff closes its peek", async () => {
  const answer = heldLookup();
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  const looking = files.peekDefinition();

  core.pullRequestFiles.mockResolvedValue(ok(ready("def", picking.length, [diffFile("a.py", 0)])));
  await files.ask();
  answer(ok({ state: "cancelled" }));
  await looking;

  expect(files.peek).toBeUndefined();
  expect(core.cancelDefinitions.mock.calls).toEqual([[ticketOf(0)]]);
});

it("keeps the answer when a step of its lookup comes after it", async () => {
  core.definitions.mockResolvedValue(ok(answerWith()));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.peekDefinition();

  core.definitions.mock.calls[0]?.[1].onmessage({ step: "asking", server: "ty" });

  expect(files.peek?.lookup).toEqual({ state: "answered", answer: answerWith() });
});

it("says what the lookup waits for as the core says it, and when it started to", async () => {
  const answer = heldLookup();
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  const clock = vi.spyOn(Date, "now").mockReturnValue(5000);
  const looking = files.peekDefinition();
  const waiting = core.definitions.mock.calls[0]?.[1];

  waiting?.onmessage({ step: "starting", server: "ty" });
  const starting = files.peek?.lookup;
  waiting?.onmessage({ step: "asking", server: "ty" });
  clock.mockRestore();

  expect(starting).toEqual({ state: "looking", waiting: { step: "starting", server: "ty" }, since: 5000 });
  expect(files.peek?.lookup).toEqual({
    state: "looking",
    waiting: { step: "asking", server: "ty" },
    since: 5000,
  });
  answer(ok(answerWith()));
  await looking;
  expect(files.peek?.lookup).toEqual({ state: "answered", answer: answerWith() });
});

it("leaves the peek alone when a lookup a newer one replaced says what it waits for", async () => {
  const older = heldLookup();
  core.definitions.mockResolvedValueOnce(ok(answerWith("Lib/b.py", 9)));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  const first = files.peekDefinition();
  files.pickWord({ kind: "row", row: 4 }, null, 12, false);
  await files.peekDefinition();

  core.definitions.mock.calls[0]?.[1].onmessage({ step: "asking", server: "ty" });
  older(ok({ state: "cancelled" }));
  await first;

  expect(files.peek?.lookup).toEqual({ state: "answered", answer: answerWith("Lib/b.py", 9) });
});

it("shows the newest lookup when an older one answers after it", async () => {
  const older = heldLookup();
  core.definitions.mockResolvedValueOnce(ok(answerWith("Lib/b.py", 9)));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  const first = files.peekDefinition();
  files.pickWord({ kind: "row", row: 4 }, null, 12, false);
  await files.peekDefinition();

  older(ok(answerWith("Lib/a.py", 1)));
  await first;

  expect(files.peek).toMatchObject({
    symbol: "width",
    lookup: { state: "answered", answer: answerWith("Lib/b.py", 9) },
  });
});

it("says why a lookup failed", async () => {
  const problem = "ty couldn't answer: the server ended before it answered";
  core.definitions.mockResolvedValue({ status: "error", error: { kind: "internal", message: problem } });
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);

  await files.peekDefinition();

  expect(files.peek?.lookup).toEqual({ state: "failed", problem });
});

it("says why when the core can't be asked, and stops searching", async () => {
  core.definitions.mockRejectedValue(new Error("The window lost the core."));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);

  await files.peekDefinition();

  expect(files.peek?.lookup).toEqual({ state: "failed", problem: "Error: The window lost the core." });
});

/** clangd builds its index, and has indexed `done` of 452 files. */
const building = (done: number): IndexNews => ({
  state: "building",
  server: "clangd",
  files: { done, total: 452 },
});

/** The channel on which the core tells the `index`th lookup of its server's index. */
const indexOf = (index: number) => core.definitions.mock.calls[index]?.[2];

it("shows how far clangd has got under its answer, and the places it names once the index is built", async () => {
  const answer = heldLookup();
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  const looking = files.peekDefinition();

  // The window may hear of the index before the answer.
  indexOf(0)?.onmessage(building(120));
  answer(ok(answerWith("Include/spam.h", 3)));
  await looking;
  const first = files.peek?.indexing;
  indexOf(0)?.onmessage(building(200));
  const later = files.peek;
  const defined = answerWith("Objects/other.c", 3);
  indexOf(0)?.onmessage({ state: "built", hits: defined.state === "found" ? defined.hits : [] });

  expect(first).toEqual(building(120));
  expect(later?.indexing).toEqual(building(200));
  expect(later?.lookup).toEqual({ state: "answered", answer: answerWith("Include/spam.h", 3) });
  // The core asked clangd again, so the window asks nothing, and the line goes with the old answer.
  expect(files.peek?.lookup).toEqual({ state: "answered", answer: defined });
  expect(files.peek?.indexing).toBeUndefined();
  expect(files.peek?.code).not.toBe(later?.code);
  expect(core.definitions).toHaveBeenCalledTimes(1);
});

it("keeps the hit's code when the answer once the index is built names the same line", async () => {
  core.definitions.mockResolvedValue(hitsFound(hitAt("Include/spam.h", "base", 3)));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.peekDefinition();
  indexOf(0)?.onmessage(building(120));
  const code = files.peek?.code;

  indexOf(0)?.onmessage({ state: "built", hits: [hitAt("Include/spam.h", "base", 3)] });

  expect(files.peek?.indexing).toBeUndefined();
  expect(files.peek?.code).toBe(code);
});

it("keeps the hit the user picked once the index is built, if the new places name it at the same place", async () => {
  const picked = hitAt("Include/b.h", "base", 7);
  core.definitions.mockResolvedValue(hitsFound(hitAt("Include/a.h", "base", 3), picked));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.peekDefinition();
  files.showHit(1);
  const code = files.peek?.code;

  indexOf(0)?.onmessage({ state: "built", hits: [hitAt("Objects/a.c", "base", 3), picked] });
  const kept = files.peek?.code;
  indexOf(0)?.onmessage({ state: "built", hits: [hitAt("Objects/b.c", "base", 9)] });

  expect(kept).toBe(code);
  expect(kept?.index).toBe(1);
  // Places that don't name it show the first.
  expect(files.peek?.code?.index).toBe(0);
  expect(files.peek?.code).not.toBe(code);
});

it("shows the code of a hit the index finds where the answer before it found none", async () => {
  core.definitions.mockResolvedValue(hitsFound());
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.peekDefinition();
  const before = files.peek?.code;

  indexOf(0)?.onmessage({ state: "built", hits: [hitAt("Objects/other.c", "base", 3)] });

  expect(before).toBeUndefined();
  expect(files.peek?.code?.index).toBe(0);
});

it("takes the line away and keeps the answer when the server stops before it builds its index", async () => {
  core.definitions.mockResolvedValue(ok(answerWith("Include/spam.h", 3)));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.peekDefinition();
  indexOf(0)?.onmessage(building(120));

  indexOf(0)?.onmessage({ state: "stopped" });

  expect(files.peek?.indexing).toBeUndefined();
  expect(files.peek?.lookup).toEqual({ state: "answered", answer: answerWith("Include/spam.h", 3) });
});

it("shows what came of the index while Go to definition found the row, once it opens the peek", async () => {
  // A line the core can't find in the diff opens the peek.
  core.definitions.mockResolvedValue(hitsFound(hitAt("a.py", "base", 3)));
  let rowFound: (row: unknown) => void = () => {};
  core.pullRequestRow.mockReturnValueOnce(
    new Promise((resolve) => {
      rowFound = resolve;
    }),
  );
  const files = await pickable();
  files.pickWord({ kind: "row", row: 3 }, null, 13, false);
  const going = files.goToDefinition();
  await vi.waitFor(() => {
    expect(core.pullRequestRow).toHaveBeenCalled();
  });

  indexOf(0)?.onmessage(building(451));
  indexOf(0)?.onmessage({ state: "built", hits: [hitAt("Objects/other.c", "base", 3)] });
  rowFound(ok(null));
  await going;

  expect(files.peek?.lookup).toEqual({
    state: "answered",
    answer: { state: "found", hits: [hitAt("Objects/other.c", "base", 3)] },
  });
  expect(files.peek?.indexing).toBeUndefined();
});

/** The hits `peek` lists, once its lookup found them. */
const hitsIn = (peek: Peek | undefined) =>
  peek?.lookup.state === "answered" && peek.lookup.answer.state === "found"
    ? peek.lookup.answer.hits
    : undefined;

it("counts the hits Go to definition goes to after what the core said of the index before the answer", async () => {
  const answer = heldLookup();
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("a.py", "head", 9)));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 3 }, null, 13, false);

  // Two hits the index found, before the answer's one: the peek lists them.
  const going = files.goToDefinition();
  indexOf(0)?.onmessage({
    state: "built",
    hits: [hitAt("Lib/a.py", "base", 3), hitAt("Lib/b.py", "base", 5)],
  });
  answer(hitsFound(hitAt("Lib/shapes.py", "base", 3)));
  await going;
  const listed = hitsIn(files.peek);
  files.closePeek();
  // One hit the index found, before the answer's two: it goes there.
  const twice = heldLookup();
  const again = files.goToDefinition();
  indexOf(1)?.onmessage({ state: "built", hits: [hitAt("Lib/shapes.py", "base", 3)] });
  twice(hitsFound(hitAt("Lib/a.py", "base", 3), hitAt("Lib/b.py", "base", 5)));
  await again;

  expect(listed?.map((hit) => hit.place.path)).toEqual(["Lib/a.py", "Lib/b.py"]);
  expect(files.peek).toBeUndefined();
  expect(files.fileView?.place.path).toBe("Lib/shapes.py");
});

it("shows the places the index names while Go to definition finds the row, rather than go to the old hit", async () => {
  core.definitions.mockResolvedValue(hitsFound(hitAt("a.py", "head", 9)));
  let rowFound: (row: unknown) => void = () => {};
  core.pullRequestRow.mockReturnValueOnce(
    new Promise((resolve) => {
      rowFound = resolve;
    }),
  );
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  const going = files.goToDefinition();
  await vi.waitFor(() => {
    expect(core.pullRequestRow).toHaveBeenCalled();
  });

  indexOf(0)?.onmessage({
    state: "built",
    hits: [hitAt("Objects/a.c", "base", 3), hitAt("a.py", "head", 9)],
  });
  rowFound(inRow(4));
  await going;

  expect(hitsIn(files.peek)?.map((hit) => hit.place.path)).toEqual(["Objects/a.c", "a.py"]);
  expect(files.peekFocus).toBe("take");
  expect(files.marked).toBeUndefined();
  expect(files.jump).toBeUndefined();
  expect(core.cancelDefinitions).not.toHaveBeenCalled();
});

it("goes to the hit while the index only says how far it has got", async () => {
  core.definitions.mockResolvedValue(hitsFound(hitAt("a.py", "head", 9)));
  let rowFound: (row: unknown) => void = () => {};
  core.pullRequestRow.mockReturnValueOnce(
    new Promise((resolve) => {
      rowFound = resolve;
    }),
  );
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  const going = files.goToDefinition();
  await vi.waitFor(() => {
    expect(core.pullRequestRow).toHaveBeenCalled();
  });

  indexOf(0)?.onmessage(building(120));
  rowFound(inRow(4));
  await going;

  expect(files.marked).toEqual(landed(4, "head"));
  expect(files.peek).toBeUndefined();
});

it("cancels a lookup when its peek closes, and what the core says of the index then changes nothing", async () => {
  core.definitions.mockResolvedValue(ok(answerWith("Include/spam.h", 3)));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.peekDefinition();
  indexOf(0)?.onmessage(building(120));

  files.closePeek();
  indexOf(0)?.onmessage({ state: "built", hits: [hitAt("Objects/other.c", "base", 3)] });

  expect(files.peek).toBeUndefined();
  // The core stops watching the index for it, and asks clangd nothing more.
  expect(core.cancelDefinitions.mock.calls).toEqual([[ticketOf(0)]]);
});

/** ty's hit at line `line` of `path` in the Repository, at `side`. */
const hitAt = (path: string, side: "base" | "head", line: number): Hit => ({
  place: { kind: "repository", path, side, commit: side },
  line,
  column: 4,
  text: "def area(width):",
});
const hitsFound = (...hits: Hit[]) => ok<Answer>({ state: "found", hits });
/** A line of PR 11's diff in `picking`, as Go to definition asks for its row. */
const lineOf = (path: string, side: "base" | "head", line: number): DiffLine => ({
  repository: "python/cpython",
  number: 11,
  head: "abc",
  base: "base",
  path,
  side,
  line,
});
/** The core's answer that row `row` of the diff shows a hit's line. */
const inRow = (row: number) => ok<LineInDiff>({ kind: "row", row });
/** Go to definition's landing on row `row`, at `side`. */
const landed = (row: number, side: "base" | "head") => ({ at: { kind: "row", row }, side });

it("goes to a hit on a line the diff shows, and marks the line on the hit's side", async () => {
  core.definitions.mockResolvedValue(hitsFound(hitAt("a.py", "head", 9)));
  core.pullRequestRow.mockResolvedValue(inRow(4));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);

  await files.goToDefinition();

  expect(core.definitions.mock.calls[0]?.[0]).toEqual(lookupOf("head", "a.py", 8, 4));
  expect(core.pullRequestRow.mock.calls).toEqual([[lineOf("a.py", "head", 9)]]);
  expect(files.jump).toEqual({ row: 4 });
  expect(files.marked).toEqual(landed(4, "head"));
  expect(files.peek).toBeUndefined();
  expect(files.notice).toBeUndefined();
  // No peek shows the answer, so the core stops watching the server's index for it (#680).
  expect(core.cancelDefinitions.mock.calls).toEqual([[ticketOf(0)]]);
});

it("lands a hit at the base on the line's old side, and closes the peek", async () => {
  core.definitions.mockResolvedValueOnce(ok({ state: "not_set_up" }));
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("a.py", "base", 8)));
  core.pullRequestRow.mockResolvedValue(inRow(3));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 3 }, null, 13, false);
  await files.peekDefinition();

  await files.goToDefinition();

  expect(core.pullRequestRow.mock.calls).toEqual([[lineOf("a.py", "base", 8)]]);
  expect(files.marked).toEqual(landed(3, "base"));
  expect(files.peek).toBeUndefined();
});

/** The core's answer that a gap of file 0 hides a hit's line, line `line` at the head. */
const gapHides = (line: number) => ok<LineInDiff>({ kind: "hidden", file: 0, head_line: line });

it("opens the lines around a hit on a line no hunk shows, then goes there and marks it", async () => {
  core.definitions.mockResolvedValue(hitsFound(hitAt("a.py", "base", 2)));
  core.pullRequestRow.mockResolvedValue(gapHides(3));
  core.pullRequestLines.mockImplementation(({ start, end }) => Promise.resolve(ok(headLines(start, end))));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 3 }, null, 13, false);
  files.toggle(0);

  await files.goToDefinition();

  // As around a thread on a line no hunk shows, 3 lines either side.
  const asked = core.pullRequestLines.mock.calls.map(([lines]) => [lines.file, lines.start, lines.end]);
  expect(asked).toEqual([[0, 1, 7]]);
  expect(files.line(0, 3)).toEqual({ text: "line 3", spans: [] });
  expect(files.collapsed(0)).toBe(false);
  expect(files.jump).toEqual({ file: 0, line: 3 });
  expect(files.marked).toEqual({ at: { kind: "hidden", file: 0, head_line: 3 }, side: "base" });
  expect(files.peek).toBeUndefined();
});

it("goes on while the lines around a hit come, and Escape or a newer diff then stops it", async () => {
  core.definitions.mockResolvedValue(hitsFound(hitAt("a.py", "head", 9)));
  core.pullRequestRow.mockResolvedValueOnce(gapHides(30));
  core.pullRequestRow.mockResolvedValueOnce(gapHides(50));
  const answers: ((lines: unknown) => void)[] = [];
  core.pullRequestLines.mockImplementation(
    () =>
      new Promise((resolve) => {
        answers.push(resolve);
      }),
  );
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);

  const stopped = files.goToDefinition();
  await vi.waitFor(() => {
    expect(answers).toHaveLength(1);
  });
  const whileLinesCome = [files.going, files.notice];
  files.closePeek();
  answers[0]?.(ok(headLines(27, 34)));
  await stopped;
  const afterStop = [files.jump, files.marked, files.going, files.notice, files.peek];
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  const outrun = files.goToDefinition();
  await vi.waitFor(() => {
    expect(answers).toHaveLength(2);
  });
  core.pullRequestFiles.mockResolvedValue(ok(ready("def", picking.length, [diffFile("a.py", 0)])));
  await files.ask();
  answers[1]?.(ok(headLines(47, 54)));
  await outrun;

  expect(whileLinesCome).toEqual([true, "Searching for the definition of area…"]);
  expect(afterStop).toEqual([undefined, undefined, false, undefined, undefined]);
  expect(files.jump).toBeUndefined();
  expect(files.marked).toBeUndefined();
  expect(files.peek).toBeUndefined();
});

it("opens the peek on a hit whose lines don't come: the read failed, or the file ends before it", async () => {
  core.definitions.mockResolvedValue(hitsFound(hitAt("a.py", "head", 9)));
  core.pullRequestRow.mockResolvedValueOnce(gapHides(30));
  core.pullRequestRow.mockResolvedValueOnce(gapHides(LENGTH + 10));
  core.pullRequestLines.mockResolvedValueOnce({
    status: "error",
    error: { kind: "internal", message: "no" },
  });
  core.pullRequestLines.mockImplementation(({ start, end }) => Promise.resolve(ok(headLines(start, end))));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);

  await files.goToDefinition();
  const failed = [files.peek?.lookup.state, files.error];
  files.closePeek();
  await files.goToDefinition();

  expect(failed).toEqual(["answered", "no"]);
  expect(files.peek?.lookup).toEqual({
    state: "answered",
    answer: { state: "found", hits: [hitAt("a.py", "head", 9)] },
  });
  expect(files.jump).toBeUndefined();
  expect(files.marked).toBeUndefined();
  expect(files.going).toBe(false);
});

it("says no line shows a hit whose lines don't come when Open goes to it", async () => {
  const hits = [hitAt("a.py", "head", 9), hitAt("a.py", "head", 8)];
  core.definitions.mockResolvedValue(hitsFound(...hits));
  core.pullRequestRow.mockResolvedValue(gapHides(LENGTH + 10));
  core.pullRequestLines.mockImplementation(({ start, end }) => Promise.resolve(ok(headLines(start, end))));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.goToDefinition();

  await files.openHit();

  expect(files.notice).toBe("No line of the diff shows a.py:9.");
  expect(files.peek?.code?.index).toBe(0);
  expect(files.jump).toBeUndefined();
  expect(files.marked).toBeUndefined();
});

it("turns to the file of a hit on a line no hunk shows while the tab shows one file at a time", async () => {
  core.definitions.mockResolvedValue(hitsFound(hitAt("b.py", "head", 5)));
  core.pullRequestRow.mockResolvedValue(ok<LineInDiff>({ kind: "hidden", file: 1, head_line: 5 }));
  core.pullRequestLines.mockImplementation(({ start, end }) => Promise.resolve(ok(headLines(start, end))));
  const files = await pickable("abc", [diffFile("b.py", picking.length)]);
  files.mode = "one";
  const before = files.shown;
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);

  await files.goToDefinition();

  expect(before).toEqual({ kind: "file", file: 0 });
  expect(files.shown).toEqual({ kind: "file", file: 1 });
  expect(files.line(1, 5)).toEqual({ text: "line 5", spans: [] });
  expect(files.jump).toEqual({ file: 1, line: 5 });
  expect(files.marked).toEqual({ at: { kind: "hidden", file: 1, head_line: 5 }, side: "head" });
});

it("says it searches while it looks, and for a moment that it found no definition", async () => {
  const answer = heldLookup();
  const files = await pickable();
  files.pickWord({ kind: "row", row: 3 }, null, 13, false);
  vi.useFakeTimers();

  const going = files.goToDefinition();
  const searching = files.notice;
  answer(hitsFound());
  await going;
  const nothing = files.notice;
  vi.advanceTimersByTime(NOTICE_MS);

  expect(searching).toBe("Searching for the definition of width…");
  expect(nothing).toBe("No definition of width at base. Ctrl+Shift+F searches for it.");
  expect(files.notice).toBeUndefined();
  expect(files.peek).toBeUndefined();
  expect(core.pullRequestRow).not.toHaveBeenCalled();
  expect(core.cancelDefinitions.mock.calls).toEqual([[ticketOf(0)]]);
});

it("says why a lookup found nothing in Rust, and keeps the line twice as long", async () => {
  core.definitions.mockResolvedValue(hitsFound());
  core.pullRequestRows.mockResolvedValue(ok(picking));
  const files = await loaded(ready("abc", picking.length, [diffFile("src/lib.rs", 0)]));
  files.need(0, picking.length - 1);
  await vi.waitFor(() => {
    expect(files.row(4)).toBeDefined();
  });
  files.pickWord({ kind: "row", row: 3 }, null, 13, false);
  vi.useFakeTimers();

  await files.goToDefinition();
  const said = files.notice;
  vi.advanceTimersByTime(7999);
  const kept = files.notice;
  vi.advanceTimersByTime(1);

  expect([said, kept, files.notice]).toEqual([
    "No definition of width at base. Ctrl+Shift+F searches for it. rust-analyzer doesn't expand proc macros.",
    said,
    undefined,
  ]);
});

it("names the Search action's remapped key on the line over the diff, or the palette command", async () => {
  core.definitions.mockResolvedValue(hitsFound());
  const files = await pickable();
  files.pickWord({ kind: "row", row: 3 }, null, 13, false);
  remapKeys({ search_in_rail: "ctrl+f9" });
  await files.goToDefinition();
  const remapped = files.notice;
  remapKeys({ search_in_rail: "" });
  await files.goToDefinition();

  expect([remapped, files.notice]).toEqual([
    "No definition of width at base. Ctrl+F9 searches for it.",
    "No definition of width at base. The command palette's View: Search in the Rail searches for it.",
  ]);
});

it("closes a peek on another word as it searches, and stops when the peek's Escape closes", async () => {
  core.definitions.mockResolvedValueOnce(ok({ state: "not_set_up" }));
  const answer = heldLookup();
  const files = await pickable();
  files.pickWord({ kind: "row", row: 3 }, null, 13, false);
  await files.peekDefinition();

  const going = files.goToDefinition();
  const peekWhileGoing = files.peek;
  const goingWhileSearching = files.going;
  files.closePeek();
  answer(hitsFound(hitAt("a.py", "head", 9)));
  await going;

  expect(peekWhileGoing).toBeUndefined();
  expect(goingWhileSearching).toBe(true);
  expect(files.going).toBe(false);
  expect(files.notice).toBeUndefined();
  expect(core.pullRequestRow).not.toHaveBeenCalled();
  expect(files.peek).toBeUndefined();
  // The search was still running, so the core cancels it, and only it.
  expect(core.cancelDefinitions.mock.calls).toEqual([[ticketOf(1)]]);
});

/** ty's hit in a stub of its own, outside the Repository. */
const outsideHit: Hit = {
  place: { kind: "outside", path: "C:/ty/builtins.pyi" },
  line: 1,
  column: 0,
  text: "",
};

it("opens the peek with the list on several hits, and goes to none of them", async () => {
  const hits = [hitAt("a.py", "head", 9), hitAt("Lib/shapes.py", "base", 3)];
  core.definitions.mockResolvedValue(hitsFound(...hits));
  core.pullRequestRow.mockResolvedValue(inRow(4));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);

  await files.goToDefinition();

  expect(files.peek).toMatchObject({
    symbol: "area",
    lookup: { state: "answered", answer: { state: "found", hits } },
  });
  expect(files.peek?.code?.index).toBe(0);
  expect(files.openable).toBe("ready");
  // The list takes the focus, so ↑ ↓ pick a hit and Enter or F12 go to it.
  expect(files.peekFocus).toBe("take");
  expect(core.pullRequestRow).not.toHaveBeenCalled();
  expect(files.marked).toBeUndefined();
  expect(files.fileView).toBeUndefined();
  expect(files.going).toBe(false);
  expect(files.notice).toBeUndefined();
  // The peek shows the answer, so the core goes on watching the server's index for it (#680).
  expect(core.cancelDefinitions).not.toHaveBeenCalled();
});

it("goes to the hit the peek shows, marks its line, closes the peek and hands the diff its focus", async () => {
  core.definitions.mockResolvedValue(hitsFound(hitAt("Lib/shapes.py", "base", 3), hitAt("a.py", "head", 9)));
  core.pullRequestRow.mockResolvedValue(inRow(4));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.goToDefinition();
  files.showHit(1);

  await files.openHit();

  expect(core.pullRequestRow.mock.calls).toEqual([[lineOf("a.py", "head", 9)]]);
  expect(files.jump).toEqual({ row: 4 });
  expect(files.marked).toEqual(landed(4, "head"));
  expect(files.peek).toBeUndefined();
  expect(files.fileView).toBeUndefined();
  expect(files.diffWantsFocus).toBe(true);
  // No peek shows the answer, so the core stops watching the server's index for it (#680).
  expect(core.cancelDefinitions.mock.calls).toEqual([[ticketOf(0)]]);
});

it("opens the file view on the hit the peek shows, with the code the peek read for it", async () => {
  core.definitions.mockResolvedValue(hitsFound(outsideHit, hitAt("Lib/shapes.py", "base", 3)));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 3 }, null, 13, false);
  await files.peekDefinition();
  files.showHit(1);

  await files.openHit();

  // The peek's code for the first hit, then the second's, which the file view takes.
  expect(codes).toHaveLength(2);
  expect(files.fileView?.code).toBe(codes[1]);
  expect(files.fileView).toMatchObject({
    place: { kind: "repository", path: "Lib/shapes.py", side: "base", commit: "base" },
    landing: { line: 3 },
  });
  expect(files.peek).toBeUndefined();
  expect(core.pullRequestRow).not.toHaveBeenCalled();
  // The file view takes the focus itself.
  expect(files.diffWantsFocus).toBe(false);
  expect(core.cancelDefinitions.mock.calls).toEqual([[ticketOf(0)]]);
});

it("offers no Open on a hit outside the Repository, and goes nowhere from it", async () => {
  core.definitions.mockResolvedValue(hitsFound(outsideHit, hitAt("a.py", "head", 9)));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.goToDefinition();

  const openable = files.openable;
  await files.openHit();

  expect(openable).toBeUndefined();
  expect(files.peek?.code?.index).toBe(0);
  expect(files.going).toBe(false);
  expect(files.notice).toBeUndefined();
  expect(core.pullRequestRow).not.toHaveBeenCalled();
  expect(core.cancelDefinitions).not.toHaveBeenCalled();
});

it("opens the peek on a single hit outside the Repository, which has nowhere else to go", async () => {
  core.definitions.mockResolvedValue(hitsFound(outsideHit));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);

  await files.goToDefinition();

  expect(hitsIn(files.peek)).toEqual([outsideHit]);
  // A single hit has no list to pick from.
  expect(files.peekFocus).toBeUndefined();
  expect(core.pullRequestRow).not.toHaveBeenCalled();
  expect(files.fileView).toBeUndefined();
});

/** Picks the word `word` at `start` of line `line` in the code the peek of `files` shows, as a click does
 * once the line has come. */
const pickInPeek = (files: PrFilesState, line: number, word: string, start: number) => {
  const code = files.peek?.code;
  if (code === undefined) throw new Error("the peek shows no code");
  code.pick = { line, word, start, end: start + word.length, caret: start };
};

it("looks up a word picked in the peek's code at the hit's commit, and names the peek it replaced", async () => {
  core.definitions.mockResolvedValueOnce(
    hitsFound(hitAt("a.py", "head", 9), hitAt("Lib/shapes.py", "base", 3)),
  );
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.peekDefinition();
  files.showHit(1);
  const first = files.peek;
  pickInPeek(files, 3, "width", 9);
  const answer = heldLookup();

  const looking = files.followPick();
  const whileLooking = [files.peek, files.peekFocus];
  files.peekFocus = undefined;
  answer(hitsFound(hitAt("Lib/sizes.py", "base", 12)));
  await looking;

  expect(core.definitions.mock.calls[1]?.[0]).toEqual(lookupOf("base", "Lib/shapes.py", 3, 9));
  // The peek it opened first, which has no crumbs of its own.
  const followed = {
    at: { kind: "row", row: 2 },
    layout: "inline",
    symbol: "width",
    path: "Lib/shapes.py",
    side: "base",
    commit: "base",
    // The hit is at the base, but the peek's line is at the head, so it stays in the right column.
    column: "right",
    trail: [first],
  };
  expect(whileLooking).toEqual([{ ...followed, lookup: { state: "looking" } }, "take"]);
  expect(files.peek).toMatchObject({
    ...followed,
    lookup: { state: "answered", answer: { state: "found", hits: [hitAt("Lib/sizes.py", "base", 12)] } },
  });
  expect(files.peek?.trail?.[0]?.code).toBe(first?.code);
  expect(files.peek?.code?.index).toBe(0);
  // The list takes the focus the peek held while it looked, if the peek still holds it.
  expect(files.peekFocus).toBe("keep");
  // The peek stays under its line.
  expect(files.layout.at(3)).toEqual({ kind: "thread", id: PEEK_ID, into: 0 });
});

it("brings back an earlier peek as the user left it on a click on its crumb, and drops the crumbs after it", async () => {
  core.definitions
    .mockResolvedValueOnce(hitsFound(hitAt("Lib/shapes.py", "base", 3)))
    .mockResolvedValueOnce(hitsFound(hitAt("Lib/sizes.py", "base", 12)))
    .mockResolvedValueOnce(hitsFound(hitAt("Lib/units.py", "base", 1)));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.peekDefinition();
  indexOf(0)?.onmessage(building(120));
  const first = files.peek;
  pickInPeek(files, 3, "width", 9);
  await files.followPick();
  pickInPeek(files, 12, "unit", 4);
  await files.followPick();
  const symbols = (peek = files.peek) => [...(peek?.trail ?? []).map((crumb) => crumb.symbol), peek?.symbol];
  const followed = symbols();

  files.backTo(1);
  const second = symbols();
  files.backTo(0);

  expect(followed).toEqual(["area", "width", "unit"]);
  expect(second).toEqual(["area", "width"]);
  expect(symbols()).toEqual(["area"]);
  expect(files.peek?.code).toBe(first?.code);
  expect(files.peek?.code?.pick?.word).toBe("width");
  // Nothing would take the line that said clangd indexed away, as the core no longer watches it.
  expect([first?.indexing?.state, files.peek?.indexing]).toEqual(["building", undefined]);
  expect(files.peekFocus).toBe("take");
  // The core stops watching the index for the peek each crumb replaced.
  expect(core.cancelDefinitions.mock.calls).toEqual([[ticketOf(2)], [expect.any(Number)]]);
});

it("cancels a lookup from inside the peek when a crumb brings an earlier peek back, or the peek closes", async () => {
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("Lib/shapes.py", "base", 3)));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.peekDefinition();
  const first = files.peek;
  pickInPeek(files, 3, "width", 9);
  const answer = heldLookup();
  const looking = files.followPick();

  files.backTo(0);
  answer(hitsFound(hitAt("Lib/sizes.py", "base", 12)));
  await looking;
  const back = files.peek;
  heldLookup();
  void files.followPick();
  files.closePeek();

  expect(back).toEqual({ ...first, trail: [] });
  expect(core.cancelDefinitions.mock.calls).toEqual([[ticketOf(1)], [ticketOf(2)]]);
  // Escape closes the peek, crumbs and all, and hands the diff its focus.
  expect(files.peek).toBeUndefined();
  expect(files.diffWantsFocus).toBe(true);
});

it("looks nothing up from inside a peek with no word picked in its code, and no crumb is there to go back to", async () => {
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("Lib/shapes.py", "base", 3)));
  const files = await pickable();
  await files.followPick();
  files.backTo(0);
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.peekDefinition();
  const shown = files.peek;

  await files.followPick();
  files.backTo(0);

  expect(files.peek).toBe(shown);
  expect(core.definitions).toHaveBeenCalledOnce();
  expect(core.cancelDefinitions).not.toHaveBeenCalled();
});

it("says over the diff for a moment that it can't look up a word in a file outside the Repository", async () => {
  core.definitions.mockResolvedValueOnce(hitsFound(outsideHit));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.peekDefinition();
  const shown = files.peek;
  pickInPeek(files, 1, "str", 6);
  vi.useFakeTimers();

  await files.followPick();
  const said = files.notice;
  vi.advanceTimersByTime(NOTICE_MS);

  expect(said).toBe("Tsugiki can't go to definitions from a file outside the Repository yet.");
  expect(files.notice).toBeUndefined();
  expect(files.peek).toBe(shown);
  expect(core.definitions).toHaveBeenCalledOnce();
});

it("says over the diff for a moment that no line shows a hit whose row the core can't find", async () => {
  const hits = ["gone.py", "error.py", "thrown.py"].map((path) => hitAt(path, "head", 9));
  core.definitions.mockResolvedValue(hitsFound(...hits));
  core.pullRequestRow.mockResolvedValueOnce(ok(null));
  core.pullRequestRow.mockResolvedValueOnce({ status: "error", error: { kind: "internal", message: "no" } });
  core.pullRequestRow.mockRejectedValueOnce(new Error("The window lost the core."));
  const changed = ["gone.py", "error.py", "thrown.py"].map((path) => diffFile(path, picking.length));
  const files = await pickable("abc", changed);
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.goToDefinition();
  vi.useFakeTimers();

  const said = [];
  for (const index of [0, 1, 2]) {
    files.showHit(index);
    await files.openHit();
    said.push([files.peek?.code?.index, files.notice]);
  }
  vi.advanceTimersByTime(NOTICE_MS);

  expect(said).toEqual([
    [0, "No line of the diff shows gone.py:9."],
    [1, "No line of the diff shows error.py:9."],
    [2, "No line of the diff shows thrown.py:9."],
  ]);
  expect(files.notice).toBeUndefined();
  expect(files.going).toBe(false);
  expect(files.marked).toBeUndefined();
  expect(files.fileView).toBeUndefined();
  expect(core.cancelDefinitions).not.toHaveBeenCalled();
});

it("goes while it finds the hit's row, and takes no other Open until it has", async () => {
  core.definitions.mockResolvedValue(hitsFound(hitAt("a.py", "head", 9), hitAt("a.py", "head", 8)));
  let row: (row: unknown) => void = () => {};
  core.pullRequestRow.mockReturnValue(
    new Promise((resolve) => {
      row = resolve;
    }),
  );
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.goToDefinition();

  const opening = files.openHit();
  const whileGoing = [files.going, files.openable];
  await files.openHit();
  row(inRow(4));
  await opening;

  expect(whileGoing).toEqual([true, "going"]);
  expect(core.pullRequestRow).toHaveBeenCalledOnce();
  expect(files.going).toBe(false);
  expect(files.marked).toEqual(landed(4, "head"));
});

it("goes to no hit while there is no peek, or no hit in it", async () => {
  const answer = heldLookup();
  core.definitions.mockResolvedValue(ok({ state: "not_set_up", server: "ty" }));
  const files = await pickable();
  await files.openHit();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  const looking = files.peekDefinition();
  await files.openHit();
  const whileLooking = files.peek?.lookup;
  answer(hitsFound());
  await looking;
  await files.openHit();
  const noHit = files.peek?.lookup;
  await files.peekDefinition();

  await files.openHit();

  expect(whileLooking).toEqual({ state: "looking" });
  expect(noHit).toEqual({ state: "answered", answer: { state: "found", hits: [] } });
  expect(files.peek).toMatchObject({ lookup: { state: "answered", answer: { state: "not_set_up" } } });
  expect(core.pullRequestRow).not.toHaveBeenCalled();
  expect(core.cancelDefinitions).not.toHaveBeenCalled();
});

it("goes nowhere once the peek shows another hit, or has closed, while it found the row", async () => {
  core.definitions.mockResolvedValue(hitsFound(hitAt("a.py", "head", 9), hitAt("a.py", "head", 8)));
  const rows: ((row: unknown) => void)[] = [];
  core.pullRequestRow.mockImplementation(
    () =>
      new Promise((resolve) => {
        rows.push(resolve);
      }),
  );
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.goToDefinition();

  const opening = files.openHit();
  await vi.waitFor(() => {
    expect(rows).toHaveLength(1);
  });
  files.showHit(1);
  rows[0]?.(inRow(4));
  await opening;
  const other = files.peek?.code?.index;
  const reopening = files.openHit();
  await vi.waitFor(() => {
    expect(rows).toHaveLength(2);
  });
  files.closePeek();
  rows[1]?.(inRow(3));
  await reopening;

  expect(other).toBe(1);
  expect(files.marked).toBeUndefined();
  expect(files.jump).toBeUndefined();
  expect(files.peek).toBeUndefined();
});

it("opens the peek on a hit whose line the core can't find, or on an answer with no hit to go to", async () => {
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("a.py", "base", 3)));
  core.definitions.mockResolvedValueOnce({
    status: "error",
    error: { kind: "internal", message: "ty broke" },
  });
  core.pullRequestRow.mockResolvedValue(ok(null));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 3 }, null, 13, false);

  await files.goToDefinition();
  const nowhere = files.peek;
  await files.goToDefinition();

  expect(nowhere).toMatchObject({
    symbol: "width",
    lookup: { state: "answered", answer: { state: "found", hits: [hitAt("a.py", "base", 3)] } },
  });
  expect(nowhere?.code).toBeDefined();
  expect(files.peek?.lookup).toEqual({ state: "failed", problem: "ty broke" });
  expect(files.marked).toBeUndefined();
  expect(files.notice).toBeUndefined();
  expect(files.fileView).toBeUndefined();
});

it("opens the file view on a hit in a file the PR doesn't change, at the hit's commit", async () => {
  core.definitions.mockResolvedValueOnce(ok({ state: "not_set_up" }));
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("Lib/shapes.py", "base", 3)));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 3 }, null, 13, false);
  await files.peekDefinition();

  await files.goToDefinition();

  expect(files.fileView).toMatchObject({
    place: { kind: "repository", path: "Lib/shapes.py", side: "base", commit: "base" },
    landing: { line: 3 },
  });
  expect(core.pullRequestRow).not.toHaveBeenCalled();
  expect(files.peek).toBeUndefined();
  expect(files.marked).toBeUndefined();
  expect(files.notice).toBeUndefined();
  expect(files.going).toBe(false);
  // No peek shows the answer, so the core stops watching the server's index for it (#680).
  expect(core.cancelDefinitions.mock.calls).toEqual([[ticketOf(1)]]);
});

it("reads the first hit's code once, whether the peek or the file view shows it", async () => {
  core.definitions.mockResolvedValue(hitsFound(hitAt("Lib/shapes.py", "base", 3)));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 3 }, null, 13, false);

  await files.goToDefinition();

  expect(codes).toHaveLength(1);
  expect(files.fileView?.code).toBe(codes[0]);
});

it("opens the file view on a hit in a file the PR only renames, as the diff shows none of its lines", async () => {
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("Lib/shapes.py", "base", 3)));
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("Lib/forms.py", "head", 3)));
  const renamed = diffFile("Lib/forms.py", picking.length, {
    old_path: "Lib/shapes.py",
    change: { kind: "lines", added: 0, removed: 0 },
  });
  const files = await pickable("abc", [renamed]);
  files.pickWord({ kind: "row", row: 3 }, null, 13, false);

  await files.goToDefinition();
  const atBase = files.fileView?.place;
  files.closeFileView();
  await files.goToDefinition();

  expect(atBase).toEqual({ kind: "repository", path: "Lib/shapes.py", side: "base", commit: "base" });
  expect(files.fileView?.place).toEqual({
    kind: "repository",
    path: "Lib/forms.py",
    side: "head",
    commit: "head",
  });
  expect(core.pullRequestRow).not.toHaveBeenCalled();
});

it("closes the file view and hands the diff its focus back, and keeps it while a newer diff comes", async () => {
  core.definitions.mockResolvedValue(hitsFound(hitAt("Lib/shapes.py", "base", 3)));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 3 }, null, 13, false);
  await files.goToDefinition();
  const opened = files.fileView;

  core.pullRequestFiles.mockResolvedValue(ok(ready("def", picking.length, [diffFile("a.py", 0)])));
  await files.ask();
  const afterNewerDiff = files.fileView;
  files.closeFileView();

  // The view reads its file at its own commit, which a newer diff doesn't change.
  expect(afterNewerDiff).toBe(opened);
  expect(files.fileView).toBeUndefined();
  expect(files.diffWantsFocus).toBe(true);
});

it("tells the history of each file view the user opens or closes, and nothing the history shows", async () => {
  core.definitions.mockResolvedValue(hitsFound(hitAt("Lib/shapes.py", "base", 3)));
  const moved = vi.fn();
  core.pullRequestRows.mockResolvedValue(ok(picking));
  core.pullRequestFiles.mockResolvedValue(ok(ready("abc", picking.length, [diffFile("a.py", 0)])));
  const files = bareFiles(11, timer(), undefined, "all", moved);
  await files.load();
  files.need(0, picking.length - 1);
  await vi.waitFor(() => {
    expect(files.row(4)).toBeDefined();
  });
  files.pickWord({ kind: "row", row: 3 }, null, 13, false);
  await files.goToDefinition();
  const opened = files.fileView;

  files.closeFileView();
  files.showFileView(opened);
  files.showFileView(undefined);

  expect(opened).toBeDefined();
  expect(moved.mock.calls).toEqual([
    [
      {
        kind: "jump",
        from: expect.objectContaining({
          kind: "diff",
          spot: expect.objectContaining({ path: "a.py", line: 8, side: "base" }),
        }),
        to: expect.objectContaining({ kind: "file", view: opened }),
      },
    ],
    [{ kind: "file", view: undefined }],
  ]);
});

it("hands no focus to a diff still on its way when the file view closes over it", async () => {
  const files = await loaded();

  files.closeFileView();

  expect(files.diffWantsFocus).toBe(false);
});

it("goes nowhere once a newer lookup started, or the peek closed, while it found the row", async () => {
  core.definitions.mockResolvedValue(hitsFound(hitAt("a.py", "head", 9)));
  let row: (row: unknown) => void = () => {};
  core.pullRequestRow.mockReturnValue(
    new Promise((resolve) => {
      row = resolve;
    }),
  );
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);

  const going = files.goToDefinition();
  await vi.waitFor(() => {
    expect(core.pullRequestRow).toHaveBeenCalled();
  });
  files.closePeek();
  row(inRow(4));
  await going;

  expect(files.marked).toBeUndefined();
  expect(files.jump).toBeUndefined();
  expect(files.notice).toBeUndefined();
});

it("drops the search's words and the mark when a newer diff comes", async () => {
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("a.py", "head", 9)));
  core.pullRequestRow.mockResolvedValue(inRow(4));
  const answer = heldLookup();
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.goToDefinition();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  const going = files.goToDefinition();

  core.pullRequestFiles.mockResolvedValue(ok(ready("def", picking.length, [diffFile("a.py", 0)])));
  await files.ask();
  answer(hitsFound());
  await going;

  expect(files.marked).toBeUndefined();
  expect(files.notice).toBeUndefined();
});

it("closes the peek when a newer diff comes, as its rows are other lines", async () => {
  core.definitions.mockResolvedValue(ok(answerWith()));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.peekDefinition();

  core.pullRequestFiles.mockResolvedValue(ok(ready("def", picking.length, [diffFile("a.py", 0)])));
  await files.ask();

  expect(files.peek).toBeUndefined();
});

/** The Files tab of `picking`'s diff with the file view of `Lib/shapes.py` at the base over it, as Go to
 * definition opens it on line 3, and the word `area` picked on line 5 of its code. */
const inFileView = async () => {
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("Lib/shapes.py", "base", 3)));
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.goToDefinition();
  const view = files.fileView;
  if (view === undefined) throw new Error("no file view opened");
  view.code.pick = { line: 5, word: "area", start: 4, end: 8, caret: 4 };
  return { files, view };
};

it("looks up the word picked in the file view at its commit, and lands on a hit in its own file there", async () => {
  const { files, view } = await inFileView();
  const before = view.landing;
  view.code.scrollTop = 200;
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("Lib/shapes.py", "base", 40)));

  await files.goToDefinition();

  expect(before).toEqual({ line: 3 });
  expect(core.definitions.mock.calls[1]?.[0]).toEqual(lookupOf("base", "Lib/shapes.py", 5, 4));
  expect(files.fileView).toBe(view);
  expect(view.landing).toEqual({ line: 40 });
  // The view scrolls to the line from wherever the user left it, and its code takes the focus. The pick
  // leaves line 5 for line 40, which no chunk has read here, so it takes none.
  expect(view.code.scrollTop).toBeUndefined();
  expect(view.code.pick).toBeUndefined();
  expect(files.viewWantsFocus).toBe(true);
  expect(files.peek).toBeUndefined();
  expect(core.pullRequestRow).not.toHaveBeenCalled();
  expect(core.cancelDefinitions.mock.calls).toEqual([[ticketOf(0)], [ticketOf(1)]]);
});

it("opens another file view on a hit in another file the PR doesn't change", async () => {
  const { files, view } = await inFileView();
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("Lib/sizes.py", "base", 12)));

  await files.goToDefinition();

  expect(files.fileView).not.toBe(view);
  expect(files.fileView).toMatchObject({
    place: { path: "Lib/sizes.py", commit: "base" },
    landing: { line: 12 },
  });
  expect(files.fileView?.code).toBe(codes.at(-1));
});

it("goes to the diff from the file view on a hit in a file the PR changes, closing the view", async () => {
  const { files } = await inFileView();
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("a.py", "head", 9)));
  core.pullRequestRow.mockResolvedValue(inRow(4));

  await files.goToDefinition();

  expect(core.pullRequestRow.mock.calls).toEqual([[lineOf("a.py", "head", 9)]]);
  expect(files.fileView).toBeUndefined();
  expect(files.jump).toEqual({ row: 4 });
  expect(files.marked).toEqual(landed(4, "head"));
  expect(files.diffWantsFocus).toBe(true);
});

it("opens the lines around a hit no hunk shows from the file view, then closes the view and lands there", async () => {
  const { files } = await inFileView();
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("a.py", "base", 2)));
  core.pullRequestRow.mockResolvedValue(gapHides(3));
  core.pullRequestLines.mockImplementation(({ start, end }) => Promise.resolve(ok(headLines(start, end))));

  await files.goToDefinition();

  expect(core.pullRequestLines.mock.calls.map(([lines]) => [lines.file, lines.start, lines.end])).toEqual([
    [0, 1, 7],
  ]);
  expect(files.line(0, 3)).toEqual({ text: "line 3", spans: [] });
  expect(files.fileView).toBeUndefined();
  expect(files.jump).toEqual({ file: 0, line: 3 });
  expect(files.marked).toEqual({ at: { kind: "hidden", file: 0, head_line: 3 }, side: "base" });
  expect(files.diffWantsFocus).toBe(true);
});

it("opens the peek under the file view's line, which the diff lays out no place for, and closes it into the view", async () => {
  const { files, view } = await inFileView();
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("Lib/sizes.py", "base", 12)));

  await files.peekDefinition();
  const opened = [files.peek, files.peekOpened, files.layout.threadAt(PEEK_ID)];
  files.closePeek();

  expect(opened).toEqual([
    expect.objectContaining({
      at: { kind: "view", view, line: 5 },
      symbol: "area",
      side: "base",
      commit: "base",
    }),
    true,
    undefined,
  ]);
  expect(files.peek).toBeUndefined();
  expect(files.fileView).toBe(view);
  expect([files.viewWantsFocus, files.diffWantsFocus]).toEqual([true, false]);
});

it("goes from the peek in the file view to a hit as Go to definition from the view goes", async () => {
  const { files, view } = await inFileView();
  core.definitions.mockResolvedValue(hitsFound(hitAt("Lib/shapes.py", "base", 40), hitAt("a.py", "head", 9)));
  core.pullRequestRow.mockResolvedValue(inRow(4));

  await files.goToDefinition();
  const listed = [files.peek?.at, files.peekFocus];
  await files.openHit();
  const inView = [files.fileView, view.landing, files.peek];
  // The landing moved the caret to line 40, which no chunk has read here, so the test picks a word again.
  view.code.pick = { line: 5, word: "area", start: 4, end: 8, caret: 4 };
  await files.goToDefinition();
  files.showHit(1);
  await files.openHit();

  expect(listed).toEqual([{ kind: "view", view, line: 5 }, "take"]);
  expect(inView).toEqual([view, { line: 40 }, undefined]);
  expect(files.fileView).toBeUndefined();
  expect(files.marked).toEqual(landed(4, "head"));
  expect(files.diffWantsFocus).toBe(true);
});

it("closes the peek in the file view as the view closes or the history shows another, and keeps it for the same", async () => {
  const { files, view } = await inFileView();
  core.definitions.mockResolvedValue(ok({ state: "not_set_up" }));
  await files.peekDefinition();

  files.showFileView(view);
  const kept = files.peek?.at.kind;
  files.showFileView(undefined);
  const leftForTheDiff = files.peek;
  files.showFileView(view);
  await files.peekDefinition();
  files.closeFileView();

  expect([kept, leftForTheDiff, files.peek, files.fileView]).toEqual([
    "view",
    undefined,
    undefined,
    undefined,
  ]);
  // Each peek that closed had its lookup cancelled, as the core may watch a server's index for it.
  expect(core.cancelDefinitions.mock.calls).toEqual([[ticketOf(0)], [ticketOf(1)], [ticketOf(2)]]);
});

it("asks nothing from the file view with no word picked there, though the diff has one", async () => {
  const { files, view } = await inFileView();
  view.code.pick = undefined;

  await files.peekDefinition();
  await files.goToDefinition();

  expect(core.definitions).toHaveBeenCalledOnce();
  expect(files.peek).toBeUndefined();
});

it("says it can't look up from a file view at a commit the PR has moved on from, and asks nothing", async () => {
  const { files, view } = await inFileView();
  core.pullRequestFiles.mockResolvedValue(ok(ready("def", picking.length, [diffFile("a.py", 0)], "rebased")));
  await files.ask();
  vi.useFakeTimers();

  await files.goToDefinition();
  const said = files.notice;
  vi.advanceTimersByTime(NOTICE_MS);

  expect(files.fileView).toBe(view);
  expect(said).toBe("The PR has moved on from base, so Tsugiki can't go to definitions from it.");
  expect(files.notice).toBeUndefined();
  expect(core.definitions).toHaveBeenCalledOnce();
});

it("looks up from a file view at the PR's head at the head", async () => {
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("Lib/forms.py", "head", 3)));
  const renamed = diffFile("Lib/forms.py", picking.length, {
    old_path: "Lib/shapes.py",
    change: { kind: "lines", added: 0, removed: 0 },
  });
  const files = await pickable("head", [renamed]);
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.goToDefinition();
  const view = files.fileView;
  if (view === undefined) throw new Error("no file view opened");
  view.code.pick = { line: 5, word: "area", start: 4, end: 8, caret: 4 };
  core.definitions.mockResolvedValueOnce(ok({ state: "not_set_up" }));

  await files.peekDefinition();

  expect(core.definitions.mock.calls[1]?.[0]).toEqual(lookupOf("head", "Lib/forms.py", 5, 4, "head"));
  expect(files.peek).toMatchObject({ at: { kind: "view", view, line: 5 }, side: "head", commit: "head" });
});

it("lets a lookup from the file view go nowhere once the PR leaves the Detail pane", async () => {
  const moved = vi.fn();
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("Lib/shapes.py", "base", 3)));
  core.pullRequestRows.mockResolvedValue(ok(picking));
  core.pullRequestFiles.mockResolvedValue(ok(ready("abc", picking.length, [diffFile("a.py", 0)])));
  const files = bareFiles(11, timer(), undefined, "all", moved);
  await files.load();
  files.need(0, picking.length - 1);
  await vi.waitFor(() => {
    expect(files.row(4)).toBeDefined();
  });
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  await files.goToDefinition();
  const view = files.fileView;
  if (view === undefined) throw new Error("no file view opened");
  view.code.pick = { line: 5, word: "area", start: 4, end: 8, caret: 4 };
  const answer = heldLookup();

  const going = files.goToDefinition();
  files.stop();
  answer(hitsFound(hitAt("a.py", "head", 9)));
  await going;

  expect(moved.mock.calls).toEqual([
    [
      {
        kind: "jump",
        from: expect.objectContaining({ kind: "diff" }),
        to: expect.objectContaining({ kind: "file", view }),
      },
    ],
  ]);
  expect(files.fileView).toBe(view);
  expect(core.pullRequestRow).not.toHaveBeenCalled();
  expect(core.cancelDefinitions.mock.calls).toEqual([[ticketOf(0)], [ticketOf(1)]]);
});

/** The ends of the diff `ready` gives at the head `abc`, which a search's match names. */
const MATCHED = { base: "base", head: "abc" };

it("opens a match the rail's Search found in a file the PR changes at its line at the head, and focuses the diff", async () => {
  core.pullRequestRow.mockResolvedValue(inRow(4));
  const files = await pickable();

  await files.openMatch("a.py", 9, MATCHED);

  expect(core.pullRequestRow.mock.calls).toEqual([[lineOf("a.py", "head", 9)]]);
  expect(files.jump).toEqual({ row: 4 });
  expect(files.marked).toEqual(landed(4, "head"));
  expect(files.picked).toBeUndefined();
  expect(files.diffWantsFocus).toBe(true);
  expect(files.fileView).toBeUndefined();
});

it("closes the file view to open a match in a file the PR changes, and opens the lines around a hidden one", async () => {
  const { files } = await inFileView();
  core.pullRequestRow.mockResolvedValue(gapHides(3));
  core.pullRequestLines.mockImplementation(({ start, end }) => Promise.resolve(ok(headLines(start, end))));

  await files.openMatch("a.py", 3, MATCHED);

  expect(core.pullRequestLines.mock.calls.map(([lines]) => [lines.file, lines.start, lines.end])).toEqual([
    [0, 1, 7],
  ]);
  expect(files.fileView).toBeUndefined();
  expect(files.jump).toEqual({ file: 0, line: 3 });
  expect(files.marked).toEqual({ at: { kind: "hidden", file: 0, head_line: 3 }, side: "head" });
});

it("opens a match in a file the PR doesn't touch in the file view at the base, and one it only renames at the head", async () => {
  const renamed = diffFile("Lib/forms.py", picking.length, {
    old_path: "Lib/shapes.py",
    change: { kind: "lines", added: 0, removed: 0 },
  });
  const files = await pickable("abc", [renamed]);

  await files.openMatch("Lib/os.py", 12, MATCHED);
  const untouched = files.fileView;
  await files.openMatch("Lib/forms.py", 3, MATCHED);

  expect(untouched).toMatchObject({
    place: { kind: "repository", path: "Lib/os.py", side: "base", commit: "base" },
    landing: { line: 12 },
  });
  expect(files.fileView).toMatchObject({
    place: { kind: "repository", path: "Lib/forms.py", side: "head", commit: "abc" },
    landing: { line: 3 },
  });
  expect(core.pullRequestRow).not.toHaveBeenCalled();
});

it("says for a moment that no line shows a match the core can't find, and goes nowhere on a newer diff", async () => {
  core.pullRequestRow.mockResolvedValueOnce(ok(null));
  const files = await pickable();
  await files.openMatch("a.py", 99, MATCHED);
  const said = files.notice;
  const row = Promise.withResolvers<unknown>();
  core.pullRequestRow.mockReturnValueOnce(row.promise);

  const going = files.openMatch("a.py", 9, MATCHED);
  core.pullRequestFiles.mockResolvedValue(ok(ready("def", picking.length, [diffFile("a.py", 0)])));
  await files.ask();
  row.resolve(inRow(4));
  await going;

  expect(said).toBe("No line of the diff shows a.py:99.");
  expect(files.marked).toBeUndefined();
});

it("opens no match before the diff is ready", async () => {
  const files = await loaded();

  await files.openMatch("a.py", 9, MATCHED);

  expect([files.fileView, files.marked]).toEqual([undefined, undefined]);
  expect(core.pullRequestRow).not.toHaveBeenCalled();
});

it("lands on a match in the file view on show when it shows the match's file at that commit, and closes its peek", async () => {
  const files = await pickable();
  await files.openMatch("Lib/os.py", 12, MATCHED);
  const view = files.fileView;
  if (view === undefined) throw new Error("no file view opened");
  view.code.pick = { line: 12, word: "path", start: 0, end: 4, caret: 0 };
  core.definitions.mockResolvedValueOnce(ok({ state: "not_set_up" }));
  await files.peekDefinition();
  const peeked = files.peek !== undefined;
  files.viewWantsFocus = false;

  await files.openMatch("Lib/os.py", 40, MATCHED);

  expect(files.fileView).toBe(view);
  expect(view.landing).toEqual({ line: 40 });
  expect(view.code.hasPendingPick).toBe(false);
  expect([peeked, files.peek, files.viewWantsFocus]).toEqual([true, undefined, true]);
});

it("says for a moment that a match the search found in an older diff waits for the search to run again", async () => {
  const files = await pickable();

  await files.openMatch("a.py", 9, { ...MATCHED, head: "older" });
  await files.openMatch("a.py", 9, { ...MATCHED, base: "older" });

  expect(files.notice).toBe("The search ran on an older diff of the PR, and runs again on this one.");
  expect([files.fileView, files.marked]).toEqual([undefined, undefined]);
  expect(core.pullRequestRow).not.toHaveBeenCalled();
});

it("records a single jump move for diff-to-diff, file-to-file, and file-to-diff jumps, and restores spots", async () => {
  const moves: HistoryMove[] = [];
  core.pullRequestRows.mockResolvedValue(ok(picking));
  core.pullRequestFiles.mockResolvedValue(ok(ready("abc", picking.length, [diffFile("a.py", 0)])));
  const choice = new DiffViewChoice();
  const files = bareFiles(11, timer(), choice, "all", (move) => moves.push(move));
  await files.load();
  files.need(0, picking.length - 1);
  await vi.waitFor(() => {
    expect(files.row(4)).toBeDefined();
  });

  // Live diff scroll reader + detach + stale detach.
  let diffTop = 80;
  const detachFirst = files.attachDiffScroll(() => diffTop);
  expect(files.diffScrollTop).toBe(80);
  diffTop = 140;
  expect(files.diffScrollTop).toBe(140);
  let secondTop = 180;
  const detachSecond = files.attachDiffScroll(() => secondTop);
  detachFirst();
  expect(files.diffScrollTop).toBe(180);
  secondTop = 210;
  detachSecond();
  expect(files.diffScrollTop).toBe(210);
  files.noteDiffScroll(120);

  // Diff -> diff jump (with resolved pick).
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("a.py", "head", 9)));
  core.pullRequestRow.mockResolvedValueOnce(inRow(4));
  await files.goToDefinition();
  expect(moves).toHaveLength(1);
  const diffJump = moves[0];
  expect(diffJump).toMatchObject({
    kind: "jump",
    from: { kind: "diff", spot: { path: "a.py", line: 8, scrollTop: 120 } },
    to: { kind: "diff", spot: { path: "a.py", line: 9, at: { kind: "row", row: 4 } } },
  });
  expect(files.picked).toMatchObject({ word: "return", line: 9 });

  // Diff -> file view -> same file view -> diff (each a single jump move).
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("Lib/shapes.py", "base", 3)));
  await files.goToDefinition();
  const view = files.fileView;
  if (view === undefined) throw new Error("expected file view");
  view.code.pick = { line: 3, word: "area", start: 4, end: 8, caret: 5 };
  view.code.scrollTop = 60;
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("Lib/shapes.py", "base", 40)));
  await files.goToDefinition();
  expect(moves).toHaveLength(3);
  expect(moves[2]).toMatchObject({
    kind: "jump",
    from: { kind: "file", view, spot: { line: 3, scrollTop: 60 } },
    to: { kind: "file", view, spot: { line: 40, caret: { kind: "column", column: 4 } } },
  });

  // Back to diff from file view counts as one move (no intermediate closeFileView move).
  view.code.pick = { line: 40, word: "bar", start: 0, end: 3, caret: 1 };
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("a.py", "base", 2)));
  core.pullRequestRow.mockResolvedValueOnce(gapHides(3));
  core.pullRequestLines.mockImplementation(({ start, end }) => Promise.resolve(ok(headLines(start, end))));
  await files.goToDefinition();
  expect(moves).toHaveLength(4);
  expect(moves[3]).toMatchObject({
    kind: "jump",
    from: { kind: "file", view, spot: { line: 40 } },
    to: { kind: "diff", spot: { path: "a.py", line: 2, at: { kind: "line", file: 0, line: 3 } } },
  });

  // Restoring a file-view spot sets landing, caret, scroll and focus, and closes an open peek.
  const fileSpot = {
    line: 3,
    caret: { kind: "pick" as const, pick: { line: 3, word: "area", start: 4, end: 8, caret: 5 } },
    scrollTop: 60,
  };
  files.showFileView(view, fileSpot);
  expect([files.fileView, view.landing, view.code.scrollTop, files.viewWantsFocus]).toEqual([
    view,
    { line: 3 },
    60,
    true,
  ]);

  // Snapshot updates file-view spot (including when scrollTop/pick are unset) and ignores mismatched views.
  const pr = { number: 11, kind: "pull_request" as const, issue: undefined };
  const filePlace: HistoryPlace = { kind: "file", line: pr, view, spot: { ...fileSpot } };
  view.code.scrollTop = undefined;
  view.code.dropPick();
  files.snapshotPlace(filePlace);
  expect(filePlace.spot).toEqual(fileSpot);
  view.code.scrollTop = 95;
  view.code.pick = { line: 5, word: "next", start: 0, end: 4, caret: 2 };
  files.snapshotPlace(filePlace);
  expect(filePlace.spot).toMatchObject({
    line: 5,
    scrollTop: 95,
    caret: { kind: "pick", pick: view.code.pick },
  });
  const otherPlace: HistoryPlace = { kind: "file", line: pr, view: new FileView(view.place, 1, view.code) };
  files.snapshotPlace(otherPlace);
  files.snapshotPlace(pr);

  // Restoring a diff spot (both exact scrollTop and mode-mismatch fallback, plus side-by-side column caret).
  if (diffJump?.kind !== "jump" || diffJump.from.kind !== "diff") throw new Error("expected diff jump");
  files.restoreDiff(diffJump.from.spot);
  expect([files.fileView, files.jump, files.picked?.word, files.diffWantsFocus]).toEqual([
    undefined,
    { scrollTop: 120 },
    "area",
    true,
  ]);
  const diffPlace: HistoryPlace = { kind: "diff", line: pr, spot: { ...diffJump.from.spot } };
  files.noteDiffScroll(240);
  files.snapshotPlace(diffPlace);
  expect(diffPlace.spot).toMatchObject({ scrollTop: 240, line: 8, path: "a.py" });
  files.dropPick();
  files.noteDiffScroll(260);
  files.snapshotPlace(diffPlace);
  expect(diffPlace.spot).toMatchObject({ scrollTop: 260, line: 8, path: "a.py" });

  // Snapshot skips diff spot when diffKey mismatches or fileView is open.
  const staleSpot: DiffSpot = { ...diffJump.from.spot, diff: "other..diff" };
  const stalePlace: HistoryPlace = { kind: "diff", line: pr, spot: staleSpot };
  files.snapshotPlace(stalePlace);
  expect(staleSpot.scrollTop).toBe(120);

  // Mode mismatch falls back to jumping to the row or expanded line, and side-by-side column caret works.
  choice.toggle();
  files.showMode("one");
  files.restoreDiff({
    ...diffJump.from.spot,
    side: "base",
    caret: { kind: "column", column: 11 },
    scrollTop: 120,
    mode: "all",
  });
  expect([files.jump, files.picked]).toEqual([{ row: 2 }, expect.objectContaining({ column: "left" })]);
  files.restoreDiff({
    ...diffJump.from.spot,
    side: "head",
    at: { kind: "line", file: 0, line: 3 },
    caret: { kind: "column", column: 0 },
    scrollTop: undefined,
    mode: "one",
  });
  expect([files.jump, files.picked]).toEqual([
    { file: 0, line: 3 },
    expect.objectContaining({ column: "right", word: "line" }),
  ]);

  // Stale diff restore still hands focus to the diff without jumping.
  files.jump = undefined;
  files.diffWantsFocus = false;
  files.restoreDiff(staleSpot);
  expect([files.jump, files.diffWantsFocus]).toEqual([undefined, true]);
});

it("applies a pending diff caret once an unread chunk arrives, and restores diff stops asynchronously", async () => {
  const moves: HistoryMove[] = [];
  const bigRows: DiffRow[] = [
    ...picking,
    ...Array.from({ length: 2 * CHUNK + 10 }, (_, i) => ({
      kind: "added" as const,
      new: 10 + i,
      text: "    return target",
    })),
  ];
  core.pullRequestFiles.mockResolvedValue(ok(ready("abc", bigRows.length, [diffFile("a.py", 0)])));
  core.pullRequestRows.mockImplementation(({ start }) =>
    Promise.resolve(ok(bigRows.slice(start, start + CHUNK))),
  );
  const files = bareFiles(11, timer(), undefined, "all", (move) => moves.push(move));
  await files.load();
  files.need(0, 4);
  await vi.waitFor(() => {
    expect(files.row(2)).toBeDefined();
  });

  // Jump to a row in chunk 2 (past the prefetched chunk 1): caret waits until chunk 2 arrives.
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  const farRow = 2 * CHUNK + 2;
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("a.py", "head", 10 + farRow - picking.length)));
  core.pullRequestRow.mockResolvedValueOnce(inRow(farRow));
  await files.goToDefinition();
  expect(files.picked).toBeUndefined();
  expect(moves[0]).toMatchObject({
    kind: "jump",
    to: { kind: "diff", spot: { caret: { kind: "column", column: 4 } } },
  });

  // Loading chunk 2 places the pending caret.
  files.need(farRow, farRow);
  await vi.waitFor(() => {
    expect(files.picked).toMatchObject({ at: { kind: "row", row: farRow }, word: "return" });
  });

  // Restoring a diff stop before the diff loads applies it once ask() returns ready.
  const fresh = bareFiles(11, timer());
  const hiddenSpot: DiffSpot = {
    diff: "base..abc",
    file: 0,
    path: "a.py",
    line: 2,
    at: { kind: "line", file: 0, line: 3 },
    side: "head",
    caret: { kind: "column", column: 0 },
    scrollTop: undefined,
    mode: "all",
  };
  core.pullRequestLines.mockImplementation(({ start, end }) => Promise.resolve(ok(headLines(start, end))));
  fresh.restoreDiff(hiddenSpot);
  await fresh.load();
  await vi.waitFor(() => {
    expect(fresh.jump).toEqual({ file: 0, line: 3 });
  });
  expect(fresh.picked?.word).toBe("line");

  // Restoring a hidden-line stop that gets superseded before lines arrive drops the stale restore.
  let sendLines: (answer: unknown) => void = () => {};
  core.pullRequestLines.mockReturnValueOnce(new Promise((resolve) => (sendLines = resolve)));
  const otherHidden: DiffSpot = { ...hiddenSpot, at: { kind: "line", file: 0, line: 50 }, line: 50 };
  fresh.restoreDiff(otherHidden);
  fresh.showFileView(undefined);
  sendLines(ok(headLines(47, 54)));
  await nextTask();
  expect(fresh.jump).toEqual({ file: 0, line: 3 });

  // Open a diff hit from peek after dropping diff pick records no history move.
  moves.length = 0;
  files.pickWord({ kind: "row", row: farRow }, null, 6, false);
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("a.py", "head", 10 + farRow - picking.length)));
  core.pullRequestRow.mockResolvedValueOnce(inRow(farRow));
  await files.peekDefinition();
  files.dropPick();
  await files.openHit();
  expect(moves).toEqual([]);

  // Open from peek after dropping diff pick still opens a file view via file history move.
  moves.length = 0;
  files.pickWord({ kind: "row", row: farRow }, null, 6, false);
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("Lib/shapes.py", "base", 3)));
  await files.peekDefinition();
  files.dropPick();
  await files.openHit();
  expect(moves).toEqual([{ kind: "file", view: files.fileView }]);
  // And from a file view with no pick (dropped while peek was open), source still captures the file view.
  const openView = files.fileView;
  if (openView === undefined) throw new Error("expected view");
  openView.code.pick = { line: 3, word: "x", start: 0, end: 1, caret: 0 };
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("Lib/other.py", "base", 9)));
  await files.peekDefinition();
  openView.code.dropPick();
  await files.openHit();
  expect(moves[1]).toMatchObject({
    kind: "jump",
    from: { kind: "file", view: openView, spot: { line: 3, caret: undefined } },
    to: { kind: "file", spot: { line: 9 } },
  });
});

it("highlights other occurrences at the picked row's revision across unified, split, context, and expanded lines", async () => {
  const renamedRows: DiffRow[] = [
    { kind: "file", path: "new.py", old_path: "old.py", change: { kind: "lines", added: 1, removed: 1 } },
    { kind: "hunk", text: "@@ -10,3 +12,3 @@" },
    { kind: "context", old: 10, new: 12, text: "i = 1" },
    { kind: "removed", old: 11, text: "return i" },
    { kind: "added", new: 13, text: "return i + 1" },
    { kind: "file", path: "other.py", old_path: null, change: { kind: "lines", added: 1, removed: 0 } },
    { kind: "hunk", text: "@@ -1,0 +1,1 @@" },
    { kind: "added", new: 1, text: "i = 99" },
  ];
  const file0 = diffFile("new.py", 0, {
    old_path: "old.py",
    gaps: [{ row: 1, old: 1, new: 1, lines: 9 }],
  });
  const file1 = diffFile("other.py", 5);
  core.pullRequestFiles.mockResolvedValue(ok(ready("head-1", renamedRows.length, [file0, file1], "base-1")));
  core.pullRequestRows.mockResolvedValue(ok(renamedRows));
  const files = bareFiles(11);
  await files.load();
  files.need(0, 7);
  await vi.waitFor(() => {
    expect(files.row(4)).toBeDefined();
  });

  // Picking a removed row asks at `base` using the renamed file's old path, without cancelling definitions.
  core.documentHighlights.mockResolvedValueOnce(
    ok([
      { line: 8, start: 0, end: 1 },
      { line: 10, start: 0, end: 1 },
      { line: 11, start: 7, end: 8 },
    ]),
  );
  files.pickWord({ kind: "row", row: 3 }, "left", 7, false);
  expect(core.cancelDefinitions).not.toHaveBeenCalled();
  expect(core.documentHighlights).toHaveBeenLastCalledWith(
    expect.objectContaining({
      base: "base-1",
      head: "head-1",
      path: "old.py",
      side: "base",
      line: 11,
      column: 7,
    }),
  );
  await vi.waitFor(() => {
    expect(files.occurrencesIn({ kind: "row", row: 2 }, null)).toEqual([{ start: 0, end: 1 }]);
  });
  // Unified: removed + context + expanded lines map via base line; added and other files stay plain.
  expect(files.occurrencesIn({ kind: "row", row: 3 }, null)).toEqual([{ start: 7, end: 8 }]);
  expect(files.occurrencesIn({ kind: "row", row: 4 }, null)).toEqual([]);
  expect(files.occurrencesIn({ kind: "row", row: 7 }, null)).toEqual([]);
  expect(files.occurrencesIn({ kind: "line", file: 0, line: 10 }, null, 8)).toEqual([{ start: 0, end: 1 }]);
  expect(files.occurrencesIn({ kind: "line", file: 1, line: 10 }, null, 8)).toEqual([]);
  // Split: base matches land on the left half only (removed, context left, expanded left).
  expect(files.occurrencesIn({ kind: "row", row: 3 }, "left")).toEqual([{ start: 7, end: 8 }]);
  expect(files.occurrencesIn({ kind: "row", row: 2 }, "left")).toEqual([{ start: 0, end: 1 }]);
  expect(files.occurrencesIn({ kind: "row", row: 2 }, "right")).toEqual([]);
  expect(files.occurrencesIn({ kind: "row", row: 4 }, "right")).toEqual([]);
  expect(files.occurrencesIn({ kind: "line", file: 0, line: 10 }, "left", 8)).toEqual([{ start: 0, end: 1 }]);
  expect(files.occurrencesIn({ kind: "line", file: 0, line: 10 }, "right", 8)).toEqual([]);

  // Picking an added row asks at `head` with the new path; occurrences map to head rows and split right.
  core.documentHighlights.mockResolvedValueOnce(
    ok([
      { line: 5, start: 2, end: 3 },
      { line: 12, start: 0, end: 1 },
      { line: 13, start: 7, end: 8 },
    ]),
  );
  files.pickWord({ kind: "row", row: 4 }, "right", 7, false);
  expect(core.documentHighlights).toHaveBeenLastCalledWith(
    expect.objectContaining({
      path: "new.py",
      side: "head",
      line: 13,
      column: 7,
    }),
  );
  await vi.waitFor(() => {
    expect(files.occurrencesIn({ kind: "row", row: 2 }, null)).toEqual([{ start: 0, end: 1 }]);
  });
  expect(files.occurrencesIn({ kind: "row", row: 3 }, null)).toEqual([]);
  expect(files.occurrencesIn({ kind: "row", row: 4 }, null)).toEqual([{ start: 7, end: 8 }]);
  expect(files.occurrencesIn({ kind: "row", row: 2 }, "left")).toEqual([]);
  expect(files.occurrencesIn({ kind: "row", row: 2 }, "right")).toEqual([{ start: 0, end: 1 }]);
  expect(files.occurrencesIn({ kind: "line", file: 0, line: 5 }, "left", 3)).toEqual([]);
  expect(files.occurrencesIn({ kind: "line", file: 0, line: 5 }, "right", 3)).toEqual([{ start: 2, end: 3 }]);
  // Non-code rows and lines without matches return no occurrences.
  expect(files.occurrencesIn({ kind: "row", row: 1 }, null)).toEqual([]);
  expect(files.occurrencesIn({ kind: "line", file: 0, line: 99 }, null, 99)).toEqual([]);

  // Double-click on the same word keeps existing highlights without re-asking.
  const callsBeforeSelect = core.documentHighlights.mock.calls.length;
  files.pickWord({ kind: "row", row: 4 }, "right", 7, true);
  expect(core.documentHighlights).toHaveBeenCalledTimes(callsBeforeSelect);
  expect(files.occurrencesIn({ kind: "row", row: 2 }, null)).toEqual([{ start: 0, end: 1 }]);

  // Superseding a pending highlight cancels the old ticket and drops its late reply.
  let resolveOld: (value: unknown) => void = () => {};
  core.documentHighlights.mockReturnValueOnce(new Promise((resolve) => (resolveOld = resolve)));
  files.pickWord({ kind: "row", row: 2 }, null, 0, false);
  const oldTicket = core.documentHighlights.mock.calls.at(-1)?.[0]?.ticket;
  expect(files.occurrencesIn({ kind: "row", row: 2 }, null)).toEqual([]);
  files.dropPick();
  expect(core.cancelHighlights).toHaveBeenCalledWith(oldTicket);
  resolveOld(ok([{ line: 12, start: 0, end: 1 }]));
  await nextTask();
  expect(files.occurrencesIn({ kind: "row", row: 2 }, null)).toEqual([]);

  // A newer diff clears diff highlights and cancels pending requests.
  let resolveBeforeNewDiff: (value: unknown) => void = () => {};
  core.documentHighlights.mockReturnValueOnce(new Promise((resolve) => (resolveBeforeNewDiff = resolve)));
  files.pickWord({ kind: "row", row: 4 }, null, 7, false);
  const beforeNewDiffTicket = core.documentHighlights.mock.calls.at(-1)?.[0]?.ticket;
  core.pullRequestFiles.mockResolvedValueOnce(
    ok(ready("head-2", renamedRows.length, [file0, file1], "base-1")),
  );
  await files.ask();
  expect(core.cancelHighlights).toHaveBeenCalledWith(beforeNewDiffTicket);
  resolveBeforeNewDiff(ok([{ line: 13, start: 7, end: 8 }]));
  await nextTask();
  expect(files.occurrencesIn({ kind: "row", row: 4 }, null)).toEqual([]);

  // A file view whose diff stops being ready asks no highlights.
  await files.openMatch("Lib/shapes.py", 3, { base: "base-1", head: "head-2" });
  const opened = files.fileView;
  expect(opened).toBeDefined();
  core.pullRequestFiles.mockResolvedValueOnce(ok({ state: "fetching" }));
  await files.ask();
  const beforeUnready = core.documentHighlights.mock.calls.length;
  opened?.code.refreshHighlights();
  expect(core.documentHighlights).toHaveBeenCalledTimes(beforeUnready);
});

it("picks the destination word on the matching diff side, and skips unverified base hits on expanded rows", async () => {
  const moves: HistoryMove[] = [];
  const choice = new DiffViewChoice();
  choice.toggle();
  core.pullRequestRows.mockResolvedValue(ok(picking));
  core.pullRequestFiles.mockResolvedValue(ok(ready("abc", picking.length, [diffFile("a.py", 0)])));
  const files = bareFiles(11, timer(), choice, "all", (move) => moves.push(move));
  await files.load();
  files.need(0, picking.length - 1);
  await vi.waitFor(() => {
    expect(files.row(4)).toBeDefined();
  });

  // Base hit on a removed row picks on the left side at the hit's UTF-16 column, and F12 follows it.
  files.pickWord({ kind: "row", row: 2 }, "right", 4, false);
  core.definitions.mockResolvedValueOnce(
    hitsFound({
      place: { kind: "repository", path: "a.py", side: "base", commit: "base" },
      line: 8,
      column: 11,
      text: "    return width * 2",
    }),
  );
  core.pullRequestRow.mockResolvedValueOnce(inRow(3));
  await files.goToDefinition();
  expect(files.picked).toMatchObject({
    at: { kind: "row", row: 3 },
    column: "left",
    side: "base",
    line: 8,
    word: "width",
    caret: 11,
  });
  expect(files.marked).toEqual(landed(3, "base"));

  // Pressing F12 again uses the landed word without an intervening click.
  core.definitions.mockResolvedValueOnce(
    hitsFound({
      place: { kind: "repository", path: "a.py", side: "head", commit: "abc" },
      line: 9,
      column: 11,
      text: "    return width ** 2",
    }),
  );
  core.pullRequestRow.mockResolvedValueOnce(inRow(4));
  await files.goToDefinition();
  expect(core.definitions.mock.calls[1]?.[0]).toEqual(lookupOf("base", "a.py", 8, 11));
  expect(files.picked).toMatchObject({
    at: { kind: "row", row: 4 },
    column: "right",
    side: "head",
    line: 9,
    word: "width",
    caret: 11,
  });

  // Base hit on an expanded diff row whose displayed head text differs has no verified column mapping:
  // it drops the old pick, marks the line alone, and saves no caret in history.
  core.definitions.mockResolvedValueOnce(
    hitsFound({
      place: { kind: "repository", path: "a.py", side: "base", commit: "base" },
      line: 2,
      column: 4,
      text: "def old_name(width):",
    }),
  );
  core.pullRequestRow.mockResolvedValueOnce(gapHides(3));
  core.pullRequestLines.mockImplementationOnce(({ start, end }) =>
    Promise.resolve(
      ok(
        Array.from({ length: end - start }, (_, at) => ({
          text: start + at === 3 ? "def new_name(width):" : `line ${String(start + at)}`,
          spans: [],
        })),
      ),
    ),
  );
  await files.goToDefinition();
  expect(files.marked).toEqual({ at: { kind: "hidden", file: 0, head_line: 3 }, side: "base" });
  expect(files.picked).toBeUndefined();
  const unverifiedMove = moves.at(-1);
  expect(unverifiedMove).toMatchObject({
    kind: "jump",
    to: { kind: "diff", spot: { caret: undefined } },
  });
  // Restoring that diff stop keeps no pick instead of picking an unverified word.
  if (unverifiedMove?.kind !== "jump" || unverifiedMove.to.kind !== "diff") {
    throw new Error("expected diff jump");
  }
  files.pickWord({ kind: "row", row: 4 }, "right", 11, false);
  files.restoreDiff(unverifiedMove.to.spot);
  expect(files.picked).toBeUndefined();

  // Base hit on an expanded diff row whose displayed head text matches picks the word on the base side.
  files.pickWord({ kind: "row", row: 4 }, "right", 11, false);
  core.definitions.mockResolvedValueOnce(
    hitsFound({
      place: { kind: "repository", path: "a.py", side: "base", commit: "base" },
      line: 10,
      column: 4,
      text: "def shared_helper():",
    }),
  );
  core.pullRequestRow.mockResolvedValueOnce(gapHides(12));
  core.pullRequestLines.mockImplementationOnce(({ start, end }) =>
    Promise.resolve(
      ok(
        Array.from({ length: end - start }, (_, at) => ({
          text: start + at === 12 ? "def shared_helper():" : `line ${String(start + at)}`,
          spans: [],
        })),
      ),
    ),
  );
  await files.goToDefinition();
  expect(files.picked).toMatchObject({
    at: { kind: "line", file: 0, line: 12 },
    column: "left",
    word: "shared_helper",
    caret: 4,
  });

  // A hit at a column with no word, on a context row, or on a row that doesn't show its side.
  core.definitions.mockResolvedValueOnce(
    hitsFound({
      place: { kind: "repository", path: "a.py", side: "base", commit: "base" },
      line: 7,
      column: 4,
      text: "def area(width):",
    }),
  );
  core.pullRequestRow.mockResolvedValueOnce(inRow(2));
  await files.goToDefinition();
  expect(files.picked).toMatchObject({
    at: { kind: "row", row: 2 },
    column: "left",
    word: "area",
    caret: 4,
  });

  core.definitions.mockResolvedValueOnce(
    hitsFound({
      place: { kind: "repository", path: "a.py", side: "head", commit: "abc" },
      line: 9,
      column: 1,
      text: "    return width ** 2",
    }),
  );
  core.pullRequestRow.mockResolvedValueOnce(inRow(4));
  await files.goToDefinition();
  expect(files.marked).toEqual(landed(4, "head"));
  expect(files.picked).toBeUndefined();

  files.pickWord({ kind: "row", row: 4 }, "right", 11, false);
  core.definitions.mockResolvedValueOnce(
    hitsFound({
      place: { kind: "repository", path: "a.py", side: "base", commit: "base" },
      line: 9,
      column: 4,
      text: "    return width ** 2",
    }),
  );
  core.pullRequestRow.mockResolvedValueOnce(inRow(4));
  await files.goToDefinition();
  expect(files.marked).toEqual(landed(4, "base"));
  expect(files.picked).toBeUndefined();
});

it("clears a pending diff pick on navigation away, newer landing, search match, or user pick", async () => {
  const bigRows: DiffRow[] = [
    ...picking,
    ...Array.from({ length: 2 * CHUNK + 10 }, (_, i) => ({
      kind: "added" as const,
      new: 10 + i,
      text: "    return target",
    })),
  ];
  const farRow = 2 * CHUNK + 2;
  const openBig = async () => {
    const choice = new DiffViewChoice();
    core.pullRequestFiles.mockResolvedValue(
      ok({
        ...ready("abc", bigRows.length, [diffFile("a.py", 0), diffFile("b.py", 2 * CHUNK + 14)]),
        viewed: ["unviewed", "unviewed"],
      }),
    );
    core.pullRequestRows.mockImplementation(({ start }) =>
      Promise.resolve(ok(bigRows.slice(start, start + CHUNK))),
    );
    const files = bareFiles(11, timer(), choice);
    await files.load();
    files.need(0, 4);
    await vi.waitFor(() => {
      expect(files.row(CHUNK)).toBeDefined();
    });
    return { files, choice };
  };
  const jumpToFar = async (files: PrFilesState) => {
    files.pickWord({ kind: "row", row: CHUNK }, null, 11, false);
    core.definitions.mockResolvedValueOnce(hitsFound(hitAt("a.py", "head", 10 + farRow - picking.length)));
    core.pullRequestRow.mockResolvedValueOnce(inRow(farRow));
    await files.goToDefinition();
    expect(files.picked).toBeUndefined();
  };

  // Intervening user pick on a loaded row while chunk 2 is held back wins when chunk 2 arrives.
  const first = await openBig();
  const deliver1 = heldRows();
  await jumpToFar(first.files);
  first.files.need(farRow, farRow);
  first.files.pickWord({ kind: "row", row: CHUNK }, null, 11, false);
  deliver1(ok(bigRows.slice(2 * CHUNK, 3 * CHUNK)));
  await vi.waitFor(() => {
    expect(first.files.row(farRow)).toBeDefined();
  });
  expect(first.files.picked).toMatchObject({ at: { kind: "row", row: CHUNK }, word: "target" });

  // Opening a search match clears a pending pick without picking a word on the matched line.
  const second = await openBig();
  const deliver2 = heldRows();
  await jumpToFar(second.files);
  second.files.need(farRow, farRow);
  core.pullRequestRow.mockResolvedValueOnce(inRow(4));
  await second.files.openMatch("a.py", 9, MATCHED);
  deliver2(ok(bigRows.slice(2 * CHUNK, 3 * CHUNK)));
  await vi.waitFor(() => {
    expect(second.files.row(farRow)).toBeDefined();
  });
  expect(second.files.picked).toBeUndefined();
  expect(second.files.marked).toEqual(landed(4, "head"));

  // Toggling side-by-side while chunk 2 is loading picks on the matching right half once chunk 2 arrives.
  const third = await openBig();
  const deliver3 = heldRows();
  await jumpToFar(third.files);
  third.files.need(farRow, farRow);
  third.choice.toggle();
  deliver3(ok(bigRows.slice(2 * CHUNK, 3 * CHUNK)));
  await vi.waitFor(() => {
    expect(third.files.picked).toMatchObject({
      at: { kind: "row", row: farRow },
      column: "right",
      word: "return",
    });
  });

  // Collapsing the file that holds the pending pick clears it before its chunk arrives.
  const fourth = await openBig();
  const deliver4 = heldRows();
  await jumpToFar(fourth.files);
  fourth.files.need(farRow, farRow);
  fourth.files.toggle(0);
  deliver4(ok(bigRows.slice(2 * CHUNK, 3 * CHUNK)));
  await nextTask();
  expect(fourth.files.picked).toBeUndefined();

  // A pending diff pick whose arriving chunk's row doesn't show its side leaves no pick.
  const fifth = await openBig();
  const deliver5 = heldRows();
  fifth.files.pickWord({ kind: "row", row: CHUNK }, null, 11, false);
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("a.py", "base", 10 + farRow - picking.length)));
  core.pullRequestRow.mockResolvedValueOnce(inRow(farRow));
  await fifth.files.goToDefinition();
  fifth.files.need(farRow, farRow);
  deliver5(ok(bigRows.slice(2 * CHUNK, 3 * CHUNK)));
  await vi.waitFor(() => {
    expect(fifth.files.row(farRow)).toBeDefined();
  });
  expect(fifth.files.picked).toBeUndefined();

  // Marking Viewed collapses the file that holds the pending pick and clears it before its chunk arrives.
  const sixth = await openBig();
  const deliver6 = heldRows();
  await jumpToFar(sixth.files);
  sixth.files.need(farRow, farRow);
  sixth.files.toggleViewed(0);
  deliver6(ok(bigRows.slice(2 * CHUNK, 3 * CHUNK)));
  await nextTask();
  expect(sixth.files.picked).toBeUndefined();
});

it("picks a file view's destination word when its chunk loads, unless superseded by a click or navigation", async () => {
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);

  // Jump into a new file view: pick waits on chunk 0, then picks `area`.
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("Lib/shapes.py", "base", 3)));
  await files.goToDefinition();
  const view = files.fileView;
  if (view === undefined) throw new Error("expected file view");
  expect(view.code.hasPendingPick).toBe(true);
  expect(view.code.pick).toBeUndefined();

  // Opening a hit from Definition peek into a new file view also picks at its column once loaded.
  files.closeFileView();
  expect(view.code.hasPendingPick).toBe(false);
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  core.definitions.mockResolvedValueOnce(
    hitsFound(hitAt("Lib/shapes.py", "base", 3), hitAt("Lib/other.py", "base", 12)),
  );
  await files.goToDefinition();
  files.showHit(1);
  await files.openHit();
  const fromPeek = files.fileView;
  if (fromPeek === undefined) throw new Error("expected file view from peek");
  expect(fromPeek.place.path).toBe("Lib/other.py");
  expect(fromPeek.code.hasPendingPick).toBe(true);

  // Cancelling pending pick (as when switching away from the Files tab) drops it.
  files.cancelPendingPick();
  expect(fromPeek.code.hasPendingPick).toBe(false);

  // Landing in a file view on an already-loaded line with no word at the column records no caret.
  const moves: HistoryMove[] = [];
  core.pullRequestRows.mockResolvedValue(ok(picking));
  core.pullRequestFiles.mockResolvedValue(ok(ready("abc", picking.length, [diffFile("a.py", 0)])));
  const tracked = bareFiles(11, timer(), undefined, "all", (m) => moves.push(m));
  await tracked.load();
  tracked.need(0, picking.length - 1);
  await vi.waitFor(() => {
    expect(tracked.row(2)).toBeDefined();
  });
  tracked.pickWord({ kind: "row", row: 2 }, null, 6, false);
  core.definitions.mockResolvedValueOnce(hitsFound(hitAt("Lib/shapes.py", "base", 1)));
  await tracked.goToDefinition();
  const loadedView = tracked.fileView;
  if (loadedView === undefined) throw new Error("expected file view");
  vi.spyOn(loadedView.code, "line").mockReturnValue("    ");
  loadedView.code.pick = { line: 1, word: "x", start: 0, end: 1, caret: 0 };
  core.definitions.mockResolvedValueOnce(
    hitsFound({
      place: { kind: "repository", path: "Lib/shapes.py", side: "base", commit: "base" },
      line: 1,
      column: 2,
      text: "    ",
    }),
  );
  await tracked.goToDefinition();
  expect(loadedView.code.pick).toBeUndefined();
  expect(loadedView.code.hasPendingPick).toBe(false);
  expect(moves.at(-1)).toMatchObject({
    kind: "jump",
    to: { kind: "file", spot: { line: 1, caret: undefined } },
  });
});

it("handles keyboard caret movement across unloaded chunks, split pairs, mode switches and history restores (#1240)", async () => {
  // Before the diff is ready, moveCaret does nothing.
  core.pullRequestFiles.mockResolvedValueOnce(ok({ state: "fetching", head: "abc" }));
  const waiting = bareFiles(11, timer());
  await waiting.load();
  expect(waiting.moveCaret("down", { first: 0, last: 10 })).toBe("none");

  // Pending horizontal and vertical caret moves wait for evicted/unloaded chunks and resume once loaded.
  const bigRows: DiffRow[] = [
    { kind: "file", path: "a.py", old_path: null, change: { kind: "lines", added: CHUNK + 5, removed: 0 } },
    { kind: "hunk", text: "@@ -0,0 +1,520 @@" },
    ...Array.from({ length: CHUNK + 5 }, (_, i) => ({
      kind: "added" as const,
      new: i + 1,
      text: `val_${String(i + 1)}`,
    })),
  ];
  let deliverChunk0: (value: unknown) => void = () => {};
  let deliverChunk1: (value: unknown) => void = () => {};
  core.pullRequestRows.mockImplementation(({ start }) => {
    if (start === 0) return new Promise((resolve) => (deliverChunk0 = resolve));
    return new Promise((resolve) => (deliverChunk1 = resolve));
  });
  core.pullRequestFiles.mockResolvedValue(ok(ready("abc", bigRows.length, [diffFile("a.py", 0)])));
  const big = bareFiles(11, timer());
  await big.load();
  big.need(0, 10);
  deliverChunk0(ok(bigRows.slice(0, CHUNK)));
  await vi.waitFor(() => {
    expect(big.row(2)).toBeDefined();
  });

  // Place caret on row 2, scroll far away to evict chunk 0 (by moving to chunk 2? Use 4*CHUNK for eviction).
  expect(big.moveCaret("down", { first: 0, last: 10 })).toBe("moved");
  expect(big.caret).toMatchObject({ at: { kind: "row", row: 2 }, offset: 0 });
  // Move caret to last row of chunk 0 (row CHUNK - 1), then press Down into unloaded chunk 1.
  big.pickWord({ kind: "row", row: CHUNK - 1 }, null, 2, false);
  expect(big.moveCaret("down", { first: CHUNK - 5, last: CHUNK + 5 })).toBe("moved");
  // Chunk 1 hasn't resolved yet; once it arrives, the pending vertical move lands on row CHUNK.
  deliverChunk1(ok(bigRows.slice(CHUNK, 2 * CHUNK)));
  await vi.waitFor(() => {
    expect(big.caret).toMatchObject({ at: { kind: "row", row: CHUNK }, offset: 2, preferred: 2 });
  });
  expect(big.picked).toMatchObject({ word: `val_${String(CHUNK - 1)}`, line: CHUNK - 1 });

  // Reaching the top or bottom code line keeps the caret in place and reveals it.
  big.pickWord({ kind: "row", row: 2 }, null, 1, false);
  big.jump = undefined;
  expect(big.moveCaret("up", { first: 0, last: 10 })).toBe("moved");
  expect(big.caret).toMatchObject({ at: { kind: "row", row: 2 }, offset: 1 });
  expect(big.jump).toEqual({ reveal: 2 });

  // Horizontal move on an evicted chunk fetches that chunk and completes once it arrives.
  const hugeRows: DiffRow[] = [
    { kind: "file", path: "a.py", old_path: null, change: { kind: "lines", added: 4 * CHUNK, removed: 0 } },
    { kind: "hunk", text: "@@ -0,0 +1,2048 @@" },
    ...Array.from({ length: 4 * CHUNK }, (_, i) => ({
      kind: "added" as const,
      new: i + 1,
      text: `sym_${String(i + 1)}`,
    })),
  ];
  let refetchChunk0: (value: unknown) => void = () => {};
  let chunk0Calls = 0;
  core.pullRequestRows.mockImplementation(({ start }) => {
    if (start === 0) {
      chunk0Calls += 1;
      if (chunk0Calls === 1) return Promise.resolve(ok(hugeRows.slice(0, CHUNK)));
      return new Promise((resolve) => (refetchChunk0 = resolve));
    }
    return Promise.resolve(ok(hugeRows.slice(start, start + CHUNK)));
  });
  core.pullRequestFiles.mockResolvedValue(ok(ready("abc", hugeRows.length, [diffFile("a.py", 0)])));
  const huge = bareFiles(11, timer());
  await huge.load();
  huge.need(0, 10);
  await vi.waitFor(() => {
    expect(huge.row(2)).toBeDefined();
  });
  huge.pickWord({ kind: "row", row: 2 }, null, 1, false);
  // Evict chunk 0 by moving need far away.
  huge.need(3 * CHUNK, 3 * CHUNK + 10);
  expect(huge.row(2)).toBeUndefined();
  expect(huge.moveCaret("right", { first: 3 * CHUNK, last: 3 * CHUNK + 10 })).toBe("moved");
  refetchChunk0(ok(hugeRows.slice(0, CHUNK)));
  await vi.waitFor(() => {
    expect(huge.caret).toMatchObject({ at: { kind: "row", row: 2 }, offset: 2, preferred: 2 });
  });

  // Split pairs: initial placement on removed-only, added+removed, added-note + removed, and added-note-only;
  // plus expanded context in split mode, switching unified -> side-by-side, and restoring history spots.
  const splitRows: DiffRow[] = [
    { kind: "file", path: "a.py", old_path: null, change: { kind: "lines", added: 3, removed: 3 } },
    { kind: "hunk", text: "@@ -5,3 +5,4 @@" },
    { kind: "removed", old: 5, text: "only_removed" },
    { kind: "removed", old: 6, text: "left_pair" },
    { kind: "note", text: "\\ No newline at end of file" },
    { kind: "added", new: 5, text: "right_pair" },
    { kind: "note", text: "\\ No newline at end of file" },
    { kind: "added", new: 6, text: "added_two" },
    { kind: "note", text: "\\ No newline at end of file" },
  ];
  core.pullRequestRows.mockResolvedValue(ok(splitRows));
  core.pullRequestLines.mockResolvedValue(ok([{ text: "expanded_split", spans: [] }]));
  core.pullRequestFiles.mockResolvedValue(
    ok(
      ready("abc", splitRows.length, [
        diffFile("a.py", 0, {
          gaps: [{ row: 1, old: 1, new: 1, lines: 4 }],
          pairs: [
            { row: 2, removed: 1, added: 0 },
            { row: 3, removed: 2, added: 2 },
            { row: 7, removed: 0, added: 2 },
          ],
        }),
      ]),
    ),
  );
  const choice = new DiffViewChoice();
  choice.toggle();
  const split = bareFiles(11, timer(), choice);
  await split.load();
  split.need(0, splitRows.length - 1);
  await vi.waitFor(() => {
    expect(split.row(2)).toBeDefined();
  });

  // Initial placement on removed-only pair (place 2) picks left side.
  expect(split.moveCaret("down", { first: 2, last: 2 })).toBe("moved");
  expect(split.caret).toMatchObject({ at: { kind: "row", row: 2 }, column: "left", offset: 0 });
  // Initial placement on pair with both removed and added (place 3) prefers right side.
  split.dropPick();
  expect(split.moveCaret("down", { first: 3, last: 3 })).toBe("moved");
  expect(split.caret).toMatchObject({ at: { kind: "row", row: 5 }, column: "right", offset: 0 });
  // Initial placement on pair with two notes (place 4) and an added-only note (place 6) both skip.
  split.dropPick();
  expect(split.moveCaret("down", { first: 4, last: 4 })).toBe("scroll");
  expect(split.moveCaret("down", { first: 6, last: 6 })).toBe("scroll");
  // Caret on right skips removed-only row 2 when moving up from place 3.
  split.pickWord({ kind: "row", row: 5 }, "right", 1, false);
  expect(split.moveCaret("up", { first: 0, last: 6 })).toBe("moved");
  expect(split.caret).toMatchObject({ at: { kind: "row", row: 5 }, column: "right", offset: 1 });

  // Expanded context in split mode: initial placement chooses right side; vertical move from left stays left.
  split.expandBelow({ file: 0, old: 1, new: 1, lines: 4 });
  await vi.waitFor(() => {
    expect(split.layout.placeOfLine(0, 1)).toBeDefined();
  });
  const expandedPlace = split.layout.placeOfLine(0, 1) as number;
  split.dropPick();
  expect(split.moveCaret("down", { first: expandedPlace, last: expandedPlace })).toBe("moved");
  expect(split.caret).toMatchObject({ at: { kind: "line", file: 0, line: 1 }, column: "right", offset: 0 });
  split.pickWord({ kind: "row", row: 2 }, "left", 1, false);
  expect(split.moveCaret("up", { first: 0, last: 6 })).toBe("moved");
  expect(split.caret).toMatchObject({ at: { kind: "line", file: 0, line: 1 }, column: "left", offset: 1 });

  // Unified pick carried into side-by-side resolves removed -> left and added -> right.
  choice.toggle();
  split.pickWord({ kind: "row", row: 2 }, null, 1, false);
  choice.toggle();
  expect(split.moveCaret("right", { first: 0, last: 6 })).toBe("moved");
  expect(split.caret).toMatchObject({ at: { kind: "row", row: 2 }, column: "left", offset: 2 });
  choice.toggle();
  split.pickWord({ kind: "row", row: 5 }, null, 1, false);
  choice.toggle();
  expect(split.moveCaret("right", { first: 0, last: 6 })).toBe("moved");
  expect(split.caret).toMatchObject({ at: { kind: "row", row: 5 }, column: "right", offset: 2 });
  // Collapsing file 0 removes the caret from the layout, so arrow falls back to scroll when no code shows.
  split.toggle(0);
  expect(split.moveCaret("down", { first: 0, last: 6 })).toBe("scroll");
  split.toggle(0);

  // Restoring a DiffSpot with a double-click pick (caret: null) leaves caret undefined; numeric caret
  // restores it.
  const diffId = "base..abc";
  split.restoreDiff({
    diff: diffId,
    file: 0,
    path: "a.py",
    line: 1,
    at: { kind: "row", row: 5 },
    side: "head",
    caret: {
      kind: "pick",
      pick: {
        at: { kind: "row", row: 5 },
        column: "right",
        file: 0,
        side: "head",
        line: 1,
        word: "right_pair",
        start: 0,
        end: 10,
        caret: null,
      },
    },
    scrollTop: 0,
    mode: "all",
  });
  expect(split.caret).toBeUndefined();
  expect(split.picked).toMatchObject({ word: "right_pair", caret: null });

  // Restoring a numeric pick whose row is unloaded uses pick.caret as preferred column.
  split.restoreDiff({
    diff: diffId,
    file: 0,
    path: "a.py",
    line: 1,
    at: { kind: "row", row: 999 },
    side: "head",
    caret: {
      kind: "pick",
      pick: {
        at: { kind: "row", row: 999 },
        column: "right",
        file: 0,
        side: "head",
        line: 1,
        word: "far",
        start: 3,
        end: 6,
        caret: 4,
      },
    },
    scrollTop: 0,
    mode: "all",
  });
  expect(split.caret).toMatchObject({ at: { kind: "row", row: 999 }, offset: 4, preferred: 4 });

  // Visible double-click pick whose chunk was evicted uses pick.start as preferred column on vertical move.
  huge.pickWord({ kind: "row", row: 2 }, null, 1, true);
  huge.need(3 * CHUNK, 3 * CHUNK + 10);
  expect(huge.row(2)).toBeUndefined();
  expect(huge.moveCaret("down", { first: 0, last: 5 })).toBe("moved");

  // Off-screen pick with no caret starts from the first visible code line instead of the off-screen pick.
  const addedPlace = split.layout.placeOfRow(7) as number;
  split.pickWord({ kind: "row", row: 5 }, "right", 0, true);
  expect(split.caret).toBeUndefined();
  expect(split.moveCaret("down", { first: addedPlace, last: addedPlace })).toBe("moved");
  expect(split.caret).toMatchObject({ at: { kind: "row", row: 7 }, column: "right", offset: 0 });
});

// Composers delegate their fields to the state classes each kind owns, so a write through the tab
// reads back through the tab.
it("reads and writes each composer's open place through the tab", async () => {
  const files = await loaded();

  files.composer = { row: 2, target: newsTarget };
  expect(files.composer).toEqual({ row: 2, target: newsTarget });
  files.composer = undefined;
  expect(files.composer).toBeUndefined();

  files.replyThread = "T1";
  expect(files.replyThread).toBe("T1");
  files.replyThread = undefined;
  expect(files.replyThread).toBeUndefined();

  files.editDraft = { draft: "PRRC_1", original: "Old draft" };
  expect(files.editDraft).toEqual({ draft: "PRRC_1", original: "Old draft" });
  files.editDraft = undefined;
  expect(files.editDraft).toBeUndefined();

  files.editSubmitted = { comment: "PRRC_9", original: "Old text" };
  expect(files.editSubmitted).toEqual({ comment: "PRRC_9", original: "Old text" });
  files.editSubmitted = undefined;
  expect(files.editSubmitted).toBeUndefined();
});

// The peek's notice and going delegate to the peek, which the tab's own say forwards to.
it("says over the diff and takes the words away through the tab", async () => {
  const files = await loaded();
  vi.useFakeTimers();

  files.say("Searching…");
  expect(files.notice).toBe("Searching…");
  files.notice = "Still searching";
  expect(files.notice).toBe("Still searching");
  files.say(undefined);
  expect(files.notice).toBeUndefined();

  files.going = true;
  expect(files.going).toBe(true);
  files.going = false;
  expect(files.going).toBe(false);
});

// A pending caret move asks for the jump that reveals its waiting place, through its host.
it("takes the jump a pending caret move asks for", async () => {
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  // Evict chunk 0 by asking for a far chunk, so Down waits for an unread row.
  files.need(3 * CHUNK, 3 * CHUNK + 9);
  expect(files.moveCaret("down", { first: 0, last: picking.length - 1 })).toBe("moved");
  expect(files.jump).toMatchObject({ reveal: expect.any(Number) });
});

// The strand a read carries names its target through the tab, for the composer that places it.
it("names a stranded draft's target through the tab", async () => {
  const files = await loaded({
    ...readyFiles(3, {
      files: [diffFile("NEWS", 0)],
      unsent: [{ target: strandedGone.target, saved: strandedGone.saved }],
    }),
  });
  const view = files.view;
  if (view?.state !== "ready") throw new Error("expected a ready diff");
  expect(files.targetOfStranded(newThreadKey(strandedGone.target), view)).toEqual(strandedGone.target);
  expect(files.targetOfStranded(newThreadKey(newsTarget), view)).toBeUndefined();
});

// The commits a hit's code checks against are the diff on show's ends.
it("gives a hit's code the ends of the diff on show", async () => {
  const files = await loaded(ready("abc", 3));
  const hit: Hit = {
    place: { kind: "outside", path: "Include/spam.h" },
    line: 3,
    column: 0,
    text: "",
  };
  expect(files.ends()).toEqual({ base: "base", head: "abc" });
  const code = files.hitCode(hit, 0);
  expect(codes).toEqual([code]);
});

// A pending caret move completes through the tab once its chunk arrives.
it("resumes a pending caret move through the tab when its chunk arrives", async () => {
  const files = await pickable();
  files.pickWord({ kind: "row", row: 2 }, null, 6, false);
  // Caret on row 2, then evict chunk 0 by asking for a far chunk, so Down waits for an unread row.
  files.need(3 * CHUNK, 3 * CHUNK + 9);
  expect(files.moveCaret("down", { first: 0, last: picking.length - 1 })).toBe("moved");
  const view = files.view;
  if (view?.state !== "ready") throw new Error("expected a ready diff");
  files.jump = undefined;
  files.resumePendingMove(view, 1);
  expect(files.jump).toBeUndefined();
  files.resumePendingMove(view, 0);
  expect(files.jump).toMatchObject({ reveal: expect.any(Number) });
});

// A destination pick waits for its chunk, then lands through the tab.
it("picks a waiting destination through the tab once its row arrives", async () => {
  const bigRows: DiffRow[] = [
    ...picking,
    ...Array.from({ length: 2 * CHUNK + 10 }, (_, i) => ({
      kind: "added" as const,
      new: 10 + i,
      text: "    return target",
    })),
  ];
  core.pullRequestFiles.mockResolvedValue(ok(ready("abc", bigRows.length, [diffFile("a.py", 0)])));
  core.pullRequestRows.mockImplementation(({ start }) =>
    Promise.resolve(ok(bigRows.slice(start, start + CHUNK))),
  );
  const files = bareFiles(11, timer());
  await files.load();
  files.need(0, 4);
  await vi.waitFor(() => {
    expect(files.row(2)).toBeDefined();
  });

  const farRow = 2 * CHUNK + 2;
  files.pickAt({ kind: "row", row: farRow }, "head", 4);
  expect(files.diffPick.hasPendingPick).toBe(true);

  files.need(farRow, farRow);
  await vi.waitFor(() => {
    expect(files.picked).toMatchObject({ at: { kind: "row", row: farRow }, word: "return" });
  });
  expect(files.diffPick.hasPendingPick).toBe(false);
  expect(core.documentHighlights).toHaveBeenCalled();
});

// An edit opened before the diff comes waits, and forgetting its reveal clears the wait.
it("forgets a waiting submitted-edit reveal through the tab", async () => {
  const files = await loaded({ state: "fetching" });
  files.openSubmittedEdit("PRRC_9", "Old text", false, { thread: "T1" });
  files.submittedEditComposer.forgetEditReveal();

  core.pullRequestFiles.mockResolvedValue(
    ok({
      ...readyFiles(3, { files: [diffFile("a.py", 0, { generated: true })] }),
      threads: { kind: "shown", threads: [{ ...diffThread("T1", 2), resolution: "resolved", comments: [] }] },
    }),
  );
  await files.ask();
  expect(files.jump).toBeUndefined();
});

// Closing an edit whose reveal still waits for the diff forgets the wait, and the peek's closes and
// restores write the tab's jump and focus flags through their hosts.
it("writes the peek's jump and focus flags through the tab", async () => {
  const files = await loaded({ state: "fetching" });
  files.openSubmittedEdit("PRRC_9", "Old text", false, { thread: "T1" });
  files.closeSubmittedEdit();

  core.pullRequestFiles.mockResolvedValue(
    ok({
      ...readyFiles(3, { files: [diffFile("a.py", 0, { generated: true })] }),
      threads: {
        kind: "shown",
        threads: [{ ...diffThread("T1", 2), resolution: "resolved", comments: [] }],
      },
    }),
  );
  await files.ask();
  // The wait stays until its own thread forgets it: forgetting T2 leaves the T1 wait to land.
  const waiting = await loaded({ state: "fetching" });
  waiting.openSubmittedEdit("PRRC_9", "Old text", false, { thread: "T1" });
  waiting.forgetReveal("T2");
  core.pullRequestFiles.mockResolvedValue(
    ok({
      ...readyFiles(3, { files: [diffFile("a.py", 0, { generated: true })] }),
      threads: {
        kind: "shown",
        threads: [{ ...diffThread("T1", 2), resolution: "resolved", comments: [] }],
      },
    }),
  );
  await waiting.ask();
  expect(waiting.jump).toEqual({ id: "T1" });
  expect(files.jump).toBeUndefined();

  const pickableFiles = await pickable();
  pickableFiles.diffWantsFocus = false;
  pickableFiles.closePeek();
  expect(pickableFiles.diffWantsFocus).toBe(true);

  pickableFiles.viewWantsFocus = false;
  await pickableFiles.openMatch("Lib/os.py", 12, MATCHED);
  expect(pickableFiles.fileView).toBeDefined();
  pickableFiles.diffWantsFocus = false;
  pickableFiles.closePeek();
  expect(pickableFiles.viewWantsFocus).toBe(true);
  expect(pickableFiles.diffWantsFocus).toBe(false);

  pickableFiles.diffWantsFocus = false;
  pickableFiles.restoreDiff({
    diff: "other..diff",
    file: 0,
    path: "a.py",
    line: 2,
    at: { kind: "row", row: 2 },
    side: "head",
    caret: undefined,
    scrollTop: undefined,
    mode: "all",
  });
  expect(pickableFiles.diffWantsFocus).toBe(true);
});
