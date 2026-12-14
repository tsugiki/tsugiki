import { expect, it, vi } from "vitest";
import { commands } from "$lib/data/bindings";
import { closeItem, postComment } from "./item-write";

vi.mock("$lib/data/bindings", () => ({ commands: { postComment: vi.fn(), closeOnGithub: vi.fn() } }));
vi.mock("$lib/data/channel", () => ({ Channel: class {} }));

it("keeps the message when the app loses the reply to a comment", async () => {
  vi.mocked(commands.postComment).mockRejectedValueOnce(new Error("Lost the reply"));

  const answer = await postComment("owner/project", 42, "Thanks", vi.fn());

  expect(commands.postComment).toHaveBeenCalledWith(
    { repository: "owner/project", number: 42, body: "Thanks" },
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

it("returns the submission timestamp for an accepted comment", async () => {
  vi.mocked(commands.postComment).mockResolvedValueOnce({ status: "ok", data: "2026-11-04T10:00:00Z" });

  expect(await postComment("owner/project", 42, "Thanks", vi.fn())).toEqual({
    status: "ok",
    data: "2026-11-04T10:00:00Z",
  });
});
