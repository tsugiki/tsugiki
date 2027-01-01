import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { commands, events, type FailedRead, type SavedUnsent } from "$lib/data/bindings";
import {
  conversationThread,
  diffFile,
  diffThread,
  done,
  ok,
  ownOpeningComment,
  readyFiles,
  reviewedThread,
  unsentDraft,
  workbenchRow,
} from "$lib/testing/fixtures";
import { hud } from "./hud.svelte";
import { PanesState } from "./panes.svelte";
import { PrViewState, type PrView } from "./pr-view.svelte";

vi.mock("$lib/data/bindings", async () => {
  const { prFilesEvents } = await import("$lib/testing/fixtures");
  return {
    commands: {
      pullRequest: vi.fn(),
      openPullRequest: vi.fn(),
      closeItem: vi.fn(),
      pullRequestFiles: vi.fn(),
      acceptDiff: vi.fn(),
      cloning: vi.fn(),
      mirrorStates: vi.fn(async () => []),
      mirrorsHeld: vi.fn(async () => false),
      textSearch: vi.fn(async () => ({ status: "ok", data: { kind: "running", id: 1 } })),
      textSearchState: vi.fn(async () => ({ state: "no_checkout", id: 1 })),
      textSearchCancel: vi.fn(async () => null),
    },
    events: {
      ...prFilesEvents(() => vi.fn(async () => () => {})),
      textSearchChanged: { listen: vi.fn(async () => () => {}) },
    },
  };
});

const view: PrView = {
  ...workbenchRow(11, { title: "gh-10: Fix the crash", author: "some-author", ci: null }),
  content: null,
  pending_review: null,
  unsent_threads: [],
  unsent_replies: [],
  unsent_edits: [],
  unsent_submit: null,
  own: false,
  checks: null,
  totals: null,
  shares_review_of: null,
  issues: [],
  hidden: null,
  holding: {
    key: { kind: "pull_request", number: 11 },
    mark: { numbers: [11], up_to: null, findings: [] },
  },
  unsent: null,
  unsent_posted_edits: [],
  unsent_submitted_edits: [],
  unsent_title: null,
  unsent_body: null,
  viewer: null,
  pending_close: null,
};

