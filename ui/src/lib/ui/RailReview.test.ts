import { cleanup, fireEvent, render, screen, within } from "@testing-library/svelte";
import { afterEach, expect, it, vi } from "vitest";
import type { PendingDraft, PendingReview, PrViewState } from "$lib/state/pr-view.svelte";
import type { PrState } from "$lib/state/workbench.svelte";
import RailReview from "./RailReview.svelte";

const draft = (more: Partial<PendingDraft> = {}): PendingDraft => ({
  thread: "T1",
  path: "Lib/ast.py",
  subject: { kind: "line", side: "RIGHT", line: 12, original: 12, start: null },
  words: "Why not a set?",
  id: 1,
  ...more,
});

/** The tab in a PR view in `state` with `pending_review`, and what a click on a draft opens. */
const drawn = (pending_review: PendingReview | null, state: PrState = "OPEN") => {
  const pr = {
    view: { state, pending_review },
    openThread: vi.fn(),
  };
  render(RailReview, { pr: pr as unknown as PrViewState });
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
        id: 2,
      }),
      draft({ thread: "T3", path: "README.rst", subject: { kind: "file" }, words: "", id: 3 }),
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
        id: 4,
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

it("says the PR has no Pending review before its view arrives", () => {
  render(RailReview, { pr: { view: undefined, openThread: vi.fn() } as unknown as PrViewState });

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
