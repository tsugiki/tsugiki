import { describe, expect, it } from "vitest";
import { diffThread, readyFiles, reviewComment } from "$lib/testing/fixtures";
import {
  SubmittedEditComposer,
  type SubmittedEditComposerHost,
  type SubmittedEditOwner,
} from "./submitted-edit-composer.svelte";
import type { SavedUnsent } from "$lib/data/bindings";
import type { DiffThread_Serialize as DiffThread } from "$lib/data/bindings";

const filled: SavedUnsent = {
  revision: 1,
  state: { kind: "draft", body: "Saved edit", not_sent: false },
};

/** The viewer's own submitted comment, as the tab shows it. */
const own = (): DiffThread["comments"][number] =>
  reviewComment({ author: "octocat", posted: "PRRC_9", body: "Old text" });

/** An owner that holds no submitted-edit Unsent text, and so offers no Edit in a Read-only Repository. */
const bareOwner = (): SubmittedEditOwner => ({
  noteSubmittedEditUnsent: () => {},
  readSubmittedEdits: () => {},
  submittedEditUnsent: () => undefined,
  submittedEditComments: () => [],
  submittedEditProblem: () => undefined,
});

/** A submitted edit composer over `threads`, with the moves its host records. */
const submitted = (
  threads: DiffThread[],
  host: Partial<SubmittedEditComposerHost> = {},
  owner: SubmittedEditOwner = bareOwner(),
) => {
  const revealed: string[] = [];
  const forgotten: string[] = [];
  let closed = 0;
  const state = new SubmittedEditComposer(
    {
      view: readyFiles(0, { threads: { kind: "shown", threads } }),
      threads,
      viewer: "octocat",
      folded: () => false,
      collapsedRaw: () => false,
      shown: undefined,
      reveal: (id) => revealed.push(id),
      revealingThread: () => undefined,
      forgetReveal: (id) => forgotten.push(id),
      closeOthers: () => {
        closed += 1;
      },
      ...host,
    } as SubmittedEditComposerHost,
    owner,
  );
  return { state, revealed, forgotten, closedOthers: () => closed };
};

describe("SubmittedEditComposer", () => {
  it("opens only where Edit is offered, and a second open of the same comment keeps the first text", () => {
    const { state, closedOthers } = submitted([diffThread("T1", 4, "open", 1)]);
    state.openSubmittedEdit("PRRC_9", "Old text", true);
    expect(state.editSubmitted).toBeUndefined();
    state.openSubmittedEdit("PRRC_9", "Old text");
    expect(state.editSubmitted).toEqual({ comment: "PRRC_9", original: "Old text" });
    expect(closedOthers()).toBe(1);
    state.openSubmittedEdit("PRRC_9", "Changed text");
    expect(state.editSubmitted).toEqual({ comment: "PRRC_9", original: "Old text" });
    state.closeSubmittedEdit();
    expect(state.editSubmitted).toBeUndefined();
  });

  it("offers Edit in a Read-only Repository for a comment with saved submitted text", () => {
    const owner: SubmittedEditOwner = {
      noteSubmittedEditUnsent: () => {},
      readSubmittedEdits: () => {},
      submittedEditUnsent: () => filled,
      submittedEditComments: () => ["PRRC_9"],
      submittedEditProblem: () => undefined,
    };
    const { state } = submitted([diffThread("T1", 4, "open", 1)], {}, owner);
    state.openSubmittedEdit("PRRC_9", "Old text", true);
    expect(state.editSubmitted).toEqual({ comment: "PRRC_9", original: "Old text" });
  });

  it("reveals the holding thread when the edit opens off show, and not when it shows", () => {
    const folded = submitted([diffThread("T1", 4, "open", 1)], { collapsedRaw: () => true });
    folded.state.editSubmitted = { comment: "PRRC_9", original: "Old text", where: { thread: "T1" } };
    expect(folded.state.holdingThread()).toBe("T1");
    folded.state.openSubmittedEdit("PRRC_10", "Other text", false, { thread: "T1" });
    expect(folded.revealed).toEqual(["T1"]);
    expect(folded.state.editThreadShown("T1")).toBe(false);

    const shown = submitted([{ ...diffThread("T1", 4), comments: [own()] }]);
    shown.state.openSubmittedEdit("PRRC_9", "Old text", false, { thread: "T1" });
    expect(shown.revealed).toEqual([]);
    expect(shown.state.editThreadShown("T1")).toBe(true);
    expect(shown.state.submittedEditThread(diffThread("T2", 8))).toBe(false);
  });

  it("forgets a waiting reveal for its holding thread when the edit closes", () => {
    const waiting = submitted([diffThread("T1", 4, "open", 1)], { revealingThread: () => "T1" });
    waiting.state.editSubmitted = { comment: "PRRC_9", original: "Old text", where: { thread: "T1" } };
    waiting.state.closeSubmittedEdit();
    expect(waiting.forgotten).toEqual(["T1"]);
    expect(waiting.state.editSubmitted).toBeUndefined();
  });
});
