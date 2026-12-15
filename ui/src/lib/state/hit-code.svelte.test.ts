import { beforeEach, expect, it, vi } from "vitest";
import type { DefinitionCode, DefinitionLookup, Hit } from "$lib/data/bindings";
import { fileLines, ok } from "$lib/testing/fixtures";
import { nextTask } from "$lib/testing/helpers";
import { CODE_CHUNK, HitCode } from "./hit-code.svelte";
import { SPANS_WAIT } from "./spans-wait";

const core = vi.hoisted(() => ({
  definitionCode: vi.fn<(code: DefinitionCode) => Promise<unknown>>(),
  definitionSpans: vi.fn<(code: DefinitionCode) => Promise<unknown>>(),
  documentHighlights: vi.fn<(lookup: DefinitionLookup) => Promise<unknown>>(),
  cancelHighlights: vi.fn<(ticket: number) => Promise<void>>(),
}));

vi.mock("$lib/data/bindings", () => ({
  commands: {
    definitionCode: core.definitionCode,
    definitionSpans: core.definitionSpans,
    documentHighlights: core.documentHighlights,
    cancelHighlights: core.cancelHighlights,
  },
}));

/** A file of `count` lines, each its own number. */
const answerFrom = (count: number) => core.definitionCode.mockImplementation(fileLines(count));

const atBase: Hit = {
  place: { kind: "repository", path: "Objects/unicodeobject.c", side: "base", commit: "abc" },
  line: 450,
  column: 0,
  text: "",
};

beforeEach(() => {
  core.definitionCode.mockReset();
  core.definitionSpans.mockReset();
  core.documentHighlights.mockReset();
  core.cancelHighlights.mockReset();
  core.definitionSpans.mockResolvedValue(ok([]));
  core.documentHighlights.mockResolvedValue(ok([]));
  core.cancelHighlights.mockResolvedValue();
});

const keyword = { start: 0, end: 4, highlight: "keyword" as const };

/** Spans for each line `code` asks for: its first word a keyword. */
const keywords = (code: DefinitionCode) => ok(Array.from({ length: code.end - code.start }, () => [keyword]));

it("shows the lines with their spans when the spans come in time", async () => {
  answerFrom(1000);
  core.definitionSpans.mockImplementation((code) => Promise.resolve(keywords(code)));
  const code = new HitCode("python/cpython", atBase, 0);

  code.show(447, 464);
  await vi.waitFor(() => {
    expect(code.line(450)).toBe("line 450");
  });

  expect(code.spans(450)).toEqual([keyword]);
  expect(code.spans(601)).toBeUndefined();
  const file = { kind: "repository", path: "Objects/unicodeobject.c", commit: "abc" };
  expect(core.definitionSpans).toHaveBeenCalledWith({
    repository: "python/cpython",
    file,
    start: 2 * CODE_CHUNK + 1,
    end: 3 * CODE_CHUNK + 1,
  });
});

it("shows the lines plain while the core parses the file, and paints them when the spans come", async () => {
  vi.useFakeTimers();
  answerFrom(1000);
  let parsed: (spans: unknown) => void = () => {};
  core.definitionSpans.mockReturnValue(new Promise((resolve) => (parsed = resolve)));
  const code = new HitCode("python/cpython", atBase, 0);

  code.show(1, 18);
  await vi.advanceTimersByTimeAsync(SPANS_WAIT);
  const plain = [code.line(1), code.spans(1)];
  parsed(ok([[keyword]]));
  await vi.advanceTimersByTimeAsync(0);
  vi.useRealTimers();

  expect(plain).toEqual(["line 1", undefined]);
  expect(code.spans(1)).toEqual([keyword]);
});

it("leaves the lines plain when their spans fail", async () => {
  answerFrom(10);
  core.definitionSpans.mockResolvedValue({ status: "error", error: { message: "git failed" } });
  const failing = new HitCode("python/cpython", atBase, 0);
  core.definitionSpans.mockRejectedValueOnce(new Error("The window lost the core."));
  const lost = new HitCode("python/cpython", atBase, 1);

  lost.show(1, 18);
  failing.show(1, 18);
  await vi.waitFor(() => {
    expect([lost.line(1), failing.line(1)]).toEqual(["line 1", "line 1"]);
  });
  await nextTask();

  expect([lost.spans(1), failing.spans(1)]).toEqual([undefined, undefined]);
});

