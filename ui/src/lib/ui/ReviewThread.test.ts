import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/svelte";
import { expect, it, vi } from "vitest";
import {
  submittedEditAt,
  submittedEditHolds,
  type DiffThread,
  type EditSubmitted,
  type PrFilesState,
} from "$lib/state/pr-files.svelte";
import { ActionNotice } from "$lib/state/action-notice.svelte";
import { restoreDraft } from "$lib/state/draft-deletion";
import { deleteReviewComment, setThreadResolution, updateReviewComment } from "$lib/state/item-write";
import { diffThread, done, reviewComment } from "$lib/testing/fixtures";
import { stampOf } from "./time";
import ReviewThread from "./ReviewThread.svelte";

vi.mock("$lib/state/item-write", () => ({
  deleteReviewComment: vi.fn(),
  setThreadResolution: vi.fn(),
  updateReviewComment: vi.fn(),
}));

vi.mock("$lib/state/draft-deletion", async (original) => ({
  ...(await original<typeof import("$lib/state/draft-deletion")>()),
  restoreDraft: vi.fn(),
}));

const resolve = vi.mocked(setThreadResolution);
const updateDraft = vi.mocked(updateReviewComment);

const NOW = new Date("2026-11-04T12:00:00Z");

const comment = (changes: Partial<DiffThread["comments"][number]> = {}) =>
  reviewComment({ body_html: "<p>Why not a set?</p>", ...changes });

const thread = (changes: Partial<DiffThread> = {}): DiffThread => ({
  ...diffThread("T1", 2),
  comments: [comment()],
  ...changes,
});

/** The submitted-edit predicates for a stub diff, from the helpers the state itself uses. */
const submittedPredicates = (edit: EditSubmitted | undefined) => ({
  editingSubmitted: (comment: DiffThread["comments"][number], id: string, at: number) =>
    submittedEditAt(edit, comment, id, at),
  submittedEditThread: (one: DiffThread) => submittedEditHolds(edit, one),
});

const shown = (shown: DiffThread, folded = false, now = NOW) => {
  const ontoggle = vi.fn();
  const onlink = vi.fn();
  const onperson = vi.fn();
  render(ReviewThread, { thread: shown, folded, now, ontoggle, onlink, onperson });
  return { ontoggle, onlink, onperson };
};

/** The thread's first line, which names who started it. */
const head = () => document.querySelector<HTMLElement>(".head") as HTMLElement;
/** The chevron that folds the thread. */
const toggle = () => screen.getAllByRole("button")[0] as HTMLElement;

it("gives a comment's time its date and time in a tooltip", () => {
  shown(thread());

  const by = document.querySelector("article .by") as HTMLElement;
  expect(by.textContent).toBe("some-reviewer · 2h ago");
  expect(by.getAttribute("title")).toBe(stampOf("2026-11-04T10:00:00Z"));
});

it("says the time since with a clock a day on", () => {
  shown(thread(), false, new Date("2026-11-05T12:00:00Z"));

  expect(document.querySelector("article .by")?.textContent).toBe("some-reviewer · 1d ago");
});

it("shows who started a thread and its comments, oldest first, and folds on a click on its first line", async () => {
  const { ontoggle } = shown(
    thread({ comments: [comment(), comment({ author: null, body_html: "<p>It reads better</p>" })] }),
  );

  expect(head().textContent).toBe("▾some-reviewer · 2 comments");
  expect(toggle().getAttribute("aria-expanded")).toBe("true");
  expect([...document.querySelectorAll("article .by")].map((by) => by.textContent)).toEqual([
    "some-reviewer · 2h ago",
    "deleted user · 2h ago",
  ]);
  expect(screen.getByText("It reads better")).toBeTruthy();
  await fireEvent.click(toggle());
  expect(ontoggle).toHaveBeenCalledOnce();
});

it("fills the Inbox's search box from a thread's first comment, each comment after it, and the head", async () => {
  const { onperson } = shown(
    thread({ comments: [comment(), comment({ author: null, body_html: "<p>It reads better</p>" })] }),
  );

  const names = screen.getAllByRole("button", { name: "some-reviewer" });
  expect(names).toHaveLength(2);
  for (const name of names) await fireEvent.click(name);

  expect(onperson.mock.calls).toEqual([["some-reviewer"], ["some-reviewer"]]);
});

