import { beforeEach, describe, expect, it, vi } from "vitest";
import { diffFile, ok, readyFiles } from "$lib/testing/fixtures";
import { DiffLayout } from "./diff-layout";
import { DiffPick, type DiffPickHost } from "./diff-pick.svelte";
import type { Pick } from "./pick";
import type { DiffRow_Serialize as DiffRow, HeadLine } from "$lib/data/bindings";

const core = vi.hoisted(() => ({
  documentHighlights: vi.fn<(lookup: unknown) => Promise<unknown>>(),
  cancelHighlights: vi.fn<(ticket: number) => Promise<void>>(),
}));

vi.mock("$lib/data/bindings", async (original) => {
  const real = await original<typeof import("$lib/data/bindings")>();
  return {
    ...real,
    commands: {
      ...real.commands,
      documentHighlights: core.documentHighlights,
      cancelHighlights: core.cancelHighlights,
    },
  };
});

const text = "    return 😀 width";
const rows: Record<number, DiffRow | undefined> = {
  4: { kind: "added", new: 9, text },
};

/** The word `width` picked on row 4, with the caret `caret` inside it. */
const pick = (caret: number | null): Pick => ({
  at: { kind: "row", row: 4 },
  column: null,
  file: 0,
  side: "head",
  line: 9,
  word: "width",
  start: 14,
  end: 19,
  caret,
});

/** A DiffPick over one file's diff whose rows `send` holds, with the layout that shows them. */
const picking = (send: Record<number, DiffRow | undefined>, view: unknown = undefined) => {
  const ready = readyFiles(5, { files: [diffFile("a.py", 0)] });
  const host: DiffPickHost = {
    view: (view ?? ready) as DiffPickHost["view"],
    layout: new DiffLayout(5, [{ path: "a.py", row: 0, gaps: [], rest: null, pairs: [] }], () => false),
    shownAs: "unified",
    row: (at) => send[at],
    line: (): HeadLine => ({ text: "", spans: [] }),
    heldLine: () => undefined,
    need: () => {},
    setJump: () => {},
    repository: "python/cpython",
    stopped: false,
    diffKeyOf: (shown) => (shown?.state === "ready" ? `${shown.base}..${shown.head}` : undefined),
    cancelFileViewPick: () => {},
  };
  return new DiffPick(host);
};

beforeEach(() => {
  core.documentHighlights.mockReset();
  core.documentHighlights.mockResolvedValue(ok([]));
  core.cancelHighlights.mockReset();
  core.cancelHighlights.mockResolvedValue();
});

describe("DiffPick.restorePick", () => {
  it("restores the caret's preferred column from the line the row shows", () => {
    const restored = picking(rows);
    restored.pickAt({ kind: "row", row: 999 }, "head", 5);
    expect(restored.hasPendingPick).toBe(true);

    restored.restorePick(pick(16));

    expect(restored.hasPendingPick).toBe(false);
    expect(restored.picked).toMatchObject({ word: "width", caret: 16 });
    // The emoji is one character in two UTF-16 units, so the preferred column counts one fewer.
    expect(restored.caret).toMatchObject({ at: { kind: "row", row: 4 }, offset: 16, preferred: 15 });
  });

  it("restores a pick on a row nothing sent, keeping the caret's offset as its preferred column", () => {
    const restored = picking({});

    restored.restorePick(pick(16));

    expect(restored.picked).toMatchObject({ word: "width", caret: 16 });
    expect(restored.caret).toMatchObject({ at: { kind: "row", row: 4 }, offset: 16, preferred: 16 });
  });

  it("restores a pick with no diff on show, keeping the caret's offset as its preferred column", () => {
    const restored = picking(rows, { state: "fetching" });

    restored.restorePick(pick(16));

    expect(restored.picked).toMatchObject({ word: "width", caret: 16 });
    expect(restored.caret).toMatchObject({ at: { kind: "row", row: 4 }, offset: 16, preferred: 16 });
  });

  it("takes the pending pick for the chunk its row arrived with, and only that chunk", () => {
    const restored = picking(rows);
    restored.pickAt({ kind: "row", row: 999 }, "head", 5);
    expect(restored.hasPendingPick).toBe(true);

    restored.takePendingPick(0);
    expect(restored.hasPendingPick).toBe(true);
    restored.takePendingPick(1);
    expect(restored.hasPendingPick).toBe(false);
  });
});
