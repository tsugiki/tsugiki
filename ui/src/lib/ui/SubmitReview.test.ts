import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/svelte";
import { tick } from "svelte";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import {
  discardReview,
  saveUnsentText,
  submitReview,
  type DiscardReviewInput,
  type SavedUnsent,
  type SubmitReviewInput,
} from "$lib/state/item-write";
import type { PendingDraft, PendingReview, PrViewState } from "$lib/state/pr-view.svelte";

import type { RepositoryState } from "$lib/state/repository-state.svelte";
import { OFFLINE_REASON, OWN_PR_REASON, UNREAD_PENDING_REASON } from "$lib/state/submit-review";
import { pendingDraft as draft } from "$lib/testing/fixtures";
import SubmitReview from "./SubmitReview.svelte";

vi.mock("$lib/state/item-write", () => ({
  discardReview: vi.fn(),
  saveUnsentText: vi.fn(),
  submitReview: vi.fn(),
}));

const save = vi.mocked(saveUnsentText);
const submit = vi.mocked(submitReview);
const discard = vi.mocked(discardReview);

const ONLINE: RepositoryState = { read_only: [], connection: "online" };
const OFFLINE: RepositoryState = { read_only: [], connection: "offline" };
const SUBMITTED_AT = "2026-11-04T10:00:00Z";

// Each render gets its own PR number so a send left in flight or uncertain by one test cannot show up in
// the next, as live sends are keyed by PR.
let nextNumber = 11;
const submitKey = (number: number) =>
  ({ repository: "python/cpython", kind: "submit_summary", number }) as const;

const pendingReview = (drafts: PendingDraft[] = [draft()], id: string | null = "PRR_1"): PendingReview => ({
  id,
  drafts,
});

const saved = (body: string, revision = 1): SavedUnsent => ({
  revision,
  state: { kind: "draft", body, not_sent: false, needs_placement: false },
});

/** The form with a PR whose view holds `options`. */
const shown = (
  options: {
    view?: "open" | "none";
    pending_review?: PendingReview | null;
    own?: boolean;
    submit?: SavedUnsent | null;
    repositoryState?: RepositoryState;
  } = {},
) => {
  const number = nextNumber;
  nextNumber += 1;
  const pr = {
    number,
    view:
      options.view === "none"
        ? null
        : {
            state: "OPEN",
            content: {},
            pending_review: options.pending_review === undefined ? pendingReview() : options.pending_review,
            own: options.own ?? false,
            unsent_submit: options.submit ?? null,
          },
    submitUnsent: options.submit ?? undefined,
    noteSubmitUnsent: vi.fn(),
  };
  render(SubmitReview, {
    pr: pr as unknown as PrViewState,
    repository: "python/cpython",
    repositoryState: options.repositoryState ?? ONLINE,
  });
  return pr;
};

const summary = () => screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Summary" });
const radio = (name: string) => screen.getByRole<HTMLInputElement>("radio", { name });
const button = () => screen.getByRole<HTMLButtonElement>("button", { name: "Submit review" });
const discardButton = () => screen.getByRole<HTMLButtonElement>("button", { name: "Discard review" });
const why = () => document.querySelector(".why")?.textContent ?? null;

