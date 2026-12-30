import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { tick } from "svelte";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { remapKeys } from "$lib/state/keymap.svelte";
import { PanesState } from "$lib/state/panes.svelte";
import {
  PrViewState,
  type PendingDraft,
  type PendingReview,
  type PrChecks,
  type PrView,
} from "$lib/state/pr-view.svelte";
import type { DiffRow, FilesMode } from "$lib/state/pr-files.svelte";
import type { RepositoryState } from "$lib/state/repository-state.svelte";
import {
  conversationThread,
  diffFile,
  diffThread,
  done,
  ok,
  ownOpeningComment,
  prViewOf,
  readyFiles,
  refused,
  reviewComment,
  saved,
  reviewOf,
  reviewedThread,
  treedFiles,
  workbenchRow,
} from "$lib/testing/fixtures";
import { headerButtons, openOnGitHubFrom } from "$lib/testing/helpers";
import { stampOf } from "./time";
import PrDetail from "./PrDetail.svelte";

const core = vi.hoisted(() => ({
  pullRequest: vi.fn(),
  saveUnsentText: vi.fn(),
  postComment: vi.fn(),
  updatePostedComment: vi.fn(),
  updateSubmittedComment: vi.fn(),
  updateItem: vi.fn(),
  openPullRequest: vi.fn(),
  openOnGithub: vi.fn(),
  openLink: vi.fn(),
  pullRequestFiles: vi.fn(),
  acceptDiff: vi.fn(),
  pullRequestRows: vi.fn(),
  pullRequestSpans: vi.fn(),
  cloning: vi.fn(),
  mirrorStates: vi.fn(),
  mirrorsHeld: vi.fn(),
  savePaneLayout: vi.fn(),
  listen: vi.fn(),
}));

vi.mock("$lib/data/bindings", async () => {
  const { itemMoves, prFilesEvents } = await import("$lib/testing/fixtures");
  return {
    commands: {
      pullRequest: core.pullRequest,
      saveUnsentText: core.saveUnsentText,
      postComment: core.postComment,
      updatePostedComment: core.updatePostedComment,
      updateSubmittedComment: core.updateSubmittedComment,
      updateItem: core.updateItem,
      openPullRequest: core.openPullRequest,
      ...itemMoves(),
      openOnGithub: core.openOnGithub,
      openLink: core.openLink,
      pullRequestFiles: core.pullRequestFiles,
      acceptDiff: core.acceptDiff,
      pullRequestRows: core.pullRequestRows,
      pullRequestSpans: core.pullRequestSpans,
      cloning: core.cloning,
      mirrorStates: core.mirrorStates,
      mirrorsHeld: core.mirrorsHeld,
      savePaneLayout: core.savePaneLayout,
    },
    events: prFilesEvents(() => core.listen),
  };
});

const view: PrView = prViewOf(
  workbenchRow(11, {
    title: "gh-10: Fix the crash",
    seen: { mark: { numbers: [11], up_to: "2026-11-04T10:00:00Z", findings: [] }, state: "new_activity" },
  }),
  {
    content: {
      body: "",
      can_edit: false,
      body_html: "<p>The description</p>",
      comments: [
        {
          id: 1,
          author: "some-reviewer",
          created_at: "2026-11-04T09:00:00Z",
          body_html: '<p><a href="https://github.com/python/cpython/pull/1">A link</a></p>',
          body: "A link",
          hidden: null,
        },
      ],
      earlier_comments: 2,
      events: [],
      earlier_events: 0,
      opened_at: null,
      reviews: [
        {
          id: 2,
          author: "some-reviewer",
          state: "APPROVED",
          commit: "0123abcdef",
          submitted_at: "2026-11-04T10:00:00Z",
          body_html: "",
          hidden: null,
          threads: [],
        },
      ],
      earlier_reviews: 0,
    },
    holding: {
      key: { kind: "pull_request", number: 11 },
      mark: { numbers: [11], up_to: "2026-11-04T10:00:00Z", findings: [] },
    },
  },
);

const NOW = new Date("2026-11-04T11:00:00Z");
const UPDATED = "2026-11-04T10:00:00Z";

/** A PR view whose item the viewer may edit, with the raw description `body`. */
const editablePrView = (body: string): PrView => ({
  ...view,
  content: { ...view.content!, body, can_edit: true },
});

it("offers Edit beside the PR title only when the viewer may edit it, and saves the new title", async () => {
  core.updateItem.mockResolvedValue(ok("2026-11-04T10:00:00Z"));
  core.saveUnsentText.mockResolvedValue(saved);
  await shown(editablePrView("The raw description"), undefined);

  expect(screen.queryByRole("form", { name: "Edit title" })).toBeNull();
  const heading = screen.getByRole("heading", { level: 2 });
  await fireEvent.click(within(heading).getByRole("button", { name: "Edit" }));

  const form = await screen.findByRole("form", { name: "Edit title" });
  const box = within(form).getByRole("textbox", { name: "Title" }) as HTMLInputElement;
  expect(box.type).toBe("text");
  expect(box.value).toBe("gh-10: Fix the crash");
  await fireEvent.input(box, { target: { value: "gh-10: Fix the crash better" } });
  // Typing in the Description beside it hands the saved text to the pane as it goes.
  const description = within(form).getByRole("textbox", { name: "Description" }) as HTMLTextAreaElement;
  await fireEvent.input(description, { target: { value: "A new description" } });
  await fireEvent.click(within(form).getByRole("button", { name: "Save" }));

  await waitFor(() => expect(core.updateItem).toHaveBeenCalledTimes(1));
  expect(core.updateItem).toHaveBeenCalledExactlyOnceWith(
    {
      repository: "python/cpython",
      number: 11,
      original_title: "gh-10: Fix the crash",
      original_body: "The raw description",
      title: "gh-10: Fix the crash better",
      body: "A new description",
      title_revision: 2,
      body_revision: 2,
    },
    expect.anything(),
  );
  expect(core.saveUnsentText.mock.calls.map((call) => call.slice(1))).toEqual([
    ["gh-10: Fix the crash better", 2, 0],
    ["A new description", 2, 0],
  ]);
});

it("keeps the PR title edit open, over an empty description, when a refresh brings no content", async () => {
  core.updateItem.mockResolvedValue(ok("2026-11-04T10:00:00Z"));
  core.saveUnsentText.mockResolvedValue(saved);
  await shown(editablePrView("The raw description"), undefined);

  const heading = screen.getByRole("heading", { level: 2 });
  await fireEvent.click(within(heading).getByRole("button", { name: "Edit" }));
  const form = await screen.findByRole("form", { name: "Edit title" });
  expect(within(form).getByRole("textbox", { name: "Title" })).toBeTruthy();

  core.pullRequest.mockResolvedValue(ok({ ...editablePrView(""), content: null }));
  await onShow!.open();
  await tick();
  expect(onShow!.view?.content).toBeNull();
  expect(await screen.findByRole("form", { name: "Edit title" })).toBeTruthy();
});

it("offers no title Edit on a PR the viewer may not edit", async () => {
  await shown(view, undefined);

  const heading = screen.getByRole("heading", { level: 2 });
  expect(within(heading).queryByRole("button", { name: "Edit" })).toBeNull();
});

it("links the PR title to GitHub on a Read-only Repository with no saved edit text", async () => {
  const readOnly: RepositoryState = { read_only: ["token"], connection: "online" };
  await shown(editablePrView("The raw description"), undefined, vi.fn(), vi.fn(), new PanesState(), {
    repositoryState: readOnly,
  });

  const heading = screen.getByRole("heading", { level: 2 });
  await openOnGitHubFrom(heading);
  expect(core.openOnGithub).toHaveBeenCalledWith("python/cpython", { kind: "pull_request", number: 11 });
});

it("offers Edit beside the PR description when the viewer may edit it, and saves both fields", async () => {
  core.updateItem.mockResolvedValue(ok("2026-11-04T10:00:00Z"));
  core.saveUnsentText.mockResolvedValue(saved);
  await shown(editablePrView("The raw description"), undefined);

  const heading = screen.getByRole("heading", { name: "Description Edit" });
  await fireEvent.click(within(heading).getByRole("button", { name: "Edit" }));

  const form = await screen.findByRole("form", { name: "Edit description" });
  const box = within(form).getByRole("textbox", { name: "Description" }) as HTMLTextAreaElement;
  expect(box.value).toBe("The raw description");
  await fireEvent.input(box, { target: { value: "A new description" } });
  // Typing in the Title beside it hands the saved text to the pane as it goes.
  const title = within(form).getByRole("textbox", { name: "Title" }) as HTMLInputElement;
  await fireEvent.input(title, { target: { value: "gh-10: Fix the crash better" } });
  await fireEvent.blur(title);
  await fireEvent.click(within(form).getByRole("button", { name: "Save" }));

  await waitFor(() =>
    expect(core.updateItem).toHaveBeenCalledWith(
      {
        repository: "python/cpython",
        number: 11,
        original_title: "gh-10: Fix the crash",
        original_body: "The raw description",
        title: "gh-10: Fix the crash better",
        body: "A new description",
        title_revision: 2,
        body_revision: 2,
      },
      expect.anything(),
    ),
  );

  // The title's Edit button stays offered while the description composer is open.
  const titleHeading = screen.getByRole("heading", { level: 2 });
  expect(within(titleHeading).getByRole("button", { name: "Edit" })).toBeTruthy();
});

