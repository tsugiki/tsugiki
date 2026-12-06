import { fireEvent, render, screen, waitFor } from "@testing-library/svelte";
import { tick, type ComponentProps } from "svelte";
import { beforeEach, expect, it, vi } from "vitest";
import { closeItem, postComment } from "$lib/state/item-write";
import { done } from "$lib/testing/fixtures";
import CloseItem from "./CloseItem.svelte";
import ConversationComposer from "./ConversationComposer.svelte";

vi.mock("$lib/state/item-write", () => ({ postComment: vi.fn(), closeItem: vi.fn() }));

const post = vi.mocked(postComment);
const close = vi.mocked(closeItem);
const issue = { repository: "owner/project", number: 42, kind: "issue", open: true } as const;
const SUBMITTED_AT = "2026-11-04T10:00:00Z";
const posted = { status: "ok", data: SUBMITTED_AT } as const;
const button = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });

beforeEach(() => {
  post.mockReset();
  close.mockReset();
});

async function compose(props: ComponentProps<typeof ConversationComposer> = issue) {
  const view = render(ConversationComposer, props);
  const box = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Comment" });
  const send = screen.getByRole<HTMLButtonElement>("button", { name: "Send" });
  expect(send.disabled).toBe(true);
  await fireEvent.submit(send.form!);
  expect(post).not.toHaveBeenCalled();
  await fireEvent.input(box, { target: { value: "  Thanks\n" } });
  return { ...view, box, send };
}

it("locks the text during Send and clears it after GitHub's comment is saved", async () => {
  const { box, send } = await compose();
  const answer = Promise.withResolvers<Awaited<ReturnType<typeof post>>>();
  post.mockReturnValueOnce(answer.promise);

  await fireEvent.click(send);
  expect(post).toHaveBeenCalledWith("owner/project", 42, "  Thanks\n", expect.any(Function));
  expect(send.disabled).toBe(true);
  expect(box.readOnly).toBe(true);
  expect(screen.getByRole("status").textContent).toBe("Sending…");

  answer.resolve(posted);
  await waitFor(() => expect(box.value).toBe(""));
  const onChecking = post.mock.calls[0]![3];
  onChecking();
  await tick();
  expect(screen.queryByRole("status")).toBeNull();
  expect(box.readOnly).toBe(false);
});

it("keeps refused text with the reason and rate-limit reset time", async () => {
  const { box, send } = await compose({ ...issue, number: 45 });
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
  const { send } = await compose({ ...issue, number: 46 });
  post.mockResolvedValueOnce({
    status: "error",
    error: { kind: "write_refused", message: "The repository is Read-only." },
  });

  await fireEvent.click(send);

  expect(screen.getByRole("alert").textContent).toContain("The repository is Read-only.");
  expect(send.disabled).toBe(false);
});

it("locks the composer while the check waits and keeps the draft when no comment is found", async () => {
  const { unmount, send } = await compose();
  const answer = Promise.withResolvers<Awaited<ReturnType<typeof post>>>();
  post.mockImplementationOnce((_repository, _number, _body, checking) => {
    checking();
    return answer.promise;
  });

  await fireEvent.click(send);
  expect(screen.getByRole("status").textContent).toBe(
    "May have been sent · checking when the connection is back",
  );
  expect(send.disabled).toBe(true);
  unmount();
  render(ConversationComposer, issue);
  const box = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Comment" });
  const reopenedSend = screen.getByRole<HTMLButtonElement>("button", { name: "Send" });
  expect(reopenedSend.disabled).toBe(true);
  expect(box.readOnly).toBe(true);

  answer.resolve({ status: "error", error: { kind: "write_refused", message: "Not sent" } });
  await waitFor(() => expect(screen.getByRole("alert").textContent?.trim()).toBe("Not sent"));
  expect(box.value).toBe("  Thanks\n");
  expect(reopenedSend.disabled).toBe(false);
});

it.each([
  [43, { kind: "write_outcome_unknown", message: "GitHub hasn't confirmed the comment." }],
  [44, { message: "Lost the reply" }],
] as const)(
  "keeps text and blocks a second send for #%i after an uncertain result",
  async (number, error) => {
    const { box, send } = await compose({ ...issue, number });
    post.mockResolvedValueOnce({ status: "error", error });

    await fireEvent.click(send);

    expect(screen.getByRole("alert").textContent).toContain(error.message);
    expect(box.value).toBe("  Thanks\n");
    expect(send.disabled).toBe(true);
  },
);