describe("PrViewState", () => {
  beforeEach(() => {
    vi.mocked(commands.openPullRequest).mockResolvedValue(done);
    vi.mocked(commands.closeItem).mockResolvedValue(done);
    vi.mocked(commands.pullRequest).mockResolvedValue(ok(view));
    vi.mocked(commands.pullRequestFiles).mockResolvedValue({ status: "ok", data: { state: "fetching" } });
    vi.mocked(commands.cloning).mockResolvedValue(null);
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.clearAllMocks();
  });

  it("opens the PR with the core, holds what it answers, and remembers the Issue it came from", async () => {
    const state = new PrViewState("python/cpython", 11, 10, new PanesState());

    await state.load();

    expect(commands.openPullRequest).toHaveBeenCalledWith("python/cpython", 11);
    expect(commands.pullRequest).toHaveBeenCalledWith("python/cpython", 11);
    expect(state.view?.title).toBe("gh-10: Fix the crash");
    expect(state.issue).toBe(10);
    state.stop();
  });

  it("tells the HUD it showed a PR as a PR", async () => {
    const shown = vi.spyOn(hud, "itemShown");
    const state = new PrViewState("python/cpython", 11, 10, new PanesState());

    await state.load();

    expect(shown).toHaveBeenCalledWith("pull_request", 11, false);
    state.stop();
    shown.mockRestore();
  });

  it("names no Issue before its view arrives, and goes back to the one it was opened from", () => {
    const state = new PrViewState("python/cpython", 11, 10, new PanesState());

    expect(state.holdingIssue).toBeUndefined();
    expect(state.returnIssue).toBe(10);
    state.stop();
  });

  it("goes back to the first Issue its view names when the user didn't open it from one", async () => {
    vi.mocked(commands.pullRequest).mockResolvedValue(
      ok({
        ...view,
        issues: [{ number: 7, pinned: false }],
        holding: { key: { kind: "issue", number: 7 }, mark: view.holding.mark },
      }),
    );
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());
    await state.load();

    expect(state.returnIssue).toBe(7);
    state.stop();
  });

  it("goes back to the Issue its view names once a read drops the one it was opened from", async () => {
    vi.mocked(commands.pullRequest).mockResolvedValue(
      ok({
        ...view,
        issues: [{ number: 7, pinned: false }],
        holding: { key: { kind: "issue", number: 7 }, mark: view.holding.mark },
      }),
    );
    const state = new PrViewState("python/cpython", 11, 12, new PanesState());
    await state.load();

    expect(state.returnIssue).toBe(7);
    expect(state.holdingIssue).toEqual({ number: 7, pinned: false });
    state.stop();
  });

  it("shows the Conversation while opening the PR still waits for git", async () => {
    vi.mocked(commands.openPullRequest).mockReturnValue(new Promise(() => {}));
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());

    void state.load();

    await vi.waitFor(() => expect(state.view?.title).toBe("gh-10: Fix the crash"));
    state.stop();
  });

  it("leaves the diff unread while the PR is on its Conversation", async () => {
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());

    await state.load();

    expect(commands.pullRequestFiles).not.toHaveBeenCalled();
    expect(state.files.view).toBeUndefined();
    state.stop();
  });

  it("reads the diff the first time the Files tab shows, and keeps it after", async () => {
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());
    await state.load();

    state.switchTab();
    await vi.waitFor(() => expect(state.files.view).toEqual({ state: "fetching" }));
    state.switchTab();
    state.switchTab();

    expect(commands.pullRequestFiles).toHaveBeenCalledExactlyOnceWith("python/cpython", 11);
    state.stop();
  });

  it("reads the diff of a PR opened on a thread", async () => {
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());

    state.openThread("T1");
    await state.load();

    await vi.waitFor(() => expect(state.files.view).toEqual({ state: "fetching" }));
    expect(commands.pullRequestFiles).toHaveBeenCalledOnce();
    state.stop();
  });

  it("leaves reading the PR from GitHub again to the core, and tells it once the user leaves", async () => {
    vi.useFakeTimers();
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());
    await state.load();

    await vi.advanceTimersByTimeAsync(120_000);
    state.stop();

    await vi.waitFor(() => {
      expect(commands.closeItem).toHaveBeenCalledExactlyOnceWith("python/cpython", 11);
    });
    expect(commands.openPullRequest).toHaveBeenCalledTimes(1);
  });

  it("hears why a read of this PR from GitHub failed, and of no other item", async () => {
    let hear: ((failed: FailedRead) => void) | undefined;
    vi.mocked(events.readFailed.listen).mockImplementationOnce(async (callback) => {
      hear = (payload) => {
        callback({ event: "read-failed", id: 1, payload });
      };
      return () => {};
    });
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());
    await state.load();
    expect(state.failedRead).toBeUndefined();

    hear?.({ repository: "python/cpython", number: 12, why: "not_on_github" });
    hear?.({ repository: "python/other", number: 11, why: "not_on_github" });
    expect(state.failedRead).toBeUndefined();

    hear?.({ repository: "python/cpython", number: 11, why: "waits_on_github" });
    expect(state.failedRead).toBe("waits_on_github");
    state.stop();
  });

  it("stops the listener that started when the other can't, and says why", async () => {
    const stop = vi.fn();
    vi.mocked(events.changed.listen).mockResolvedValueOnce(stop);
    vi.mocked(events.readFailed.listen).mockRejectedValueOnce(new Error("no events"));
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());

    await state.load();

    expect(stop).toHaveBeenCalledOnce();
    expect(state.error).toBe("Error: no events");
    expect(commands.openPullRequest).not.toHaveBeenCalled();
  });

  it("opens on the Conversation and switches between its two tabs", () => {
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());
    expect(state.tab).toBe("conversation");

    state.switchTab();
    expect(state.tab).toBe("files");
    state.switchTab();
    expect(state.tab).toBe("conversation");
  });

  it("opens its Files tab on all the files, or one at a time when the settings say so", () => {
    expect(new PrViewState("python/cpython", 11, undefined, new PanesState()).files.mode).toBe("all");
    expect(
      new PrViewState("python/cpython", 11, undefined, new PanesState(), undefined, "one").files.mode,
    ).toBe("one");
  });

  it("opens a thread on the Files tab", () => {
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());
    const reveal = vi.spyOn(state.files, "reveal");

    state.openThread("T1");

    expect(state.tab).toBe("files");
    expect(reveal).toHaveBeenCalledExactlyOnceWith("T1");
  });

  it("knows whether either tab holds Unsent text", () => {
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());
    const before = state.hasUnsentText;
    state.view = {
      ...view,
      unsent: {
        revision: 1,
        state: { kind: "draft", body: "Still typing", not_sent: false },
      },
    };
    const conversation = state.hasUnsentText;
    state.view = {
      ...view,
      unsent_threads: [
        {
          target: { kind: "file", path: "Lib/ast.py" },
          saved: {
            revision: 1,
            state: { kind: "draft", body: "A thread", not_sent: false },
          },
        },
      ],
    };
    const files = state.hasUnsentText;
    state.view = { ...view, unsent_threads: [] };
    const reply = (() => {
      state.view = {
        ...view,
        unsent_replies: [
          {
            thread: "T1",
            saved: {
              revision: 1,
              state: { kind: "draft", body: "A reply", not_sent: false },
            },
          },
        ],
      };
      return state.hasUnsentText;
    })();
    state.view = { ...view, unsent_replies: [] };
    state.view = {
      ...view,
      unsent_edits: [
        {
          draft: "PRRC_1",
          saved: {
            revision: 1,
            state: { kind: "draft", body: "An edit", not_sent: false },
          },
        },
      ],
    };
    const edit = state.hasUnsentText;
    state.view = { ...view, unsent_edits: [] };
    vi.spyOn(state.files, "hasUnsentText", "get").mockReturnValue(true);
    const local = state.hasUnsentText;

    expect([before, conversation, files, reply, edit, local]).toEqual([false, true, true, true, true, true]);
    state.stop();
  });

  it("keeps the newest Submit summary and counts it as Unsent text", () => {
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());
    const at = (revision: number, body: string): SavedUnsent => ({
      revision,
      state: { kind: "draft", body, not_sent: false },
    });
    const remote = at(2, "From the read");
    state.view = { ...view, unsent_submit: remote };
    const fromRead = state.submitUnsent;
    const unsentFromRead = state.hasUnsentText;

    state.noteSubmitUnsent(at(3, "From the form"));
    const localNewer = state.submitUnsent;
    const unsentFromForm = state.hasUnsentText;

    state.noteSubmitUnsent(at(2, "An older edit"));
    const olderIgnored = state.submitUnsent;

    state.view = { ...view, unsent_submit: at(4, "A newer read") };
    const readNewer = state.submitUnsent;

    // The read that drops the entry that outranked the form's note retires it with the entry, so
    // the older local text does not resurface (#1410).
    state.view = { ...view, unsent_submit: null };
    const onlyLocal = state.submitUnsent;
    const cleared = new PrViewState("python/cpython", 12, undefined, new PanesState());
    cleared.view = { ...view, unsent_submit: null };

    expect([
      fromRead,
      unsentFromRead,
      localNewer,
      unsentFromForm,
      olderIgnored,
      readNewer,
      onlyLocal,
    ]).toEqual([
      remote,
      true,
      at(3, "From the form"),
      true,
      at(3, "From the form"),
      at(4, "A newer read"),
      undefined,
    ]);
    expect(cleared.submitUnsent).toBeUndefined();
    expect(cleared.hasUnsentText).toBe(false);
    state.stop();
    cleared.stop();
  });

  it("never stores a Submit note older than the read's entry when no local note is held", () => {
    const at = (revision: number, body: string): SavedUnsent => ({
      revision,
      state: { kind: "draft", body, not_sent: false },
    });
    // A stale note older than the read's entry, with no local note held, is never stored either, so
    // it cannot resurface as Unsent text when a later read drops that entry (#1398).
    const stale = new PrViewState("python/cpython", 13, undefined, new PanesState());
    const readRev = at(6, "From the read");
    stale.view = { ...view, unsent_submit: readRev };
    stale.noteSubmitUnsent(at(4, "Stale note"));
    expect(stale.submitUnsent).toEqual(readRev);
    stale.view = { ...view, unsent_submit: null };
    expect(stale.submitUnsent).toBeUndefined();
    expect(stale.hasUnsentText).toBe(false);
    stale.stop();
  });

  it("stores a Submit note at the read's own revision when no local note is held", () => {
    const at = (revision: number, body: string): SavedUnsent => ({
      revision,
      state: { kind: "draft", body, not_sent: false },
    });
    // A note at the read's own revision, with no local note held, is stored and wins the tie once
    // the read's entry goes: the guard drops only strictly older notes (#1398).
    const tied = new PrViewState("python/cpython", 14, undefined, new PanesState());
    tied.view = { ...view, unsent_submit: at(6, "From the read") };
    tied.noteSubmitUnsent(at(6, "Same revision"));
    expect(tied.submitUnsent).toEqual(at(6, "Same revision"));
    tied.view = { ...view, unsent_submit: null };
    expect(tied.submitUnsent).toEqual(at(6, "Same revision"));
    expect(tied.hasUnsentText).toBe(true);
    tied.stop();
  });

  it("retires a Submit note stored before any read once a later read drops the entry that outranked it", () => {
    const at = (revision: number, body: string): SavedUnsent => ({
      revision,
      state: { kind: "draft", body, not_sent: false },
    });
    const state = new PrViewState("python/cpython", 15, undefined, new PanesState());
    // A note handed over before the first read: no view yet, so the reader answers with it alone.
    state.noteSubmitUnsent(at(2, "Before any read"));
    expect(state.submitUnsent).toEqual(at(2, "Before any read"));
    expect(state.hasUnsentText).toBe(true);

    // A read carrying a newer entry outranks it; the note stays stored but outranked.
    state.view = { ...view, unsent_submit: at(5, "From the read") };
    expect(state.submitUnsent).toEqual(at(5, "From the read"));

    // A still later read drops that entry: the outranked note goes with it, and stays gone even
    // for a note at the dropped entry's own revision (#1410).
    state.view = { ...view, unsent_submit: null };
    expect(state.submitUnsent).toBeUndefined();
    expect(state.hasUnsentText).toBe(false);
    state.noteSubmitUnsent(at(5, "Resurrection attempt"));
    expect(state.submitUnsent).toBeUndefined();

    // A genuinely newer edit after the drop saves normally.
    state.noteSubmitUnsent(at(6, "Edited after the drop"));
    expect(state.submitUnsent).toEqual(at(6, "Edited after the drop"));
    expect(state.hasUnsentText).toBe(true);
    state.stop();
  });

  it("asks both the Conversation and Files view again after one store change", async () => {
    vi.mocked(commands.mirrorStates).mockResolvedValue([]);
    vi.mocked(commands.mirrorsHeld).mockResolvedValue(false);
    const content = (resolution: "open" | "resolved", action: "resolve" | "unresolve"): PrView => ({
      ...view,
      content: {
        body: "",
        can_edit: false,
        body_html: "",
        comments: [],
        earlier_comments: 0,
        events: [],
        earlier_events: 0,
        opened_at: null,
        reviews: [
          {
            id: null,
            author: null,
            state: "COMMENTED",
            commit: null,
            submitted_at: "2026-11-04T10:00:00Z",
            body_html: "",
            hidden: null,
            threads: [conversationThread({ opening: { kind: "words", words: "Why?" }, resolution, action })],
          },
        ],
        earlier_reviews: 0,
      },
    });
    const files = (resolution: "open" | "resolved", action: "resolve" | "unresolve") =>
      ok(
        readyFiles(6, {
          files: [diffFile("Lib/ast.py", 0)],
          threads: {
            kind: "shown",
            threads: [{ ...diffThread("T1", { kind: "row", row: 2, side: "RIGHT" }), resolution, action }],
          },
        }),
      );
    vi.mocked(commands.pullRequest).mockResolvedValue(ok(content("open", "resolve")));
    vi.mocked(commands.pullRequestFiles).mockResolvedValue(files("open", "resolve"));
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());
    await state.load();
    state.tab = "files";
    await vi.waitFor(() => expect(state.files.threads[0]?.resolution).toBe("open"));
    const views = vi.mocked(commands.pullRequest).mock.calls.length;
    const diffs = vi.mocked(commands.pullRequestFiles).mock.calls.length;
    vi.mocked(commands.pullRequest).mockResolvedValue(ok(content("resolved", "unresolve")));
    vi.mocked(commands.pullRequestFiles).mockResolvedValue(files("resolved", "unresolve"));

    for (const [handler] of vi.mocked(events.changed.listen).mock.calls) {
      handler({ payload: { repository: "python/cpython", items: [11] } } as never);
    }

    await vi.waitFor(() => expect(vi.mocked(commands.pullRequest).mock.calls.length).toBeGreaterThan(views));
    await vi.waitFor(() =>
      expect(vi.mocked(commands.pullRequestFiles).mock.calls.length).toBeGreaterThan(diffs),
    );
    await vi.waitFor(() => expect(state.view?.content?.reviews[0]?.threads[0]?.resolution).toBe("resolved"));
    await vi.waitFor(() => expect(state.files.threads[0]?.resolution).toBe("resolved"));
    expect(state.files.threads[0]?.action).toBe("unresolve");
    state.stop();
  });

  it("opens the Files tab at the files changed since the Stale review the PR view read", async () => {
    const stale: PrView = {
      ...view,
      your_review: {
        kind: "stale_review",
        reviewed: "1".repeat(40),
        head: "abc",
        files: [{ path: "Lib/os.py", whitespace_only: false }],
      },
    };
    vi.mocked(commands.pullRequest).mockResolvedValue(ok(stale));
    vi.mocked(commands.pullRequestFiles).mockResolvedValue(
      ok(readyFiles(6, { files: [diffFile("Lib/ast.py", 0), diffFile("Lib/os.py", 3)] })),
    );
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());
    await state.load();

    state.reviewChanges();

    expect(state.tab).toBe("files");
    await vi.waitFor(() => expect(state.files.jump).toEqual({ page: { kind: "file", file: 1 } }));
    expect([state.files.sinceReview(0), state.files.sinceReview(1)]).toEqual(["unchanged", "changed"]);
    state.stop();
  });

  it("reads the diff once for the rail's Search on the Conversation, and opens a match on the Files tab", async () => {
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());
    const opened = vi.spyOn(state.files, "openMatch").mockResolvedValue();

    state.loadFiles();
    state.loadFiles();
    const onConversation = state.tab;
    await state.openMatch({ path: "Lib/os.py", line: 12, ends: { base: "b0", head: "abc" } });

    expect(onConversation).toBe("conversation");
    await vi.waitFor(() => expect(commands.pullRequestFiles).toHaveBeenCalled());
    expect(commands.pullRequestFiles).toHaveBeenCalledOnce();
    expect(state.tab).toBe("files");
    expect(opened).toHaveBeenCalledWith("Lib/os.py", 12, { base: "b0", head: "abc" });
    state.stop();
  });

  it("opens a file quick open found on the Files tab", () => {
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());
    const opened = vi.spyOn(state.files, "openPath").mockReturnValue();

    state.openFile("Lib/os.py");

    expect(state.tab).toBe("files");
    expect(opened).toHaveBeenCalledWith("Lib/os.py");
    state.stop();
  });

  it("goes to a file the rail's tree opens on the Files tab, from the Conversation", () => {
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());
    const gone = vi.spyOn(state.files, "goToFile").mockReturnValue();

    state.goToFile(2);

    expect(state.tab).toBe("files");
    expect(gone).toHaveBeenCalledWith(2);
    state.stop();
  });

  it("asks the Files tab for the diff again when the rail's Search finds no checkout of it", async () => {
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());
    const asked = vi.spyOn(state.files, "ask").mockResolvedValue();

    state.search.follow({ kind: "ready", base: "b0", head: "abc" });
    state.search.seed("spam");

    await vi.waitFor(() => expect(asked).toHaveBeenCalledOnce());
    state.stop();
  });

  it("clears pending definition picks when switching away from the Files tab", () => {
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());
    const cancel = vi.spyOn(state.files, "cancelPendingPick");

    state.tab = "files";
    expect(cancel).not.toHaveBeenCalled();

    state.tab = "conversation";
    expect(cancel).toHaveBeenCalledOnce();
    state.stop();
  });

  it("holds submitted and posted edits' Unsent text on the view, so both tabs read it", async () => {
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());
    await state.load();

    const draft = (revision: number, body: string) =>
      ({
        revision,
        state: { kind: "draft", body, not_sent: false },
      }) as const;
    expect(state.hasPostedEditText).toBe(false);
    expect(state.hasSubmittedEditText).toBe(false);
    // A persisted submitted edit counts before the Files diff loads (#1327).
    state.view = {
      ...state.view!,
      unsent_submitted_edits: [{ comment: "PRRC_1", saved: draft(2, "Saved on disk") }],
    };
    expect(state.submittedEditUnsent("PRRC_1")).toEqual(draft(2, "Saved on disk"));
    expect(state.hasSubmittedEditText).toBe(true);
    expect(state.hasUnsentText).toBe(true);
    // A composer note through Files lands on the view too, and a newer discarded note clears the count.
    state.files.noteSubmittedUnsent("PRRC_1", draft(3, "Local edit"));
    expect(state.submittedEditUnsent("PRRC_1")).toEqual(draft(3, "Local edit"));
    expect(state.files.unsentSubmitted("PRRC_1")).toEqual(draft(3, "Local edit"));
    // An older note loses to the read's newer revision.
    state.files.noteSubmittedUnsent("PRRC_1", draft(1, "Older"));
    expect(state.submittedEditUnsent("PRRC_1")).toEqual(draft(3, "Local edit"));
    // A newer read replaces the held note.
    state.view = {
      ...state.view!,
      unsent_submitted_edits: [{ comment: "PRRC_1", saved: draft(5, "From the read") }],
    };
    expect(state.submittedEditUnsent("PRRC_1")).toEqual(draft(5, "From the read"));
    state.files.noteSubmittedUnsent("PRRC_1", { revision: 6, state: { kind: "empty" } });
    expect(state.submittedEditUnsent("PRRC_1")).toEqual({ revision: 6, state: { kind: "empty" } });
    expect(state.hasSubmittedEditText).toBe(false);
    expect(state.hasPostedEditText).toBe(false);

    // A read carrying a posted edit's text alone also counts.
    state.view = {
      ...state.view!,
      unsent_posted_edits: [{ comment: "IC_1", saved: draft(1, "Posted edit") }],
    };
    expect(state.hasPostedEditText).toBe(true);
    state.stop();
  });

  it("feeds each Files read's submitted edits to the one owner, so the seed reader sees the newer draft", async () => {
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());
    await state.load();
    const draft = (revision: number, body: string) =>
      ({
        revision,
        state: { kind: "draft", body, not_sent: false },
      }) as const;
    // The Detail note holds an older empty tombstone; the Files read holds the newer draft.
    state.files.noteSubmittedUnsent("PRRC_1", { revision: 2, state: { kind: "empty" } });
    // A later Files load feeds its read to the owner (#1347).
    vi.mocked(commands.pullRequestFiles).mockResolvedValue(
      ok(readyFiles(0, { unsent_submitted_edits: [{ comment: "PRRC_1", saved: draft(3, "From Files") }] })),
    );
    await state.files.ask();
    // The seed path — the Conversation badge and the composer — answers from the owner alone.
    expect(state.submittedEditUnsent("PRRC_1")).toEqual(draft(3, "From Files"));
    expect(state.files.unsentSubmitted("PRRC_1")).toEqual(draft(3, "From Files"));
    expect(state.hasSubmittedEditText).toBe(true);
    state.stop();
  });

  it("retires a submitted-edit note stored before any read once a later read drops the entry that outranked it", () => {
    const at = (revision: number, body: string): SavedUnsent => ({
      revision,
      state: { kind: "draft", body, not_sent: false },
    });
    const state = new PrViewState("python/cpython", 15, undefined, new PanesState());
    // A note handed over before the first read: no view yet, so the reader answers with it alone.
    state.noteSubmittedEditUnsent("PRRC_1", at(2, "Before any read"));
    expect(state.submittedEditUnsent("PRRC_1")).toEqual(at(2, "Before any read"));
    expect(state.hasSubmittedEditText).toBe(true);

    // A read carrying a newer entry outranks it; the note stays stored but outranked.
    state.view = {
      ...view,
      unsent_submitted_edits: [{ comment: "PRRC_1", saved: at(5, "From the read") }],
    };
    expect(state.submittedEditUnsent("PRRC_1")).toEqual(at(5, "From the read"));

    // A still later read drops that entry: the outranked note goes with it, and stays gone even
    // for a note at the dropped entry's own revision (#1425).
    state.view = { ...view, unsent_submitted_edits: [] };
    expect(state.submittedEditUnsent("PRRC_1")).toBeUndefined();
    expect(state.hasSubmittedEditText).toBe(false);
    state.noteSubmittedEditUnsent("PRRC_1", at(5, "Resurrection attempt"));
    expect(state.submittedEditUnsent("PRRC_1")).toBeUndefined();

    // A genuinely newer edit after the drop saves normally.
    state.noteSubmittedEditUnsent("PRRC_1", at(6, "Edited after the drop"));
    expect(state.submittedEditUnsent("PRRC_1")).toEqual(at(6, "Edited after the drop"));
    expect(state.hasSubmittedEditText).toBe(true);
    state.stop();
  });

  it("retires a submitted-edit note stored before any read when a Files read drops the entry that outranked it", async () => {
    const at = (revision: number, body: string): SavedUnsent => ({
      revision,
      state: { kind: "draft", body, not_sent: false },
    });
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());
    await state.load();
    state.noteSubmittedEditUnsent("PRRC_1", at(2, "Before any read"));
    expect(state.submittedEditUnsent("PRRC_1")).toEqual(at(2, "Before any read"));

    // A Files read carrying a newer entry outranks the note; a still later Files read drops it.
    vi.mocked(commands.pullRequestFiles).mockResolvedValue(
      ok(readyFiles(0, { unsent_submitted_edits: [{ comment: "PRRC_1", saved: at(5, "From Files") }] })),
    );
    await state.files.ask();
    expect(state.submittedEditUnsent("PRRC_1")).toEqual(at(5, "From Files"));
    vi.mocked(commands.pullRequestFiles).mockResolvedValue(ok(readyFiles(0)));
    await state.files.ask();
    expect(state.submittedEditUnsent("PRRC_1")).toBeUndefined();
    expect(state.hasSubmittedEditText).toBe(false);
    state.noteSubmittedEditUnsent("PRRC_1", at(5, "Resurrection attempt"));
    expect(state.submittedEditUnsent("PRRC_1")).toBeUndefined();

    state.noteSubmittedEditUnsent("PRRC_1", at(6, "Edited after the drop"));
    expect(state.submittedEditUnsent("PRRC_1")).toEqual(at(6, "Edited after the drop"));
    expect(state.hasSubmittedEditText).toBe(true);
    state.stop();
  });

  it("does not keep a submitted edit a Files read handed the owner when a view read drops its entry", async () => {
    const at = (revision: number, body: string): SavedUnsent => ({
      revision,
      state: { kind: "draft", body, not_sent: false },
    });
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());
    await state.load();
    // The PR view read holds an entry, and a newer Files read hands the same place to the owner.
    state.view = {
      ...view,
      unsent_submitted_edits: [{ comment: "PRRC_1", saved: at(2, "From the read") }],
    };
    vi.mocked(commands.pullRequestFiles).mockResolvedValue(
      ok(readyFiles(0, { unsent_submitted_edits: [{ comment: "PRRC_1", saved: at(3, "From Files") }] })),
    );
    await state.files.ask();
    expect(state.submittedEditUnsent("PRRC_1")).toEqual(at(3, "From Files"));

    // Dropping the entry in the PR view read drops the read entry the Files feed stored with it.
    state.view = { ...view, unsent_submitted_edits: [] };
    expect(state.submittedEditUnsent("PRRC_1")).toBeUndefined();
    expect(state.hasSubmittedEditText).toBe(false);

    // The next Files read's dropped entry goes the same way.
    vi.mocked(commands.pullRequestFiles).mockResolvedValue(
      ok(
        readyFiles(0, { unsent_submitted_edits: [{ comment: "PRRC_1", saved: at(4, "From Files again") }] }),
      ),
    );
    await state.files.ask();
    expect(state.submittedEditUnsent("PRRC_1")).toEqual(at(4, "From Files again"));
    vi.mocked(commands.pullRequestFiles).mockResolvedValue(ok(readyFiles(0)));
    await state.files.ask();
    expect(state.submittedEditUnsent("PRRC_1")).toBeUndefined();
    expect(state.hasSubmittedEditText).toBe(false);
    state.stop();
  });

  it("answers a submitted edit from the newer PR view read when a Files read hands an older one", async () => {
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());
    await state.load();
    state.view = {
      ...view,
      unsent_submitted_edits: [{ comment: "PRRC_1", saved: unsentDraft(5, "From the view") }],
    };
    vi.mocked(commands.pullRequestFiles).mockResolvedValue(
      ok(
        readyFiles(0, {
          unsent_submitted_edits: [{ comment: "PRRC_1", saved: unsentDraft(3, "From Files") }],
        }),
      ),
    );
    await state.files.ask();

    expect(state.submittedEditUnsent("PRRC_1")).toEqual(unsentDraft(5, "From the view"));
    expect(state.files.unsentSubmitted("PRRC_1")).toEqual(unsentDraft(5, "From the view"));
    state.stop();
  });

  it("keeps the newer Files-fed submitted edit when a later Files read carries an older revision", async () => {
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());
    await state.load();
    vi.mocked(commands.pullRequestFiles).mockResolvedValue(
      ok(readyFiles(0, { unsent_submitted_edits: [{ comment: "PRRC_1", saved: unsentDraft(5, "Newer") }] })),
    );
    await state.files.ask();
    expect(state.submittedEditUnsent("PRRC_1")).toEqual(unsentDraft(5, "Newer"));

    vi.mocked(commands.pullRequestFiles).mockResolvedValue(
      ok(readyFiles(0, { unsent_submitted_edits: [{ comment: "PRRC_1", saved: unsentDraft(3, "Older") }] })),
    );
    await state.files.ask();
    expect(state.submittedEditUnsent("PRRC_1")).toEqual(unsentDraft(5, "Newer"));
    expect(state.files.unsentSubmitted("PRRC_1")).toEqual(unsentDraft(5, "Newer"));

    vi.mocked(commands.pullRequestFiles).mockResolvedValue(
      ok(readyFiles(0, { unsent_submitted_edits: [{ comment: "PRRC_1", saved: unsentDraft(6, "Newest") }] })),
    );
    await state.files.ask();
    expect(state.submittedEditUnsent("PRRC_1")).toEqual(unsentDraft(6, "Newest"));
    state.stop();
  });

  it("says whether a submitted edit is safe from the Conversation alone, before the diff loads", async () => {
    const state = new PrViewState("python/cpython", 11, undefined, new PanesState());
    expect(state.submittedEditProblem("PRRC_9", "Old text")).toBeUndefined();
    await state.load();
    expect(state.files.view).toBeUndefined();
    // The read so far holds no content: nothing to answer with yet.
    expect(state.submittedEditProblem("PRRC_9", "Old text")).toBeUndefined();

    type Content = NonNullable<Extract<PrView, { content: unknown }>["content"]>;
    const withReviews = (content: Content) => ({ ...state.view!, content });
    const content = (reviews: Content["reviews"]): Content => ({
      body: "",
      can_edit: false,
      body_html: "",
      comments: [],
      earlier_comments: 0,
      events: [],
      earlier_events: 0,
      opened_at: null,
      reviews,
      earlier_reviews: 0,
    });
    const review = (
      body: string,
      submission: "submitted" | "pending" = "submitted",
    ): Content["reviews"][number] =>
      reviewedThread(ownOpeningComment({ body, body_html: `<p>${body}</p>`, submission }));

    // The Conversation holds the comment with the captured text: safe on both surfaces.
    state.view = withReviews(content([review("Old text")]));
    expect(state.submittedEditProblem("PRRC_9", "Old text")).toBeUndefined();
    expect(state.files.submittedEditProblem("PRRC_9", "Old text")).toBeUndefined();

    // It holds another body now, so the edit is unsafe and keeps its text with the reason (#1327). The
    // thread's words stay the captured text, so only its comment body can refuse the save.
    state.view = withReviews(
      content([
        reviewedThread(
          ownOpeningComment({ body: "Changed on GitHub", body_html: "<p>Changed on GitHub</p>" }),
          {
            words: "Old text",
          },
        ),
      ]),
    );
    expect(state.submittedEditProblem("PRRC_9", "Old text")).toBe(
      "This comment has changed on GitHub since you opened it. Your edit is kept; reopen the PR to see the change.",
    );
    expect(state.files.submittedEditProblem("PRRC_9", "Old text")).toBe(
      "This comment has changed on GitHub since you opened it. Your edit is kept; reopen the PR to see the change.",
    );

    // It no longer holds the comment as submitted at all.
    state.view = withReviews(content([review("Old text", "pending")]));
    expect(state.submittedEditProblem("PRRC_9", "Old text")).toBe(
      "This comment is no longer in the PR. Your edit is kept; reopen the PR to see it.",
    );
    state.view = withReviews(content([]));
    expect(state.submittedEditProblem("PRRC_9", "Old text")).toBe(
      "This comment is no longer in the PR. Your edit is kept; reopen the PR to see it.",
    );
    // A view whose content carries no Reviews says nothing: the Files diff answers for it.
    const bare = {
      ...state.view!,
      content: { body_html: "", comments: [] },
    } as unknown as NonNullable<typeof state.view>;
    state.view = bare;
    expect(state.submittedEditProblem("PRRC_9", "Old text")).toBeUndefined();

    // A saved submitted edit opens read-only through Files before its diff has loaded.
    state.view = {
      ...state.view!,
      unsent_submitted_edits: [
        {
          comment: "PRRC_9",
          saved: {
            revision: 1,
            state: { kind: "draft", body: "Saved edit", not_sent: false },
          },
        },
      ],
    };
    expect(state.files.canOpenSubmittedEdit("PRRC_9", true)).toBe(true);
    state.files.openSubmittedEdit("PRRC_9", "Old text", true);
    expect(state.files.editSubmitted).toEqual({ comment: "PRRC_9", original: "Old text" });
    state.stop();
  });
});