it("gives the header's update its date and time in a tooltip", async () => {
  await shown(view, undefined);

  const header = screen.getByText(/into main · updated/);

  expect(header.textContent).toBe("into main · updated 1h ago");
  expect(header.getAttribute("title")).toBe(`Updated ${stampOf(UPDATED)}`);
});

vi.mock("$lib/data/channel", () => ({ Channel: class {} }));

it("sends a comment to the PR in the pane", async () => {
  await shown(view, undefined);
  core.saveUnsentText.mockResolvedValue(saved);
  core.postComment.mockResolvedValueOnce(ok("2026-11-04T10:00:00Z"));
  const draft = screen.getByRole("textbox", { name: "Comment" });
  await fireEvent.input(draft, { target: { value: "PR comment" } });
  await fireEvent.click(screen.getByRole("button", { name: "Send" }));

  expect(core.postComment).toHaveBeenCalledExactlyOnceWith(
    { repository: "python/cpython", number: 11, body: "PR comment", revision: 1 },
    expect.anything(),
  );
});

it("edits the viewer's own posted comment in the PR's Conversation", async () => {
  const own = {
    id: 3,
    author: "octocat",
    created_at: "2026-11-04T10:30:00Z",
    body_html: "<p>Old text</p>",
    body: "Old text",
    hidden: null,
    node: "IC_1",
  };
  await shown(
    prViewOf(workbenchRow(11), {
      viewer: "octocat",
      content: { ...view.content!, comments: [own], reviews: [] },
    }),
    undefined,
  );
  core.saveUnsentText.mockResolvedValue(saved);
  core.updatePostedComment.mockResolvedValue(ok("2026-11-04T10:00:00Z"));

  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  const box = screen.getByRole("textbox", { name: "Edit comment" }) as HTMLTextAreaElement;
  expect(box.value).toBe("Old text");
  await fireEvent.input(box, { target: { value: "New text" } });
  const noted = onShow!.postedEditUnsent("IC_1");
  expect(noted?.state.kind).toBe("draft");
  expect(onShow!.hasUnsentText).toBe(true);
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await tick();

  expect(core.updatePostedComment).toHaveBeenCalledExactlyOnceWith(
    {
      repository: "python/cpython",
      number: 11,
      comment: "IC_1",
      original_body: "Old text",
      body: "New text",
      revision: 2,
    },
    expect.anything(),
  );
});

it("edits the viewer's own submitted comment in the PR's Conversation", async () => {
  await shown(
    prViewOf(workbenchRow(11), {
      viewer: "octocat",
      content: {
        ...view.content!,
        comments: [],
        reviews: [reviewedThread(ownOpeningComment())],
      },
    }),
    undefined,
  );
  onShow!.files.viewer = "octocat";
  core.saveUnsentText.mockResolvedValue(saved);
  core.updateSubmittedComment.mockResolvedValue(ok("2026-11-04T10:00:00Z"));

  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  const form = await screen.findByRole("form", { name: "Edit comment" });
  const box = within(form).getByRole("textbox") as HTMLTextAreaElement;
  expect(box.value).toBe("Old text");
  await fireEvent.input(box, { target: { value: "New text" } });
  expect(onShow!.submittedEditUnsent("PRRC_9")?.state.kind).toBe("draft");
  await fireEvent.click(within(form).getByRole("button", { name: "Save" }));

  await waitFor(() =>
    expect(core.updateSubmittedComment).toHaveBeenCalledExactlyOnceWith(
      {
        repository: "python/cpython",
        number: 11,
        comment: "PRRC_9",
        original_body: "Old text",
        body: "New text",
        revision: 2,
      },
      expect.anything(),
    ),
  );

  // A successful Save clears the submitted edit's Unsent text.
  await waitFor(() => expect(onShow!.submittedEditUnsent("PRRC_9")?.state.kind).toBe("empty"));
});

it("opens a saved submitted edit in a Read-only Repository's Conversation", async () => {
  const readOnly: RepositoryState = { read_only: ["token"], connection: "online" };
  await shown(
    prViewOf(workbenchRow(11), {
      viewer: "octocat",
      unsent_submitted_edits: [
        {
          comment: "PRRC_9",
          saved: {
            revision: 1,
            state: { kind: "draft", body: "Saved edit", not_sent: false },
          },
        },
      ],
      content: {
        ...view.content!,
        comments: [],
        reviews: [reviewedThread(ownOpeningComment())],
      },
    }),
    undefined,
    vi.fn(),
    vi.fn(),
    new PanesState(),
    { repositoryState: readOnly },
  );
  onShow!.files.viewer = "octocat";
  core.saveUnsentText.mockResolvedValue(saved);
  await tick();

  expect(screen.queryByRole("button", { name: "Edit" })).toBeTruthy();
  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  const form = await screen.findByRole("form", { name: "Edit comment" });
  const box = within(form).getByRole("textbox") as HTMLTextAreaElement;
  expect(box.value).toBe("Saved edit");
  expect(box.readOnly).toBe(true);
});

it("refuses a submitted edit a refresh changed before the Files tab loaded", async () => {
  const withOpening = (body: string): PrView =>
    prViewOf(workbenchRow(11), {
      viewer: "octocat",
      content: {
        ...view.content!,
        comments: [],
        reviews: [reviewedThread(ownOpeningComment({ body, body_html: `<p>${body}</p>` }))],
      },
    });
  await shown(withOpening("Old text"), undefined);
  onShow!.files.viewer = "octocat";
  expect(onShow!.files.view).toBeUndefined();
  core.saveUnsentText.mockResolvedValue(saved);

  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  const form = await screen.findByRole("form", { name: "Edit comment" });
  const box = within(form).getByRole("textbox") as HTMLTextAreaElement;
  expect(box.value).toBe("Old text");
  await fireEvent.input(box, { target: { value: "My edit" } });
  expect(within(form).getByRole("button", { name: "Save" })).toHaveProperty("disabled", false);

  // A refresh changes the comment on GitHub while Files has never loaded.
  onShow!.view = withOpening("Changed on GitHub");
  await tick();
  const refreshed = screen.getByRole("form", { name: "Edit comment" });
  const discard = within(refreshed).getByRole("button", { name: "Discard" });
  expect(within(refreshed).getByRole("button", { name: "Save" })).toHaveProperty("disabled", true);
  expect(discard).toHaveProperty("disabled", false);
  expect(refreshed.textContent).toContain("has changed on GitHub");

  await fireEvent.click(discard);
  await waitFor(() => expect(screen.queryByRole("form", { name: "Edit comment" })).toBeNull());
  await waitFor(() => expect(onShow!.submittedEditUnsent("PRRC_9")?.state.kind).toBe("empty"));
});

it("refuses a submitted edit a refresh deleted before the Files tab loaded", async () => {
  type Reviews = NonNullable<PrView["content"]>["reviews"];
  const content = (reviews: Reviews): PrView =>
    prViewOf(workbenchRow(11), {
      viewer: "octocat",
      content: { ...view.content!, comments: [], reviews },
    });
  await shown(content([reviewedThread(ownOpeningComment())]), undefined);
  onShow!.files.viewer = "octocat";
  expect(onShow!.files.view).toBeUndefined();
  core.saveUnsentText.mockResolvedValue(saved);

  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  const form = await screen.findByRole("form", { name: "Edit comment" });
  const box = within(form).getByRole("textbox") as HTMLTextAreaElement;
  await fireEvent.input(box, { target: { value: "My edit" } });

  onShow!.view = content([]);
  await tick();
  const orphan = await screen.findByRole("form", { name: "Edit comment" });
  const discard = within(orphan).getByRole("button", { name: "Discard" });
  expect(within(orphan).getByRole("button", { name: "Save" })).toHaveProperty("disabled", true);
  expect(discard).toHaveProperty("disabled", false);
  expect(orphan.textContent).toContain("no longer in the PR");

  await fireEvent.click(discard);
  await waitFor(() => expect(screen.queryByRole("form", { name: "Edit comment" })).toBeNull());
  await waitFor(() => expect(onShow!.submittedEditUnsent("PRRC_9")?.state.kind).toBe("empty"));
});

