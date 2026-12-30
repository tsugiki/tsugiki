import { expect, it, vi } from "vitest";
import { commands } from "$lib/data/bindings";
import {
  closeItem,
  deleteReviewComment,
  discardReview,
  moveUnsentText,
  postComment,
  postReviewThread,
  replyToReviewThread,
  saveUnsentText,
  setFileViewed,
  setThreadResolution,
  submitReview,
  updatePostedComment,
  updateReviewComment,
  updateSubmittedComment,
} from "./item-write";

vi.mock("$lib/data/bindings", () => ({
  commands: {
    saveUnsentText: vi.fn(),
    moveUnsentText: vi.fn(),
    postComment: vi.fn(),
    postReviewThread: vi.fn(),
    replyToReviewThread: vi.fn(),
    updateReviewComment: vi.fn(),
    updatePostedComment: vi.fn(),
    updateSubmittedComment: vi.fn(),
    closeOnGithub: vi.fn(),
    setFileViewed: vi.fn(),
    setThreadResolution: vi.fn(),
    submitReview: vi.fn(),
    discardReview: vi.fn(),
    deleteReviewComment: vi.fn(),
  },
}));
vi.mock("$lib/data/channel", () => ({ Channel: class {} }));

it("saves Unsent text straight through the save command, based on the last acknowledged revision", async () => {
  vi.mocked(commands.saveUnsentText).mockResolvedValueOnce({ status: "ok", data: { kind: "saved" } });
  const key = { repository: "owner/project", kind: "conversation", number: 42 } as const;

  const answer = await saveUnsentText(key, "Draft", 3, 2);

  expect(commands.saveUnsentText).toHaveBeenCalledExactlyOnceWith(key, "Draft", 3, 2);
  expect(answer).toEqual({ status: "ok", data: { kind: "saved" } });
});

it("moves stranded Unsent text straight through the move command", async () => {
  vi.mocked(commands.moveUnsentText).mockResolvedValueOnce({ status: "ok", data: 4 });
  const target = (line: number) =>
    ({
      kind: "line" as const,
      path: "Lib/ast.py",
      side: "RIGHT" as const,
      line,
      start: null,
      head: "abc",
    }) as const;
  const source = { repository: "owner/project", kind: "new_thread" as const, number: 42, target: target(12) };
  const destination = {
    repository: "owner/project",
    kind: "new_thread" as const,
    number: 42,
    target: target(14),
  };

  const answer = await moveUnsentText(source, destination, 3);

  expect(commands.moveUnsentText).toHaveBeenCalledExactlyOnceWith(source, destination, 3);
  expect(answer).toEqual({ status: "ok", data: 4 });
});

it("keeps the message when the app loses the reply to a comment", async () => {
  vi.mocked(commands.postComment).mockRejectedValueOnce(new Error("Lost the reply"));

  const answer = await postComment("owner/project", 42, "Thanks", 2, vi.fn());

  expect(commands.postComment).toHaveBeenCalledWith(
    { repository: "owner/project", number: 42, body: "Thanks", revision: 2 },
    expect.anything(),
  );
  expect(answer).toEqual({ status: "error", error: { message: "Error: Lost the reply" } });
});

it("passes on the close and the wait for read-back", async () => {
  const onChecking = vi.fn();
  vi.mocked(commands.closeOnGithub).mockImplementationOnce(async (_input, checking) => {
    checking.onmessage(true);
    return { status: "ok", data: null };
  });
  const input = {
    repository: "owner/project",
    number: 42,
    action: { kind: "not_planned" },
    submitted_at: "2026-11-04T10:00:00Z",
  } as const;
  expect(await closeItem(input, onChecking)).toEqual({ status: "ok", data: null });
  expect(commands.closeOnGithub).toHaveBeenCalledExactlyOnceWith(input, expect.anything());
  expect(onChecking).toHaveBeenCalledOnce();
});

