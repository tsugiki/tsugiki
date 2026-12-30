import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { commands, events } from "$lib/data/bindings";
import { done, ok, refused } from "$lib/testing/fixtures";
import { catchChanged } from "$lib/testing/state";
import { IssueViewState, type IssueView } from "./issue-view.svelte";

vi.mock("$lib/data/bindings", () => ({
  commands: { issue: vi.fn(), openIssue: vi.fn(), hideItem: vi.fn(), showItem: vi.fn(), closeItem: vi.fn() },
  events: {
    acted: { listen: vi.fn() },
    changed: { listen: vi.fn() },
    readFailed: { listen: vi.fn(async () => () => {}) },
  },
}));

const view = (title: string): IssueView => ({
  number: 7,
  title,
  state: "OPEN",
  people: ["issue-author"],
  mute_author: { kind: "mute", login: "issue-author" },
  pinned: false,
  updated_at: "2026-11-04T10:00:00Z",
  issue_updated_at: "2026-11-04T10:00:00Z",
  pull_requests: [],
  merged: [],
  merged_count: 0,
  author: "issue-author",
  assignees: [],
  labels: [],
  needs_attention: [],
  hidden: null,
  unsent: null,
  unsent_posted_edits: [],
  unsent_title: null,
  unsent_body: null,
  viewer: null,
  pending_close: null,
  content: null,
  seen: { mark: { numbers: [7], up_to: null, findings: [] }, state: "seen" },
});