it("keeps a read-only saved submitted edit open when the Files diff loads with no thread holding it", async () => {
  const readOnly: RepositoryState = { read_only: ["token"], connection: "online" };
  // The diff the Files tab loads has no thread holding the comment, so the tab's orphan composer renders it.
  core.pullRequestFiles.mockResolvedValue(ok(readyFiles(0)));
  await shown(
    prViewOf(workbenchRow(11), {
      viewer: "octocat",
      unsent_submitted_edits: [
        {
          comment: "PRRC_9",
          saved: { revision: 1, state: { kind: "draft", body: "Saved edit", not_sent: false } },
        },
      ],
      content: {
        ...view.content!,
        comments: [],
        reviews: [reviewedThread(ownOpeningComment())],
      },
    }),
    undefined,
    vi.fn(),
    vi.fn(),
    new PanesState(),
    { repositoryState: readOnly },
  );
  onShow!.files.viewer = "octocat";
  expect(onShow!.files.view).toBeUndefined();
  core.saveUnsentText.mockResolvedValue(saved);
  await tick();

  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  const form = await screen.findByRole("form", { name: "Edit comment" });
  const box = within(form).getByRole("textbox") as HTMLTextAreaElement;
  expect(box.value).toBe("Saved edit");
  expect(onShow!.files.editSubmitted).toEqual({
    comment: "PRRC_9",
    original: "Old text",
    where: { thread: "T1" },
  });

  onShow!.tab = "files";
  await tick();
  await vi.waitFor(() => {
    expect(onShow!.files.editSubmitted).toEqual({
      comment: "PRRC_9",
      original: "Old text",
      where: { thread: "T1" },
    });
  });

  // The Files tab mounts its orphan composer with the saved text, read-only.
  const filesForm = await screen.findByRole("form", { name: "Edit comment" });
  const filesBox = within(filesForm).getByRole("textbox") as HTMLTextAreaElement;
  expect(filesBox.value).toBe("Saved edit");
  expect(filesBox.readOnly).toBe(true);
});

it("keeps a submitted edit opened in the Conversation visible in its resolved thread on a collapsed file", async () => {
  const rows: DiffRow[] = [
    { kind: "file", path: "a.py", old_path: null, change: { kind: "lines", added: 1, removed: 0 } },
    { kind: "hunk", text: "@@ -1,2 +1,2 @@" },
    { kind: "added", new: 1, text: "new line" },
  ];
  core.pullRequestFiles.mockResolvedValue(
    ok(
      readyFiles(rows.length, {
        files: [diffFile("a.py", 0, { generated: true, pairs: [{ row: 2, removed: 0, added: 1 }] })],
        threads: {
          kind: "shown",
          threads: [
            {
              ...diffThread("T1", 2),
              resolution: "resolved",
              comments: [
                reviewComment({
                  author: "octocat",
                  body: "Old text",
                  body_html: "<p>Old text</p>",
                  submission: "submitted",
                  posted: "PRRC_9",
                }),
              ],
            },
          ],
        },
      }),
    ),
  );
  core.pullRequestRows.mockResolvedValue(ok(rows));
  await shown(
    prViewOf(workbenchRow(11), {
      viewer: "octocat",
      content: {
        ...view.content!,
        comments: [],
        reviews: [
          reviewOf({
            id: 2,
            author: "octocat",
            threads: [
              conversationThread({
                resolution: "resolved",
                opening_comment: ownOpeningComment(),
              }),
            ],
          }),
        ],
      },
    }),
    undefined,
  );
  onShow!.files.viewer = "octocat";
  expect(onShow!.files.view).toBeUndefined();
  core.saveUnsentText.mockResolvedValue(saved);

  // Opened in the Conversation, before the Files diff has loaded, the edit carries its thread.
  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  expect(onShow!.files.editSubmitted).toEqual({
    comment: "PRRC_9",
    original: "Old text",
    where: { thread: "T1" },
  });

  onShow!.tab = "files";
  await tick();
  const form = await screen.findByRole("form", { name: "Edit comment" });
  // The tab turned to the thread's file and opened it, though a Generated file starts collapsed.
  expect(onShow!.files.collapsed(0)).toBe(false);
  expect(onShow!.files.folded(0)).toBe(false);
  const threadBox = screen.getByRole("group", { name: "Review thread" });
  expect(threadBox.contains(form)).toBe(true);
  expect(within(form).getByRole("textbox")).toHaveProperty("value", "Old text");

  // The open is durable (#1348): closing the edit leaves the file open, highlighted, as the
  // reveal recorded it, instead of folding it back to its collapsed start.
  onShow!.files.closeSubmittedEdit();
  await tick();
  expect(onShow!.files.collapsed(0)).toBe(false);
});

it("says the time since with a clock a day on", async () => {
  const state = await shown(view, undefined);
  cleanup();
  render(PrDetail, {
    repository: "python/cpython",
    pr: state,
    panes: new PanesState(),
    now: new Date("2026-11-05T11:00:00Z"),
    onback: vi.fn(),
    onmark: vi.fn(),
    onarchive: vi.fn(),
    onmute: vi.fn(),
    onmuteauthor: vi.fn(),
  });

  expect(screen.getByText(/into main · updated/).textContent).toBe("into main · updated 1d ago");
});

/** The PR on show, which stops after each test, as its Files tab loads once it shows. */
let onShow: PrViewState | undefined;

/** The view the core answers: the Issue `issue` a PR opened from one is under holds it. */
const held = (answer: PrView | null, issue: number | undefined): PrView | null => {
  if (!answer || issue === undefined) return answer;
  const issues = answer.issues.length > 0 ? answer.issues : [{ number: issue, pinned: false }];
  const [first] = issues;
  if (first === undefined) return answer;
  const from = issues.find((one) => one.number === issue) ?? first;
  return {
    ...answer,
    issues,
    holding: { key: { kind: "issue", number: from.number }, mark: answer.holding.mark },
  };
};

/** Shows the PR as opened from Issue `issue`, in the panes laid out as `panes` says. */
const shown = async (
  answer: PrView | null,
  issue: number | undefined,
  onback = vi.fn(),
  onmark = vi.fn(),
  panes = new PanesState(),
  buttons: {
    onarchive?: (view: PrView) => void;
    onmute?: (view: PrView) => void;
    onmuteauthor?: (view: PrView) => void;
    onperson?: (login: string) => void;
    marks?: boolean;
    repositoryState?: RepositoryState;
  } = {},
  mode: FilesMode = "all",
) => {
  core.pullRequest.mockResolvedValue(ok(held(answer, issue)));
  const state = new PrViewState("python/cpython", 11, issue, panes, undefined, mode);
  onShow = state;
  await state.load();
  render(PrDetail, {
    repository: "python/cpython",
    pr: state,
    panes,
    now: NOW,
    onback,
    onmark,
    onarchive: buttons.onarchive ?? vi.fn(),
    onmute: buttons.onmute ?? vi.fn(),
    onmuteauthor: buttons.onmuteauthor ?? vi.fn(),
    marks: buttons.marks ?? true,
    ...(buttons.onperson === undefined ? {} : { onperson: buttons.onperson }),
    ...(buttons.repositoryState === undefined ? {} : { repositoryState: buttons.repositoryState }),
  });
  return state;
};

afterEach(() => {
  onShow?.stop();
  onShow = undefined;
});

beforeEach(() => {
  vi.resetAllMocks();
  core.listen.mockResolvedValue(vi.fn());
  core.openPullRequest.mockResolvedValue(done);
  core.openOnGithub.mockResolvedValue(done);
  core.openLink.mockResolvedValue(done);
  core.pullRequestFiles.mockResolvedValue(ok({ state: "fetching" }));
  core.pullRequestSpans.mockReturnValue(new Promise(() => {}));
  core.cloning.mockResolvedValue(null);
  core.mirrorStates.mockResolvedValue([]);
  core.mirrorsHeld.mockResolvedValue(false);
});

const HEAD = "0123abcdef0123abcdef0123abcdef0123abcdef";

const checks = (over: Partial<PrChecks> = {}): PrChecks => ({
  head: HEAD,
  headline: "Fix the crash",
  parents: 1,
  state: "PENDING",
  checks: [
    {
      name: "Tests / Ubuntu",
      outcome: "running",
      details_url: "https://github.com/tsugiki/tsugiki/actions/runs/1/job/2",
      started_at: UPDATED,
      completed_at: null,
    },
    {
      name: "Tests / Windows",
      outcome: "queued",
      details_url: null,
      started_at: null,
      completed_at: null,
    },
    {
      name: "Tests / Docs",
      outcome: "passed",
      details_url: null,
      started_at: UPDATED,
      completed_at: UPDATED,
    },
    {
      name: "netlify",
      outcome: "failed",
      details_url: "https://github.com/tsugiki/tsugiki/pull/11/checks",
      started_at: UPDATED,
      completed_at: UPDATED,
    },
  ],
  ...over,
});

