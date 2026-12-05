import { fireEvent, render, screen, waitFor } from "@testing-library/svelte";
import { beforeEach, expect, it, vi } from "vitest";
import { commands } from "$lib/data/bindings";
import { done } from "$lib/testing/fixtures";
import CloseItem from "./CloseItem.svelte";

vi.mock("$lib/data/bindings", () => ({ commands: { closeOnGithub: vi.fn() } }));
vi.mock("$lib/data/channel", () => ({ Channel: class {} }));

const close = vi.mocked(commands.closeOnGithub);
const issue = { repository: "owner/project", number: 42, kind: "issue", open: true } as const;
const button = (name = "Close issue") => screen.getByRole<HTMLButtonElement>("button", { name });

beforeEach(() => {
  close.mockReset();
});

it("shows the canonical Issue and requires a different target before sending", async () => {
  close.mockResolvedValueOnce(done);
  render(CloseItem, issue);
  await fireEvent.click(button());
  const reason = screen.getByRole("combobox", { name: "Close reason" });
  await fireEvent.change(reason, { target: { value: "duplicate" } });
  expect(button().disabled).toBe(true);

  const target = screen.getByRole("textbox", { name: "Canonical issue" });
  await fireEvent.input(target, { target: { value: "invalid" } });
  expect(screen.getByText("Enter an Issue as owner/repo#123 or #123.")).toBeTruthy();
  await fireEvent.input(target, { target: { value: "#2147483648" } });
  expect(button().disabled).toBe(true);
  await fireEvent.input(target, { target: { value: "owner/..#7" } });
  expect(button().disabled).toBe(true);
  await fireEvent.input(target, { target: { value: "#87" } });
  expect(screen.getByText("owner/project#87")).toBeTruthy();
  await fireEvent.input(target, { target: { value: "Owner/Project#42" } });
  expect(button().disabled).toBe(true);
  expect(close).not.toHaveBeenCalled();

  await fireEvent.input(target, { target: { value: "other/project#87" } });
  expect(screen.getByText("other/project#87")).toBeTruthy();
  await fireEvent.click(button());
  expect(close).toHaveBeenCalledExactlyOnceWith(
    {
      repository: issue.repository,
      number: issue.number,
      action: { kind: "duplicate", repository: "other/project", number: 87 },
    },
    expect.anything(),
  );
});

it("keeps a close locked until the refreshed pane shows the closed Issue", async () => {
  const pending = Promise.withResolvers<Awaited<ReturnType<typeof close>>>();
  close.mockReturnValueOnce(pending.promise);
  const { rerender } = render(CloseItem, issue);
  await fireEvent.click(button());
  await fireEvent.click(button("Cancel"));
  await fireEvent.click(button());
  const reason = screen.getByRole("combobox", { name: "Close reason" });
  await fireEvent.change(reason, { target: { value: "not_planned" } });
  const confirm = button();
  await fireEvent.click(confirm);
  expect(screen.getByRole("status").textContent).toBe("Closing…");
  expect(close).toHaveBeenCalledExactlyOnceWith(
    { repository: issue.repository, number: issue.number, action: { kind: "not_planned" } },
    expect.anything(),
  );
  pending.resolve(done);
  await waitFor(() => expect(screen.queryByRole("status")).toBeNull());
  close.mock.calls[0]?.[1].onmessage(true);
  await rerender({ open: false });
  expect(screen.queryByRole("status")).toBeNull();
  await rerender({ open: true });
  expect(button().disabled).toBe(false);
  expect(screen.queryByRole("combobox")).toBeNull();
});

it("blocks another close while read-back waits, including after reopening the pane", async () => {
  const pending = Promise.withResolvers<Awaited<ReturnType<typeof close>>>();
  close.mockImplementationOnce((_input, checking) => {
    checking.onmessage(true);
    return pending.promise;
  });
  const pr = { ...issue, kind: "pull_request" } as const;
  const name = "Close pull request";
  const { unmount } = render(CloseItem, pr);
  await fireEvent.click(button(name));
  expect(screen.getByText("Close this pull request without merging it?")).toBeTruthy();
  await fireEvent.click(button(name));
  expect(close).toHaveBeenCalledExactlyOnceWith(
    { repository: issue.repository, number: issue.number, action: { kind: "pull_request" } },
    expect.anything(),
  );
  unmount();
  render(CloseItem, pr);
  expect(screen.getByRole("status").textContent).toContain("Checking its state");
  expect(screen.queryByRole("button", { name })).toBeNull();
  pending.resolve({ status: "error", error: { kind: "write_refused", message: "The PR is still open." } });
  await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("The PR is still open."));
  expect(button(name).disabled).toBe(false);
});

it("hides the action on Read-only repositories and disables confirmation offline", async () => {
  const { rerender } = render(CloseItem, {
    ...issue,
    repositoryState: { read_only: ["chosen"], connection: "online" },
  });
  expect(screen.queryByRole("button", { name: "Close issue" })).toBeNull();

  await rerender({ repositoryState: { read_only: [], connection: "offline" } });
  await fireEvent.click(button());
  expect(button().disabled).toBe(true);
  await fireEvent.submit(button().form!);
  expect(screen.getByText(/Offline/)).toBeTruthy();
  expect(close).not.toHaveBeenCalled();
});

it("shows GitHub's rate-limit reset after a refusal", async () => {
  close.mockResolvedValueOnce({
    status: "error",
    error: { kind: "rate_limited", message: "Rate limit reached.", resets_at: 1795953600 },
  });
  render(CloseItem, issue);
  await fireEvent.click(button());
  await fireEvent.click(button());
  expect(screen.getByRole("alert").textContent).toContain("Rate limit reached.");
  expect(screen.getByRole("alert").querySelector("time")?.dateTime).toBe(
    new Date(1795953600000).toISOString(),
  );
});

it.each(["write_outcome_unknown", "interrupted_call"] as const)(
  "keeps Close unavailable when the result is %s",
  async (kind) => {
    const message = "Lost GitHub's close confirmation.";
    if (kind === "interrupted_call") close.mockRejectedValueOnce(new Error(message));
    else close.mockResolvedValueOnce({ status: "error", error: { kind, message } });
    render(CloseItem, { ...issue, number: kind === "interrupted_call" ? 11 : 12 });
    await fireEvent.click(button());
    await fireEvent.click(button());
    expect(screen.getByRole("alert").textContent).toContain(message);
    expect(screen.queryByRole("button", { name: "Close issue" })).toBeNull();
  },
);
