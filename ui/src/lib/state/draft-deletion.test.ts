import { expect, it, vi } from "vitest";
import { commands } from "$lib/data/bindings";
import { diffThread, readyFiles } from "$lib/testing/fixtures";
import { draftPlace, restoreDraft } from "./draft-deletion";
import { postReviewThread, replyToReviewThread } from "./item-write";

vi.mock("$lib/data/bindings", () => ({ commands: { restoreDraftText: vi.fn() } }));
vi.mock("./item-write", () => ({ postReviewThread: vi.fn(), replyToReviewThread: vi.fn() }));
const diff = { repository: "owner/project", number: 12, view: readyFiles(4) };
const thread = diffThread("thread", 2);
const save = vi.mocked(commands.restoreDraftText);
const start = { side: "RIGHT", line: 2 } as const;
const subject = { kind: "line", line: 4, side: "RIGHT", start, original: 3 } as const;

it("restores a last draft reply through the Pending-only path", async () => {
  save.mockResolvedValueOnce({ status: "ok", data: 3 });
  vi.mocked(replyToReviewThread).mockImplementationOnce(async (_input, checking) => {
    checking();
    return { status: "ok", data: "sent" };
  });
  const reply = draftPlace(diff, thread, 1, "comment");
  expect(await restoreDraft(reply, "Reply")).toBeUndefined();
  expect(save).toHaveBeenCalledWith(
    { kind: "reply", repository: diff.repository, number: 12, thread: "thread" },
    "Reply",
  );
  expect(replyToReviewThread).toHaveBeenCalledWith(
    { repository: diff.repository, number: 12, thread: "thread", body: "Reply", revision: 3 },
    expect.any(Function),
  );
});

it("keeps a range at its original head when the placement check refuses Undo", async () => {
  save.mockResolvedValueOnce({ status: "ok", data: 7 });
  vi.mocked(postReviewThread).mockResolvedValueOnce({ status: "error", error: { message: "Lines changed" } });
  const place = draftPlace(diff, { ...thread, draft_subject: ["file", subject] }, 0, "comment");
  expect(await restoreDraft(place, "Range")).toBe("Lines changed");
  expect(postReviewThread).toHaveBeenCalledWith(
    {
      repository: diff.repository,
      number: 12,
      body: "Range",
      revision: 7,
      target: { kind: "line", side: "RIGHT", line: 4, start, head: diff.view.head, path: "file" },
    },
    expect.any(Function),
  );
});

it("keeps unplaceable text without posting it", async () => {
  const post = vi.mocked(postReviewThread);
  post.mockClear();
  const outdated = { ...subject, line: null };
  for (const one of [
    draftPlace(diff, { ...thread, draft_subject: ["file", outdated] }, 0, "comment"),
    draftPlace(diff, { ...thread, draft_subject: ["file", { ...outdated, original: null }] }, 0, "comment"),
    draftPlace(diff, thread, 0, "comment"),
  ]) {
    save.mockResolvedValueOnce({ status: "ok", data: 1 });
    expect(await restoreDraft(one, "Unplaced")).toContain("anchor");
    expect(save).toHaveBeenLastCalledWith(one.key, "Unplaced");
  }
  expect(post).not.toHaveBeenCalled();
});

it("keeps existing Unsent text at a whole-file draft's place", async () => {
  const place = draftPlace(diff, { ...thread, draft_subject: ["file", { kind: "file" }] }, 0, "comment");
  save.mockResolvedValueOnce({ status: "error", error: { kind: "conflict", message: "Already occupied" } });
  expect(await restoreDraft(place, "Whole file")).toBe("Already occupied");
  expect(place.key).toEqual({
    kind: "new_thread",
    target: { kind: "file", path: "file" },
    repository: diff.repository,
    number: 12,
  });
});