it("shows no edit composer in a folded thread", () => {
  const editSubmitted = { comment: "PRRC_9", original: "Old text", where: { thread: "T1", at: 0 } };
  const diff = {
    editDraft: { draft: "PRRC_1", original: "Old draft", where: { thread: "T1", at: 0 } },
    editSubmitted,
    ...submittedPredicates(editSubmitted),
    canOpenEdit: () => false,
    canOpenReply: () => false,
    isOwnSubmitted: () => false,
    submittedEditProblem: () => undefined,
    editProblem: () => undefined,
    unsentEdit: () => undefined,
    unsentSubmitted: () => undefined,
    noteEditUnsent: vi.fn(),
    noteSubmittedUnsent: vi.fn(),
    repository: "owner/project",
    number: 11,
  } as unknown as PrFilesState;
  render(ReviewThread, {
    thread: thread(),
    folded: true,
    now: NOW,
    ontoggle: vi.fn(),
    onlink: vi.fn(),
    onperson: vi.fn(),
    diff,
  });
  expect(screen.queryByRole("form")).toBeNull();
});

it("shows a folded thread as its first line, marked Resolved", () => {
  shown(thread({ resolution: "resolved", later_comments: 2 }), true);

  expect(head().textContent).toBe("▸some-reviewer · 3 commentsResolved");
  expect(toggle().getAttribute("aria-label")).toBe("some-reviewer · 3 comments, Resolved");
  expect(toggle().getAttribute("aria-expanded")).toBe("false");
  expect(document.querySelector("article")).toBeNull();
});

it("folds a hidden comment to why GitHub hid it, and opens it on a click", async () => {
  shown(thread({ comments: [comment({ hidden: "spam", body_html: "<p>Buy now</p>" })] }));

  const fold = screen.getByRole("button", { name: "Hidden as spam" });
  expect(screen.queryByText("Buy now")).toBeNull();
  await fireEvent.click(fold);
  expect(screen.getByText("Buy now")).toBeTruthy();
  expect(fold.getAttribute("aria-expanded")).toBe("true");
  await fireEvent.click(fold);
  expect(screen.queryByText("Buy now")).toBeNull();
});

it("says how many later comments are on GitHub", () => {
  shown(thread({ later_comments: 1 }));
  expect(screen.getByText("1 later comment is on GitHub.")).toBeTruthy();
});

it("counts the comments on GitHub alone, for a thread Tsugiki holds none of", () => {
  shown(thread({ comments: [], later_comments: 1 }));

  expect(head()?.textContent).toBe("▾deleted user · 1 comment");
  expect(screen.getByText("1 later comment is on GitHub.")).toBeTruthy();
});

it("sends a link in a comment to the browser", async () => {
  const { onlink } = shown(
    thread({ comments: [comment({ body_html: '<p><a href="https://example.com/">a page</a></p>' })] }),
  );

  await fireEvent.click(screen.getByText("a page"));
  expect(onlink).toHaveBeenCalledWith("https://example.com/");
});

it("says how many later comments are on GitHub, two or more", () => {
  shown(thread({ later_comments: 2 }));
  expect(screen.getByText("2 later comments are on GitHub.")).toBeTruthy();
});

it("shows a range on a draft card", () => {
  shown(
    thread({
      range: { start: { side: "LEFT", line: 12 }, end: { side: "RIGHT", line: 14 } },
    }),
  );

  expect(head().textContent).toContain("Lines −12 to +14");
  expect(toggle().getAttribute("aria-label")).toContain("Lines −12 to +14");
});

it("says when a thread is on the whole file, Outdated, outside the diff or on a file no longer in it", () => {
  const places: DiffThread["at"][] = [
    { kind: "file", file: 0 },
    { kind: "outdated", file: 0, code: null },
    { kind: "outside", file: 0, line: 80, head_line: 82, side: "RIGHT" },
    { kind: "gone", path: "Lib/old.py", code: null },
  ];
  for (const at of places) shown(thread({ at, resolution: "resolved" }), true);

  expect(
    screen
      .getAllByRole("button")
      .map((button) => button.getAttribute("aria-label"))
      .filter((label) => label !== null),
  ).toEqual([
    "some-reviewer · 1 comment, On the file, Resolved",
    "some-reviewer · 1 comment, Outdated, Resolved",
    "some-reviewer · 1 comment, Line 80, outside the diff, Resolved",
    "some-reviewer · 1 comment, Lib/old.py, Resolved",
  ]);
  expect(head()?.textContent).toBe("▸some-reviewer · 1 commentOn the fileResolved");
});

