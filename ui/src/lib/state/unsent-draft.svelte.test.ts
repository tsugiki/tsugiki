import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { SavedUnsent, UnsentKey } from "./item-write";
import { UnsentDraft } from "./unsent-draft.svelte";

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
