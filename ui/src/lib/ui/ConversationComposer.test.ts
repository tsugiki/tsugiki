import { fireEvent, render, screen, waitFor } from "@testing-library/svelte";
import { tick, type ComponentProps } from "svelte";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { copyText, openOnGitHub } from "$lib/state/browser";
import { closeItem, postComment, saveUnsentText, type SavedUnsent } from "$lib/state/item-write";
import { done } from "$lib/testing/fixtures";
import CloseItem from "./CloseItem.svelte";
import ConversationComposer from "./ConversationComposer.svelte";

vi.mock("$lib/state/browser", () => ({
  copyText: vi.fn(),
  openOnGitHub: vi.fn(),
}));

vi.mock("$lib/state/item-write", () => ({
  saveUnsentText: vi.fn(),
  postComment: vi.fn(),
  closeItem: vi.fn(),
}));

const copy = vi.mocked(copyText);
const openGitHub = vi.mocked(openOnGitHub);
const save = vi.mocked(saveUnsentText);
const post = vi.mocked(postComment);
const close = vi.mocked(closeItem);
const issue = { repository: "owner/project", number: 42, kind: "issue", open: true } as const;
const SUBMITTED_AT = "2026-11-04T10:00:00Z";
const posted = { status: "ok", data: SUBMITTED_AT } as const;
const button = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });

beforeEach(() => {
  copy.mockReset();
  copy.mockResolvedValue(undefined);
  openGitHub.mockReset();
  openGitHub.mockResolvedValue(undefined);
  save.mockReset();
  save.mockResolvedValue(done);
  post.mockReset();
  close.mockReset();
});