/** The hunk of `Lib/ast.py` an Outdated thread was written against: 6 rows, the last highlighted. */
const code = {
  rows: [
    { kind: "hunk" as const, text: "@@ -1,3 +1,3 @@" },
    { kind: "context" as const, old: 1, new: 1, text: "x = 1" },
    { kind: "removed" as const, old: 2, text: "y = 2" },
    { kind: "added" as const, new: 2, text: "y = 3" },
    { kind: "note" as const, text: "\\ No newline at end of file" },
    { kind: "context" as const, old: 3, new: 3, text: "def z" },
  ],
  spans: [[], [], [], [], [], [{ start: 0, end: 3, highlight: "keyword" as const }]],
};

it("shows the last rows of the code an Outdated thread was written against, and all of them on Show more", async () => {
  shown(thread({ at: { kind: "outdated", file: 0, code } }));
  const rows = () => [...document.querySelectorAll(".code .row")].map((row) => row.textContent);

  expect(rows()).toEqual(["2-y = 2", "2+y = 3", "\\ No newline at end of file", "33 def z"]);
  expect(document.querySelector(".code .hl-keyword")?.textContent).toBe("def");
  const more = screen.getByRole("button", { name: "Show more" });
  await fireEvent.click(more);
  expect(rows()).toHaveLength(6);
  expect(rows()[0]).toBe("@@ -1,3 +1,3 @@");
  expect(more.getAttribute("aria-expanded")).toBe("true");
  await fireEvent.click(screen.getByRole("button", { name: "Show less" }));
  expect(rows()).toHaveLength(4);
});

it("shows short code whole, with nothing more to show, and the code of a thread on a file no longer in the diff", () => {
  // Rows with no spans, should a payload leave them out, show plain.
  const short = { rows: code.rows.slice(-2), spans: [] };
  shown(thread({ at: { kind: "gone", path: "Lib/ast.py", code: short } }));

  expect([...document.querySelectorAll(".code .row")].map((row) => row.textContent)).toEqual([
    "\\ No newline at end of file",
    "33 def z",
  ]);
  expect(document.querySelector(".code .hl-keyword")).toBeNull();
  expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();
});

it("marks a draft from the user's Pending review as theirs", () => {
  shown(thread({ comments: [comment(), comment({ submission: "pending", author: "the-user" })] }));

  expect([...document.querySelectorAll("article .by")].map((by) => by.textContent)).toEqual([
    "some-reviewer · 2h ago",
    "the-user · 2h agoPending, yours",
  ]);
  expect(screen.getByText("Pending, yours").getAttribute("title")).toBe(
    "Only you see it until you submit your review on github.com.",
  );
});

it("marks a draft GitHub placed on a newer push with check its line and the advice", () => {
  shown(thread({ comments: [comment({ submission: "pending" })], line_check: "check_its_line" }));

  expect(screen.getAllByText("check its line")[0]!.classList.contains("check")).toBe(true);
  expect(screen.getByText(/GitHub placed this on a newer push than the diff shows/).textContent).toMatch(
    /Delete it and place\s+it\s+again if it's wrong\./,
  );
  expect(toggle().getAttribute("aria-label")).toContain("check its line");
});

it("does not show check its line on a thread that left the Pending review", () => {
  shown(thread({ comments: [comment({ submission: "submitted" })], line_check: "check_its_line" }));

  expect(screen.queryByText("check its line")).toBeNull();
  expect(toggle().getAttribute("aria-label")).not.toContain("check its line");
});

it("offers the action on a thread without folding it", async () => {
  resolve.mockReset();
  resolve.mockResolvedValueOnce(done);
  const ontoggle = vi.fn();
  const onlink = vi.fn();
  const onperson = vi.fn();
  render(ReviewThread, {
    thread: thread({ action: "resolve" }),
    folded: false,
    now: NOW,
    ontoggle,
    onlink,
    onperson,
    repository: "owner/project",
    number: 11,
  });

  await fireEvent.click(screen.getByRole("button", { name: "Resolve" }));

  expect(ontoggle).not.toHaveBeenCalled();
  expect(resolve).toHaveBeenCalledExactlyOnceWith(
    { repository: "owner/project", number: 11, thread: "T1", action: "resolve" },
    expect.any(Function),
  );
  await waitFor(() => expect(screen.getByRole("status").textContent).toBe("Resolved."));
});

