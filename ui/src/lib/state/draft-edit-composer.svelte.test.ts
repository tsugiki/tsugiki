import { describe, expect, it } from "vitest";
import { readyFiles } from "$lib/testing/fixtures";
import { DraftEditComposer, type DraftEditComposerHost } from "./draft-edit-composer.svelte";
import type { SavedUnsent } from "$lib/data/bindings";

const filled: SavedUnsent = {
  revision: 1,
  state: { kind: "draft", body: "Saved edit", not_sent: false },
};
const empty: SavedUnsent = {
  revision: 1,
  state: { kind: "draft", body: "", not_sent: false },
};

/** A draft edit composer over a diff whose read holds `edits`, or over no diff when it is undefined. */
const edits = (host: Partial<DraftEditComposerHost>) =>
  new DraftEditComposer({
    view: undefined,
    threads: [],
    folded: () => false,
    ...host,
  } as DraftEditComposerHost);

describe("DraftEditComposer", () => {
  it("opens only where Edit is offered, and stays on a second open of the same draft", () => {
    const writable = edits({});
    writable.openEdit("PRRC_1", "Old draft", true);
    expect(writable.editDraft).toBeUndefined();
    writable.openEdit("PRRC_1", "Old draft");
    expect(writable.editDraft).toEqual({ draft: "PRRC_1", original: "Old draft" });
    writable.openEdit("PRRC_1", "Changed draft");
    expect(writable.editDraft).toEqual({ draft: "PRRC_1", original: "Old draft" });
    writable.openEdit("PRRC_2", "Other draft", false, { thread: "T1", at: 0 });
    expect(writable.editDraft).toEqual({
      draft: "PRRC_2",
      original: "Other draft",
      where: { thread: "T1", at: 0 },
    });
    writable.closeEdit();
    expect(writable.editDraft).toBeUndefined();
  });

  it("offers Edit in a Read-only Repository for a draft with saved edit text", () => {
    const saved = edits({
      view: readyFiles(0, { unsent_edits: [{ draft: "PRRC_1", saved: filled }] }),
    });
    saved.openEdit("PRRC_1", "Old draft", true);
    expect(saved.editDraft).toEqual({ draft: "PRRC_1", original: "Old draft" });

    const blank = edits({
      view: readyFiles(0, { unsent_edits: [{ draft: "PRRC_1", saved: empty }] }),
    });
    blank.openEdit("PRRC_1", "Old draft", true);
    expect(blank.editDraft).toBeUndefined();
  });
});