it("reads the chunks that hold the lines that show, at the hit's commit, once each", async () => {
  answerFrom(1000);
  const code = new HitCode("python/cpython", atBase, 0);

  code.show(447, 464);
  code.show(447, 464);
  await vi.waitFor(() => {
    expect(code.count).toBe(1000);
  });

  const file = { kind: "repository", path: "Objects/unicodeobject.c", commit: "abc" };
  expect(core.definitionCode.mock.calls).toEqual([
    [{ repository: "python/cpython", file, start: 2 * CODE_CHUNK + 1, end: 3 * CODE_CHUNK + 1 }],
  ]);
  expect(code.line(450)).toBe("line 450");
  expect(code.line(401)).toBe("line 401");
  expect(code.line(601)).toBeUndefined();
});

it("reads a chunk across a boundary as two, and none past the file's end", async () => {
  answerFrom(250);
  const code = new HitCode("python/cpython", atBase, 0);

  code.show(190, 210);
  await vi.waitFor(() => {
    expect(code.line(210)).toBe("line 210");
  });
  code.show(240, 900);

  expect(core.definitionCode.mock.calls.map(([asked]) => asked.start)).toEqual([1, 201]);
});

it("reads a file outside the Repository by its path on disk", async () => {
  answerFrom(3);
  const outside: Hit = {
    place: { kind: "outside", path: "C:/ty/builtins.pyi" },
    line: 2,
    column: 4,
    text: "",
  };
  const code = new HitCode("python/cpython", outside, 0);

  code.show(1, 18);
  await vi.waitFor(() => {
    expect(code.count).toBe(3);
  });

  expect(core.definitionCode).toHaveBeenCalledWith({
    repository: "python/cpython",
    file: { kind: "outside", path: "C:/ty/builtins.pyi" },
    start: 1,
    end: CODE_CHUNK + 1,
  });
});

it("says why when the window loses the core", async () => {
  core.definitionCode.mockRejectedValue(new Error("The window lost the core."));
  const code = new HitCode("python/cpython", atBase, 0);

  code.show(1, 18);

  await vi.waitFor(() => {
    expect(code.problem).toBe("Error: The window lost the core.");
  });
});

it("keeps the lines it has when a later chunk fails, and asks for that chunk again", async () => {
  answerFrom(1000);
  const code = new HitCode("python/cpython", atBase, 0);
  code.show(1, 18);
  await vi.waitFor(() => {
    expect(code.line(1)).toBe("line 1");
  });
  core.definitionCode.mockResolvedValueOnce({ status: "error", error: { message: "git failed" } });

  code.show(401, 418);
  await vi.waitFor(() => {
    expect(core.definitionCode).toHaveBeenCalledTimes(2);
  });
  await Promise.resolve();
  code.show(401, 418);

  await vi.waitFor(() => {
    expect(code.line(401)).toBe("line 401");
  });
  expect(code.problem).toBeUndefined();
  expect(code.line(1)).toBe("line 1");
});

it("picks the word at a click on a line it has read, and drops the pick on no word", async () => {
  core.definitionCode.mockResolvedValue(ok({ count: 2, lines: ["x = 1", "def area(width):"] }));
  const code = new HitCode("python/cpython", atBase, 0);
  code.show(1, 2);
  await vi.waitFor(() => {
    expect(code.line(2)).toBe("def area(width):");
  });

  const clicked = code.pickWord(2, 6, false);
  const selected = code.pickWord(2, 10, true);
  // On the `=` of `x = 1`.
  const space = code.pickWord(1, 2, false);
  code.pickWord(2, 6, false);
  const unread = code.pickWord(3, 0, false);

  expect(clicked).toEqual({ line: 2, word: "area", start: 4, end: 8, caret: 6 });
  expect(selected).toEqual({ line: 2, word: "width", start: 9, end: 14, caret: null });
  expect([space, unread, code.pick]).toEqual([undefined, undefined, undefined]);
});

it("says why the file can't be read", async () => {
  core.definitionCode.mockResolvedValue({
    status: "error",
    error: { message: "No language server named x." },
  });
  const code = new HitCode("python/cpython", atBase, 0);

  code.show(1, 18);

  await vi.waitFor(() => {
    expect(code.problem).toBe("No language server named x.");
  });
});

it("reads a file it couldn't read again after a retry, and leaves one it read alone", async () => {
  core.definitionCode.mockResolvedValueOnce({ status: "error", error: { message: "git failed" } });
  const code = new HitCode("python/cpython", atBase, 0);
  code.show(1, 18);
  await vi.waitFor(() => {
    expect(code.problem).toBe("git failed");
  });
  answerFrom(1000);

  code.retry();
  code.show(1, 18);

  expect(code.problem).toBeUndefined();
  await vi.waitFor(() => {
    expect(code.line(1)).toBe("line 1");
  });
  code.retry();
  code.show(1, 18);
  expect(core.definitionCode).toHaveBeenCalledTimes(2);
});