describe("IssueViewState", () => {
  beforeEach(() => {
    vi.resetAllMocks();
    vi.mocked(commands.openIssue).mockResolvedValue(done);
    for (const move of [commands.hideItem, commands.showItem, commands.closeItem])
      vi.mocked(move).mockResolvedValue(done);
    vi.mocked(commands.issue).mockResolvedValue(ok(view("First")));
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("opens the Issue with the core and holds what it answers", async () => {
    catchChanged();
    const state = new IssueViewState("python/cpython", 7);
    expect(state.view).toBeUndefined();

    await state.load();

    expect(commands.openIssue).toHaveBeenCalledWith("python/cpython", 7);
    expect(commands.issue).toHaveBeenCalledWith("python/cpython", 7);
    expect(state.view?.title).toBe("First");
    state.stop();
  });

  it("holds null for an Issue Tsugiki doesn't hold", async () => {
    catchChanged();
    vi.mocked(commands.issue).mockResolvedValue(ok(null));
    const state = new IssueViewState("python/cpython", 7);

    await state.load();

    expect(state.view).toBeNull();
    state.stop();
  });

  it("forgets why a read failed once a later read saves the Issue it doesn't hold", async () => {
    const { send } = catchChanged();
    vi.mocked(commands.issue).mockResolvedValue(ok(null));
    const state = new IssueViewState("python/cpython", 7);
    await state.load();
    state.failedRead = "waits_on_github";

    send("python/cpython", [8]);
    expect(state.failedRead).toBe("waits_on_github");
    send("python/cpython", [7]);

    expect(state.failedRead).toBeUndefined();
    state.stop();
  });

  it("keeps why a read failed when the Issue it holds changes, as Mark Seen changes it too", async () => {
    const { send } = catchChanged();
    const state = new IssueViewState("python/cpython", 7);
    await state.load();
    state.failedRead = "waits_on_github";

    send("python/cpython", [7]);

    expect(state.failedRead).toBe("waits_on_github");
    state.stop();
  });

  it("asks again when its Repository changes, and only then", async () => {
    const { send } = catchChanged();
    const state = new IssueViewState("python/cpython", 7);
    await state.load();
    vi.mocked(commands.issue).mockResolvedValue(ok(view("Second")));

    send("python/other");
    await vi.waitFor(() => {
      expect(commands.issue).toHaveBeenCalledTimes(1);
    });
    send("python/cpython");

    await vi.waitFor(() => {
      expect(state.view?.title).toBe("Second");
    });
    state.stop();
  });

  it("opening it again tells the core again", async () => {
    catchChanged();
    const state = new IssueViewState("python/cpython", 7);
    await state.load();

    await state.open();

    expect(commands.openIssue).toHaveBeenCalledTimes(2);
    state.stop();
  });

  it("leaves reading the Issue from GitHub again to the core, which hears when a PR hides it and it shows", async () => {
    vi.useFakeTimers();
    catchChanged();
    const state = new IssueViewState("python/cpython", 7);
    await state.load();

    await vi.advanceTimersByTimeAsync(120_000);
    state.hide();
    await vi.waitFor(() => {
      expect(commands.hideItem).toHaveBeenCalledExactlyOnceWith("python/cpython", 7);
    });
    state.show();
    await vi.waitFor(() => {
      expect(commands.showItem).toHaveBeenCalledExactlyOnceWith("python/cpython", 7);
    });

    expect(commands.openIssue).toHaveBeenCalledOnce();
    state.stop();
  });

  it("tells the core the user left the Issue once it stops", async () => {
    catchChanged();
    const state = new IssueViewState("python/cpython", 7);
    await state.load();

    state.stop();

    await vi.waitFor(() => {
      expect(commands.closeItem).toHaveBeenCalledExactlyOnceWith("python/cpython", 7);
    });
  });

  it("tells the core what the user did only once it has answered the opening", async () => {
    catchChanged();
    const opening = Promise.withResolvers<typeof done>();
    vi.mocked(commands.openIssue).mockReturnValueOnce(opening.promise);
    const state = new IssueViewState("python/cpython", 7);
    const loading = state.load();
    await vi.waitFor(() => {
      expect(commands.openIssue).toHaveBeenCalledOnce();
    });

    state.stop();
    await Promise.resolve();
    expect(commands.closeItem).not.toHaveBeenCalled();
    opening.resolve(done);
    await loading;

    await vi.waitFor(() => {
      expect(commands.closeItem).toHaveBeenCalledOnce();
    });
  });

  it("has nothing to catch up on once it shows, when it was opened again while hidden", async () => {
    const { send } = catchChanged();
    const state = new IssueViewState("python/cpython", 7);
    await state.load();
    state.hide();
    send("python/cpython");

    await state.open();
    state.show();

    expect(commands.issue).toHaveBeenCalledTimes(2);
    // Opening shows the Issue to the core, so the view says again that it's hidden, until it shows.
    await vi.waitFor(() => {
      expect(commands.showItem).toHaveBeenCalledOnce();
    });
    expect(commands.hideItem).toHaveBeenCalledTimes(2);
    // The core counts each view of an item once, so opening again closes first.
    expect(commands.closeItem).toHaveBeenCalledOnce();
    state.stop();
  });

  it("comes back as it was, without asking the core, when nothing changed while it was hidden", async () => {
    const { send } = catchChanged();
    const state = new IssueViewState("python/cpython", 7);
    await state.load();

    state.hide();
    send("python/other");
    state.show();
    await Promise.resolve();

    expect(state.view?.title).toBe("First");
    expect(commands.issue).toHaveBeenCalledOnce();
    state.stop();
  });

  it("asks the core again once it shows, when its Repository changed while it was hidden", async () => {
    const { send } = catchChanged();
    const state = new IssueViewState("python/cpython", 7);
    await state.load();
    vi.mocked(commands.issue).mockResolvedValue(ok(view("Second")));

    state.hide();
    send("python/cpython");
    send("python/cpython");
    await Promise.resolve();
    expect(commands.issue).toHaveBeenCalledOnce();
    state.show();

    await vi.waitFor(() => {
      expect(state.view?.title).toBe("Second");
    });
    expect(commands.issue).toHaveBeenCalledTimes(2);
    expect(commands.openIssue).toHaveBeenCalledOnce();
    state.stop();
  });

  it("stops listening when told to", async () => {
    const { stop } = catchChanged();
    const state = new IssueViewState("python/cpython", 7);
    await state.load();

    state.stop();

    expect(stop).toHaveBeenCalledOnce();
  });

  it("stops listening if it was told to while the listener was on its way", async () => {
    const { stop } = catchChanged();
    const state = new IssueViewState("python/cpython", 7);
    const loading = state.load();

    state.stop();
    await loading;

    expect(stop).toHaveBeenCalledOnce();
    expect(commands.openIssue).not.toHaveBeenCalled();
    expect(commands.closeItem).not.toHaveBeenCalled();
  });

  it("says so when it can't listen", async () => {
    vi.mocked(events.changed.listen).mockRejectedValue(new Error("no events"));
    const state = new IssueViewState("python/cpython", 7);

    await state.load();

    expect(state.error).toBe("Error: no events");
    expect(commands.openIssue).not.toHaveBeenCalled();
  });

  it("says why the core refused to open it, and the next good read clears only a read's error", async () => {
    catchChanged();
    vi.mocked(commands.openIssue).mockResolvedValue(refused("no database"));
    vi.mocked(commands.issue).mockResolvedValue(refused("no database"));
    const state = new IssueViewState("python/cpython", 7);

    await state.load();
    expect(state.error).toBe("no database");

    vi.mocked(commands.openIssue).mockResolvedValue(done);
    vi.mocked(commands.issue).mockResolvedValue(ok(view("First")));
    await state.open();

    expect(state.error).toBeUndefined();
    state.stop();
  });

  it("says so when the core doesn't answer at all", async () => {
    catchChanged();
    vi.mocked(commands.openIssue).mockRejectedValue(new Error("no core"));
    vi.mocked(commands.issue).mockRejectedValue(new Error("no core"));
    const state = new IssueViewState("python/cpython", 7);

    await state.load();

    expect(state.error).toBe("Error: no core");
    state.stop();
  });

  it("drops an older answer that arrives late", async () => {
    const { send } = catchChanged();
    const older = Promise.withResolvers<ReturnType<typeof ok<IssueView>>>();
    const state = new IssueViewState("python/cpython", 7);
    await state.load();
    vi.mocked(commands.issue).mockReturnValueOnce(older.promise);
    vi.mocked(commands.issue).mockResolvedValue(ok(view("Newer")));

    send("python/cpython");
    send("python/cpython");
    await vi.waitFor(() => {
      expect(state.view?.title).toBe("Newer");
    });
    older.resolve(ok(view("Older")));
    await Promise.resolve();

    expect(state.view?.title).toBe("Newer");
    state.stop();
  });

  it("keeps a newer local Unsent text revision when a delayed read returns an older one", async () => {
    const { send } = catchChanged();
    const state = new IssueViewState("python/cpython", 7);
    state.noteUnsent({ revision: 1, state: { kind: "empty" } });
    await state.load();

    state.noteUnsent({
      revision: 3,
      state: { kind: "draft", body: "Local edit", not_sent: false },
    });
    // An older local note is ignored.
    state.noteUnsent({
      revision: 2,
      state: { kind: "draft", body: "Stale note", not_sent: false },
    });
    expect(state.view?.unsent).toEqual({
      revision: 3,
      state: { kind: "draft", body: "Local edit", not_sent: false },
    });

    // A read returning an older revision preserves the newer local Unsent text.
    vi.mocked(commands.issue).mockResolvedValueOnce(
      ok({
        ...view("Updated"),
        unsent: {
          revision: 2,
          state: { kind: "draft", body: "Older", not_sent: false },
        },
      }),
    );
    send("python/cpython");
    await vi.waitFor(() => {
      expect(state.view?.title).toBe("Updated");
    });
    expect(state.view?.unsent).toEqual({
      revision: 3,
      state: { kind: "draft", body: "Local edit", not_sent: false },
    });

    // A read returning a newer revision replaces it.
    vi.mocked(commands.issue).mockResolvedValueOnce(
      ok({ ...view("Cleared"), unsent: { revision: 4, state: { kind: "empty" } } }),
    );
    send("python/cpython");
    await vi.waitFor(() => {
      expect(state.view?.title).toBe("Cleared");
    });
    expect(state.view?.unsent).toEqual({ revision: 4, state: { kind: "empty" } });
    state.stop();
  });

  it("holds a posted edit's Unsent text over the read, latest revision winning", async () => {
    catchChanged();
    const state = new IssueViewState("python/cpython", 7);
    await state.load();

    const draft = (revision: number, body: string) =>
      ({
        revision,
        state: { kind: "draft", body, not_sent: false },
      }) as const;
    state.notePostedEditUnsent("IC_1", draft(2, "Local edit"));
    expect(state.postedEditUnsent("IC_1")).toEqual(draft(2, "Local edit"));
    // An older note is ignored; the same revision replaces.
    state.notePostedEditUnsent("IC_1", draft(1, "Stale note"));
    expect(state.postedEditUnsent("IC_1")).toEqual(draft(2, "Local edit"));
    state.notePostedEditUnsent("IC_1", draft(2, "Same revision"));
    expect(state.postedEditUnsent("IC_1")).toEqual(draft(2, "Same revision"));
    expect(state.hasPostedEditText).toBe(true);

    // A read carrying a newer revision wins over the local note.
    state.view = {
      ...state.view!,
      unsent_posted_edits: [{ comment: "IC_1", saved: draft(3, "From the read") }],
    };
    expect(state.postedEditUnsent("IC_1")).toEqual(draft(3, "From the read"));
    // An older local note still loses to the read; a newer one wins again.
    state.notePostedEditUnsent("IC_1", draft(2, "Older"));
    expect(state.postedEditUnsent("IC_1")).toEqual(draft(3, "From the read"));
    state.notePostedEditUnsent("IC_1", draft(4, "Newer local"));
    expect(state.postedEditUnsent("IC_1")).toEqual(draft(4, "Newer local"));
    expect(state.postedEditUnsent("IC_other")).toBeUndefined();

    // Without the view's remote entry, the local note alone counts.
    state.view = { ...state.view!, unsent_posted_edits: [] };
    expect(state.hasPostedEditText).toBe(true);
    // A discarded edit clears the count even while a read still carries the earlier revision.
    state.view = {
      ...state.view!,
      unsent_posted_edits: [{ comment: "IC_1", saved: draft(3, "From the read") }],
    };
    state.notePostedEditUnsent("IC_1", { revision: 5, state: { kind: "empty" } });
    expect(state.postedEditUnsent("IC_1")).toEqual({ revision: 5, state: { kind: "empty" } });
    expect(state.hasPostedEditText).toBe(false);

    // A note older than the read's entry, for a comment with no local note held, is never
    // stored either, so it cannot resurface when a later read drops that entry (#1383).
    state.view = {
      ...state.view!,
      unsent_posted_edits: [{ comment: "IC_2", saved: draft(6, "From the read") }],
    };
    state.notePostedEditUnsent("IC_2", draft(4, "Stale note"));
    expect(state.postedEditUnsent("IC_2")).toEqual(draft(6, "From the read"));
    state.view = { ...state.view!, unsent_posted_edits: [] };
    expect(state.postedEditUnsent("IC_2")).toBeUndefined();
    expect(state.postedEditUnsent("IC_1")).toEqual({ revision: 5, state: { kind: "empty" } });
    expect(state.hasPostedEditText).toBe(false);

    // A note at the read's own revision, with no local note held, is stored and wins the
    // tie once the read's entry goes: the guard drops only strictly older notes (#1383).
    state.view = {
      ...state.view!,
      unsent_posted_edits: [{ comment: "IC_3", saved: draft(6, "From the read") }],
    };
    state.notePostedEditUnsent("IC_3", draft(6, "Same revision"));
    expect(state.postedEditUnsent("IC_3")).toEqual(draft(6, "Same revision"));
    state.view = { ...state.view!, unsent_posted_edits: [] };
    expect(state.postedEditUnsent("IC_3")).toEqual(draft(6, "Same revision"));
    state.stop();
  });

  it("retires a posted-edit note stored before any read once a later read drops the entry that outranked it", async () => {
    catchChanged();
    const state = new IssueViewState("python/cpython", 7);

    const draft = (revision: number, body: string) =>
      ({
        revision,
        state: { kind: "draft", body, not_sent: false },
      }) as const;
    // A note handed over before the first read: no view yet, so the reader answers with it alone.
    state.notePostedEditUnsent("IC_1", draft(2, "Before any read"));
    expect(state.postedEditUnsent("IC_1")).toEqual(draft(2, "Before any read"));
    expect(state.hasPostedEditText).toBe(true);

    // A read carrying a newer entry outranks it; the note stays stored but outranked.
    state.view = {
      ...view("First"),
      unsent_posted_edits: [{ comment: "IC_1", saved: draft(5, "From the read") }],
    };
    expect(state.postedEditUnsent("IC_1")).toEqual(draft(5, "From the read"));

    // A still later read drops that entry: the outranked note goes with it, and stays gone even
    // for a note at the dropped entry's own revision (#1410).
    state.view = { ...state.view!, unsent_posted_edits: [] };
    expect(state.postedEditUnsent("IC_1")).toBeUndefined();
    expect(state.hasPostedEditText).toBe(false);
    state.notePostedEditUnsent("IC_1", draft(5, "Resurrection attempt"));
    expect(state.postedEditUnsent("IC_1")).toBeUndefined();

    // A genuinely newer edit after the drop saves normally.
    state.notePostedEditUnsent("IC_1", draft(6, "Edited after the drop"));
    expect(state.postedEditUnsent("IC_1")).toEqual(draft(6, "Edited after the drop"));
    expect(state.hasPostedEditText).toBe(true);

    // Another comment's note the dropped entry never outranked is untouched.
    state.notePostedEditUnsent("IC_2", draft(2, "Kept"));
    state.view = {
      ...state.view!,
      unsent_posted_edits: [{ comment: "IC_2", saved: draft(1, "Older read") }],
    };
    expect(state.postedEditUnsent("IC_2")).toEqual(draft(2, "Kept"));
    state.view = { ...state.view!, unsent_posted_edits: [] };
    expect(state.postedEditUnsent("IC_2")).toEqual(draft(2, "Kept"));
    state.stop();
  });

  it("retires title and body notes stored before any read once a later read drops the entry that outranked it", async () => {
    catchChanged();
    const state = new IssueViewState("python/cpython", 7);

    const draft = (revision: number, body: string) =>
      ({
        revision,
        state: { kind: "draft", body, not_sent: false },
      }) as const;
    // Notes handed over before the first read: no view yet, so the readers answer with them alone.
    state.noteItemTitleUnsent(draft(2, "Title before any read"));
    state.noteItemBodyUnsent(draft(2, "Body before any read"));
    expect(state.itemTitleUnsent()).toEqual(draft(2, "Title before any read"));
    expect(state.itemBodyUnsent()).toEqual(draft(2, "Body before any read"));
    expect(state.hasItemEditText).toBe(true);

    // A read carrying newer entries outranks both; the notes stay stored but outranked.
    state.view = {
      ...view("First"),
      unsent_title: draft(5, "Title from the read"),
      unsent_body: draft(5, "Body from the read"),
    };
    expect(state.itemTitleUnsent()).toEqual(draft(5, "Title from the read"));
    expect(state.itemBodyUnsent()).toEqual(draft(5, "Body from the read"));

    // A still later read drops those entries: the outranked notes go with them, and stay gone
    // even for notes at the dropped entries' own revisions (#1410).
    state.view = { ...state.view!, unsent_title: null, unsent_body: null };
    expect(state.itemTitleUnsent()).toBeUndefined();
    expect(state.itemBodyUnsent()).toBeUndefined();
    expect(state.hasItemEditText).toBe(false);
    state.noteItemTitleUnsent(draft(5, "Title resurrection attempt"));
    state.noteItemBodyUnsent(draft(5, "Body resurrection attempt"));
    expect(state.itemTitleUnsent()).toBeUndefined();
    expect(state.itemBodyUnsent()).toBeUndefined();

    // Genuinely newer edits after the drop save normally.
    state.noteItemTitleUnsent(draft(6, "Title edited after the drop"));
    state.noteItemBodyUnsent(draft(6, "Body edited after the drop"));
    expect(state.itemTitleUnsent()).toEqual(draft(6, "Title edited after the drop"));
    expect(state.itemBodyUnsent()).toEqual(draft(6, "Body edited after the drop"));
    expect(state.hasItemEditText).toBe(true);
    state.stop();
  });

  it("holds a title and description edit's Unsent text over the read, latest revision winning", async () => {
    catchChanged();
    const state = new IssueViewState("python/cpython", 7);
    await state.load();

    const draft = (revision: number, body: string) =>
      ({
        revision,
        state: { kind: "draft", body, not_sent: false },
      }) as const;
    state.noteItemTitleUnsent(draft(2, "Local title"));
    expect(state.itemTitleUnsent()).toEqual(draft(2, "Local title"));
    // An older note is ignored; the same revision replaces.
    state.noteItemTitleUnsent(draft(1, "Stale note"));
    expect(state.itemTitleUnsent()).toEqual(draft(2, "Local title"));
    state.noteItemTitleUnsent(draft(2, "Same revision"));
    expect(state.itemTitleUnsent()).toEqual(draft(2, "Same revision"));
    expect(state.hasItemEditText).toBe(true);

    // The description's place plays by the same rule, and either place counts.
    state.noteItemBodyUnsent(draft(2, "Local description"));
    state.noteItemBodyUnsent(draft(1, "Stale note"));
    expect(state.itemBodyUnsent()).toEqual(draft(2, "Local description"));
    state.noteItemTitleUnsent({ revision: 3, state: { kind: "empty" } });
    state.noteItemBodyUnsent({ revision: 3, state: { kind: "empty" } });
    expect(state.hasItemEditText).toBe(false);

    // A read carrying a newer revision wins over the local note, and a read that drops that
    // entry retires the outranked local note with it (#1410).
    state.noteItemTitleUnsent(draft(4, "Newer local"));
    state.view = { ...state.view!, unsent_title: draft(3, "From the read") };
    expect(state.itemTitleUnsent()).toEqual(draft(4, "Newer local"));
    state.view = { ...state.view!, unsent_title: draft(5, "From the read") };
    expect(state.itemTitleUnsent()).toEqual(draft(5, "From the read"));
    state.view = { ...state.view!, unsent_title: null };
    expect(state.itemTitleUnsent()).toBeUndefined();
    expect(state.itemBodyUnsent()).toEqual({ revision: 3, state: { kind: "empty" } });

    // A note newer than the local note but older than the read's place is never stored, so
    // nothing resurfaces when a later read drops that place (#1383, #1410).
    state.view = { ...state.view!, unsent_title: draft(7, "From the read") };
    state.noteItemTitleUnsent(draft(5, "Stale note"));
    state.view = { ...state.view!, unsent_title: null };
    expect(state.itemTitleUnsent()).toBeUndefined();

    state.view = { ...state.view!, unsent_body: draft(5, "From the read") };
    state.noteItemBodyUnsent(draft(4, "Stale note"));
    state.view = { ...state.view!, unsent_body: null };
    // The read that dropped the outranking entry retired only the outranked local note; the body's
    // own cleared revision stands, as no read outranked it (#1410).
    expect(state.itemBodyUnsent()).toBeUndefined();
    state.noteItemBodyUnsent({ revision: 6, state: { kind: "empty" } });
    expect(state.itemBodyUnsent()).toEqual({ revision: 6, state: { kind: "empty" } });

    // A genuinely newer edit after the drop saves normally (#1410).
    state.noteItemTitleUnsent(draft(8, "Edited after the drop"));
    expect(state.itemTitleUnsent()).toEqual(draft(8, "Edited after the drop"));

    // A note at the read's own revision, with no newer local note held, is stored and wins
    // the tie once the read's place goes (#1383).
    state.view = { ...state.view!, unsent_title: null };
    const tide = new IssueViewState("python/cpython", 7);
    await tide.load();
    tide.view = { ...tide.view!, unsent_title: draft(6, "From the read") };
    tide.noteItemTitleUnsent(draft(6, "Same revision"));
    expect(tide.itemTitleUnsent()).toEqual(draft(6, "Same revision"));
    tide.view = { ...tide.view!, unsent_title: null };
    expect(tide.itemTitleUnsent()).toEqual(draft(6, "Same revision"));

    tide.view = { ...tide.view!, unsent_body: draft(6, "From the read") };
    tide.noteItemBodyUnsent(draft(6, "Same revision"));
    expect(tide.itemBodyUnsent()).toEqual(draft(6, "Same revision"));
    tide.view = { ...tide.view!, unsent_body: null };
    expect(tide.itemBodyUnsent()).toEqual(draft(6, "Same revision"));
    tide.stop();
    state.stop();
  });
});