afterEach(() => {
  vi.useRealTimers();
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

it("locks the text during Send, flushes the edit before debounce, and clears after save", async () => {
  const { box, send } = await compose();
  const answer = Promise.withResolvers<Awaited<ReturnType<typeof post>>>();
  post.mockReturnValueOnce(answer.promise);

  await fireEvent.click(send);
  await waitFor(() => expect(post).toHaveBeenCalled());
  expect(save).toHaveBeenCalledExactlyOnceWith(
    { repository: "owner/project", kind: "conversation", number: 42 },
    "  Thanks\n",
    1,
  );
  expect(post).toHaveBeenCalledWith("owner/project", 42, "  Thanks\n", 1, expect.any(Function));
  expect(send.disabled).toBe(true);
  expect(box.readOnly).toBe(true);
  expect(screen.getByRole("status").textContent).toBe("Sending…");

  answer.resolve(posted);
  await waitFor(() => expect(box.value).toBe(""));
  const onChecking = post.mock.calls[0]![4];
  onChecking();
  await tick();
  expect(screen.queryByRole("status")).toBeNull();
  expect(box.readOnly).toBe(false);
});

it("debounces saves at 500 ms and flushes pending edits on blur and window close", async () => {
  vi.useFakeTimers();
  const onunsent = vi.fn();
  const { unmount } = render(ConversationComposer, { ...issue, number: 61, onunsent });
  const box = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Comment" });

  await fireEvent.input(box, { target: { value: "First" } });
  await vi.advanceTimersByTimeAsync(499);
  expect(save).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(1);
  expect(save).toHaveBeenCalledExactlyOnceWith(
    { repository: "owner/project", kind: "conversation", number: 61 },
    "First",
    1,
  );

  // Blur flushes before the debounce fires, and a second blur sends nothing extra.
  await fireEvent.input(box, { target: { value: "On blur" } });
  await fireEvent.blur(box);
  expect(save).toHaveBeenLastCalledWith(
    { repository: "owner/project", kind: "conversation", number: 61 },
    "On blur",
    2,
  );
  await fireEvent.blur(window);
  expect(save).toHaveBeenCalledTimes(2);

  // Window close flushes pending edits before the debounce fires.
  await fireEvent.input(box, { target: { value: "Before close" } });
  window.dispatchEvent(new Event("beforeunload"));
  expect(save).toHaveBeenLastCalledWith(
    { repository: "owner/project", kind: "conversation", number: 61 },
    "Before close",
    3,
  );

  // Clearing the box flushes null on pagehide.
  await fireEvent.input(box, { target: { value: "" } });
  window.dispatchEvent(new Event("pagehide"));
  expect(save).toHaveBeenLastCalledWith(
    { repository: "owner/project", kind: "conversation", number: 61 },
    null,
    4,
  );
  expect(onunsent).toHaveBeenLastCalledWith({ revision: 4, state: { kind: "empty" } });
  unmount();
});

it("restores saved text from the view model and ignores delayed reads with older revisions", async () => {
  const initial: SavedUnsent = {
    revision: 3,
    state: { kind: "draft", body: "Restored draft", not_sent: false, needs_placement: false },
  };
  const { rerender } = render(ConversationComposer, { ...issue, number: 62, unsent: initial });
  const box = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Comment" });
  expect(box.value).toBe("Restored draft");

  // User edits the box to revision 4.
  await fireEvent.input(box, { target: { value: "Newer local edit" } });
  // A delayed read arrives with revision 3; it must not clobber revision 4.
  await rerender({
    unsent: {
      revision: 3,
      state: { kind: "draft", body: "Restored draft", not_sent: false, needs_placement: false },
    },
  });
  expect(box.value).toBe("Newer local edit");

  // User clears the box to revision 5; a delayed read with revision 4 must not restore text.
  await fireEvent.input(box, { target: { value: "" } });
  await rerender({
    unsent: {
      revision: 4,
      state: { kind: "draft", body: "Newer local edit", not_sent: false, needs_placement: false },
    },
  });
  expect(box.value).toBe("");

  // A newer revision from the Store (e.g. revision 6) is applied.
  await rerender({
    unsent: {
      revision: 6,
      state: { kind: "draft", body: "From store", not_sent: false, needs_placement: false },
    },
  });
  expect(box.value).toBe("From store");
});

it("restores a persisted uncertain check locked after restart and updates when recovery finishes", async () => {
  const checking: SavedUnsent = {
    revision: 5,
    state: { kind: "checking", body: "Pending after restart" },
  };
  const { rerender } = render(ConversationComposer, { ...issue, number: 63, unsent: checking });
  const box = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Comment" });
  const send = button("Send");

  expect(box.value).toBe("Pending after restart");
  expect(box.readOnly).toBe(true);
  expect(send.disabled).toBe(true);
  expect(screen.getByRole("status").textContent).toBe(
    "May have been sent · checking when the connection is back",
  );
  // Input while locked is ignored.
  await fireEvent.input(box, { target: { value: "Ignored" } });
  expect(save).not.toHaveBeenCalled();

  // Recovery finds no match -> unlocks, keeps text, and shows "Not sent".
  await rerender({
    unsent: {
      revision: 5,
      state: { kind: "draft", body: "Pending after restart", not_sent: true, needs_placement: false },
    },
  });
  expect(box.readOnly).toBe(false);
  expect(send.disabled).toBe(false);
  expect(box.value).toBe("Pending after restart");
  expect(screen.getByRole("alert").textContent?.trim()).toBe("Not sent");

  // Editing clears the "Not sent" notice.
  await fireEvent.input(box, { target: { value: "Edited after not sent" } });
  expect(screen.queryByRole("alert")).toBeNull();

  // Persisted checking that resolves as matched clears the box via bumped revision.
  await rerender({
    unsent: { revision: 7, state: { kind: "checking", body: "Will match" } },
  });
  expect(box.value).toBe("Will match");
  expect(box.readOnly).toBe(true);
  await rerender({
    unsent: { revision: 8, state: { kind: "empty" } },
  });
  expect(box.value).toBe("");
  expect(box.readOnly).toBe(false);
});

it("keeps refused text with the reason and rate-limit reset time", async () => {
  const { box, send } = await compose({ ...issue, number: 45 });
  post.mockResolvedValueOnce({
    status: "error",
    error: { kind: "rate_limited", message: "GitHub is rate limiting.", resets_at: 1795953600 },
  });

  await fireEvent.click(send);

  expect((await screen.findByRole("alert")).textContent).toContain("GitHub is rate limiting.");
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

  expect((await screen.findByRole("alert")).textContent).toContain("The repository is Read-only.");
  expect(send.disabled).toBe(false);
});

it("locks the composer while the check waits and keeps the draft when no comment is found", async () => {
  const { unmount, send } = await compose();
  const answer = Promise.withResolvers<Awaited<ReturnType<typeof post>>>();
  post.mockImplementationOnce((_repository, _number, _body, _revision, checking) => {
    checking();
    return answer.promise;
  });

  await fireEvent.click(send);
  expect((await screen.findByRole("status")).textContent).toBe(
    "May have been sent · checking when the connection is back",
  );
  expect(send.disabled).toBe(true);
  unmount();
  render(ConversationComposer, {
    ...issue,
    unsent: { revision: 1, state: { kind: "checking", body: "  Thanks\n" } },
  });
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

    expect((await screen.findByRole("alert")).textContent).toContain(error.message);
    expect(box.value).toBe("  Thanks\n");
    expect(send.disabled).toBe(true);
  },
);

it("closes a duplicate only after GitHub confirms the comment, even after reopening the pane", async () => {
  const props = { ...issue, number: 51 };
  const comment = Promise.withResolvers<Awaited<ReturnType<typeof post>>>();
  const closed = Promise.withResolvers<Awaited<ReturnType<typeof close>>>();
  post.mockImplementationOnce((_repository, _number, _body, _revision, checking) => {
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
  await waitFor(() => expect(post).toHaveBeenCalled());
  expect(post).toHaveBeenCalledExactlyOnceWith(
    issue.repository,
    props.number,
    "  Thanks\n",
    1,
    expect.any(Function),
    { kind: "duplicate", repository: "owner/other", number: 52 },
  );
  expect(close).not.toHaveBeenCalled();
  expect(button("Send").disabled).toBe(true);
  render(CloseItem, props);
  expect(screen.queryByRole("button", { name: "Close issue" })).toBeNull();

  unmount();
  const { rerender } = render(ConversationComposer, {
    ...props,
    unsent: { revision: 1, state: { kind: "checking", body: "  Thanks\n" } },
  });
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
  post.mockImplementationOnce((_repository, _number, _body, _revision, checking) => {
    checking();
    return checked.promise;
  });
  const { unmount } = await compose(props);
  await fireEvent.click(button("Comment and close"));
  await fireEvent.click(button("Comment and close"));
  await waitFor(() => expect(post).toHaveBeenCalled());
  unmount();
  checked.resolve({ status: "error", error: { kind: "write_refused", message: "Not sent" } });
  await checked.promise;
  await tick();
  render(ConversationComposer, {
    ...props,
    unsent: {
      revision: 1,
      state: { kind: "draft", body: "  Thanks\n", not_sent: true, needs_placement: false },
    },
  });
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
  await waitFor(() => expect(box.value).toBe(""));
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
  const { rerender } = await compose({ ...issue, number: 55 });
  await fireEvent.click(button("Comment and close"));
  await fireEvent.click(button("Comment and close"));
  const alert = await screen.findByRole("alert");
  expect(alert.textContent).toContain("Comment posted. Close unconfirmed.");
  expect(alert.textContent).toContain("Lost the close reply.");
  expect(screen.queryByRole("button", { name: "Retry close" })).toBeNull();

  // Once background read-back confirms the item is still open, Retry close becomes available.
  await rerender({
    pendingClose: {
      kind: "failed",
      action: { kind: "completed" },
      message: "GitHub reports that this item is still open.",
      resets_at: null,
    },
  });
  expect(screen.getByRole("alert").textContent).toContain("Comment posted. Close failed.");
  expect(button("Retry close").disabled).toBe(false);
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

it("clears the composer on remount when a send finished while away, and when the Store advances first", async () => {
  const away = Promise.withResolvers<Awaited<ReturnType<typeof post>>>();
  post.mockReturnValueOnce(away.promise);
  const propsA = { ...issue, number: 64 };
  const first = await compose(propsA);
  await fireEvent.click(button("Send"));
  await waitFor(() => expect(post).toHaveBeenCalledOnce());
  first.unmount();
  away.resolve(posted);
  await away.promise;
  await tick();

  // Remounting after acceptance clears even if the view still hands back the old revision.
  const remounted = render(ConversationComposer, {
    ...propsA,
    unsent: {
      revision: 1,
      state: { kind: "draft", body: "  Thanks\n", not_sent: false, needs_placement: false },
    },
  });
  expect(screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Comment" }).value).toBe("");
  remounted.unmount();

  // Store revision advancing before the IPC call settles clears the live send state and ignores the late ok.
  const race = Promise.withResolvers<Awaited<ReturnType<typeof post>>>();
  post.mockReturnValueOnce(race.promise);
  const propsB = { ...issue, number: 65 };
  const second = render(ConversationComposer, {
    ...propsB,
    unsent: {
      revision: 4,
      state: { kind: "draft", body: "Racing", not_sent: false, needs_placement: false },
    },
  });
  const boxB = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Comment" });
  await fireEvent.click(button("Send"));
  await waitFor(() => expect(post).toHaveBeenCalledTimes(2));
  await second.rerender({ unsent: { revision: 5, state: { kind: "empty" } } });
  expect(boxB.value).toBe("");
  expect(boxB.readOnly).toBe(false);
  race.resolve(posted);
  await race.promise;
  await tick();
  expect(boxB.value).toBe("");
  second.unmount();

  // A remount whose Store revision is newer than the accepted send keeps that newer text.
  post.mockClear();
  const stale = Promise.withResolvers<Awaited<ReturnType<typeof post>>>();
  post.mockReturnValueOnce(stale.promise);
  const propsC = { ...issue, number: 67 };
  const third = await compose(propsC);
  await fireEvent.click(third.send);
  await waitFor(() => expect(post).toHaveBeenCalledOnce());
  third.unmount();
  stale.resolve(posted);
  await stale.promise;
  await tick();
  render(ConversationComposer, {
    ...propsC,
    unsent: {
      revision: 4,
      state: { kind: "draft", body: "Later edit", not_sent: false, needs_placement: false },
    },
  });
  expect(screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Comment" }).value).toBe("Later edit");
});

it("restores persisted Comment and close states across restart and retries only the close", async () => {
  const props = { ...issue, number: 66 };
  const duplicate = { kind: "duplicate", repository: "owner/other", number: 99 } as const;

  const { rerender, unmount } = render(ConversationComposer, {
    ...props,
    pendingClose: { kind: "closing" },
  });
  expect(screen.getByRole("status").textContent).toBe("Comment posted. Closing…");
  expect(screen.queryByRole("button", { name: "Comment and close" })).toBeNull();

  // Standalone Close hides while a recovered follow-up close is closing or checking.
  const standalone = render(CloseItem, { ...props, pendingClose: { kind: "closing" } });
  expect(screen.queryByRole("button", { name: "Close issue" })).toBeNull();
  await standalone.rerender({ pendingClose: { kind: "checking" } });
  expect(screen.queryByRole("button", { name: "Close issue" })).toBeNull();
  standalone.unmount();

  await rerender({ pendingClose: { kind: "checking" } });
  expect(screen.getByRole("status").textContent).toContain("Checking its state");
  expect(screen.queryByRole("button", { name: "Retry close" })).toBeNull();

  await rerender({
    pendingClose: {
      kind: "failed",
      action: duplicate,
      message: "GitHub reports that this item is still open.",
      resets_at: null,
    },
  });
  expect(screen.getByRole("alert").textContent).toContain("Comment posted. Close failed.");
  expect(screen.getByRole("alert").textContent).toContain("GitHub reports that this item is still open.");

  close.mockResolvedValueOnce(done);
  await fireEvent.click(button("Retry close"));
  expect(post).not.toHaveBeenCalled();
  expect(close).toHaveBeenCalledExactlyOnceWith(
    { repository: props.repository, number: props.number, action: duplicate },
    expect.any(Function),
  );
  await rerender({ open: false, pendingClose: null });
  expect(screen.getByText("Comment posted. Issue closed.")).toBeTruthy();
  unmount();
});

it("hides the empty composer in a Read-only Repository and opens restored Unsent text with Copy and Discard", async () => {
  const onunsent = vi.fn();
  const tokenReadOnly = { read_only: ["token" as const], connection: "online" as const };
  const { rerender } = render(ConversationComposer, {
    ...issue,
    number: 71,
    repositoryState: tokenReadOnly,
    onunsent,
  });

  expect(screen.queryByRole("textbox", { name: "Comment" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Send" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Comment and close" })).toBeNull();

  // Existing Unsent text restored after restart opens with Read-only reason, Copy and open, and Discard.
  await rerender({
    unsent: {
      revision: 3,
      state: { kind: "draft", body: "  Restored text\n", not_sent: false, needs_placement: false },
    },
  });
  const box = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Comment" });
  expect(box.value).toBe("  Restored text\n");
  expect(box.readOnly).toBe(true);
  expect(screen.getByText("Read-only: your token can't write to owner/project")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Send" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Comment and close" })).toBeNull();

  // Input on the readonly fallback is ignored and saves nothing.
  await fireEvent.input(box, { target: { value: "Edited" } });
  expect(box.value).toBe("  Restored text\n");
  expect(save).not.toHaveBeenCalled();

  // Discard clears Unsent text and hides the composer while Read-only holds.
  await fireEvent.click(button("Discard"));
  expect(save).toHaveBeenCalledExactlyOnceWith(
    { repository: "owner/project", kind: "conversation", number: 71 },
    null,
    4,
  );
  expect(onunsent).toHaveBeenLastCalledWith({ revision: 4, state: { kind: "empty" } });
  expect(screen.queryByRole("textbox", { name: "Comment" })).toBeNull();
});

it("keeps refused text on Read-only, preserves it when Copy or Open fails, and hides once Copy and open succeeds", async () => {
  const props = { ...issue, number: 72, kind: "pull_request" as const };
  const { box, send, rerender } = await compose(props);
  post.mockResolvedValueOnce({
    status: "error",
    error: {
      kind: "write_refused",
      message: "GitHub said: Resource not accessible by personal access token",
    },
  });

  await fireEvent.click(send);
  await waitFor(() =>
    expect(screen.getByRole("alert").textContent).toContain(
      "Resource not accessible by personal access token",
    ),
  );
  await rerender({ repositoryState: { read_only: ["token"], connection: "offline" } });

  expect(box.value).toBe("  Thanks\n");
  expect(box.readOnly).toBe(true);
  expect(screen.getByText("Read-only: your token can't write to owner/project")).toBeTruthy();
  expect(screen.queryByText(/Offline/)).toBeNull();
  expect(screen.queryByRole("button", { name: "Send" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Comment and close" })).toBeNull();

  // Failed clipboard copy leaves the text available and does not open GitHub or clear.
  copy.mockResolvedValueOnce("Tsugiki couldn't copy the comment to the clipboard.");
  await fireEvent.click(button("Copy and open on GitHub"));
  expect(copy).toHaveBeenCalledExactlyOnceWith("  Thanks\n");
  expect(openGitHub).not.toHaveBeenCalled();
  expect(screen.getByRole("alert").textContent).toBe("Tsugiki couldn't copy the comment to the clipboard.");
  expect(box.value).toBe("  Thanks\n");
  expect(save).toHaveBeenCalledTimes(1);

  // Failed browser open leaves the text available without clearing.
  openGitHub.mockResolvedValueOnce("Tsugiki couldn't open the system browser.");
  await fireEvent.click(button("Copy and open on GitHub"));
  expect(openGitHub).toHaveBeenCalledExactlyOnceWith("owner/project", { kind: "pull_request", number: 72 });
  expect(screen.getByRole("alert").textContent).toBe("Tsugiki couldn't open the system browser.");
  expect(box.value).toBe("  Thanks\n");
  expect(save).toHaveBeenCalledTimes(1);

  // Successful copy and open clears Unsent text and hides the box.
  await fireEvent.click(button("Copy and open on GitHub"));
  await waitFor(() => expect(screen.queryByRole("textbox", { name: "Comment" })).toBeNull());
  expect(save).toHaveBeenLastCalledWith(
    { repository: "owner/project", kind: "conversation", number: 72 },
    null,
    2,
  );
  expect(openGitHub).toHaveBeenLastCalledWith("owner/project", { kind: "pull_request", number: 72 });
});

it("keeps the close failure without restoring the posted comment when Close is refused as Read-only", async () => {
  const props = { ...issue, number: 73 };
  post.mockResolvedValueOnce(posted);
  close.mockResolvedValueOnce({
    status: "error",
    error: {
      kind: "write_refused",
      message: "GitHub said: Resource not accessible by personal access token",
    },
  });
  const { rerender } = await compose(props);

  await fireEvent.click(button("Comment and close"));
  await fireEvent.click(button("Comment and close"));
  await waitFor(() => expect(close).toHaveBeenCalledOnce());
  await rerender({ repositoryState: { read_only: ["token"], connection: "online" } });

  expect(screen.queryByRole("textbox", { name: "Comment" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Copy and open on GitHub" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Discard" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Retry close" })).toBeNull();
  expect(screen.getByRole("alert").textContent).toContain("Comment posted. Close failed.");
  expect(screen.getByRole("alert").textContent).toContain("Resource not accessible by personal access token");
});

it("keeps a persisted read-back check locked in a Read-only Repository until recovery finishes", async () => {
  const { rerender } = render(ConversationComposer, {
    ...issue,
    number: 74,
    repositoryState: { read_only: ["chosen"], connection: "online" },
    unsent: { revision: 2, state: { kind: "checking", body: "In flight before settings change" } },
  });

  expect(screen.getByRole("status").textContent).toBe(
    "May have been sent · checking when the connection is back",
  );
  expect(screen.queryByRole("button", { name: "Copy and open on GitHub" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Discard" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Send" })).toBeNull();

  await rerender({
    unsent: {
      revision: 2,
      state: {
        kind: "draft",
        body: "In flight before settings change",
        not_sent: true,
        needs_placement: false,
      },
    },
  });
  expect(screen.getByText("Read-only: you chose it in this Repository's settings")).toBeTruthy();
  expect(screen.getByRole("alert").textContent?.trim()).toBe("Not sent");
  expect(button("Copy and open on GitHub")).toBeTruthy();
  expect(button("Discard")).toBeTruthy();
});

it("allows editing Offline in a writable Repository, disables both comment send actions, and waits on reconnect", async () => {
  const props = {
    ...issue,
    number: 75,
    repositoryState: { read_only: [], connection: "offline" as const },
  };
  const { rerender } = render(ConversationComposer, props);
  const box = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Comment" });

  expect(box.readOnly).toBe(false);
  expect(screen.getByRole("status").textContent).toBe("Offline · send it once the connection is back");

  await fireEvent.input(box, { target: { value: "Written offline" } });
  expect(box.value).toBe("Written offline");
  expect(button("Send").disabled).toBe(true);
  expect(button("Comment and close").disabled).toBe(true);
  await fireEvent.submit(button("Send").form!);
  expect(post).not.toHaveBeenCalled();

  // Reconnecting re-enables both actions without sending.
  await rerender({ repositoryState: { read_only: [], connection: "online" } });
  expect(screen.queryByRole("status")).toBeNull();
  expect(button("Send").disabled).toBe(false);
  expect(button("Comment and close").disabled).toBe(false);
  expect(post).not.toHaveBeenCalled();
  expect(close).not.toHaveBeenCalled();

  // Pressing Send after reconnecting sends the saved text.
  post.mockResolvedValueOnce(posted);
  await fireEvent.click(button("Send"));
  await waitFor(() => expect(post).toHaveBeenCalledOnce());
  expect(post).toHaveBeenCalledWith("owner/project", 75, "Written offline", 1, expect.any(Function));
});

it("shows the byte counter at 252,144 bytes, allows 262,144 bytes, and blocks at 262,145 bytes", async () => {
  const props = { ...issue, number: 76 };
  render(ConversationComposer, props);
  const box = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Comment" });

  // 252,143 bytes: no counter, sending allowed.
  await fireEvent.input(box, { target: { value: "a".repeat(252_143) } });
  expect(screen.queryByText(/of 262,144 bytes/)).toBeNull();
  expect(box.getAttribute("aria-describedby")).toBeNull();
  expect(box.getAttribute("aria-invalid")).toBe("false");
  expect(button("Send").disabled).toBe(false);
  expect(button("Comment and close").disabled).toBe(false);

  // 252,144 bytes: counter appears without error styling, sending still allowed.
  await fireEvent.input(box, { target: { value: "a".repeat(252_144) } });
  const near = screen.getByText("252,144 of 262,144 bytes");
  expect(near.classList.contains("size-count")).toBe(true);
  expect(screen.queryByRole("alert")).toBeNull();
  expect(box.getAttribute("aria-describedby")).toBe(near.id);
  expect(box.getAttribute("aria-invalid")).toBe("false");
  expect(button("Send").disabled).toBe(false);
  expect(button("Comment and close").disabled).toBe(false);

  // 262,145 bytes: styled as an error, text stays editable, both comment actions disabled.
  await fireEvent.input(box, { target: { value: "a".repeat(262_145) } });
  const over = screen.getByRole("alert");
  expect(over.classList.contains("size-error")).toBe(true);
  expect(over.textContent).toBe("262,145 of 262,144 bytes · 1 byte over GitHub's limit");
  expect(box.getAttribute("aria-describedby")).toBe(over.id);
  expect(box.getAttribute("aria-invalid")).toBe("true");
  expect(box.readOnly).toBe(false);
  expect(button("Send").disabled).toBe(true);
  expect(button("Comment and close").disabled).toBe(true);

  // 262,144 bytes: error clears and submission succeeds at the exact limit.
  const atLimit = "a".repeat(262_144);
  await fireEvent.input(box, { target: { value: atLimit } });
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.getByText("262,144 of 262,144 bytes").classList.contains("size-count")).toBe(true);
  expect(box.getAttribute("aria-invalid")).toBe("false");
  expect(button("Send").disabled).toBe(false);
  expect(button("Comment and close").disabled).toBe(false);

  post.mockResolvedValueOnce(posted);
  await fireEvent.click(button("Send"));
  await waitFor(() => expect(post).toHaveBeenCalledOnce());
  expect(post).toHaveBeenCalledWith("owner/project", 76, atLimit, 4, expect.any(Function));
});

it("counts multibyte UTF-8 bytes, blocks oversized form and Comment and close submits, and leaves standalone Close usable", async () => {
  const props = { ...issue, number: 77 };
  const { rerender } = render(ConversationComposer, props);
  const box = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Comment" });

  // Open Comment and close while valid so its expanded submit form is tested against an oversized edit.
  await fireEvent.input(box, { target: { value: "Ready" } });
  await fireEvent.click(button("Comment and close"));

  // 4-byte emoji: 65,536 * 4 + 1 = 262,145 UTF-8 bytes (only 131,073 JS UTF-16 code units).
  const overMultibyte = `${"😀".repeat(65_536)}a`;
  await fireEvent.input(box, { target: { value: overMultibyte } });
  expect(box.readOnly).toBe(false);
  expect(box.value).toBe(overMultibyte);
  expect(screen.getByRole("alert").textContent).toBe("262,145 of 262,144 bytes · 1 byte over GitHub's limit");
  expect(button("Send").disabled).toBe(true);
  expect(button("Comment and close").disabled).toBe(true);

  // Direct form submission on Send or Comment and close reaches neither mutation.
  await fireEvent.submit(button("Send").form!);
  await fireEvent.submit(button("Comment and close").form!);
  expect(post).not.toHaveBeenCalled();
  expect(close).not.toHaveBeenCalled();

  // Standalone Close remains usable under its existing rules.
  close.mockResolvedValueOnce(done);
  const standalone = render(CloseItem, props);
  expect(button("Close issue").disabled).toBe(false);
  await fireEvent.click(button("Close issue"));
  await fireEvent.click(button("Close issue"));
  expect(close).toHaveBeenCalledExactlyOnceWith(
    { repository: "owner/project", number: 77, action: { kind: "completed" } },
    expect.any(Function),
  );
  expect(post).not.toHaveBeenCalled();
  standalone.unmount();

  // Shortening by 1 byte re-enables actions when other guards allow sending.
  await fireEvent.input(box, { target: { value: "😀".repeat(65_536) } });
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.getByText("262,144 of 262,144 bytes")).toBeTruthy();
  expect(button("Send").disabled).toBe(false);
  expect(button("Comment and close").disabled).toBe(false);

  // Within-limit whitespace still obeys the empty-text guard.
  await fireEvent.input(box, { target: { value: " ".repeat(252_144) } });
  expect(screen.getByText("252,144 of 262,144 bytes")).toBeTruthy();
  expect(button("Send").disabled).toBe(true);
  expect(button("Comment and close").disabled).toBe(true);

  // Shortening while Offline removes the size error while Offline still blocks submission.
  await rerender({ repositoryState: { read_only: [], connection: "offline" } });
  await fireEvent.input(box, { target: { value: `${"é".repeat(131_072)}a` } });
  expect(screen.getByRole("alert").textContent).toBe("262,145 of 262,144 bytes · 1 byte over GitHub's limit");
  await fireEvent.input(box, { target: { value: "é".repeat(131_072) } });
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.getByText("262,144 of 262,144 bytes")).toBeTruthy();
  expect(button("Send").disabled).toBe(true);
  expect(button("Comment and close").disabled).toBe(true);

  await rerender({ repositoryState: { read_only: [], connection: "online" } });
  expect(button("Send").disabled).toBe(false);
  expect(button("Comment and close").disabled).toBe(false);
});
