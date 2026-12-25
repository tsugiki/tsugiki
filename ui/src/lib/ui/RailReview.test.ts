import { cleanup, fireEvent, render, screen, within } from "@testing-library/svelte";
import { afterEach, expect, it, vi } from "vitest";
import type { PendingReview, PrViewState } from "$lib/state/pr-view.svelte";
import type { RepositoryState } from "$lib/state/repository-state.svelte";
import { OFFLINE_REASON, READ_ONLY_FORM_REPLACEMENT } from "$lib/state/submit-review";
import type { PrState } from "$lib/state/workbench.svelte";
import { pendingDraft as draft } from "$lib/testing/fixtures";
import RailReview from "./RailReview.svelte";

const ONLINE: RepositoryState = { read_only: [], connection: "online" };
const OFFLINE: RepositoryState = { read_only: [], connection: "offline" };
const READ_ONLY: RepositoryState = { read_only: ["token"], connection: "online" };

/** The tab in a PR view in `state` with `pending_review`, and what a click on a draft opens. */
const drawn = (
  pending_review: PendingReview | null,
  state: PrState = "OPEN",
  repositoryState: RepositoryState = ONLINE,
) => {
  const pr = {
    number: 11,
    view: { state, content: {}, pending_review, own: false, unsent_submit: null },
    submitUnsent: undefined,
    noteSubmitUnsent: vi.fn(),
    openThread: vi.fn(),
  };
  render(RailReview, {
    pr: pr as unknown as PrViewState,
    repository: "python/cpython",
    repositoryState,
  });
  return pr;
};

const drafts = () => within(screen.getByRole("list", { name: "Drafts" })).getAllByRole("button");

afterEach(() => {
  cleanup();
});

it("lists each draft with its place and first words, and opens its thread on a click", async () => {
  const pr = drawn({
    id: "PRR_1",
    drafts: [
      draft(),
      draft({
        thread: "T2",
        path: "Lib/os.py",
        subject: { kind: "line", side: "LEFT", line: null, original: 7, start: null },
        words: "A reply",
        id: "PRRC_2",
      }),
      draft({ thread: "T3", path: "README.rst", subject: { kind: "file" }, words: "", id: "PRRC_3" }),
      draft({
        thread: "T4",
        subject: {
          kind: "line",
          side: "RIGHT",
          line: 14,
          original: 14,
          start: { side: "LEFT", line: 12 },
        },
        words: "A range",
        id: "PRRC_4",
      }),
    ],
  });

  expect(drafts().map((button) => button.textContent?.replace(/\s+/g, " ").trim())).toEqual([
    "Lib/ast.py:12 Why not a set?",
    "Lib/os.py:7 A reply",
    "README.rst",
    "Lib/ast.py:−12 to +14 A range",
  ]);
  expect(drafts().map((button) => button.title)).toEqual([
    "Why not a set?",
    "A reply",
    "README.rst",
    "A range",
  ]);
  await fireEvent.click(drafts()[1] as HTMLElement);

  expect(pr.openThread).toHaveBeenCalledExactlyOnceWith("T2");
});

it("says the Pending review is empty while it holds no draft", () => {
  drawn({ id: "PRR_1", drafts: [] });

  expect(screen.getByText("Your Pending review is empty")).toBeDefined();
  expect(screen.queryByRole("list", { name: "Drafts" })).toBeNull();
});

it("says the PR has no Pending review while it has none", () => {
  drawn(null);

  expect(screen.getByText("You have no Pending review on this PR.")).toBeDefined();
  expect(screen.queryByRole("list", { name: "Drafts" })).toBeNull();
});

it("says the PR has no Pending review offline, beside why Submit is off", () => {
  drawn(null, "OPEN", OFFLINE);

  expect(screen.getByText("You have no Pending review on this PR.")).toBeDefined();
  expect(screen.getByText(OFFLINE_REASON)).toBeDefined();
});

it("says the PR has no Pending review before its view arrives", () => {
  render(RailReview, {
    pr: {
      number: 11,
      view: undefined,
      openThread: vi.fn(),
      submitUnsent: undefined,
    } as unknown as PrViewState,
    repository: "python/cpython",
  });

  expect(screen.getByText("You have no Pending review on this PR.")).toBeDefined();
});

it.each([
  ["MERGED", "This PR is merged. GitHub still takes comments, though the author may no longer look."],
  ["CLOSED", "This PR is closed. GitHub still takes comments, though the author may no longer look."],
] as const)("shows the composer's note on a %s PR", (state, note) => {
  drawn({ id: "PRR_1", drafts: [draft()] }, state);

  expect(screen.getByText(note)).toBeDefined();
  expect(drafts()).toHaveLength(1);
});

it("shows no note while the PR is open", () => {
  drawn({ id: "PRR_1", drafts: [] });

  expect(document.querySelector(".rail-note")?.textContent).toBe("Your Pending review is empty");
});

it("says the PR has no Pending review on a Read-only Repository, once", () => {
  drawn(null, "OPEN", READ_ONLY);

  expect(screen.getAllByText("You have no Pending review on this PR.")).toHaveLength(1);
  expect(screen.getByText(READ_ONLY_FORM_REPLACEMENT)).toBeDefined();
});

it("puts the Submit form in place of the token message on a Read-only Repository", () => {
  drawn({ id: "PRR_1", drafts: [draft()] }, "OPEN", READ_ONLY);

  expect(screen.getByText(READ_ONLY_FORM_REPLACEMENT)).toBeDefined();
  expect(screen.queryByRole("button", { name: "Submit review" })).toBeNull();
  expect(drafts()).toHaveLength(1);
});

it("shows the Submit form at the foot on a writable Repository", () => {
  drawn({ id: "PRR_1", drafts: [draft()] });

  expect(screen.getByRole("button", { name: "Submit review" })).toBeDefined();
  expect(screen.queryByText(READ_ONLY_FORM_REPLACEMENT)).toBeNull();
});