it("shows CI progress in the header and opens its checks grouped by outcome", async () => {
  await shown({ ...view, ci: "FAILURE", checks: checks({ state: "FAILURE" }) }, 10);

  const summary = screen.getByRole("button", { name: "CI failed · 2 of 4 checks finished" });
  expect(summary.getAttribute("aria-expanded")).toBe("false");
  await fireEvent.click(summary);

  expect(summary.getAttribute("aria-expanded")).toBe("true");
  const panel = screen.getByRole("region", { name: "Checks" });
  const groups = [...panel.querySelectorAll("section")].map((group) => [
    group.querySelector("h3")?.textContent?.replace(/\s+/g, " ").trim(),
    [...group.querySelectorAll("li")].map((row) => row.textContent?.replace(/\s+/g, " ").trim()),
  ]);
  expect(groups).toEqual([
    ["Failed 1", ["Failed netlify"]],
    ["In progress 2", ["Running Tests / Ubuntu", "Queued Tests / Windows"]],
    ["Finished 1", ["Passed Tests / Docs"]],
  ]);
  await fireEvent.click(screen.getByRole("button", { name: "netlify" }));
  expect(core.openLink).toHaveBeenCalledExactlyOnceWith("https://github.com/tsugiki/tsugiki/pull/11/checks");
});

it("shows the overall CI state word when the checks are not known", async () => {
  await shown({ ...view, ci: "PENDING", checks: null }, 10);

  expect(screen.getByText("CI running")).toBeTruthy();
  expect(screen.queryByRole("button", { name: /^CI/ })).toBeNull();
});

it("marks cached checks as last known while offline", async () => {
  const passed = checks({
    state: "SUCCESS",
    checks: (["passed", "passed", "skipped", "neutral"] as const).map((outcome, at) => ({
      name: `Check ${String(at)}`,
      outcome,
      details_url: null,
      started_at: UPDATED,
      completed_at: UPDATED,
    })),
  });
  await shown({ ...view, ci: "SUCCESS", checks: passed }, 10, vi.fn(), vi.fn(), new PanesState(), {
    repositoryState: { read_only: [], connection: "offline" },
  });

  expect(screen.getByRole("button", { name: "CI passed · 4 checks · last known" })).toBeTruthy();
});

it("opens on the Conversation: the title and author, the description, comments and Reviews", async () => {
  await shown(view, 10);

  expect(screen.getByRole("region", { name: "PR view" })).toBeTruthy();
  expect(screen.getByRole("heading", { level: 2 }).textContent).toContain("#11 gh-10: Fix the crash");
  expect(screen.getByRole("button", { name: "pr-author" }).closest("b")).toBeTruthy();
  expect(screen.getByRole("tab", { name: "Conversation" }).getAttribute("aria-selected")).toBe("true");
  expect(screen.getByRole("tab", { name: "Files" }).getAttribute("aria-selected")).toBe("false");
  expect(screen.getByText("The description").tagName).toBe("P");
  const headers = [...document.querySelectorAll("article > header, p.review")].map(
    (line) => line.textContent,
  );
  expect(headers).toEqual(["some-reviewer · 2h ago", "some-reviewer approved at 0123abc · 1h ago"]);
  expect(screen.getByText("2 earlier comments are on GitHub.")).toBeTruthy();
});

it("names a deleted author on the byline where the login is gone", async () => {
  await shown({ ...view, author: null }, 10);

  expect(document.querySelector("p.byline b")?.textContent).toBe("deleted user");
});

it("fills the Inbox's search box from the PR's author, and does nothing unless the page listens", async () => {
  const onperson = vi.fn();
  await shown(view, 10, vi.fn(), vi.fn(), new PanesState(), { onperson });

  await fireEvent.click(screen.getByRole("button", { name: "pr-author" }));
  expect(onperson).toHaveBeenCalledExactlyOnceWith("pr-author");
  cleanup();

  await shown(view, 10);
  await fireEvent.click(screen.getByRole("button", { name: "pr-author" }));
});

it("says over the title which Issue the PR is under, where it goes and when it changed", async () => {
  await shown(view, 10);

  expect(document.querySelector(".crumb")?.textContent.replace(/\s+/g, " ").trim()).toBe(
    "gh-10 › into main · updated 1h ago",
  );
  expect(document.querySelector("p.byline")?.textContent).toBe(
    `pr-author ${document.querySelector(".words")?.textContent ?? ""}`,
  );
});

it("shows GitHub's totals on Conversation and Files, and omits them when none were saved", async () => {
  const totals = { additions: 120, deletions: 48, changed_files: 7 };
  await shown({ ...view, totals }, 10);

  expect(document.querySelector(".totals")?.textContent).toBe("+120 −48 · 7 files");
  expect(document.querySelector(".totals")?.querySelector('[aria-label="120 additions"]')).toBeTruthy();
  expect(document.querySelector(".totals")?.querySelector('[aria-label="48 deletions"]')).toBeTruthy();

  await fireEvent.click(screen.getByRole("tab", { name: "Files" }));
  expect(document.querySelector(".totals")?.textContent).toBe("+120 −48 · 7 files");
  cleanup();

  await shown({ ...view, totals: { additions: 1, deletions: 0, changed_files: 1 } }, 10);
  expect(document.querySelector(".totals")?.textContent).toBe("+1 −0 · 1 file");
  cleanup();

  await shown(view, 10);
  expect(document.querySelector(".totals")).toBeNull();
});

it("marks the PR's title with the icon of its state", async () => {
  await shown({ ...view, state: "OPEN", is_draft: true }, 10);

  expect(
    within(screen.getByRole("heading", { level: 2 }))
      .getByRole("img")
      .getAttribute("title"),
  ).toBe("Draft PR");
});

it("says Draft in the PR view's state words only while the PR is open", async () => {
  const open = await shown({ ...view, state: "OPEN", is_draft: true }, 10);
  expect(document.querySelector("p.byline .words")?.textContent).toBe("Open · Draft · CI passed");
  open.stop();
  cleanup();
  await shown({ ...view, state: "CLOSED", is_draft: true }, 10);
  expect(document.querySelector("p.byline .words")?.textContent).toBe("Closed · CI passed");
});

it("says it's reading from GitHub until the first read lands", async () => {
  await shown({ ...view, author: null, content: null }, 10);

  expect(screen.getByText("Reading from GitHub…")).toBeTruthy();
  expect(screen.getByText("deleted user")).toBeTruthy();
});

it.each([
  ["no_token", "Tsugiki can't ask GitHub for the Conversation without a token. The status bar says why."],
  ["waits_on_github", "The Conversation comes once GitHub answers."],
  ["not_on_github", "GitHub doesn't have this PR, or your token can't see it."],
  ["other", "Tsugiki couldn't read this PR's Conversation from GitHub. tsugiki.log says why."],
] as const)("says why the first read failed: %s", async (why, words) => {
  const state = await shown({ ...view, content: null }, 10);

  state.failedRead = why;

  await vi.waitFor(() => expect(screen.getByText(words)).toBeTruthy());
  expect(screen.queryByText("Reading from GitHub…")).toBeNull();
});

it("shows the Conversation it holds when a later read fails", async () => {
  const state = await shown(view, 10);

  state.failedRead = "waits_on_github";

  await vi.waitFor(() => expect(screen.getByText("The description")).toBeTruthy());
  expect(screen.queryByText("The Conversation comes once GitHub answers.")).toBeNull();
});

it("switches to the Files tab on a click, which waits for the PR's commits", async () => {
  const state = await shown(view, 10);

  await fireEvent.click(screen.getByRole("tab", { name: "Files" }));

  expect(state.tab).toBe("files");
  expect(screen.getByRole("tab", { name: "Files" }).getAttribute("aria-selected")).toBe("true");
  await vi.waitFor(() =>
    expect(screen.getByRole("tabpanel", { name: "Files" }).textContent?.trim()).toBe(
      "Fetching the PR's commits…",
    ),
  );
  expect(screen.queryByText("The description")).toBeNull();

  await fireEvent.click(screen.getByRole("tab", { name: "Conversation" }));
  expect(state.tab).toBe("conversation");
});

it("opens a thread's place in the Files tab", async () => {
  const thread = {
    id: "T1",
    path: "Lib/ast.py",
    subject: { kind: "line" as const, side: "RIGHT" as const, line: 12, original: 12, start: null },
    opening: { kind: "words" as const, words: "Why not a set?" },
    replies: 0,
    resolution: "open" as const,
    anchor: "current" as const,
    action: null,
  };
  const reviews = view.content?.reviews.map((review) => ({ ...review, threads: [thread] })) ?? [];
  const content = view.content === null ? null : { ...view.content, reviews };
  const state = await shown({ ...view, content }, 10);
  const reveal = vi.spyOn(state.files, "reveal");

  await fireEvent.click(screen.getByRole("button", { name: "Lib/ast.py:12" }));

  expect(state.tab).toBe("files");
  expect(reveal).toHaveBeenCalledExactlyOnceWith("T1");
});

/** A PR whose Review at commit abc1234 went stale in three files, one of them only in whitespace. */
const stale: PrView = {
  ...view,
  your_review: {
    kind: "stale_review",
    reviewed: "abc1234def5678abc1234def5678abc1234def56",
    head: "def5678abc1234def5678abc1234def5678abc12",
    files: [
      { path: "Lib/ast.py", whitespace_only: false },
      { path: "Lib/os.py", whitespace_only: true },
      { path: "Lib/re.py", whitespace_only: false },
    ],
  },
};

