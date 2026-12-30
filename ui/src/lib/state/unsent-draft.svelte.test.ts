import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ok, saved } from "$lib/testing/fixtures";
import type { SavedUnsent, UnsentKey } from "./item-write";

vi.mock("./item-write", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./item-write")>();
  return { ...actual, saveUnsentText: vi.fn() };
});

const saveUnsent = vi.mocked(
  (await import("./item-write")).saveUnsentText as typeof import("./item-write").saveUnsentText,
);

const { UnsentDraft } = await import("./unsent-draft.svelte");

const newThreadKey: UnsentKey = {
  repository: "python/cpython",
  kind: "new_thread",
  number: 42,
  target: { kind: "file", path: "Lib/ast.py" },
};
const conversationKey: UnsentKey = { repository: "python/cpython", kind: "conversation", number: 42 };

const stranded: SavedUnsent = {
  revision: 2,
  state: { kind: "stranded", body: "Stranded words", not_sent: false },
};
const olderDraft: SavedUnsent = {
  revision: 1,
  state: { kind: "draft", body: "Stranded words", not_sent: false },
};
const equalDraft: SavedUnsent = {
  revision: 2,
  state: { kind: "draft", body: "Stranded words", not_sent: false },
};

beforeEach(() => {
  // An edit's debounced save never fires here; these tests read the state #notify emits synchronously.
  vi.useFakeTimers();
});

afterEach(() => {
  vi.clearAllTimers();
  vi.useRealTimers();
});

it("holds stranded text against a delayed older or equal draft read, and the next edit stays stranded", () => {
  const noted: SavedUnsent[] = [];
  const draft = new UnsentDraft("hold-old", newThreadKey, stranded, (saved) => noted.push(saved));
  draft.follow(olderDraft);
  expect(draft.saved).toEqual(stranded);
  draft.follow(equalDraft);
  expect(draft.saved).toEqual(stranded);

  draft.edited();
  expect(noted).toEqual([
    { revision: 3, state: { kind: "stranded", body: "Stranded words", not_sent: false } },
  ]);
});

it("holds stranded text against an older stranded read, rolling nothing back", () => {
  const held: SavedUnsent = {
    revision: 3,
    state: { kind: "stranded", body: "Stranded, edited", not_sent: true },
  };
  const draft = new UnsentDraft("hold-older-stranded", newThreadKey, held);
  draft.follow(stranded);
  expect(draft.saved).toEqual(held);
  // The held snapshot still matches the live revision, so its not-sent refusal still shows.
  expect(draft.status).toEqual({ kind: "refused", message: "Not sent", resetsAt: null });
});

it("holds stranded text against a read that brings nothing", () => {
  const draft = new UnsentDraft("hold-null", newThreadKey, stranded);
  draft.follow(undefined);
  expect(draft.saved).toEqual(stranded);
});

it("adopts a stranded read as its first saved state, from nothing or from a plain draft", () => {
  const fresh = new UnsentDraft("adopt-fresh", newThreadKey, undefined);
  fresh.follow(stranded);
  expect(fresh.saved).toEqual(stranded);
  expect(fresh.body).toBe("Stranded words");
  expect(fresh.revision).toBe(2);

  const plain = new UnsentDraft("adopt-plain", newThreadKey, olderDraft);
  const marked: SavedUnsent = {
    revision: 2,
    state: { kind: "stranded", body: "Stranded words", not_sent: false },
  };
  plain.follow(marked);
  expect(plain.saved).toEqual(marked);
  expect(plain.body).toBe("Stranded words");
  expect(plain.revision).toBe(2);
});

it("takes a newer draft read over held stranded text", () => {
  const draft = new UnsentDraft("take-newer", newThreadKey, stranded);
  const newer: SavedUnsent = {
    revision: 3,
    state: { kind: "draft", body: "Placed elsewhere", not_sent: false },
  };
  draft.follow(newer);
  expect(draft.saved).toEqual(newer);
  expect(draft.body).toBe("Placed elsewhere");
});

it("emits a plain draft from an edit on a conversation key, even with stranded text saved", () => {
  const noted: SavedUnsent[] = [];
  const draft = new UnsentDraft("conversation-edit", conversationKey, stranded, (saved) => noted.push(saved));
  draft.edited();
  expect(noted).toEqual([{ revision: 3, state: { kind: "draft", body: "Stranded words", not_sent: false } }]);

  // And a conversation key does not hold its saved state back from an older read: the hold is a new
  // thread's alone.
  const other = new UnsentDraft("conversation-follow", conversationKey, stranded);
  other.follow(olderDraft);
  expect(other.saved).toEqual(olderDraft);
});

