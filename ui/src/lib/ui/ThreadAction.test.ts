import { fireEvent, render, screen, waitFor } from "@testing-library/svelte";
import { beforeEach, expect, it, vi } from "vitest";
import { done } from "$lib/testing/fixtures";
import { nextTask } from "$lib/testing/helpers";
import { setThreadResolution } from "$lib/state/item-write";
import ThreadAction from "./ThreadAction.svelte";

vi.mock("$lib/state/item-write", () => ({ setThreadResolution: vi.fn() }));

const change = vi.mocked(setThreadResolution);
const props = {
  repository: "owner/project",
  number: 42,
  thread: "PRRT_1",
  action: "resolve" as const,
};

beforeEach(() => {
  change.mockReset();
});

it("resolves a thread and reports sending and checking while read-back waits", async () => {
  const pending = Promise.withResolvers<Awaited<ReturnType<typeof change>>>();
  let told = () => {};
  change.mockImplementationOnce((_input, checking) => {
    told = checking;
    return pending.promise;
  });
  render(ThreadAction, props);

  await fireEvent.click(screen.getByRole("button", { name: "Resolve" }));

  expect(change).toHaveBeenCalledExactlyOnceWith(
    { repository: "owner/project", number: 42, thread: "PRRT_1", action: "resolve" },
    expect.any(Function),
  );
  expect(screen.getByRole("status").textContent).toBe("Resolve…");
  told();
  await waitFor(() =>
    expect(screen.getByRole("status").textContent).toContain("GitHub may have resolved this thread"),
  );
  expect(screen.queryByRole("button", { name: "Resolve" })).toBeNull();
  pending.resolve(done);
  await waitFor(() => expect(screen.getByRole("status").textContent).toBe("Resolved."));
});

it("unresolves a thread and resets when GitHub allows the other action after a refresh", async () => {
  const pending = Promise.withResolvers<Awaited<ReturnType<typeof change>>>();
  let told = () => {};
  change.mockImplementationOnce((_input, checking) => {
    told = checking;
    return pending.promise;
  });
  const { rerender } = render(ThreadAction, { ...props, action: "unresolve" });

  expect(screen.getByRole("button", { name: "Unresolve" })).toBeTruthy();
  await fireEvent.click(screen.getByRole("button", { name: "Unresolve" }));
  expect(change).toHaveBeenCalledExactlyOnceWith(
    { repository: "owner/project", number: 42, thread: "PRRT_1", action: "unresolve" },
    expect.any(Function),
  );
  expect(screen.getByRole("status").textContent).toBe("Unresolve…");
  told();
  await waitFor(() =>
    expect(screen.getByRole("status").textContent).toContain("GitHub may have marked this thread unresolved"),
  );
  pending.resolve(done);
  await waitFor(() => expect(screen.getByRole("status").textContent).toBe("Unresolved."));

  await rerender({ ...props, action: "resolve" });
  expect(screen.queryByRole("status")).toBeNull();
  expect(screen.getByRole("button", { name: "Resolve" })).toBeTruthy();
});

it("ignores a checking update and answer after the thread's action changes", async () => {
  const pending = Promise.withResolvers<Awaited<ReturnType<typeof change>>>();
  let told = () => {};
  change.mockImplementationOnce((_input, checking) => {
    told = checking;
    return pending.promise;
  });
  const { rerender } = render(ThreadAction, props);

  await fireEvent.click(screen.getByRole("button", { name: "Resolve" }));
  await rerender({ ...props, action: "unresolve" });
  told();
  pending.resolve(done);
  await nextTask();

  expect(screen.queryByRole("status")).toBeNull();
  expect(screen.getByRole("button", { name: "Unresolve" })).toBeTruthy();
});

it("keeps showing checking when the action remounts while read-back waits", async () => {
  const pending = Promise.withResolvers<Awaited<ReturnType<typeof change>>>();
  let told = () => {};
  change.mockImplementationOnce((_input, checking) => {
    told = checking;
    return pending.promise;
  });
  const first = render(ThreadAction, props);

  await fireEvent.click(screen.getByRole("button", { name: "Resolve" }));
  told();
  await waitFor(() =>
    expect(screen.getByRole("status").textContent).toContain("GitHub may have resolved this thread"),
  );
  first.unmount();
  render(ThreadAction, props);

  expect(screen.getByRole("status").textContent).toContain("GitHub may have resolved this thread");
  expect(screen.queryByRole("button", { name: "Resolve" })).toBeNull();
  pending.resolve(done);
  await waitFor(() => expect(screen.getByRole("button", { name: "Resolve" })).toBeTruthy());
});

it("hides the action on a Read-only Repository and disables it Offline", async () => {
  const { rerender } = render(ThreadAction, {
    ...props,
    repositoryState: { read_only: ["chosen"], connection: "online" },
  });
  expect(screen.queryByRole("button", { name: "Resolve" })).toBeNull();

  await rerender({ ...props, repositoryState: { read_only: [], connection: "offline" } });
  const button = screen.getByRole<HTMLButtonElement>("button", { name: "Resolve" });
  expect(button.disabled).toBe(true);
  expect(button.title).toBe("Offline · resolve it once the connection is back");
  await fireEvent.click(button);
  expect(change).not.toHaveBeenCalled();

  await rerender({
    ...props,
    action: "unresolve",
    repositoryState: { read_only: [], connection: "offline" },
  });
  expect(screen.getByRole<HTMLButtonElement>("button", { name: "Unresolve" }).title).toBe(
    "Offline · unresolve it once the connection is back",
  );
});

it("shows a refusal and offers to try again", async () => {
  change.mockResolvedValueOnce({
    status: "error",
    error: { kind: "write_refused", message: "GitHub refused the change." },
  });
  change.mockResolvedValueOnce(done);
  render(ThreadAction, props);

  await fireEvent.click(screen.getByRole("button", { name: "Resolve" }));
  await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("GitHub refused the change."));
  const button = screen.getByRole("button", { name: "Resolve" });
  expect(button).toBeTruthy();
  await fireEvent.click(button);
  expect(change).toHaveBeenCalledTimes(2);
  await waitFor(() => expect(screen.getByRole("status").textContent).toBe("Resolved."));
});

it("shows the rate-limit reset after a refusal", async () => {
  change.mockResolvedValueOnce({
    status: "error",
    error: { kind: "rate_limited", message: "Rate limit reached.", resets_at: 1795953600 },
  });
  render(ThreadAction, props);

  await fireEvent.click(screen.getByRole("button", { name: "Resolve" }));
  await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("Rate limit reached."));
  expect(screen.getByRole("alert").querySelector("time")?.dateTime).toBe(
    new Date(1795953600000).toISOString(),
  );
});

it.each(["write_outcome_unknown", "interrupted_call"] as const)(
  "keeps the action unavailable when the result is %s",
  async (kind) => {
    const message = "Lost GitHub's answer.";
    if (kind === "interrupted_call") change.mockResolvedValueOnce({ status: "error", error: { message } });
    else change.mockResolvedValueOnce({ status: "error", error: { kind, message } });
    render(ThreadAction, props);

    await fireEvent.click(screen.getByRole("button", { name: "Resolve" }));

    await waitFor(() => expect(screen.getByRole("alert").textContent).toContain(message));
    expect(screen.queryByRole("button", { name: "Resolve" })).toBeNull();
  },
);
