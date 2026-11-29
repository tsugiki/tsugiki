import { expect, it, vi } from "vitest";
import { commands } from "$lib/data/bindings";
import { postComment } from "./conversation";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {} }));
vi.mock("$lib/data/bindings", () => ({ commands: { postComment: vi.fn() } }));

it("keeps the message when the app loses the reply to a comment", async () => {
  vi.mocked(commands.postComment).mockRejectedValueOnce(new Error("Lost the reply"));

  const answer = await postComment("owner/project", 42, "Thanks", vi.fn());

  expect(commands.postComment).toHaveBeenCalledWith(
    { repository: "owner/project", number: 42, body: "Thanks" },
    expect.anything(),
  );
  expect(answer).toEqual({ status: "error", error: { message: "Error: Lost the reply" } });
});