it("places a caret once an unread chunk arrives, unless another pick, drop, cancel or landing supersedes it", async () => {
  core.definitionCode.mockResolvedValue(ok({ count: 2, lines: ["x = 1", "def area(width):"] }));
  const code = new HitCode("python/cpython", atBase, 0);

  // Unread line: waits for chunk 0, then picks `area`.
  expect(code.pickAt(2, 6)).toBeUndefined();
  expect(code.hasPendingPick).toBe(true);
  code.show(1, 2);
  await vi.waitFor(() => {
    expect(code.pick).toEqual({ line: 2, word: "area", start: 4, end: 8, caret: 6 });
  });
  expect(code.hasPendingPick).toBe(false);

  // Already-read line: picks at once and leaves no pending pick, even when no word is there or past EOF.
  expect(code.pickAt(2, 10)).toEqual({ line: 2, word: "width", start: 9, end: 14, caret: 10 });
  expect(code.hasPendingPick).toBe(false);
  expect(code.pickAt(1, 2)).toBeUndefined();
  expect(code.hasPendingPick).toBe(false);
  expect(code.pickAt(99, 0)).toBeUndefined();
  expect(code.hasPendingPick).toBe(false);

  // A drop, cancel or restore clears a pending caret before its chunk arrives.
  const waiting = new HitCode("python/cpython", atBase, 0);
  waiting.pickAt(2, 6);
  waiting.dropPick();
  waiting.show(1, 2);
  await vi.waitFor(() => {
    expect(waiting.line(2)).toBe("def area(width):");
  });
  expect(waiting.pick).toBeUndefined();

  const cancelled = new HitCode("python/cpython", atBase, 0);
  cancelled.pickAt(2, 6);
  cancelled.cancelPendingPick();
  expect(cancelled.hasPendingPick).toBe(false);
  cancelled.show(1, 2);
  await vi.waitFor(() => {
    expect(cancelled.line(2)).toBe("def area(width):");
  });
  expect(cancelled.pick).toBeUndefined();

  const restored = new HitCode("python/cpython", atBase, 0);
  const saved = { line: 1, word: "x", start: 0, end: 1, caret: 0 };
  restored.pickAt(2, 6);
  restored.restorePick(saved);
  restored.show(1, 2);
  await vi.waitFor(() => {
    expect(restored.line(2)).toBe("def area(width):");
  });
  expect(restored.pick).toEqual(saved);

  // Out-of-range pending line in an arriving chunk is consumed without leaving a stuck pending pick.
  const short = new HitCode("python/cpython", atBase, 0);
  short.pickAt(5, 2);
  expect(short.hasPendingPick).toBe(true);
  short.show(1, 5);
  await vi.waitFor(() => {
    expect(short.count).toBe(2);
  });
  expect([short.hasPendingPick, short.pick]).toEqual([false, undefined]);

  // Holding back a later chunk: clicking a loaded word supersedes the pending pick before that chunk arrives.
  let deliverSecond: (value: unknown) => void = () => {};
  core.definitionCode.mockResolvedValueOnce(
    ok({
      count: CODE_CHUNK + 2,
      lines: Array.from({ length: CODE_CHUNK }, (_, i) => `first_${String(i + 1)} = 1`),
    }),
  );
  core.definitionCode.mockReturnValueOnce(new Promise((resolve) => (deliverSecond = resolve)));
  const multi = new HitCode("python/cpython", atBase, 0);
  multi.show(1, 10);
  await vi.waitFor(() => {
    expect(multi.line(1)).toBe("first_1 = 1");
  });
  multi.pickAt(CODE_CHUNK + 1, 4);
  expect(multi.hasPendingPick).toBe(true);
  multi.show(CODE_CHUNK + 1, CODE_CHUNK + 2);
  // User clicks a loaded word in chunk 0 before chunk 1 arrives.
  multi.pickWord(1, 2, false);
  expect(multi.hasPendingPick).toBe(false);
  deliverSecond(ok({ count: CODE_CHUNK + 2, lines: ["def target():", "    pass"] }));
  await vi.waitFor(() => {
    expect(multi.line(CODE_CHUNK + 1)).toBe("def target():");
  });
  expect(multi.pick).toEqual({ line: 1, word: "first_1", start: 0, end: 7, caret: 2 });
});

