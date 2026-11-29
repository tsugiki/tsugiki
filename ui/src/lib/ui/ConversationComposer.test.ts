import { fireEvent, render, screen, waitFor } from "@testing-library/svelte";
import { expect, it, vi } from "vitest";
import { postComment } from "$lib/state/conversation";
import ConversationComposer from "./ConversationComposer.svelte";

vi.mock("$lib/state/conversation", () => ({ postComment: vi.fn() }));

const post = vi.mocked(postComment);

async function compose() {
  post.mockReset();
  render(ConversationComposer, { repository: "owner/project", number: 42 });
  const box = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Comment" });
  const send = screen.getByRole<HTMLButtonElement>("button", { name: "Send" });
  expect(send.disabled).toBe(true);
  await fireEvent.submit(send.form!);
  expect(post).not.toHaveBeenCalled();
  await fireEvent.input(box, { target: { value: "  Thanks\n" } });
  return { box, send };
}

it("locks the text during Send and clears it after GitHub's comment is saved", async () => {
  const { box, send } = await compose();
  const answer = Promise.withResolvers<Awaited<ReturnType<typeof post>>>();
  post.mockReturnValueOnce(answer.promise);

  await fireEvent.click(send);
  expect(post).toHaveBeenCalledWith("owner/project", 42, "  Thanks\n");
  expect(send.disabled).toBe(true);
  expect(box.readOnly).toBe(true);
  expect(screen.getByRole("status").textContent).toBe("Sending…");

  answer.resolve({ status: "ok", data: null });
  await waitFor(() => expect(box.value).toBe(""));
  expect(box.readOnly).toBe(false);
});

it("keeps refused text with the reason and rate-limit reset time", async () => {
  const { box, send } = await compose();
  post.mockResolvedValueOnce({
    status: "error",
    error: { kind: "rate_limited", message: "GitHub is rate limiting.", resets_at: 1795953600 },
  });

  await fireEvent.click(send);

  expect(screen.getByRole("alert").textContent).toContain("GitHub is rate limiting.");
  expect(screen.getByRole("alert").querySelector("time")?.dateTime).toBe(
    new Date(1795953600000).toISOString(),
  );
  expect(box.value).toBe("  Thanks\n");
  expect(send.disabled).toBe(false);
  await fireEvent.input(box, { target: { value: "Trying again" } });
  expect(screen.queryByRole("alert")).toBeNull();
});

it("keeps an ordinary refusal with no reset time", async () => {
  const { send } = await compose();
  post.mockResolvedValueOnce({
    status: "error",
    error: { kind: "write_refused", message: "The repository is Read-only." },
  });

  await fireEvent.click(send);

  expect(screen.getByRole("alert").textContent).toContain("The repository is Read-only.");
  expect(send.disabled).toBe(false);
});

it.each([
  { kind: "write_outcome_unknown", message: "GitHub hasn't confirmed the comment." },
  { message: "Lost the reply" },
] as const)("keeps text and blocks a second send after $message", async (error) => {
  const { box, send } = await compose();
  post.mockResolvedValueOnce({ status: "error", error });

  await fireEvent.click(send);

  expect(screen.getByRole("alert").textContent).toContain(error.message);
  expect(box.value).toBe("  Thanks\n");
  expect(send.disabled).toBe(true);
});