it("starts a seeded edit at revision 1 so an untouched save is positive, and an unseeded composer at 0", () => {
  const seeded = new UnsentDraft("seeded-text", conversationKey, undefined, undefined, "Old text");
  expect(seeded.revision).toBe(1);
  expect(seeded.body).toBe("Old text");

  // An empty seed is still a seed: an edit of an empty description sends revision 1 untouched (#1346).
  const emptySeeded = new UnsentDraft("seeded-empty", conversationKey, undefined, undefined, "");
  expect(emptySeeded.revision).toBe(1);
  expect(emptySeeded.body).toBe("");

  const plain = new UnsentDraft("unseeded", conversationKey, undefined);
  expect(plain.revision).toBe(0);
  plain.edited();
  expect(plain.revision).toBe(1);

  // Saved text outranks the seed's starting revision.
  const savedState = new UnsentDraft("seeded-saved", conversationKey, stranded, undefined, "Old text");
  expect(savedState.revision).toBe(2);
  expect(savedState.body).toBe("Stranded words");
});

it("adopts the kept state a refused save answers with, and bases the next edit on it (#1400)", async () => {
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(ok({ kind: "kept", revision: 2, state: { kind: "empty" } } as const));
  const noted: SavedUnsent[] = [];
  const draft = new UnsentDraft("refused-save", newThreadKey, stranded, (saved) => noted.push(saved));

  draft.edited();
  await draft.flushSave();

  // The save carried the revision it was based on, and the kept tombstone replaced the local edit
  // instead of the draft retrying over it at the new base.
  expect(saveUnsent).toHaveBeenCalledWith(newThreadKey, "Stranded words", 3, 2);
  expect(draft.body).toBe("");
  expect(draft.revision).toBe(2);
  expect(draft.saved).toEqual({ revision: 2, state: { kind: "empty" } });
  expect(noted.at(-1)).toEqual({ revision: 2, state: { kind: "empty" } });

  // A new edit at the source saves again, based on the adopted revision.
  saveUnsent.mockResolvedValue(saved);
  draft.edited();
  await draft.flushSave();
  expect(saveUnsent).toHaveBeenLastCalledWith(newThreadKey, null, 3, 2);
});

it("reissues a save whose answer never arrived once, at the same base, before the next flush (#1400)", async () => {
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValueOnce({ status: "error", error: { message: "lost answer" } });
  // The first save landed before its answer was lost, so the reissue refuses against its own revision
  // carrying the same body, which settles the base there as a landed save.
  saveUnsent.mockResolvedValueOnce(
    ok({
      kind: "kept",
      revision: 2,
      state: { kind: "draft", body: "Opened", not_sent: false },
    } as const),
  );
  saveUnsent.mockResolvedValue(saved);
  const draft = new UnsentDraft("lost-answer", conversationKey, {
    revision: 1,
    state: { kind: "draft", body: "Opened", not_sent: false },
  });

  draft.edited();
  await draft.flushSave();
  expect(saveUnsent).toHaveBeenCalledTimes(2);
  expect(saveUnsent).toHaveBeenLastCalledWith(conversationKey, "Opened", 2, 1);

  // The next edit chains on the settled base, not the stale one the lost save carried.
  draft.edited();
  await draft.flushSave();
  expect(saveUnsent).toHaveBeenLastCalledWith(conversationKey, "Opened", 3, 2);
});

it("re-arms the edit when both a save and its reissue lose their answers (#1400)", async () => {
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue({ status: "error", error: { message: "lost answer" } });
  const draft = new UnsentDraft("double-lost", conversationKey, {
    revision: 1,
    state: { kind: "draft", body: "Opened", not_sent: false },
  });

  draft.edited();
  await draft.flushSave();
  // Both attempts lost their answers, at the same base and revision.
  expect(saveUnsent).toHaveBeenCalledTimes(2);
  expect(saveUnsent).toHaveBeenLastCalledWith(conversationKey, "Opened", 2, 1);

  // The next flush retries the same revision on the same base, not a stale chain onto revision 3.
  saveUnsent.mockResolvedValue(saved);
  await draft.flushSave();
  expect(saveUnsent).toHaveBeenLastCalledWith(conversationKey, "Opened", 2, 1);

  draft.edited();
  await draft.flushSave();
  expect(saveUnsent).toHaveBeenLastCalledWith(conversationKey, "Opened", 3, 2);
});

it("settles a refused send onto a checking kept state recorded under it (#1400)", async () => {
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(
    ok({ kind: "kept", revision: 5, state: { kind: "checking", body: "Checked words" } } as const),
  );
  const draft = new UnsentDraft("blocked-checking", conversationKey, {
    revision: 2,
    state: { kind: "draft", body: "Local words", not_sent: false },
  });

  draft.edited();
  const sending = draft.send(true, async () => {
    await Promise.resolve();
    return { status: "error", error: { kind: "rate_limited", message: "Slow down", resets_at: null } };
  });
  await sending;
  // The send's refusal settles it explicitly onto the kept state: the local text gives way at the
  // refusal, and no refused entry stands over the adopted text.
  expect(draft.revision).toBe(5);
  expect(draft.body).toBe("Checked words");
  expect(draft.status).toEqual({ kind: "checking" });

  saveUnsent.mockResolvedValue(saved);
  draft.edited();
  await draft.flushSave();
  expect(saveUnsent).toHaveBeenLastCalledWith(conversationKey, "Checked words", 6, 5);
});