beforeEach(() => {
  save.mockReset();
  save.mockResolvedValue({ status: "ok", data: null });
  submit.mockReset();
  submit.mockResolvedValue({ status: "ok", data: SUBMITTED_AT });
  discard.mockReset();
  discard.mockResolvedValue({ status: "ok", data: null });
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

it("starts on Comment, and keeps Submit off with the reason until a summary or a draft is there", async () => {
  shown({ pending_review: pendingReview([]) });

  expect([
    radio("Comment").checked,
    radio("Approve").checked,
    radio("Request changes").checked,
    button().disabled,
    why(),
  ]).toEqual([true, false, false, true, "A Comment needs a summary or a draft."]);

  await fireEvent.click(radio("Request changes"));
  expect([button().disabled, why()]).toEqual([true, "Request changes needs a summary or a draft."]);

  await fireEvent.click(radio("Approve"));
  expect([button().disabled, why()]).toEqual([false, null]);

  await fireEvent.click(radio("Comment"));
  await fireEvent.input(summary(), { target: { value: "Looks good" } });
  expect([button().disabled, why()]).toEqual([false, null]);
});

it("enables Comment and Request changes with a draft and no summary", () => {
  shown({ pending_review: pendingReview([draft()]) });

  expect([radio("Comment").checked, button().disabled, why()]).toEqual([true, false, null]);
});

it("says why Submit is off while a Pending review shows without its ID", () => {
  shown({ pending_review: pendingReview([draft()], null) });
  expect([button().disabled, why()]).toEqual([true, UNREAD_PENDING_REASON]);
  cleanup();

  shown({ view: "none" });
  expect([button().disabled, why()]).toEqual([true, UNREAD_PENDING_REASON]);
});

it("with no Pending review, Approve needs no summary and Comment and Request changes need one", async () => {
  shown({ pending_review: null });

  expect([button().disabled, why()]).toEqual([true, "A Comment needs a summary."]);

  await fireEvent.input(summary(), { target: { value: "  \n" } });
  expect([button().disabled, why()]).toEqual([true, "A Comment needs a summary."]);

  await fireEvent.click(radio("Request changes"));
  expect([button().disabled, why()]).toEqual([true, "Request changes needs a summary."]);

  await fireEvent.click(radio("Approve"));
  expect([button().disabled, why()]).toEqual([false, null]);

  await fireEvent.click(radio("Comment"));
  await fireEvent.input(summary(), { target: { value: "Looks good" } });
  expect([button().disabled, why()]).toEqual([false, null]);
});

it("submits a bare Approve as a new Review when there is no Pending review", async () => {
  const pr = shown({ pending_review: null });
  await fireEvent.click(radio("Approve"));
  await fireEvent.click(button());

  expect(submit.mock.calls[0]?.[0]).toEqual({
    repository: "python/cpython",
    number: pr.number,
    target: { kind: "new" },
    event: { kind: "approve" },
    body: null,
    revision: null,
  });
});

it("submits Comment and Request changes as a new Review with their summary", async () => {
  const pr = shown({ pending_review: null });
  await fireEvent.input(summary(), { target: { value: "Please look" } });
  await fireEvent.click(button());

  expect(submit.mock.calls[0]?.[0]).toEqual({
    repository: "python/cpython",
    number: pr.number,
    target: { kind: "new" },
    event: { kind: "comment" },
    body: "Please look",
    revision: 1,
  });
  await waitFor(() => {
    expect(summary().value).toBe("");
  });

  await fireEvent.click(radio("Request changes"));
  await fireEvent.input(summary(), { target: { value: "Please fix" } });
  await fireEvent.click(button());

  expect(submit.mock.calls[1]?.[0]).toMatchObject({
    target: { kind: "new" },
    event: { kind: "request_changes" },
    body: "Please fix",
  });
});

it("submits Comment with the exact summary and its revision, then clears it", async () => {
  const pr = shown();
  await fireEvent.input(summary(), { target: { value: "Looks good" } });
  await fireEvent.click(button());

  expect(submit).toHaveBeenCalledExactlyOnceWith(
    {
      repository: "python/cpython",
      number: pr.number,
      target: { kind: "pending", review: "PRR_1" },
      event: { kind: "comment" },
      body: "Looks good",
      revision: 1,
    },
    expect.any(Function),
  );
  await waitFor(() => {
    expect(summary().value).toBe("");
  });
  expect(radio("Comment").checked).toBe(true);
});

it("submits Request changes with a summary and returns to Comment", async () => {
  shown({ pending_review: pendingReview([]) });
  await fireEvent.click(radio("Request changes"));
  await fireEvent.input(summary(), { target: { value: "Please fix" } });
  await fireEvent.click(button());

  expect(submit.mock.calls[0]?.[0]).toMatchObject({
    event: { kind: "request_changes" },
    body: "Please fix",
    revision: 1,
  });
  await waitFor(() => {
    expect(radio("Comment").checked).toBe(true);
  });
});

it("submits a bare Approve with no body or revision and returns to Comment", async () => {
  const pr = shown();
  await fireEvent.click(radio("Approve"));
  await fireEvent.click(button());

  expect(submit.mock.calls[0]?.[0]).toEqual({
    repository: "python/cpython",
    number: pr.number,
    target: { kind: "pending", review: "PRR_1" },
    event: { kind: "approve" },
    body: null,
    revision: null,
  });
  await waitFor(() => {
    expect(radio("Comment").checked).toBe(true);
  });
  expect(save).not.toHaveBeenCalled();
});

it("sends a whitespace-only summary as no body", async () => {
  shown();
  await fireEvent.click(radio("Approve"));
  await fireEvent.input(summary(), { target: { value: "  \n" } });
  await fireEvent.click(button());

  expect(submit.mock.calls[0]?.[0]).toMatchObject({
    event: { kind: "approve" },
    body: null,
    revision: null,
  });
});

it("submits Request changes with a draft and no summary, sending no body", async () => {
  shown({ pending_review: pendingReview([draft()]) });
  await fireEvent.click(radio("Request changes"));
  expect(button().disabled).toBe(false);
  await fireEvent.click(button());

  expect(submit.mock.calls[0]?.[0]).toMatchObject({
    event: { kind: "request_changes" },
    body: null,
    revision: null,
  });
});

it("shows GitHub's words when it refuses a draft-only Request changes and keeps the review's summary", async () => {
  submit.mockResolvedValueOnce({
    status: "error",
    error: {
      kind: "query_refused",
      message: "GitHub said: Could not request_changes for pull request review.",
    },
  });
  shown({ pending_review: pendingReview([draft()]) });
  await fireEvent.click(radio("Request changes"));
  await fireEvent.click(button());

  expect((await screen.findByRole("alert")).textContent?.trim()).toBe(
    "GitHub said: Could not request_changes for pull request review.",
  );
  expect(summary().value).toBe("");
});

it("submits on Ctrl+Enter or Cmd+Enter in the summary, and does nothing while Submit is off", async () => {
  shown();
  const box = summary();
  await fireEvent.keyDown(box, { key: "Enter" });
  await fireEvent.keyDown(radio("Comment"), { key: "Enter", ctrlKey: true });
  expect(submit).not.toHaveBeenCalled();

  await fireEvent.keyDown(box, { key: "Enter", metaKey: true });
  expect(submit).toHaveBeenCalledOnce();
  submit.mockClear();
  cleanup();

  shown();
  await fireEvent.keyDown(summary(), { key: "Enter", ctrlKey: true });
  await waitFor(() => {
    expect(submit).toHaveBeenCalledOnce();
  });
  submit.mockClear();
  cleanup();

  // Offline, or with a Pending review Tsugiki cannot name.
  shown({ repositoryState: OFFLINE });
  await fireEvent.keyDown(summary(), { key: "Enter", ctrlKey: true });
  expect(submit).not.toHaveBeenCalled();
  cleanup();

  shown({ pending_review: pendingReview([draft()], null) });
  await fireEvent.keyDown(summary(), { key: "Enter", ctrlKey: true });
  expect(submit).not.toHaveBeenCalled();
  cleanup();

  // With no Pending review, Ctrl+Enter submits the new Review through the same handler.
  shown({ pending_review: null });
  await fireEvent.input(summary(), { target: { value: "Looks good" } });
  await fireEvent.keyDown(summary(), { key: "Enter", ctrlKey: true });
  await waitFor(() => {
    expect(submit).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({ target: { kind: "new" }, body: "Looks good" }),
      expect.any(Function),
    );
  });
});

it("disables Approve and Request changes on the user's own PR with the reason", () => {
  shown({ own: true });

  expect([
    radio("Comment").checked,
    radio("Comment").disabled,
    radio("Approve").disabled,
    radio("Request changes").disabled,
    screen.getByText(OWN_PR_REASON).textContent,
    button().disabled,
  ]).toEqual([true, false, true, true, OWN_PR_REASON, false]);
});

it("restores the summary as Unsent text and saves edits under the PR's Submit summary key", async () => {
  const pr = shown({ submit: saved("Restored summary", 4) });
  const box = summary();
  expect(box.value).toBe("Restored summary");
  expect(button().disabled).toBe(false);

  await fireEvent.input(box, { target: { value: "A newer summary" } });
  expect(pr.noteSubmitUnsent).toHaveBeenCalledWith({
    revision: 5,
    state: { kind: "draft", body: "A newer summary", not_sent: false, needs_placement: false },
  });
  await fireEvent.blur(box);
  expect(save).toHaveBeenCalledExactlyOnceWith(submitKey(pr.number), "A newer summary", 5);
});

it("keeps the summary editable offline, saves it, and disables Submit with the reason", async () => {
  const pr = shown({ repositoryState: OFFLINE });
  const box = summary();
  await fireEvent.input(box, { target: { value: "Write this later" } });
  await fireEvent.blur(box);

  expect(save).toHaveBeenCalledExactlyOnceWith(submitKey(pr.number), "Write this later", 1);
  expect([box.readOnly, button().disabled, why()]).toEqual([false, true, OFFLINE_REASON]);
  await fireEvent.click(button());
  expect(submit).not.toHaveBeenCalled();
});

it("says so on NOT_FOUND and keeps the summary", async () => {
  submit.mockResolvedValueOnce({
    status: "error",
    error: {
      kind: "not_found",
      message: "Your Pending review was submitted or discarded on GitHub.",
    },
  });
  shown();
  await fireEvent.input(summary(), { target: { value: "Looks good" } });
  await fireEvent.click(button());

  expect((await screen.findByRole("alert")).textContent?.trim()).toBe(
    "Your Pending review was submitted or discarded on GitHub.",
  );
  expect(summary().value).toBe("Looks good");
});

it("locks the summary and choices while Sending and Checking, and ignores edits", async () => {
  const answer = Promise.withResolvers<Awaited<ReturnType<typeof submitReview>>>();
  let checking: (() => void) | undefined;
  submit.mockImplementationOnce((_input: SubmitReviewInput, onChecking: () => void) => {
    checking = onChecking;
    return answer.promise;
  });
  shown();
  await fireEvent.input(summary(), { target: { value: "Since the review" } });
  await fireEvent.click(button());

  expect([
    button().disabled,
    summary().readOnly,
    radio("Comment").disabled,
    screen.getByRole("status").textContent,
    why(),
  ]).toEqual([true, true, true, "Sending…", null]);
  await fireEvent.input(summary(), { target: { value: "Ignored" } });
  expect(summary().value).toBe("Since the review");

  checking?.();
  await tick();
  expect(screen.getByRole("status").textContent).toBe(
    "May have been sent · checking when the connection is back",
  );
  expect(summary().readOnly).toBe(true);

  answer.resolve({ status: "error", error: { kind: "write_refused", message: "Not sent" } });
  await waitFor(() => {
    expect(screen.getByRole("alert").textContent?.trim()).toBe("Not sent");
  });
  expect(summary().value).toBe("Since the review");
  expect(button().disabled).toBe(false);
});

it("shows an unknown outcome as checking and keeps the summary locked", async () => {
  submit.mockResolvedValueOnce({
    status: "error",
    error: { kind: "write_outcome_unknown", message: "GitHub didn't confirm the Submit." },
  });
  shown();
  await fireEvent.input(summary(), { target: { value: "Maybe sent" } });
  await fireEvent.click(button());

  await waitFor(() => {
    expect(screen.getByRole("status").textContent).toBe(
      "May have been sent · checking when the connection is back",
    );
  });
  expect([summary().readOnly, button().disabled]).toEqual([true, true]);
});

it("keeps a persisted Checking state locked after a reload", () => {
  shown({ submit: { revision: 3, state: { kind: "checking", body: "Still checking" } } });

  expect(summary().value).toBe("Still checking");
  expect([summary().readOnly, button().disabled]).toEqual([true, true]);
});

it("shows the byte counter near GitHub's limit and blocks an oversized summary", async () => {
  const pr = shown();
  const box = summary();
  await fireEvent.input(box, { target: { value: "a".repeat(252_144) } });
  expect(screen.getByText("252,144 of 262,144 bytes").classList.contains("size-count")).toBe(true);
  expect([button().disabled, box.readOnly]).toEqual([false, false]);

  await fireEvent.input(box, { target: { value: "a".repeat(262_145) } });
  expect(screen.getByRole("alert").textContent).toBe("262,145 of 262,144 bytes · 1 byte over GitHub's limit");
  expect([button().disabled, box.readOnly]).toEqual([true, false]);
  await fireEvent.blur(box);
  expect(save).toHaveBeenCalledWith(submitKey(pr.number), "a".repeat(262_145), 2);
});

it("shows Discard review only while a Pending review is open", () => {
  shown({ pending_review: null });
  expect(screen.queryByRole("button", { name: "Discard review" })).toBeNull();
  cleanup();

  shown({ view: "none" });
  expect(screen.queryByRole("button", { name: "Discard review" })).toBeNull();
  cleanup();

  shown({ pending_review: pendingReview([]) });
  expect(screen.getByRole("button", { name: "Discard review" })).toBeTruthy();
});

it("asks before discarding, then sends the exact review it showed", async () => {
  const pr = shown({ pending_review: pendingReview([draft(), draft()]) });
  await fireEvent.click(screen.getByRole("button", { name: "Discard review" }));

  expect(discard).not.toHaveBeenCalled();
  expect(
    screen.getByText("Discard this Pending review and its 2 drafts? GitHub keeps no copy."),
  ).toBeTruthy();
  await fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(screen.queryByRole("button", { name: "Discard" })).toBeNull();
  expect(discard).not.toHaveBeenCalled();

  await fireEvent.click(screen.getByRole("button", { name: "Discard review" }));
  await fireEvent.click(screen.getByRole("button", { name: "Discard" }));

  expect(discard).toHaveBeenCalledExactlyOnceWith(
    { repository: "python/cpython", number: pr.number, review: "PRR_1" },
    expect.any(Function),
  );
});

it("targets the review the confirmation showed when a refresh replaces it", async () => {
  const number = nextNumber;
  nextNumber += 1;
  const pr = (id: string) =>
    ({
      number,
      view: {
        state: "OPEN",
        content: {},
        pending_review: { id, drafts: [] },
        own: false,
        unsent_submit: null,
      },
      submitUnsent: undefined,
      noteSubmitUnsent: vi.fn(),
    }) as unknown as PrViewState;
  const { rerender } = render(SubmitReview, {
    pr: pr("PRR_first"),
    repository: "python/cpython",
    repositoryState: ONLINE,
  });
  await fireEvent.click(screen.getByRole("button", { name: "Discard review" }));
  expect(screen.getByText("Discard this Pending review? GitHub keeps no copy.")).toBeTruthy();
  await rerender({
    pr: pr("PRR_replacement"),
    repository: "python/cpython",
    repositoryState: ONLINE,
  });
  await fireEvent.click(screen.getByRole("button", { name: "Discard" }));

  expect(discard.mock.calls[0]?.[0]).toEqual({
    repository: "python/cpython",
    number,
    review: "PRR_first",
  });
});

it("keeps Discard unavailable while it checks and keeps the PR's summary", async () => {
  const answer = Promise.withResolvers<Awaited<ReturnType<typeof discardReview>>>();
  let checking: (() => void) | undefined;
  discard.mockImplementationOnce((_input: DiscardReviewInput, onChecking: () => void) => {
    checking = onChecking;
    return answer.promise;
  });
  shown();
  await fireEvent.input(summary(), { target: { value: "Keep me" } });
  await fireEvent.click(screen.getByRole("button", { name: "Discard review" }));
  await fireEvent.click(screen.getByRole("button", { name: "Discard" }));

  expect(screen.getByRole("status").textContent).toBe("Discarding…");
  expect(discardButton().disabled).toBe(true);
  checking?.();
  await tick();
  expect(screen.getByRole("status").textContent).toBe("Checking with GitHub…");
  expect(discardButton().disabled).toBe(true);
  expect(summary().value).toBe("Keep me");

  answer.resolve({ status: "ok", data: null });
  await waitFor(() => {
    expect(discardButton().disabled).toBe(false);
  });
  expect(summary().value).toBe("Keep me");
});

it("shows why a discard was not confirmed and keeps the review open", async () => {
  discard.mockResolvedValueOnce({
    status: "error",
    error: {
      kind: "write_refused",
      message: "GitHub still has your Pending review. Discard was not confirmed.",
    },
  });
  shown();
  await fireEvent.click(screen.getByRole("button", { name: "Discard review" }));
  await fireEvent.click(screen.getByRole("button", { name: "Discard" }));

  expect((await screen.findByRole("alert")).textContent?.trim()).toBe(
    "GitHub still has your Pending review. Discard was not confirmed.",
  );
  expect(discardButton().disabled).toBe(false);
});

it("keeps Discard review off with no review ID, offline, or on a Read-only Repository", () => {
  shown({ pending_review: pendingReview([], null) });
  const unread = discardButton();
  expect([unread.disabled, unread.title]).toEqual([true, UNREAD_PENDING_REASON]);
  cleanup();

  shown({ repositoryState: OFFLINE });
  expect(discardButton().disabled).toBe(true);
  cleanup();

  shown({ repositoryState: { read_only: ["token"], connection: "online" } });
  expect(screen.queryByRole("button", { name: "Discard review" })).toBeNull();
});