it("passes on a new review thread and the wait for read-back", async () => {
  const onChecking = vi.fn();
  const input = {
    repository: "owner/project",
    number: 42,
    target: { kind: "line", path: "Lib/ast.py", side: "RIGHT", line: 12, start: null, head: "abc" },
    body: "Looks good",
    revision: 2,
  } as const;
  vi.mocked(commands.postReviewThread).mockImplementationOnce(async (_input, checking) => {
    checking.onmessage(true);
    return { status: "ok", data: "2026-11-04T10:00:00Z" };
  });

  expect(await postReviewThread(input, onChecking)).toEqual({
    status: "ok",
    data: "2026-11-04T10:00:00Z",
  });
  expect(commands.postReviewThread).toHaveBeenCalledExactlyOnceWith(input, expect.anything());
  expect(onChecking).toHaveBeenCalledOnce();
});

it("passes on a review thread reply and the wait for read-back", async () => {
  const onChecking = vi.fn();
  const input = {
    repository: "owner/project",
    number: 42,
    thread: "PRRT_1",
    body: "Thanks",
    revision: 2,
  } as const;
  vi.mocked(commands.replyToReviewThread).mockImplementationOnce(async (_input, checking) => {
    checking.onmessage(true);
    return { status: "ok", data: "2026-11-04T10:00:00Z" };
  });

  expect(await replyToReviewThread(input, onChecking)).toEqual({
    status: "ok",
    data: "2026-11-04T10:00:00Z",
  });
  expect(commands.replyToReviewThread).toHaveBeenCalledExactlyOnceWith(input, expect.anything());
  expect(onChecking).toHaveBeenCalledOnce();
});

it("passes on a draft edit and the wait for read-back", async () => {
  const onChecking = vi.fn();
  const input = {
    repository: "owner/project",
    number: 42,
    draft: "PRRC_1",
    original_body: "Old draft",
    body: "New draft",
    revision: 2,
  } as const;
  vi.mocked(commands.updateReviewComment).mockImplementationOnce(async (_input, checking) => {
    checking.onmessage(true);
    return { status: "ok", data: "2026-11-04T10:00:00Z" };
  });

  expect(await updateReviewComment(input, onChecking)).toEqual({
    status: "ok",
    data: "2026-11-04T10:00:00Z",
  });
  expect(commands.updateReviewComment).toHaveBeenCalledExactlyOnceWith(input, expect.anything());
  expect(onChecking).toHaveBeenCalledOnce();
});

it("passes on a posted edit and the wait for read-back", async () => {
  const onChecking = vi.fn();
  const input = {
    repository: "owner/project",
    number: 42,
    comment: "IC_1",
    original_body: "Old text",
    body: "New text",
    revision: 2,
  } as const;
  vi.mocked(commands.updatePostedComment).mockImplementationOnce(async (_input, checking) => {
    checking.onmessage(true);
    return { status: "ok", data: "2026-11-04T10:00:00Z" };
  });

  expect(await updatePostedComment(input, onChecking)).toEqual({
    status: "ok",
    data: "2026-11-04T10:00:00Z",
  });
  expect(commands.updatePostedComment).toHaveBeenCalledExactlyOnceWith(input, expect.anything());
  expect(onChecking).toHaveBeenCalledOnce();
});

it("passes on a submitted edit and the wait for read-back", async () => {
  const onChecking = vi.fn();
  const input = {
    repository: "owner/project",
    number: 42,
    comment: "PRRC_1",
    original_body: "Old text",
    body: "New text",
    revision: 2,
  } as const;
  vi.mocked(commands.updateSubmittedComment).mockImplementationOnce(async (_input, checking) => {
    checking.onmessage(true);
    return { status: "ok", data: "2026-11-04T10:00:00Z" };
  });

  expect(await updateSubmittedComment(input, onChecking)).toEqual({
    status: "ok",
    data: "2026-11-04T10:00:00Z",
  });
  expect(commands.updateSubmittedComment).toHaveBeenCalledExactlyOnceWith(input, expect.anything());
  expect(onChecking).toHaveBeenCalledOnce();
});

