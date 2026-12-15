import { expect, it, vi } from "vitest";
import type { DiffEnd } from "$lib/data/bindings";
import {
  diffShows,
  fileViewWords,
  FileView,
  lineOf,
  samePlace,
  type DiffSpot,
  type FileSpot,
  type HistoryPlace,
} from "./file-view.svelte";
import type { HitCode } from "./hit-code.svelte";

const place = (path: string, side: DiffEnd) => ({
  kind: "repository" as const,
  path,
  side,
  commit: "abcdef1234",
});

const edited = { kind: "lines" as const, added: 2, removed: 1 };

it("tells a file the diff shows lines of by its new path at the head and its old path at the base", () => {
  const files = [
    { path: "Lib/new.py", old_path: "Lib/old.py", change: edited },
    { path: "Lib/spam.py", old_path: null, change: edited },
    { path: "Lib/eggs.py", change: edited },
  ];
  const shows = (path: string, side: DiffEnd) => diffShows(files, place(path, side));

  expect(["Lib/new.py", "Lib/spam.py", "Lib/eggs.py"].map((path) => shows(path, "head"))).toEqual([
    true,
    true,
    true,
  ]);
  expect(["Lib/old.py", "Lib/spam.py", "Lib/eggs.py"].map((path) => shows(path, "base"))).toEqual([
    true,
    true,
    true,
  ]);
  expect([shows("Lib/old.py", "head"), shows("Lib/new.py", "base")]).toEqual([false, false]);
  expect(shows("Lib/other.py", "base")).toBe(false);
});

it("shows no lines of a file the PR only renames, or whose mode alone changes", () => {
  const none = { kind: "lines" as const, added: 0, removed: 0 };
  const files = [
    { path: "Lib/new.py", old_path: "Lib/old.py", change: none },
    { path: "Tools/run.py", old_path: null, change: none },
  ];

  expect(
    [place("Lib/old.py", "base"), place("Lib/new.py", "head"), place("Tools/run.py", "head")].map((at) =>
      diffShows(files, at),
    ),
  ).toEqual([false, false, false]);
});

it("names the commit and the side of the PR it is in the header", () => {
  const code = {} as HitCode;
  const words = (side: DiffEnd) => fileViewWords(new FileView(place("Lib/eggs.py", side), 4, code), 11);

  expect(words("base")).toEqual({
    back: "← Back to PR #11's diff",
    commit: "at abcdef1 · the PR's base of PR #11",
  });
  expect(words("head").commit).toBe("at abcdef1 · the PR's head of PR #11");
});

it("takes a file view in the history for one place, which belongs to its PR's line", () => {
  const code = {} as HitCode;
  const pr = { number: 11, kind: "pull_request" as const, issue: 7 };
  const view = new FileView(place("Lib/eggs.py", "base"), 4, code);
  const file: HistoryPlace = { kind: "file", line: pr, view };
  const again: HistoryPlace = { kind: "file", line: { ...pr }, view };
  const other: HistoryPlace = { kind: "file", line: pr, view: new FileView(view.place, 4, code) };
  const spotA: FileSpot = {
    line: 4,
    caret: { kind: "pick", pick: { line: 4, word: "foo", start: 2, end: 5, caret: 3 } },
    scrollTop: 20,
  };
  const spotB: FileSpot = { line: 20, caret: { kind: "column", column: 4 }, scrollTop: 340 };
  const spotNone: FileSpot = { line: 4, caret: undefined, scrollTop: 0 };
  const fileA: HistoryPlace = { kind: "file", line: pr, view, spot: spotA };
  const fileACopy: HistoryPlace = { kind: "file", line: pr, view, spot: { ...spotA, scrollTop: 99 } };
  const fileB: HistoryPlace = { kind: "file", line: pr, view, spot: spotB };
  const fileNone: HistoryPlace = { kind: "file", line: pr, view, spot: spotNone };

  expect([samePlace(file, again), samePlace(file, other)]).toEqual([true, false]);
  expect([samePlace(file, fileA), samePlace(fileA, file)]).toEqual([false, false]);
  expect([samePlace(fileA, fileACopy), samePlace(fileA, fileB), samePlace(fileA, fileNone)]).toEqual([
    true,
    false,
    false,
  ]);
  expect([samePlace(file, pr), samePlace(pr, file), samePlace(pr, { ...pr })]).toEqual([false, false, true]);
  expect([lineOf(file), lineOf(pr)]).toEqual([pr, pr]);
});