/** The line over the tabs that says the user's Review is stale, if it shows. */
const staleLine = () => document.querySelector(".stale")?.textContent.replace(/\s+/g, " ").trim();

it("says over both tabs that the user's Review is stale, at which commit and how many files changed", async () => {
  await shown(stale, 10);
  const onConversation = staleLine();

  await fireEvent.click(screen.getByRole("tab", { name: "Files" }));

  expect(onConversation).toBe(
    "Your Review at abc1234 is stale: 3 files changed, 1 only in whitespace Review changes",
  );
  expect(staleLine()).toBe(onConversation);
});

it("opens the Files tab at the first file changed since the Review on Review changes", async () => {
  const state = await shown(stale, 10);
  const showChanges = vi.spyOn(state.files, "showChanges");

  await fireEvent.click(screen.getByRole("button", { name: "Review changes" }));

  expect(state.tab).toBe("files");
  expect(showChanges).toHaveBeenCalledOnce();
});

it("names the Origin PR whose stale Review a Bot backport shares", async () => {
  await shown({ ...stale, shares_review_of: 160662 }, 10);

  // Its verdict read the Origin PR's commits, so the Backport's own files have nothing to point at.
  expect(staleLine()).toBe(
    "Your Review of #160662 at abc1234 is stale: 3 files changed, 1 only in whitespace",
  );
  expect(screen.queryByRole("button", { name: "Review changes" })).toBeNull();
});

it("says why a Review's check can't run over both tabs, with nothing to review yet", async () => {
  const reviewed = "abc1234def5678abc1234def5678abc1234def56";
  await shown({ ...view, your_review: { kind: "cant_check", reviewed, reason: { kind: "cloning" } } }, 10);

  expect(staleLine()).toBe(
    "Your Review at abc1234 may be stale: Tsugiki can't check it until the mirror is cloned",
  );
  expect(screen.queryByRole("button", { name: "Review changes" })).toBeNull();
});

it.each<PrView["your_review"]>([{ kind: "unreviewed" }, { kind: "reviewed" }])(
  "says nothing over the tabs of a PR %j",
  async (review) => {
    await shown({ ...view, your_review: review }, 10);

    expect(staleLine()).toBeUndefined();
    await fireEvent.click(screen.getByRole("tab", { name: "Files" }));
    expect(staleLine()).toBeUndefined();
  },
);

it("leaves a click on the tab already open alone", async () => {
  const state = await shown(view, 10);

  await fireEvent.click(screen.getByRole("tab", { name: "Conversation" }));

  expect(state.tab).toBe("conversation");
});

it("goes back to the Issue with its gh-N link", async () => {
  const onback = vi.fn();
  await shown(view, 10, onback);

  await fireEvent.click(screen.getByRole("button", { name: "gh-10" }));

  expect(onback).toHaveBeenCalledExactlyOnceWith(10);
});

it("has no way back for a PR opened from no Issue", async () => {
  await shown(view, undefined);

  expect(screen.queryByRole("button", { name: /^gh-/ })).toBeNull();
});

it("opens the title on GitHub", async () => {
  await shown(view, 10);

  await fireEvent.click(screen.getByRole("button", { name: "#11 gh-10: Fix the crash" }));

  expect(core.openOnGithub).toHaveBeenCalledExactlyOnceWith("python/cpython", {
    kind: "pull_request",
    number: 11,
  });
});

it("sends a link in a comment to the browser, and says if that fails", async () => {
  core.openLink.mockResolvedValue(refused("Tsugiki couldn't open the system browser."));
  await shown(view, 10);

  await fireEvent.click(screen.getByRole("link", { name: "A link" }));

  expect(core.openLink).toHaveBeenCalledExactlyOnceWith("https://github.com/python/cpython/pull/1");
  expect((await screen.findByRole("alert")).textContent).toContain(
    "Tsugiki couldn't open the system browser.",
  );
});

it("sends a link in a NEWS entry to the browser", async () => {
  const url = "https://github.com/python/cpython/issues/1";
  const news = [
    {
      path: "Misc/NEWS.d/next/Library/a.rst",
      section: "Library",
      issue: { text: "gh-1", to: { site: "gh_issue" as const, number: 1 } },
      blocks: [],
    },
  ];
  core.pullRequestFiles.mockResolvedValue(ok(readyFiles(0, { news })));
  await shown(view, 10);
  await fireEvent.click(screen.getByRole("tab", { name: "Files" }));

  await fireEvent.click(await screen.findByRole("link", { name: "gh-1" }));

  expect(core.openLink).toHaveBeenCalledExactlyOnceWith(url);
});

it("fills the Inbox's search box from a thread's author in the Files tab", async () => {
  const rows: DiffRow[] = [
    { kind: "file", path: "a.py", old_path: null, change: { kind: "lines", added: 0, removed: 0 } },
    { kind: "hunk", text: "@@ -1,2 +1,2 @@" },
    { kind: "context", old: 1, new: 1, text: "a" },
  ];
  core.pullRequestFiles.mockResolvedValue(
    ok(
      readyFiles(rows.length, {
        files: [
          diffFile("a.py", 0, {
            change: { kind: "lines", added: 0, removed: 0 },
            columns: 8,
          }),
        ],
        threads: {
          kind: "shown",
          threads: [diffThread("T1", { kind: "row", row: 2, side: "RIGHT" })],
        },
      }),
    ),
  );
  core.pullRequestRows.mockResolvedValue(ok(rows));
  const onperson = vi.fn();
  await shown(view, 10, vi.fn(), vi.fn(), new PanesState(), { onperson });
  await fireEvent.click(screen.getByRole("tab", { name: "Files" }));

  const authors = await screen.findAllByRole("button", { name: "some-reviewer" });
  for (const author of authors) await fireEvent.click(author);

  expect(onperson.mock.calls).toEqual([["some-reviewer"], ["some-reviewer"]]);
});