it("hides a thread's action on a Read-only Repository and disables it Offline", async () => {
  const ontoggle = vi.fn();
  const onlink = vi.fn();
  const onperson = vi.fn();
  const props = {
    thread: thread({ action: "resolve" }),
    folded: false,
    now: NOW,
    ontoggle,
    onlink,
    onperson,
    repository: "owner/project",
    number: 11,
  };
  const { rerender } = render(ReviewThread, {
    ...props,
    repositoryState: { read_only: ["chosen"], connection: "online" },
  });
  expect(screen.queryByRole("button", { name: "Resolve" })).toBeNull();

  await rerender({ ...props, repositoryState: { read_only: [], connection: "offline" } });
  const button = screen.getByRole<HTMLButtonElement>("button", { name: "Resolve" });
  expect(button.disabled).toBe(true);
});

it("offers a Read-only submitted comment no Edit or GitHub link without the PR's address", () => {
  const diff = {
    editDraft: undefined,
    editSubmitted: undefined,
    ...submittedPredicates(undefined),
    canOpenEdit: () => false,
    canOpenReply: () => false,
    canOpenSubmittedEdit: () => false,
    isOwnSubmitted: () => true,
  } as unknown as PrFilesState;
  render(ReviewThread, {
    thread: thread({
      comments: [
        comment({
          submission: "submitted",
          posted: "PRRC_9",
          author: "octocat",
          body: "Old",
          body_html: "<p>Old</p>",
        }),
      ],
    }),
    folded: false,
    now: NOW,
    ontoggle: vi.fn(),
    onlink: vi.fn(),
    onperson: vi.fn(),
    diff,
    repositoryState: { read_only: ["token" as const], connection: "online" as const },
  });
  expect(screen.getByText("Old")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Edit" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Open on GitHub to edit" })).toBeNull();
});

it("keeps a shifted-in reply visible when the submitted edit's comment is gone", () => {
  const editSubmitted = {
    comment: "PRRC_9",
    original: "Old text",
    where: { thread: "T1", at: 0 },
  };
  const diff = {
    editDraft: undefined,
    editSubmitted,
    ...submittedPredicates(editSubmitted),
    canOpenEdit: () => false,
    canOpenReply: () => false,
    isOwnSubmitted: () => false,
    submittedEditProblem: () =>
      "This comment is no longer in the PR. Your edit is kept; reopen the PR to see it.",
    unsentSubmitted: () => undefined,
    noteSubmittedUnsent: vi.fn(),
    repository: "owner/project",
    number: 11,
  } as unknown as PrFilesState;
  render(ReviewThread, {
    thread: thread({
      comments: [
        comment({
          submission: "submitted",
          posted: "PRRC_10",
          author: "some-reviewer",
          body: "Other reply",
          body_html: "<p>Other reply</p>",
        }),
      ],
    }),
    folded: false,
    now: NOW,
    ontoggle: vi.fn(),
    onlink: vi.fn(),
    onperson: vi.fn(),
    diff,
  });
  expect(screen.getByText("Other reply")).toBeTruthy();
  expect(screen.getAllByRole("form", { name: "Edit comment" })).toHaveLength(1);
});

it("keeps a shifted-in draft visible when the edited draft is gone", () => {
  const diff = {
    editDraft: { draft: "PRRC_1", original: "Old draft", where: { thread: "T1", at: 0 } },
    editSubmitted: undefined,
    ...submittedPredicates(undefined),
    canOpenEdit: () => false,
    canOpenReply: () => false,
    editProblem: () =>
      "This draft is no longer in your Pending review. Your edit is kept; reopen the PR to see your drafts.",
    unsentEdit: () => undefined,
    noteEditUnsent: vi.fn(),
    repository: "owner/project",
    number: 11,
  } as unknown as PrFilesState;
  render(ReviewThread, {
    thread: thread({
      comments: [
        comment({
          submission: "pending",
          draft: "PRRC_2",
          author: "octocat",
          body: "Other draft",
          body_html: "<p>Other draft</p>",
        }),
      ],
    }),
    folded: false,
    now: NOW,
    ontoggle: vi.fn(),
    onlink: vi.fn(),
    onperson: vi.fn(),
    diff,
  });
  expect(screen.getByText("Other draft")).toBeTruthy();
  expect(screen.getAllByRole("form", { name: "Edit draft comment" })).toHaveLength(1);
});