it("settles a refused send onto a kept tombstone recorded under it (#1400)", async () => {
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(ok({ kind: "kept", revision: 2, state: { kind: "empty" } } as const));
  const noted: SavedUnsent[] = [];
  const draft = new UnsentDraft("blocked-adopt", newThreadKey, stranded, (saved) => noted.push(saved));

  draft.edited();
  // A send in flight holds the lock; the refused save records the kept tombstone against the
  // submitted revision, and the refusal settles onto it instead of silently rebasing under the send.
  const sending = draft.send(true, async () => {
    await Promise.resolve();
    return { status: "error", error: { kind: "rate_limited", message: "Slow down", resets_at: null } };
  });
  await sending;
  expect(saveUnsent).toHaveBeenCalledWith(newThreadKey, "Stranded words", 3, 2);
  expect(draft.body).toBe("");
  expect(draft.revision).toBe(2);
  expect(noted.at(-1)).toEqual({ revision: 2, state: { kind: "empty" } });

  saveUnsent.mockResolvedValue(saved);
  draft.edited();
  await draft.flushSave();
  expect(saveUnsent).toHaveBeenLastCalledWith(newThreadKey, null, 3, 2);
});

it("clears the moved-under record on an uncertain outcome, settling nothing (#1401)", async () => {
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(ok({ kind: "kept", revision: 2, state: { kind: "empty" } } as const));
  const draft = new UnsentDraft("uncertain-over-move", newThreadKey, stranded);

  draft.edited();
  const sending = draft.send(true, async () => {
    await Promise.resolve();
    return { status: "error" as const, error: { kind: "write_outcome_unknown", message: "Unknown" } };
  });
  await sending;
  // The outcome is uncertain: the read-back decides, so the refused text stands and no adoption
  // happens over it — and the record does not linger to settle a later send.
  expect(draft.status.kind).toBe("uncertain");
  expect(draft.body).toBe("Stranded words");

  saveUnsent.mockResolvedValue(saved);
  draft.edited();
  await draft.flushSave();
  expect(draft.body).toBe("Stranded words");
});

it("does not settle a refused send onto a move a newer read superseded (#1401)", async () => {
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(ok({ kind: "kept", revision: 4, state: { kind: "empty" } } as const));
  const draft = new UnsentDraft("superseded-move", newThreadKey, stranded);

  draft.edited();
  let releaseSend!: (answer: {
    status: "error";
    error: { kind: string; message: string; resets_at: null };
  }) => void;
  const sending = draft.send(true, () => new Promise((resolve) => (releaseSend = resolve)));
  await Promise.resolve();
  await Promise.resolve();
  // A newer read adopts over the recorded move at revision 5; the refusal must not force the
  // recorded revision-4 state backwards over it.
  draft.follow({ revision: 5, state: { kind: "draft", body: "Newer words", not_sent: false } });

  releaseSend({ status: "error", error: { kind: "rate_limited", message: "Slow down", resets_at: null } });
  await sending;
  expect(draft.body).toBe("Newer words");
  expect(draft.revision).toBe(5);
});

it("clears a refused send's entry when adopting a landed state over it (#1401)", async () => {
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);
  const draft = new UnsentDraft("refused-then-landed", conversationKey, {
    revision: 2,
    state: { kind: "draft", body: "Local words", not_sent: false },
  });

  draft.edited();
  await draft.send(true, async () => ({
    status: "error" as const,
    error: { kind: "rate_limited", message: "Slow down", resets_at: null },
  }));
  expect(draft.status.kind).toBe("refused");

  draft.adoptLanded({ revision: 3, state: { kind: "draft", body: "Moved words", not_sent: false } });
  expect(draft.status).toEqual({ kind: "ready" });
  expect(draft.body).toBe("Moved words");

  draft.edited();
  await draft.flushSave();
  expect(saveUnsent).toHaveBeenLastCalledWith(conversationKey, "Moved words", 4, 3);
});