it("passes the Repository state to a thread's action in both the Conversation and Files tabs", async () => {
  const thread = {
    id: "T1",
    path: "Lib/ast.py",
    subject: { kind: "line" as const, side: "RIGHT" as const, line: 12, original: 12, start: null },
    opening: { kind: "words" as const, words: "Why?" },
    replies: 0,
    resolution: "open" as const,
    anchor: "current" as const,
    action: "resolve" as const,
  };
  const content =
    view.content === null
      ? null
      : {
          ...view.content,
          reviews: view.content.reviews.map((review) => ({ ...review, threads: [thread] })),
        };
  const rows: DiffRow[] = [
    { kind: "file", path: "Lib/ast.py", old_path: null, change: { kind: "lines", added: 0, removed: 0 } },
    { kind: "hunk", text: "@@ -1,2 +1,2 @@" },
    { kind: "context", old: 1, new: 1, text: "a" },
  ];
  core.pullRequestFiles.mockResolvedValue(
    ok(
      readyFiles(rows.length, {
        files: [diffFile("Lib/ast.py", 0, { change: { kind: "lines", added: 0, removed: 0 }, columns: 8 })],
        threads: {
          kind: "shown",
          threads: [{ ...diffThread("T1", { kind: "row", row: 2, side: "RIGHT" }), action: "resolve" }],
        },
      }),
    ),
  );
  core.pullRequestRows.mockResolvedValue(ok(rows));
  const repositoryState = { read_only: ["token" as const], connection: "online" as const };
  await shown({ ...view, content }, 10, vi.fn(), vi.fn(), new PanesState(), { repositoryState });

  expect(screen.queryByRole("button", { name: "Resolve" })).toBeNull();
  await fireEvent.click(screen.getByRole("tab", { name: "Files" }));
  expect(await screen.findByRole("group", { name: "Review thread" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Resolve" })).toBeNull();
});

it("says so for a PR Tsugiki doesn't hold", async () => {
  await shown(null, 10);

  expect(screen.getByText("Tsugiki doesn't hold PR #11.")).toBeTruthy();
});

it("says why it can't show the PR", async () => {
  core.pullRequest.mockResolvedValue(refused("no database"));
  const panes = new PanesState();
  const state = new PrViewState("python/cpython", 11, 10, panes);
  await state.load();
  render(PrDetail, {
    repository: "python/cpython",
    pr: state,
    panes,
    now: NOW,
    onback: vi.fn(),
    onmark: vi.fn(),
    onarchive: vi.fn(),
    onmute: vi.fn(),
    onmuteauthor: vi.fn(),
  });
  state.stop();

  expect(screen.getByRole("alert").textContent).toContain("Tsugiki can't show this PR: no database");
});

it("says atop the view that the token can't write to a Read-only Repository, and nothing otherwise", async () => {
  core.pullRequest.mockResolvedValue(ok(null));
  const panes = new PanesState();
  const state = new PrViewState("python/cpython", 11, 10, panes);
  await state.load();
  const props = {
    repository: "python/cpython",
    pr: state,
    panes,
    now: NOW,
    onback: vi.fn(),
    onmark: vi.fn(),
    onarchive: vi.fn(),
    onmute: vi.fn(),
    onmuteauthor: vi.fn(),
  };
  const words = "Read-only: your token can't write to python/cpython";
  const { rerender } = render(PrDetail, {
    ...props,
    repositoryState: { read_only: ["token"], connection: "online" },
  });
  state.stop();

  const pane = screen.getByRole("region", { name: "PR view" });
  expect(pane.querySelector("p")?.textContent).toBe(words);
  await rerender({ ...props, repositoryState: { read_only: [], connection: "online" } });
  expect(screen.queryByText(words)).toBeNull();
});

it("offers Mark Seen in its header while the PR has New activity, and Mark Unseen once it has none", async () => {
  const onmark = vi.fn();
  await shown(view, 10, vi.fn(), onmark);

  await fireEvent.click(screen.getByRole("button", { name: "Mark Seen" }));
  expect(onmark).toHaveBeenCalledOnce();
  cleanup();
  onShow?.stop();
  await shown({ ...view, seen: { ...view.seen, state: "seen" } }, 10);
  expect(screen.getByRole("button", { name: "Mark Unseen" })).toBeTruthy();
});

it("offers Archive, Mute and Mute author beside Mark Seen on a Standalone PR, and each acts on the PR", async () => {
  const onarchive = vi.fn();
  const onmute = vi.fn();
  const onmuteauthor = vi.fn();
  await shown(view, undefined, vi.fn(), vi.fn(), new PanesState(), {
    onarchive,
    onmute,
    onmuteauthor,
  });

  expect(headerButtons()).toEqual(["Archive", "Mute", "Mute pr-author", "Mark Seen"]);
  await fireEvent.click(screen.getByRole("button", { name: "Archive" }));
  await fireEvent.click(screen.getByRole("button", { name: "Mute" }));
  await fireEvent.click(screen.getByRole("button", { name: "Mute pr-author" }));

  expect(onarchive).toHaveBeenCalledExactlyOnceWith(view);
  expect(onmute).toHaveBeenCalledExactlyOnceWith(view);
  expect(onmuteauthor).toHaveBeenCalledExactlyOnceWith(view);
});

it("reads Unarchive on an Archived Standalone PR", async () => {
  await shown({ ...view, hidden: "archived" }, undefined);

  expect(headerButtons()).toEqual(["Unarchive", "Mute", "Mute pr-author", "Mark Seen"]);
});

it("shows only Unmute and Mute author on a Muted Standalone PR, and only Unmute author on a Muted author's", async () => {
  const onmute = vi.fn();
  const muted = { ...view, hidden: "muted" as const };
  await shown(muted, undefined, vi.fn(), vi.fn(), new PanesState(), { onmute, marks: false });

  expect(headerButtons()).toEqual(["Unmute", "Mute pr-author"]);
  await fireEvent.click(screen.getByRole("button", { name: "Unmute" }));
  expect(onmute).toHaveBeenCalledExactlyOnceWith(muted);

  cleanup();
  onShow?.stop();
  const byMuted = {
    ...view,
    hidden: "muted_author" as const,
    mute_author: { kind: "unmute" as const, login: "pr-author" },
  };
  await shown(byMuted, undefined, vi.fn(), vi.fn(), new PanesState(), { marks: false });

  expect(headerButtons()).toEqual(["Unmute pr-author"]);
});

it("leaves Mute author off on the user's own Standalone PR", async () => {
  await shown({ ...view, author: "me", mute_author: { kind: "off" } }, undefined);

  const off = screen.getByRole("button", { name: "Mute author" });
  expect((off as HTMLButtonElement).disabled).toBe(true);
});

it("shows only Mark Seen on a PR in an Issue's tree, whose actions act on its Issue", async () => {
  await shown(view, 10);

  expect(headerButtons()).toEqual(["Mark Seen"]);
});

it("shows only Mark Seen and the gh-N crumb on a tree PR the view wasn't opened from", async () => {
  const onback = vi.fn();
  const tree: PrView = {
    ...view,
    issues: [{ number: 10, pinned: false }],
    holding: { key: { kind: "issue", number: 10 }, mark: view.holding.mark },
  };
  await shown(tree, undefined, onback);

  expect(headerButtons()).toEqual(["Mark Seen"]);
  await fireEvent.click(screen.getByRole("button", { name: "gh-10" }));
  expect(onback).toHaveBeenCalledExactlyOnceWith(10);
});

const rail = () => screen.queryByRole("complementary", { name: "Rail" });
const railButton = () => screen.getByRole("button", { name: "Files in the rail" });
const reviewButton = () => screen.getByRole("button", { name: "Review in the rail" });
const reviewList = () => screen.getByRole("list", { name: "Drafts" });

/** A draft of the user's Pending review, on `Lib/ast.py:2` unless `more` says otherwise. */
const draft = (more: Partial<PendingDraft> = {}): PendingDraft => ({
  thread: "T1",
  path: "Lib/ast.py",
  subject: { kind: "line", side: "RIGHT", line: 2, original: 2, start: null },
  words: "Why?",
  id: "PRRC_1",
  ...more,
});

/** The user's Pending review holding `drafts`, which GitHub keeps open even while they are none. */
const pendingReview = (drafts: PendingDraft[] = []): PendingReview => ({
  id: "PRR_1",
  drafts,
});

/** The PR's own tab `tab` and its panel, apart from the rail's tabs and pane. */
const prTab = (tab: "conversation" | "files") => document.getElementById(`pr-tab-${tab}`) as HTMLElement;
const prPanel = () => document.getElementById("pr-tab-panel") as HTMLElement;

it("opens the rail from the Files button at the right of the tabs, and closes it on a second click", async () => {
  const panes = new PanesState();
  await shown(view, 10, vi.fn(), vi.fn(), panes);
  const before = [rail(), railButton().getAttribute("aria-pressed")];

  await fireEvent.click(railButton());
  const opened = [
    within(rail() as HTMLElement).getByRole("tab", { selected: true }).textContent,
    railButton().getAttribute("aria-pressed"),
    railButton().title,
    panes.railState.open,
  ];
  await fireEvent.click(railButton());

  expect(before).toEqual([null, "false"]);
  expect(opened).toEqual(["Files", "true", "Files in the rail (Ctrl+K F)", true]);
  expect([rail(), railButton().getAttribute("aria-pressed"), panes.railState.open]).toEqual([
    null,
    "false",
    false,
  ]);
  // The button stands beside the tabs, not among them.
  const tabs = prTab("files").closest<HTMLElement>('[role="tablist"]') as HTMLElement;
  expect(within(tabs).queryByRole("button", { name: "Files in the rail" })).toBeNull();
});

it("names the rail's key as [keys] gives it, and none while it has none", async () => {
  const panes = new PanesState();
  panes.railState.pick("files");
  remapKeys({ toggle_rail_files: "ctrl+j f" });
  await shown(view, 10, vi.fn(), vi.fn(), panes);
  const close = screen.getByRole("button", { name: "Close the rail" });
  const remapped = [railButton().title, close.title];
  remapKeys({ toggle_rail_files: "" });
  await tick();
  const none = [railButton().title, close.title];
  remapKeys({});

  expect(remapped).toEqual(["Files in the rail (Ctrl+J F)", "Close (Ctrl+J F)"]);
  expect(none).toEqual(["Files in the rail", "Close"]);
});

it("closes the rail on ×, and gives the focus to the Files button, as the whole pane scrolls the Conversation again", async () => {
  const panes = new PanesState();
  panes.railState.pick("files");
  await shown(view, 10, vi.fn(), vi.fn(), panes);
  const panel = prPanel();
  const beside = [panel.tabIndex, panel.hasAttribute("data-scrolls")];
  const close = screen.getByRole("button", { name: "Close the rail" });
  const tooltip = close.title;
  close.focus();

  await fireEvent.click(close);

  expect([beside, tooltip]).toEqual([[0, true], "Close (Ctrl+K F)"]);
  await vi.waitFor(() => {
    expect(document.activeElement).toBe(railButton());
  });
  // Without the rail the whole pane scrolls, as before.
  expect([rail(), panel.hasAttribute("tabindex"), panel.hasAttribute("data-scrolls")]).toEqual([
    null,
    false,
    false,
  ]);
});

it("lets the whole pane scroll, with no rail, for a PR without a view, though the rail is open", async () => {
  const panes = new PanesState();
  panes.railState.pick("files");
  await shown(null, 10, vi.fn(), vi.fn(), panes);

  const section = screen.getByRole("region", { name: "PR view" });
  expect([rail(), section.classList.contains("railed")]).toEqual([null, false]);
});

it("opens the rail on Review by itself while the PR has a Pending review, counting its drafts, and closes it once the review goes", async () => {
  const panes = new PanesState();
  const state = await shown(
    { ...view, pending_review: pendingReview([draft(), draft({ thread: "T2", id: "PRRC_2" })]) },
    10,
    vi.fn(),
    vi.fn(),
    panes,
  );
  await tick();
  const opened = [
    panes.railState.open,
    panes.railState.tab,
    within(rail() as HTMLElement).getByRole("tab", { selected: true }).textContent,
    reviewButton().textContent,
    reviewButton().title,
    reviewButton().getAttribute("aria-pressed"),
    within(reviewList()).getAllByRole("button").length,
  ];

  state.view = { ...state.view!, pending_review: null };
  await tick();

  expect(opened).toEqual([
    true,
    "review",
    "Review · 2",
    "Review · 2",
    "Review · 2 in the rail (Ctrl+K W)",
    "true",
    2,
  ]);
  expect([panes.railState.open, rail(), reviewButton().textContent]).toEqual([false, null, "Review"]);
});

it("keeps the rail open on an empty Pending review, with no count on its button", async () => {
  const panes = new PanesState();
  await shown({ ...view, pending_review: pendingReview() }, 10, vi.fn(), vi.fn(), panes);
  await tick();

  expect([panes.railState.open, panes.railState.tab, reviewButton().textContent]).toEqual([
    true,
    "review",
    "Review",
  ]);
  expect(screen.getByText("Your Pending review is empty")).toBeDefined();
});

it("opens the rail on the tab the user picked last once a Pending review comes after they picked one", async () => {
  const panes = new PanesState();
  panes.railState.pick("search");
  panes.railState.close();
  await shown({ ...view, pending_review: pendingReview([draft()]) }, 10, vi.fn(), vi.fn(), panes);
  await tick();

  expect([panes.railState.open, panes.railState.tab]).toEqual([true, "search"]);
});

it("leaves the rail on its tab when a Pending review appears while it is already open", async () => {
  const panes = new PanesState();
  panes.railState.pick("files");
  await shown({ ...view, pending_review: pendingReview([draft()]) }, 10, vi.fn(), vi.fn(), panes);
  await tick();

  expect([panes.railState.open, panes.railState.tab]).toEqual([true, "files"]);
});

it("opens a draft on its thread in the Files tab, showing the draft's file first one file at a time", async () => {
  core.pullRequestFiles.mockResolvedValue(
    ok({
      ...treedFiles(),
      threads: { kind: "shown", threads: [diffThread("T2", 25, "resolved")] },
    }),
  );
  core.pullRequestRows.mockResolvedValue(ok([]));
  core.pullRequestSpans.mockResolvedValue(ok([]));
  const panes = new PanesState();
  const state = await shown(
    {
      ...view,
      pending_review: pendingReview([
        draft({
          thread: "T2",
          path: "Lib/test/test_re.py",
          subject: { kind: "line", side: "RIGHT", line: 3, original: 3, start: null },
          id: "PRRC_2",
        }),
      ]),
    },
    10,
    vi.fn(),
    vi.fn(),
    panes,
    {},
    "one",
  );
  await tick();

  await fireEvent.click(within(reviewList()).getByRole("button"));
  await vi.waitFor(() => expect(state.files.shown).toEqual({ kind: "file", file: 2 }));

  expect([state.tab, prTab("files").getAttribute("aria-selected"), state.files.folded(0)]).toEqual([
    "files",
    "true",
    false,
  ]);
});

it("keeps the rail open when the Pending review goes while the PR has Unsent text", async () => {
  const panes = new PanesState();
  const state = await shown(
    { ...view, pending_review: pendingReview([draft()]) },
    10,
    vi.fn(),
    vi.fn(),
    panes,
  );
  await tick();

  state.view = {
    ...state.view!,
    pending_review: null,
    unsent: {
      revision: 1,
      state: { kind: "draft", body: "Still typing", not_sent: false },
    },
  };
  await tick();

  expect([panes.railState.open, panes.railState.tab, rail() !== null]).toEqual([true, "review", true]);
});

it("keeps the rail open while the Submit summary holds Unsent text, then closes when it clears", async () => {
  const panes = new PanesState();
  const state = await shown(
    { ...view, pending_review: pendingReview([draft()]) },
    10,
    vi.fn(),
    vi.fn(),
    panes,
  );
  await tick();
  state.noteSubmitUnsent({
    revision: 1,
    state: { kind: "draft", body: "A summary", not_sent: false },
  });

  state.view = { ...state.view!, pending_review: null };
  await tick();
  const deferred = [panes.railState.open, rail() !== null];

  state.noteSubmitUnsent({ revision: 2, state: { kind: "empty" } });
  await tick();

  expect(deferred).toEqual([true, true]);
  expect([panes.railState.open, rail()]).toEqual([false, null]);
});

it("stops waiting to close the rail once the user closes it while Unsent text remains", async () => {
  const panes = new PanesState();
  const state = await shown(
    { ...view, pending_review: pendingReview([draft()]) },
    10,
    vi.fn(),
    vi.fn(),
    panes,
  );
  await tick();
  state.noteSubmitUnsent({
    revision: 1,
    state: { kind: "draft", body: "A summary", not_sent: false },
  });
  state.view = { ...state.view!, pending_review: null };
  await tick();

  panes.railState.close();
  await tick();
  panes.railState.openFor("review");
  await tick();
  state.noteSubmitUnsent({ revision: 2, state: { kind: "empty" } });
  await tick();

  expect([panes.railState.open, rail() !== null]).toEqual([true, true]);
});

it("keeps the rail open when the Pending review goes while a Files composer holds persisted Unsent text", async () => {
  const panes = new PanesState();
  const state = await shown(
    {
      ...view,
      pending_review: pendingReview([draft()]),
      unsent_threads: [
        {
          target: { kind: "file", path: "Lib/ast.py" },
          saved: {
            revision: 1,
            state: { kind: "draft", body: "A file draft", not_sent: false },
          },
        },
      ],
    },
    10,
    vi.fn(),
    vi.fn(),
    panes,
  );
  await tick();

  state.view = { ...state.view!, pending_review: null };
  await tick();

  expect([panes.railState.open, rail() !== null]).toEqual([true, true]);
});

it("keeps the rail open when the Pending review goes while a Files composer holds Unsent text", async () => {
  const panes = new PanesState();
  const state = await shown(
    { ...view, pending_review: pendingReview([draft()]) },
    10,
    vi.fn(),
    vi.fn(),
    panes,
  );
  await tick();

  state.files.noteLineUnsent(
    { kind: "line", path: "Lib/ast.py", side: "RIGHT", line: 2, start: null, head: "abc" },
    { revision: 1, state: { kind: "draft", body: "A new thread", not_sent: false } },
  );
  state.view = { ...state.view!, pending_review: null };
  await tick();

  expect([panes.railState.open, rail() !== null]).toEqual([true, true]);
});

it("closes the rail when the Pending review goes while the rail is already closed", async () => {
  const panes = new PanesState();
  const state = await shown(
    { ...view, pending_review: pendingReview([draft()]) },
    10,
    vi.fn(),
    vi.fn(),
    panes,
  );
  await tick();
  panes.railState.close();

  state.view = { ...state.view!, pending_review: null };
  await tick();

  expect([panes.railState.open, rail()]).toEqual([false, null]);
});

it("shows the composer's note in the Review tab on a merged PR", async () => {
  const panes = new PanesState();
  await shown(
    { ...view, state: "MERGED", pending_review: pendingReview([draft()]) },
    10,
    vi.fn(),
    vi.fn(),
    panes,
  );
  await tick();

  expect(
    screen.getByText("This PR is merged. GitHub still takes comments, though the author may no longer look."),
  ).toBeDefined();
});

it("leaves the focus where it went after the rail held it, as the rail closes", async () => {
  const panes = new PanesState();
  panes.railState.pick("files");
  await shown(view, 10, vi.fn(), vi.fn(), panes);
  const close = screen.getByRole("button", { name: "Close the rail" });
  // The focus moves within the rail, then a click on a pane's background takes it to the page.
  screen.getByRole("separator", { name: "Rail width" }).focus();
  close.focus();
  close.blur();
  await Promise.resolve();

  panes.railState.toggle("files");
  await tick();
  await Promise.resolve();

  expect([rail(), document.activeElement]).toEqual([null, document.body]);
});

it("still hands on the focus as the rail goes after another app took it from the rail", async () => {
  const panes = new PanesState();
  panes.railState.pick("files");
  await shown(view, 10, vi.fn(), vi.fn(), panes);
  const close = screen.getByRole("button", { name: "Close the rail" });
  close.focus();
  const away = vi.spyOn(document, "hasFocus").mockReturnValue(false);
  close.blur();
  await Promise.resolve();
  away.mockRestore();

  panes.railState.toggle("files");
  await tick();

  await vi.waitFor(() => {
    expect(document.activeElement).toBe(railButton());
  });
});

it("gives the focus to the Files button as a Conversation that held it stops scrolling beside the rail", async () => {
  const panes = new PanesState();
  panes.railState.pick("files");
  await shown(view, 10, vi.fn(), vi.fn(), panes);
  const close = screen.getByRole("button", { name: "Close the rail" });
  close.focus();
  // Esc hands the focus to the Conversation beside the rail.
  await fireEvent.keyDown(close, { key: "Escape" });
  const beside = document.activeElement === prPanel();

  panes.railState.toggle("files");
  await tick();
  const closed = document.activeElement;
  // On the Files tab, where the tab doesn't scroll, the focus on the Conversation goes the same way.
  panes.railState.toggle("files");
  await tick();
  prPanel().focus();
  await fireEvent.click(prTab("files"));
  await tick();

  expect([beside, closed, document.activeElement]).toEqual([true, railButton(), railButton()]);
});

it("gives the focus back to the Conversation on Esc in the rail, which stays open, and goes no further", async () => {
  const panes = new PanesState();
  panes.railState.pick("files");
  await shown(view, 10, vi.fn(), vi.fn(), panes);
  const heard = vi.fn();
  window.addEventListener("keydown", heard);
  const close = screen.getByRole("button", { name: "Close the rail" });
  close.focus();

  // Another key in the rail goes on to the window.
  await fireEvent.keyDown(close, { key: "a" });
  await fireEvent.keyDown(close, { key: "Escape" });
  const fromClose = document.activeElement;
  // The edge is the rail's too.
  const edge = screen.getByRole("separator", { name: "Rail width" });
  edge.focus();
  await fireEvent.keyDown(edge, { key: "Escape" });
  window.removeEventListener("keydown", heard);

  expect([fromClose, document.activeElement]).toEqual([prPanel(), prPanel()]);
  expect([rail() !== null, heard.mock.calls.length]).toEqual([true, 1]);
});

it("keeps the rail open, at its width, from the Conversation to the Files tab and back", async () => {
  const panes = new PanesState();
  panes.railState.pick("files");
  panes.rail = 360;
  await shown(view, 10, vi.fn(), vi.fn(), panes);
  const body = () => document.querySelector<HTMLElement>(".body") as HTMLElement;

  await fireEvent.click(prTab("files"));
  const onFiles = [rail() !== null, body().style.getPropertyValue("--rail-width")];
  // The diff scrolls by itself, so the tab doesn't.
  const panel = prPanel();
  const scrolls = [panel.hasAttribute("tabindex"), panel.hasAttribute("data-scrolls")];
  await fireEvent.click(screen.getByRole("tab", { name: "Conversation" }));

  expect([onFiles, scrolls]).toEqual([
    [true, "360px"],
    [false, false],
  ]);
  expect([rail() !== null, body().style.getPropertyValue("--rail-width")]).toEqual([true, "360px"]);
});

it("drags the rail's left edge between its least and greatest widths, saves where it stops, and resets on a double-click", async () => {
  core.savePaneLayout.mockResolvedValue(done);
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    return { width: this.matches(".rail") ? 280 : 600 } as DOMRect;
  });
  const panes = new PanesState();
  panes.railState.pick("files");
  await shown(view, 10, vi.fn(), vi.fn(), panes);
  const edge = screen.getByRole("separator", { name: "Rail width" });
  const width = () => panes.rail;

  await fireEvent.pointerDown(edge, { button: 0, clientX: 500, pointerId: 1 });
  await fireEvent.pointerMove(edge, { clientX: 400 });
  const dragged = [width(), edge.getAttribute("aria-valuenow"), edge.getAttribute("aria-orientation")];
  // The Conversation keeps 240 px of its 600, which the rail can take the rest of, up to 640.
  await fireEvent.pointerMove(edge, { clientX: -2000 });
  const widest = width();
  await fireEvent.pointerMove(edge, { clientX: 3000 });
  await fireEvent.pointerUp(edge);
  const narrowest = width();
  // ← widens it, as it moves the edge left, and → narrows it.
  await fireEvent.keyDown(edge, { key: "ArrowLeft" });
  await fireEvent.keyUp(edge, { key: "ArrowLeft" });
  const keyed = width();
  await fireEvent.keyDown(edge, { key: "ArrowRight" });
  await fireEvent.keyUp(edge, { key: "ArrowRight" });

  await fireEvent.dblClick(edge);

  expect([dragged, widest, narrowest, keyed]).toEqual([[380, "380", "vertical"], 640, 200, 216]);
  await vi.waitFor(() => {
    expect(core.savePaneLayout.mock.calls.map(([layout]) => layout.rail)).toEqual([200, 216, 200, null]);
  });
});

it("keeps the rail's width while a narrow pane squeezes it, and narrows it from that width", async () => {
  core.savePaneLayout.mockResolvedValue(done);
  // The rail keeps 280 px but shows 150, beside a Conversation at its least.
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    return { width: this.matches(".rail") ? 150 : 240 } as DOMRect;
  });
  const panes = new PanesState();
  panes.railState.pick("files");
  await shown(view, 10, vi.fn(), vi.fn(), panes);
  const edge = screen.getByRole("separator", { name: "Rail width" });

  await fireEvent.keyDown(edge, { key: "ArrowLeft" });
  await fireEvent.keyUp(edge, { key: "ArrowLeft" });
  const widened = panes.rail;
  await fireEvent.keyDown(edge, { key: "ArrowRight" });
  await fireEvent.keyUp(edge, { key: "ArrowRight" });

  expect([widened, panes.rail]).toEqual([null, 264]);
  await vi.waitFor(() => {
    expect(core.savePaneLayout.mock.calls.map(([layout]) => layout.rail)).toEqual([264]);
  });
});

