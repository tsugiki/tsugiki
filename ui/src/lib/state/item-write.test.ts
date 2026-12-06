import { expect, it, vi } from "vitest";
import { commands } from "$lib/data/bindings";
import { closeItem, postComment, saveUnsentText } from "./item-write";

vi.mock("$lib/data/bindings", () => ({
  commands: { saveUnsentText: vi.fn(), postComment: vi.fn(), closeOnGithub: vi.fn() },
}));
vi.mock("$lib/data/channel", () => ({ Channel: class {} }));

it("saves Unsent text straight through the save command", async () => {
  vi.mocked(commands.saveUnsentText).mockResolvedValueOnce({ status: "ok", data: null });
  const key = { repository: "owner/project", kind: "conversation", number: 42 } as const;

  const answer = await saveUnsentText(key, "Draft", 3);

  expect(commands.saveUnsentText).toHaveBeenCalledExactlyOnceWith(key, "Draft", 3);
  expect(answer).toEqual({ status: "ok", data: null });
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
  } as const;
  expect(await closeItem(input, onChecking)).toEqual({ status: "ok", data: null });
  expect(commands.closeOnGithub).toHaveBeenCalledExactlyOnceWith(input, expect.anything());
  expect(onChecking).toHaveBeenCalledOnce();
});