it("compares diff history stops by diff, line and word start, while grouping by PR line", () => {
  const pr = { number: 11, kind: "pull_request" as const, issue: 7 };
  const rowSpot = (overrides: Partial<DiffSpot> = {}): DiffSpot => ({
    diff: "base..head",
    file: 0,
    path: "a.py",
    line: 10,
    at: { kind: "row", row: 2 },
    side: "head",
    caret: { kind: "column", column: 4 },
    scrollTop: 0,
    mode: "all",
    ...overrides,
  });
  const a: HistoryPlace = { kind: "diff", line: pr, spot: rowSpot() };
  const aSame: HistoryPlace = { kind: "diff", line: { ...pr }, spot: rowSpot({ scrollTop: 80 }) };
  const diffRow: HistoryPlace = { kind: "diff", line: pr, spot: rowSpot({ at: { kind: "row", row: 5 } }) };
  const expanded: HistoryPlace = {
    kind: "diff",
    line: pr,
    spot: rowSpot({ at: { kind: "line", file: 0, line: 10 } }),
  };
  const expandedSame: HistoryPlace = {
    kind: "diff",
    line: pr,
    spot: rowSpot({ at: { kind: "line", file: 0, line: 10 } }),
  };
  const diffCol: HistoryPlace = {
    kind: "diff",
    line: pr,
    spot: rowSpot({ caret: { kind: "column", column: 9 } }),
  };

  expect([
    samePlace(a, aSame),
    samePlace(a, diffRow),
    samePlace(a, expanded),
    samePlace(expanded, expandedSame),
    samePlace(a, diffCol),
    samePlace(a, pr),
    samePlace(pr, a),
  ]).toEqual([true, false, false, true, false, false, false]);
  expect(lineOf(a)).toEqual(pr);
});

it("marks the line it opened on, then each line Go to definition lands on, with the caret on its word", () => {
  const pickAt = vi.fn();
  const restorePick = vi.fn();
  const dropPick = vi.fn();
  const cancelPendingPick = vi.fn();
  const code = {
    scrollTop: 400,
    pickAt,
    restorePick,
    dropPick,
    cancelPendingPick,
  } as unknown as HitCode;
  const view = new FileView(place("Lib/eggs.py", "base"), 4, code);
  const opened = view.landing;

  view.land(30, 6);
  const landed = view.landing;
  view.land(30, 6);

  expect(opened).toEqual({ line: 4 });
  expect(landed).toEqual({ line: 30 });
  // Each landing is a new one, so the view scrolls to the same line again.
  expect(view.landing).not.toBe(landed);
  expect(code.scrollTop).toBeUndefined();
  expect(pickAt.mock.calls).toEqual([
    [30, 6],
    [30, 6],
  ]);

  // Landing without a column (as for a search match) marks the line and cancels any pending pick without
  // picking a word.
  code.scrollTop = 240;
  view.land(14);
  expect([view.landing, code.scrollTop]).toEqual([{ line: 14 }, undefined]);
  expect(cancelPendingPick).toHaveBeenCalledOnce();
  expect(pickAt).toHaveBeenCalledTimes(2);

  const savedPick = { line: 12, word: "foo", start: 4, end: 7, caret: 5 };
  view.restore({ line: 12, caret: { kind: "pick", pick: savedPick }, scrollTop: 180 });
  expect([view.landing, code.scrollTop]).toEqual([{ line: 12 }, 180]);
  expect(restorePick).toHaveBeenCalledExactlyOnceWith(savedPick);

  view.restore({ line: 18, caret: { kind: "column", column: 2 }, scrollTop: 220 });
  expect([view.landing, code.scrollTop]).toEqual([{ line: 18 }, 220]);
  expect(pickAt).toHaveBeenLastCalledWith(18, 2);

  view.restore({ line: 22, caret: undefined, scrollTop: 300 });
  expect([view.landing, code.scrollTop]).toEqual([{ line: 22 }, 300]);
  expect(dropPick).toHaveBeenCalledOnce();
});