it("keeps the Conversation where it was read to as the rail opens and closes, though its scroller moves", async () => {
  const panes = new PanesState();
  await shown(view, 10, vi.fn(), vi.fn(), panes);
  const section = screen.getByRole("region", { name: "PR view" });
  const panel = screen.getByRole("tabpanel");
  /** Lets `element` keep its scroll, which jsdom doesn't. */
  const scrolling = (element: HTMLElement) => {
    let top = 0;
    Object.defineProperty(element, "scrollTop", {
      get: () => top,
      set: (to: number) => {
        top = to;
      },
    });
  };
  scrolling(section);
  scrolling(panel);
  // The header above the tab is 100 px tall, and scrolls away with the pane.
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    return { top: this === panel ? 100 - section.scrollTop : 0 } as DOMRect;
  });
  section.scrollTop = 400;

  panes.railState.pick("files");
  await tick();
  const opened = panel.scrollTop;
  panel.scrollTop = 500;
  panes.railState.close();
  await tick();
  const closed = section.scrollTop;
  // Back at the top of the Conversation, the pane shows its header again.
  section.scrollTop = 50;
  panes.railState.pick("files");
  await tick();
  const topOpened = panel.scrollTop;
  panes.railState.close();
  await tick();

  expect([opened, closed, topOpened, section.scrollTop]).toEqual([300, 600, 0, 0]);
});