it("hosts the draft edit at its place on a pending comment with no draft left", () => {
  const diff = {
    editDraft: { draft: "PRRC_1", original: "Old draft", where: { thread: "T1", at: 0 } },
    editSubmitted: undefined,
    ...submittedPredicates(undefined),
    canOpenEdit: () => false,
    canOpenReply: () => false,
    submittedEditProblem: () => undefined,
    editProblem: () => undefined,
    unsentEdit: () => undefined,
    noteEditUnsent: vi.fn(),
    repository: "owner/project",
    number: 11,
  } as unknown as PrFilesState;
  render(ReviewThread, {
    thread: thread({
      comments: [
        comment({
          submission: "pending",
          draft: null,
          author: "octocat",
          body: "Old draft",
          body_html: "<p>Old draft</p>",
        }),
      ],
    }),
    folded: false,
    now: NOW,
    ontoggle: vi.fn(),
    onlink: vi.fn(),
    onperson: vi.fn(),
    diff,
  });
  expect(screen.getAllByRole("form", { name: "Edit draft comment" })).toHaveLength(1);
});

it("keeps a shifted-in submitted comment visible when the edited draft is gone", () => {
  const diff = {
    editDraft: { draft: "PRRC_1", original: "Old draft", where: { thread: "T1", at: 0 } },
    editSubmitted: undefined,
    ...submittedPredicates(undefined),
    canOpenEdit: () => false,
    canOpenReply: () => false,
    isOwnSubmitted: () => false,
    submittedEditProblem: () => undefined,
    editProblem: () =>
      "This draft is no longer in your Pending review. Your edit is kept; reopen the PR to see your drafts.",
    unsentEdit: () => undefined,
    noteEditUnsent: vi.fn(),
    repository: "owner/project",
    number: 11,
  } as unknown as PrFilesState;
  render(ReviewThread, {
    thread: thread({
      comments: [
        comment({
          submission: "submitted",
          posted: "PRRC_10",
          author: "some-reviewer",
          body: "Submitted reply",
          body_html: "<p>Submitted reply</p>",
        }),
      ],
    }),
    folded: false,
    now: NOW,
    ontoggle: vi.fn(),
    onlink: vi.fn(),
    onperson: vi.fn(),
    diff,
  });
  expect(screen.getByText("Submitted reply")).toBeTruthy();
  expect(screen.getAllByRole("form", { name: "Edit draft comment" })).toHaveLength(1);
});