it("closes a duplicate only after GitHub confirms the comment, even after reopening the pane", async () => {
  const props = { ...issue, number: 51 };
  const comment = Promise.withResolvers<Awaited<ReturnType<typeof post>>>();
  const closed = Promise.withResolvers<Awaited<ReturnType<typeof close>>>();
  post.mockImplementationOnce((_repository, _number, _body, checking) => {
    checking();
    return comment.promise;
  });
  close.mockReturnValueOnce(closed.promise);
  const { unmount } = await compose(props);
  await fireEvent.click(button("Comment and close"));
  await fireEvent.change(screen.getByRole("combobox", { name: "Close reason" }), {
    target: { value: "duplicate" },
  });
  expect(button("Comment and close").disabled).toBe(true);
  await fireEvent.input(screen.getByRole("textbox", { name: "Canonical issue" }), {
    target: { value: "owner/other#52" },
  });
  expect(screen.getByText("owner/other#52")).toBeTruthy();
  await fireEvent.click(button("Comment and close"));
  expect(post).toHaveBeenCalledExactlyOnceWith(
    issue.repository,
    props.number,
    "  Thanks\n",
    expect.any(Function),
  );
  expect(close).not.toHaveBeenCalled();
  expect(button("Send").disabled).toBe(true);
  render(CloseItem, props);
  expect(screen.queryByRole("button", { name: "Close issue" })).toBeNull();

  unmount();
  const { rerender } = render(ConversationComposer, props);
  expect(screen.queryByRole("button", { name: "Comment and close" })).toBeNull();
  comment.resolve(posted);
  await waitFor(() => expect(screen.getByText("Comment posted. Closing…")).toBeTruthy());
  expect(close).toHaveBeenCalledExactlyOnceWith(
    {
      repository: issue.repository,
      number: props.number,
      action: { kind: "duplicate", repository: "owner/other", number: 52 },
      submitted_at: SUBMITTED_AT,
    },
    expect.any(Function),
  );
  expect(screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Comment" }).value).toBe("");
  closed.resolve(done);
  await rerender({ open: false });
  await waitFor(() => expect(screen.getByText("Comment posted. Issue closed.")).toBeTruthy());
  await rerender({ open: true });
  expect(screen.queryByText("Comment posted. Issue closed.")).toBeNull();
  expect(screen.queryByRole("combobox", { name: "Close reason" })).toBeNull();
  expect(post).toHaveBeenCalledOnce();
});

it("keeps the comment and skips closing when read-back reports the comment was refused", async () => {
  const props = { ...issue, number: 53 };
  const checked = Promise.withResolvers<Awaited<ReturnType<typeof post>>>();
  post.mockImplementationOnce((_repository, _number, _body, checking) => {
    checking();
    return checked.promise;
  });
  const { unmount } = await compose(props);
  await fireEvent.click(button("Comment and close"));
  await fireEvent.click(button("Comment and close"));
  unmount();
  checked.resolve({ status: "error", error: { kind: "write_refused", message: "Not sent" } });
  await checked.promise;
  await tick();
  render(ConversationComposer, props);
  expect((await screen.findByRole("alert")).textContent?.trim()).toBe("Not sent");
  expect(screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Comment" }).value).toBe("  Thanks\n");
  expect(button("Comment and close").disabled).toBe(false);
  expect(close).not.toHaveBeenCalled();
});

it("offers only a close retry after read-back finds the PR still open", async () => {
  const props = { ...issue, number: 54, kind: "pull_request" } as const;
  const checked = Promise.withResolvers<Awaited<ReturnType<typeof close>>>();
  post.mockResolvedValueOnce(posted);
  close.mockImplementationOnce((_input, checking) => {
    checking();
    return checked.promise;
  });
  const { box, unmount } = await compose(props);
  await fireEvent.click(button("Comment and close"));
  await fireEvent.click(button("Comment and close"));
  expect(box.value).toBe("");
  expect(screen.getByRole("status").textContent).toContain("Checking its state");
  expect(screen.queryByRole("button", { name: "Retry close" })).toBeNull();

  unmount();
  const { rerender } = render(ConversationComposer, props);
  checked.resolve({ status: "error", error: { kind: "write_refused", message: "The PR is still open." } });
  await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("The PR is still open."));
  expect(screen.getByRole("alert").textContent).toContain("Comment posted. Close failed.");

  await rerender({ repositoryState: { read_only: [], connection: "offline" } });
  expect(button("Retry close").disabled).toBe(true);
  await fireEvent.submit(button("Retry close").form!);
  expect(close).toHaveBeenCalledOnce();
  await rerender({ repositoryState: { read_only: ["chosen"], connection: "online" } });
  expect(screen.queryByRole("button", { name: "Retry close" })).toBeNull();
  await rerender({ repositoryState: { read_only: [], connection: "online" } });
  close.mockResolvedValueOnce(done);
  await fireEvent.click(button("Retry close"));
  expect(close).toHaveBeenCalledTimes(2);
  expect(
    close.mock.calls.map(([input]) => ({ action: input.action, submitted_at: input.submitted_at })),
  ).toEqual([
    { action: { kind: "pull_request" }, submitted_at: SUBMITTED_AT },
    { action: { kind: "pull_request" }, submitted_at: undefined },
  ]);
  expect(post).toHaveBeenCalledOnce();
  expect(screen.getByText("Comment posted. Pull request closed.")).toBeTruthy();
});

it("keeps close retry unavailable when GitHub's answer stays unconfirmed", async () => {
  post.mockResolvedValueOnce(posted);
  close.mockResolvedValueOnce({
    status: "error",
    error: { kind: "write_outcome_unknown", message: "Lost the close reply." },
  });
  await compose({ ...issue, number: 55 });
  await fireEvent.click(button("Comment and close"));
  await fireEvent.click(button("Comment and close"));
  const alert = await screen.findByRole("alert");
  expect(alert.textContent).toContain("Comment posted. Close unconfirmed.");
  expect(alert.textContent).toContain("Lost the close reply.");
  expect(screen.queryByRole("button", { name: "Retry close" })).toBeNull();
});

it("requires an open writable item and a comment for Comment and close", async () => {
  const { rerender } = render(ConversationComposer, { ...issue, number: 56 });
  await fireEvent.input(screen.getByRole("textbox", { name: "Comment" }), { target: { value: "  \n" } });
  expect(button("Comment and close").disabled).toBe(true);
  await rerender({ repositoryState: { read_only: ["chosen"], connection: "online" } });
  expect(screen.queryByRole("button", { name: "Comment and close" })).toBeNull();
  await rerender({ open: false, repositoryState: { read_only: [], connection: "online" } });
  expect(screen.queryByRole("button", { name: "Comment and close" })).toBeNull();
  expect(post).not.toHaveBeenCalled();
  expect(close).not.toHaveBeenCalled();
});