it("hands the focus the pane takes on to the Conversation beside the rail, which scrolls as the pane doesn't", async () => {
  const panes = new PanesState();
  core.pullRequest.mockResolvedValue(ok(view));
  const state = new PrViewState("python/cpython", 11, 10, panes);
  onShow = state;
  await state.load();
  render(PrDetail, {
    repository: "python/cpython",
    pr: state,
    panes,
    now: NOW,
    onback: vi.fn(),
    onmark: vi.fn(),
    onarchive: vi.fn(),
    onmute: vi.fn(),
    onmuteauthor: vi.fn(),
    focusable: true,
  });
  const section = screen.getByRole("region", { name: "PR view" });
  const panel = screen.getByRole("tabpanel");
  section.focus();
  const alone = document.activeElement;
  panes.railState.pick("files");
  await tick();
  const opened = document.activeElement;
  // A focus inside the pane stays where it is.
  railButton().focus();
  const button = document.activeElement;

  section.focus();

  expect([alone, opened, button, document.activeElement]).toEqual([section, panel, railButton(), panel]);
});

it("shows an accessible merge-conflicts warning in the PR header for open and draft PRs only", async () => {
  await shown({ ...view, merge_conflicts: true }, undefined);
  expect(screen.getByRole("note", { name: "Merge conflicts" }).textContent).toBe("Merge conflicts");

  cleanup();
  await shown({ ...view, is_draft: true, merge_conflicts: true }, undefined);
  expect(screen.getByRole("note", { name: "Merge conflicts" }).textContent).toBe("Merge conflicts");

  cleanup();
  await shown({ ...view, state: "CLOSED", merge_conflicts: true }, undefined);
  expect(screen.queryByRole("note", { name: "Merge conflicts" })).toBeNull();

  cleanup();
  await shown({ ...view, state: "MERGED", merge_conflicts: true }, undefined);
  expect(screen.queryByRole("note", { name: "Merge conflicts" })).toBeNull();
});