it("keeps the edited draft's own submitted comment visible and refuses its draft edit on Save", async () => {
  updateDraft.mockClear();
  const gone =
    "This draft is no longer in your Pending review. Your edit is kept; reopen the PR to see your drafts.";
  const diff = {
    editDraft: { draft: "PRRC_1", original: "Old draft", where: { thread: "T1", at: 0 } },
    editSubmitted: undefined,
    ...submittedPredicates(undefined),
    canOpenEdit: () => false,
    canOpenReply: () => false,
    isOwnSubmitted: (one: DiffThread["comments"][number]) => one.posted === "PRRC_1",
    submittedEditProblem: () => undefined,
    editProblem: () => gone,
    unsentEdit: () => undefined,
    noteEditUnsent: vi.fn(),
    repository: "owner/project",
    number: 11,
  } as unknown as PrFilesState;
  render(ReviewThread, {
    thread: thread({
      comments: [
        comment({
          submission: "submitted",
          posted: "PRRC_1",
          draft: null,
          author: "octocat",
          body: "Old draft",
          body_html: "<p>Old draft</p>",
        }),
      ],
    }),
    folded: false,
    now: NOW,
    ontoggle: vi.fn(),
    onlink: vi.fn(),
    onperson: vi.fn(),
    diff,
  });
  expect(screen.getByText("Old draft")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Edit" })).toBeTruthy();
  expect(screen.getAllByRole("form", { name: "Edit draft comment" })).toHaveLength(1);
  expect(screen.getByText(gone)).toBeTruthy();
  const save = screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
  expect(save.disabled).toBe(true);
  await fireEvent.click(save);
  await fireEvent.keyDown(screen.getByRole("textbox", { name: "Comment" }), {
    key: "Enter",
    ctrlKey: true,
  });
  expect(updateDraft).not.toHaveBeenCalled();
});

it("hosts the draft edit on a pending comment with no draft ID that shifted into its place", async () => {
  updateDraft.mockClear();
  const gone =
    "This draft is no longer in your Pending review. Your edit is kept; reopen the PR to see your drafts.";
  const diff = {
    editDraft: { draft: "PRRC_1", original: "Old draft", where: { thread: "T1", at: 0 } },
    editSubmitted: undefined,
    ...submittedPredicates(undefined),
    canOpenEdit: () => false,
    canOpenReply: () => false,
    editProblem: () => gone,
    unsentEdit: () => undefined,
    noteEditUnsent: vi.fn(),
    repository: "owner/project",
    number: 11,
  } as unknown as PrFilesState;
  render(ReviewThread, {
    thread: thread({
      comments: [
        comment({
          submission: "pending",
          draft: null,
          author: "octocat",
          body: "Other pending",
          body_html: "<p>Other pending</p>",
        }),
      ],
    }),
    folded: false,
    now: NOW,
    ontoggle: vi.fn(),
    onlink: vi.fn(),
    onperson: vi.fn(),
    diff,
  });
  // The where fallback hosts this comment by design: it has an explicit null draft, so the guard
  // cannot tell it from the draft the edit opened on. Save stays safe through editProblem's refusal.
  expect(screen.queryByText("Other pending")).toBeNull();
  expect(screen.getAllByRole("form", { name: "Edit draft comment" })).toHaveLength(1);
  expect(screen.getByText(gone)).toBeTruthy();
  const save = screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
  expect(save.disabled).toBe(true);
  await fireEvent.click(save);
  await fireEvent.keyDown(screen.getByRole("textbox", { name: "Comment" }), {
    key: "Enter",
    ctrlKey: true,
  });
  expect(updateDraft).not.toHaveBeenCalled();
});

it("keeps a shifted-in draft visible when its place names the submitted edit's comment", () => {
  const editSubmitted = {
    comment: "PRRC_9",
    original: "Old text",
    where: { thread: "T1", at: 0 },
  };
  const diff = {
    editDraft: undefined,
    editSubmitted,
    ...submittedPredicates(editSubmitted),
    canOpenEdit: () => false,
    canOpenReply: () => false,
    submittedEditProblem: () =>
      "This comment is no longer in the PR. Your edit is kept; reopen the PR to see it.",
    unsentSubmitted: () => undefined,
    noteSubmittedUnsent: vi.fn(),
    repository: "owner/project",
    number: 11,
  } as unknown as PrFilesState;
  render(ReviewThread, {
    thread: thread({
      comments: [
        comment({
          submission: "pending",
          draft: "PRRC_2",
          author: "octocat",
          body: "Other draft",
          body_html: "<p>Other draft</p>",
        }),
      ],
    }),
    folded: false,
    now: NOW,
    ontoggle: vi.fn(),
    onlink: vi.fn(),
    onperson: vi.fn(),
    diff,
  });
  expect(screen.getByText("Other draft")).toBeTruthy();
  expect(screen.getAllByRole("form", { name: "Edit comment" })).toHaveLength(1);
});

it("offers a Read-only draft no Edit or GitHub link without the PR's address", () => {
  const diff = {
    editDraft: undefined,
    canOpenEdit: () => false,
    canOpenReply: () => false,
    ...submittedPredicates(undefined),
  } as unknown as PrFilesState;
  const props = {
    thread: thread({
      comments: [comment({ submission: "pending", draft: "PRRC_1", body: "Old", body_html: "<p>Old</p>" })],
    }),
    folded: false,
    now: NOW,
    ontoggle: vi.fn(),
    onlink: vi.fn(),
    onperson: vi.fn(),
    diff,
    repositoryState: { read_only: ["token" as const], connection: "online" as const },
  };
  for (const address of [{}, { repository: "owner/project" }]) {
    render(ReviewThread, { ...props, ...address });
    expect(screen.getByText("Old")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Edit" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Open on GitHub to submit or edit" })).toBeNull();
    cleanup();
  }
});