it("passes on a Submit and the wait for read-back", async () => {
  const onChecking = vi.fn();
  const input = {
    repository: "owner/project",
    number: 42,
    target: { kind: "pending", review: "PRR_1" },
    event: { kind: "comment" },
    body: "Looks good",
    revision: 2,
  } as const;
  vi.mocked(commands.submitReview).mockImplementationOnce(async (_input, checking) => {
    checking.onmessage(true);
    return { status: "ok", data: "2026-11-04T10:00:00Z" };
  });

  expect(await submitReview(input, onChecking)).toEqual({
    status: "ok",
    data: "2026-11-04T10:00:00Z",
  });
  expect(commands.submitReview).toHaveBeenCalledExactlyOnceWith(input, expect.anything());
  expect(onChecking).toHaveBeenCalledOnce();
});

it("passes on a Discard and the wait for read-back", async () => {
  const onChecking = vi.fn();
  const input = { repository: "owner/project", number: 42, review: "PRR_1" } as const;
  vi.mocked(commands.discardReview).mockImplementationOnce(async (_input, checking) => {
    checking.onmessage(true);
    return { status: "ok", data: null };
  });

  expect(await discardReview(input, onChecking)).toEqual({ status: "ok", data: null });
  expect(commands.discardReview).toHaveBeenCalledExactlyOnceWith(input, expect.anything());
  expect(onChecking).toHaveBeenCalledOnce();
});

it("passes on a thread change and the wait for read-back", async () => {
  const onChecking = vi.fn();
  const input = { repository: "owner/project", number: 42, thread: "PRRT_1", action: "resolve" } as const;
  vi.mocked(commands.setThreadResolution).mockImplementationOnce(async (_input, checking) => {
    checking.onmessage(true);
    return { status: "ok", data: null };
  });

  expect(await setThreadResolution(input, onChecking)).toEqual({ status: "ok", data: null });
  expect(commands.setThreadResolution).toHaveBeenCalledExactlyOnceWith(input, expect.anything());
  expect(onChecking).toHaveBeenCalledOnce();
});

it("passes on a Viewed change and the wait for read-back", async () => {
  const onChecking = vi.fn();
  const input = {
    repository: "owner/project",
    number: 42,
    path: "src/lib.rs",
    action: "mark",
  } as const;
  vi.mocked(commands.setFileViewed).mockImplementationOnce(async (_input, checking) => {
    checking.onmessage(true);
    return { status: "ok", data: null };
  });

  expect(await setFileViewed(input, onChecking)).toEqual({ status: "ok", data: null });
  expect(commands.setFileViewed).toHaveBeenCalledExactlyOnceWith(input, expect.anything());
  expect(onChecking).toHaveBeenCalledOnce();
});

it("returns the submission timestamp for an accepted comment", async () => {
  vi.mocked(commands.postComment).mockResolvedValueOnce({ status: "ok", data: "2026-11-04T10:00:00Z" });

  expect(await postComment("owner/project", 42, "Thanks", 1, vi.fn())).toEqual({
    status: "ok",
    data: "2026-11-04T10:00:00Z",
  });
});

it("passes the requested close action with Comment and close", async () => {
  vi.mocked(commands.postComment).mockResolvedValueOnce({ status: "ok", data: "2026-11-04T10:00:00Z" });
  const duplicate = { kind: "duplicate", repository: "owner/other", number: 99 } as const;

  await postComment("owner/project", 42, "Closing", 3, vi.fn(), duplicate);

  expect(commands.postComment).toHaveBeenCalledWith(
    { repository: "owner/project", number: 42, body: "Closing", revision: 3, close: duplicate },
    expect.anything(),
  );
});

it("sends Delete with the original body and reports the wait for confirmation", async () => {
  const checking = vi.fn();
  vi.mocked(commands.deleteReviewComment).mockImplementationOnce(async (_input, channel) => {
    channel.onmessage(true);
    return { status: "ok", data: null };
  });
  await deleteReviewComment("owner/project", 12, "draft", "Original", checking);
  expect(commands.deleteReviewComment).toHaveBeenCalledWith(
    { repository: "owner/project", number: 12, draft: "draft", original_body: "Original" },
    expect.anything(),
  );
  expect(checking).toHaveBeenCalledOnce();
});