it("reads live scrollTop while attached and keeps the last value on detach", () => {
  const code = new HitCode("python/cpython", atBase, 0);
  expect(code.currentScrollTop).toBeUndefined();

  let top = 120;
  const detachFirst = code.attachScroll(() => top);
  expect(code.currentScrollTop).toBe(120);
  top = 260;
  expect(code.currentScrollTop).toBe(260);

  let secondTop = 400;
  const detachSecond = code.attachScroll(() => secondTop);
  // Detaching the superseded reader leaves the newer one alone.
  detachFirst();
  expect(code.currentScrollTop).toBe(400);

  secondTop = 520;
  detachSecond();
  expect([code.scrollTop, code.currentScrollTop]).toEqual([520, 520]);
});

it("requests, renders, cancels, and clears symbol occurrences for repository files only", async () => {
  core.definitionCode.mockResolvedValue(ok({ count: 3, lines: ["i = 1", "j = i + 2", "return j"] }));
  let ends: { base: string; head: string } | undefined = { base: "abc", head: "def" };
  const code = new HitCode("python/cpython", atBase, 0, () => ends);
  code.show(1, 3);
  await vi.waitFor(() => {
    expect(code.line(1)).toBe("i = 1");
  });

  // Hold the first highlight reply so a newer pick cancels it and drops its late answer.
  let resolveFirst: (value: unknown) => void = () => {};
  core.documentHighlights.mockReturnValueOnce(new Promise((resolve) => (resolveFirst = resolve)));
  code.pickWord(1, 0, false);
  const firstCall = core.documentHighlights.mock.calls[0]?.[0];
  expect(firstCall).toMatchObject({
    repository: "python/cpython",
    base: "abc",
    head: "def",
    path: "Objects/unicodeobject.c",
    side: "base",
    line: 1,
    column: 0,
  });

  // Double-click selecting the exact same word keeps the in-flight request without re-asking.
  code.pickWord(1, 0, true);
  expect(core.documentHighlights).toHaveBeenCalledTimes(1);
  expect(core.cancelHighlights).not.toHaveBeenCalled();

  // Picking a different word cancels the first highlight and shows the second's occurrences.
  core.documentHighlights.mockResolvedValueOnce(
    ok([
      { line: 2, start: 0, end: 1 },
      { line: 3, start: 7, end: 8 },
      // Empty range is ignored.
      { line: 3, start: 2, end: 2 },
    ]),
  );
  code.pickWord(2, 0, false);
  expect(core.cancelHighlights).toHaveBeenCalledWith(firstCall?.ticket);
  await vi.waitFor(() => {
    expect(code.occurrencesOn(3)).toEqual([{ start: 7, end: 8 }]);
  });
  expect(code.occurrencesOn(2)).toEqual([{ start: 0, end: 1 }]);

  // A reply holding only empty ranges leaves occurrences unset.
  core.documentHighlights.mockResolvedValueOnce(ok([{ line: 1, start: 2, end: 2 }]));
  code.pickWord(1, 0, false);
  await nextTask();
  expect(code.occurrencesOn(1)).toEqual([]);

  // Late reply from the superseded first request is discarded.
  resolveFirst(ok([{ line: 1, start: 0, end: 1 }]));
  await nextTask();
  expect(code.occurrencesOn(1)).toEqual([]);

  // Dropping the pick clears occurrences.
  code.dropPick();
  expect(code.occurrencesOn(3)).toEqual([]);

  // Failed or empty replies leave occurrences empty without throwing.
  core.documentHighlights.mockRejectedValueOnce(new Error("boom"));
  code.pickWord(1, 0, false);
  await nextTask();
  expect(code.occurrencesOn(1)).toEqual([]);

  // A reply arriving after the PR's diff moved on is dropped, and picks on a stale commit ask nothing.
  let resolveMoved: (value: unknown) => void = () => {};
  core.documentHighlights.mockReturnValueOnce(new Promise((resolve) => (resolveMoved = resolve)));
  code.pickWord(1, 0, false);
  ends = { base: "new-base", head: "new-head" };
  resolveMoved(ok([{ line: 2, start: 4, end: 5 }]));
  await nextTask();
  expect(code.occurrencesOn(2)).toEqual([]);

  const beforeStale = core.documentHighlights.mock.calls.length;
  code.pickWord(2, 0, false);
  expect(core.documentHighlights).toHaveBeenCalledTimes(beforeStale);

  // Peek code outside the Repository never requests highlights.
  const outsideHit: Hit = { place: { kind: "outside", path: "/stdlib/os.py" }, line: 1, column: 0, text: "" };
  const outside = new HitCode("python/cpython", outsideHit, 0, () => ({ base: "abc", head: "def" }));
  outside.show(1, 3);
  await vi.waitFor(() => {
    expect(outside.line(1)).toBe("i = 1");
  });
  outside.pickWord(1, 0, false);
  expect(core.documentHighlights).toHaveBeenCalledTimes(beforeStale);
});
