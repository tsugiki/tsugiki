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