it("re-arms the edit when a save's answer carries a typed refusal, so the next flush retries it (#1400)", async () => {
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValueOnce({
    status: "error" as const,
    error: { kind: "internal" as const, message: "The Store is stopped." },
  });
  const draft = new UnsentDraft("typed-refusal", conversationKey, {
    revision: 1,
    state: { kind: "draft", body: "Opened", not_sent: false },
  });

  draft.edited();
  await draft.flushSave();
  // A typed refusal is deterministic, so the save reissues nothing now: the edit re-arms for the
  // next flush instead of chaining the next edit onto the unacknowledged base.
  expect(saveUnsent).toHaveBeenCalledTimes(1);
  expect(saveUnsent).toHaveBeenLastCalledWith(conversationKey, "Opened", 2, 1);

  saveUnsent.mockResolvedValue(saved);
  await draft.flushSave();
  expect(saveUnsent).toHaveBeenCalledTimes(2);
  expect(saveUnsent).toHaveBeenLastCalledWith(conversationKey, "Opened", 2, 1);

  draft.edited();
  await draft.flushSave();
  expect(saveUnsent).toHaveBeenLastCalledWith(conversationKey, "Opened", 3, 2);
});

it("adopts the kept state when a reissued save is refused against a moved Store (#1400)", async () => {
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValueOnce({ status: "error", error: { message: "lost answer" } });
  // The first save never landed, and the Store moved underneath it meanwhile: the reissue answers
  // kept with another place's state, which replaces the local edit instead of settling on it.
  saveUnsent.mockResolvedValueOnce(
    ok({
      kind: "kept",
      revision: 5,
      state: { kind: "draft", body: "Kept words", not_sent: false },
    } as const),
  );
  const noted: SavedUnsent[] = [];
  const draft = new UnsentDraft(
    "reissue-kept-other",
    conversationKey,
    { revision: 1, state: { kind: "draft", body: "Opened", not_sent: false } },
    (saved) => noted.push(saved),
  );

  draft.edited();
  await draft.flushSave();
  expect(saveUnsent).toHaveBeenCalledTimes(2);
  expect(draft.body).toBe("Kept words");
  expect(draft.revision).toBe(5);
  expect(noted.at(-1)).toEqual({
    revision: 5,
    state: { kind: "draft", body: "Kept words", not_sent: false },
  });

  saveUnsent.mockResolvedValue(saved);
  draft.edited();
  await draft.flushSave();
  expect(saveUnsent).toHaveBeenLastCalledWith(conversationKey, "Kept words", 6, 5);
});

it("adopts the kept state when a reissue answers kept at the save's own revision with another body (#1400)", async () => {
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValueOnce({ status: "error", error: { message: "lost answer" } });
  // Kept at the save's own revision but carrying a different body: a checking send holds that
  // revision over the save's text, so the kept state replaces the local edit.
  saveUnsent.mockResolvedValueOnce(
    ok({
      kind: "kept",
      revision: 2,
      state: { kind: "checking", body: "Checking words" },
    } as const),
  );
  const draft = new UnsentDraft("reissue-kept-checking", conversationKey, {
    revision: 1,
    state: { kind: "draft", body: "Opened", not_sent: false },
  });

  draft.edited();
  await draft.flushSave();
  expect(saveUnsent).toHaveBeenCalledTimes(2);
  expect(draft.body).toBe("Checking words");
  expect(draft.revision).toBe(2);
  expect(draft.status).toEqual({ kind: "checking" });

  saveUnsent.mockResolvedValue(saved);
  draft.edited();
  await draft.flushSave();
  expect(saveUnsent).toHaveBeenLastCalledWith(conversationKey, "Checking words", 3, 2);
});

it("settles the base when a reissue applies the save the lost answer hid (#1400)", async () => {
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValueOnce({ status: "error", error: { message: "lost answer" } });
  // The first save never reached the Store, so the reissue applies it: the base settles there and
  // the next edit chains on it.
  saveUnsent.mockResolvedValueOnce(saved);
  const draft = new UnsentDraft("reissue-saved", conversationKey, {
    revision: 1,
    state: { kind: "draft", body: "Opened", not_sent: false },
  });

  draft.edited();
  await draft.flushSave();
  expect(saveUnsent).toHaveBeenCalledTimes(2);
  expect(saveUnsent).toHaveBeenLastCalledWith(conversationKey, "Opened", 2, 1);

  saveUnsent.mockResolvedValue(saved);
  draft.edited();
  await draft.flushSave();
  expect(saveUnsent).toHaveBeenLastCalledWith(conversationKey, "Opened", 3, 2);
});

it("chains one composer's saves in issue order, each based on the last acknowledged revision", async () => {
  saveUnsent.mockReset();
  const answered: number[] = [];
  saveUnsent.mockImplementation(async (_key, _body, revision, basedOn) => {
    answered.push(basedOn);
    return saved;
  });
  const draft = new UnsentDraft("chained", conversationKey, undefined);

  draft.edited();
  const first = draft.flushSave();
  draft.body = "More";
  draft.edited();
  await Promise.all([first, draft.flushSave()]);

  expect(answered).toEqual([0, 1]);
  expect(saveUnsent.mock.calls.map((call) => call[3])).toEqual([0, 1]);
});