const deletion = (getNotice?: () => ActionNotice | undefined) => {
  const diff = {
    repository: "owner/project",
    number: 12,
    canOpenReply: () => false,
    ...submittedPredicates(undefined),
  } as unknown as PrFilesState;
  const props = {
    thread: thread({
      comments: [comment(), comment({ submission: "pending", draft: "draft", body: "Reply" })],
    }),
    diff,
    folded: false,
    now: NOW,
    ontoggle: vi.fn(),
    onperson: vi.fn(),
    onlink: vi.fn(),
  };
  render(ReviewThread, { props, context: new Map(getNotice && [[ActionNotice, getNotice]]) });
  return { diff, button: screen.getByRole<HTMLButtonElement>("button", { name: "Delete" }) };
};

it("offers Undo after confirmation and makes a failed restoration's text available", async () => {
  const notice = new ActionNotice();
  const { diff, button } = deletion(() => notice);
  vi.mocked(deleteReviewComment).mockImplementationOnce(async (_repo, _pr, _draft, _body, checking) => {
    checking();
    return done;
  });
  vi.mocked(restoreDraft).mockResolvedValueOnce("The thread was removed.");
  await fireEvent.click(button);
  await waitFor(() => expect(notice.restoreDraft).toBeDefined());
  expect(deleteReviewComment).toHaveBeenCalledWith(
    diff.repository,
    12,
    "draft",
    "Reply",
    expect.any(Function),
  );
  notice.restoreDraft?.();
  await waitFor(() =>
    expect(notice.draftProblem).toEqual({ message: "The thread was removed.", body: "Reply" }),
  );
  expect(restoreDraft).toHaveBeenCalledWith(
    { key: { repository: diff.repository, number: 12, kind: "reply", thread: "T1" }, placed: true },
    "Reply",
  );
  vi.mocked(deleteReviewComment).mockResolvedValueOnce({
    status: "error",
    error: { message: "Still pending" },
  });
  await fireEvent.click(button);
  await waitFor(() => expect(notice.draftProblem?.message).toBe("Still pending"));
  expect(notice.restoreDraft).toBeUndefined();
});

it("ignores Delete when there is no action panel", async () => {
  const { button } = deletion();
  vi.mocked(deleteReviewComment).mockClear();
  await fireEvent.click(button);
  expect(deleteReviewComment).not.toHaveBeenCalled();
});

it("keeps Delete disabled while sending or checking and drops notices for another Repository", async () => {
  let notice = new ActionNotice();
  const original = notice;
  const { button } = deletion(() => notice);
  const request = Promise.withResolvers<typeof done>();
  let check = () => {};
  vi.mocked(deleteReviewComment)
    .mockClear()
    .mockImplementationOnce((_repo, _pr, _draft, _body, checking) => {
      check = checking;
      return request.promise;
    });

  button.click();
  button.click();
  expect(deleteReviewComment).toHaveBeenCalledOnce();
  await screen.findByRole("button", { name: "Deleting…" });
  expect(button.disabled).toBe(true);
  check();
  await screen.findByRole("button", { name: "Checking…" });
  expect(button.disabled).toBe(true);
  notice = new ActionNotice();
  request.resolve(done);
  await screen.findByRole("button", { name: "Delete" });
  expect(original.restoreDraft).toBeUndefined();
  expect(notice.restoreDraft).toBeUndefined();
});

it.each([false, true])(
  "keeps the panel clear after Undo when a Repository changed (%s)",
  async (switched) => {
    let notice = new ActionNotice();
    const original = notice;
    const { button } = deletion(() => notice);
    const request = Promise.withResolvers<string | undefined>();
    vi.mocked(deleteReviewComment).mockResolvedValueOnce(done);
    vi.mocked(restoreDraft).mockClear().mockReturnValueOnce(request.promise);

    await fireEvent.click(button);
    await waitFor(() => expect(original.restoreDraft).toBeDefined());
    original.restoreDraft?.();
    expect(restoreDraft).toHaveBeenCalledOnce();
    if (switched) notice = new ActionNotice();
    request.resolve(switched ? "The thread was removed." : undefined);
    await request.promise;
    expect(original.draftProblem).toBeUndefined();
    expect(notice.draftProblem).toBeUndefined();
  },
);
