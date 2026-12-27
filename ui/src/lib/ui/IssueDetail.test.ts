import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { beforeEach, expect, it, vi } from "vitest";
import { IssueViewState, type IssueView } from "$lib/state/issue-view.svelte";
import { settingsAsk } from "$lib/state/settings-ask.svelte";
import type { TreeEntry } from "$lib/state/workbench.svelte";
import { done, ok, refused, workbenchRow } from "$lib/testing/fixtures";
import { headerButtons } from "$lib/testing/helpers";
import { stampOf } from "./time";
import IssueDetail from "./IssueDetail.svelte";

const core = vi.hoisted(() => ({
  issue: vi.fn(),
  saveUnsentText: vi.fn(),
  postComment: vi.fn(),
  updatePostedComment: vi.fn(),
  updateItem: vi.fn(),
  closeOnGithub: vi.fn(),
  openIssue: vi.fn(),
  openOnGithub: vi.fn(),
  openLink: vi.fn(),
  listen: vi.fn(),
}));

vi.mock("$lib/data/bindings", async () => {
  const { itemMoves } = await import("$lib/testing/fixtures");
  return {
    commands: {
      issue: core.issue,
      saveUnsentText: core.saveUnsentText,
      postComment: core.postComment,
      updatePostedComment: core.updatePostedComment,
      updateItem: core.updateItem,
      closeOnGithub: core.closeOnGithub,
      openIssue: core.openIssue,
      ...itemMoves(),
      openOnGithub: core.openOnGithub,
      openLink: core.openLink,
    },
    events: { changed: { listen: core.listen }, readFailed: { listen: core.listen } },
  };
});

vi.mock("$lib/data/channel", () => ({ Channel: class {} }));

/** PR `number`'s row, merged and reviewed. */
const row = (number: number) =>
  workbenchRow(number, { author: "some-author", state: "MERGED", your_review: { kind: "reviewed" } });

const opened: TreeEntry = {
  kind: "pr",
  ...row(13),
  state: "OPEN",
  your_review: { kind: "unreviewed" },
  backports: [],
};
const orphan: TreeEntry = { kind: "backport", ...row(14), target_branch: "3.12", backport: "manual" };

const view: IssueView = {
  number: 7,
  title: "It crashes",
  state: "OPEN",
  people: ["issue-author"],
  mute_author: { kind: "mute", login: "issue-author" },
  pinned: false,
  updated_at: "2026-11-04T10:00:00Z",
  issue_updated_at: "2026-11-04T10:00:00Z",
  author: "issue-author",
  assignees: [],
  labels: [],
  needs_attention: [],
  hidden: null,
  unsent: null,
  unsent_posted_edits: [],
  unsent_title: null,
  unsent_body: null,
  viewer: null,
  pending_close: null,
  pull_requests: [
    {
      kind: "pr",
      ...row(10),
      backports: [
        { ...row(11), target_branch: "3.14", backport: "bot" },
        { ...row(12), state: "OPEN", target_branch: "3.13", backport: "manual" },
      ],
    },
    opened,
    orphan,
  ],
  merged: [],
  merged_count: 0,
  seen: {
    mark: { numbers: [7, 10, 11, 12, 13, 14], up_to: null, findings: [] },
    state: "seen",
  },
  content: {
    body: "",
    can_edit: false,
    body_html: "<p>The description</p>",
    comments: [
      {
        id: 1,
        author: "some-reviewer",
        created_at: "2026-11-04T09:00:00Z",
        body_html: '<p><a href="https://github.com/python/cpython/issues/1">A link</a></p>',
        body: "A link",
        hidden: null,
      },
      {
        id: null,
        author: null,
        created_at: "2026-11-04T10:00:00Z",
        body_html: "<p>Gone</p>",
        body: "Gone",
        hidden: null,
      },
    ],
    earlier_comments: 3,
    events: [],
    earlier_events: 0,
    opened_at: "2026-10-22T10:00:00Z",
  },
};

const content = (body_html: string, earlier_comments: number) => ({
  body: "",
  can_edit: false,
  body_html,
  comments: [],
  earlier_comments,
  events: [],
  earlier_events: 0,
  opened_at: null,
});

const NOW = new Date("2026-11-04T11:00:00Z");

/** The commit the user's Review covered, and the head the check compared it with. */
const REVIEWED = { reviewed: "1".repeat(40), head: "2".repeat(40) };

const shown = async (
  answer: IssueView | null,
  onopenpr = vi.fn(),
  onmark = vi.fn(),
  onarchive = vi.fn(),
  onmute = vi.fn(),
  onmuteauthor = vi.fn(),
  onpin = vi.fn(),
  onperson?: (login: string) => void,
) => {
  core.issue.mockResolvedValue(ok(answer));
  const state = new IssueViewState("python/cpython", 7);
  await state.load();
  const issue = state;
  const on = { onopenpr, onmark, onarchive, onmute, onmuteauthor, onpin };
  render(IssueDetail, {
    repository: "python/cpython",
    issue,
    now: NOW,
    ...on,
    ...(onperson === undefined ? {} : { onperson }),
  });
  state.stop();
  return state;
};

beforeEach(() => {
  vi.resetAllMocks();
  core.listen.mockResolvedValue(vi.fn());
  core.openIssue.mockResolvedValue(done);
  core.openOnGithub.mockResolvedValue(done);
  core.openLink.mockResolvedValue(done);
});

it("shows the title and author, the description and the recent comments", async () => {
  await shown(view);

  expect(screen.getByRole("heading", { level: 2 }).textContent).toContain("#7 It crashes");
  expect(screen.getByText("The description").tagName).toBe("P");
  const headers = [...document.querySelectorAll("article > header")].map((header) => header.textContent);
  expect(headers).toEqual(["some-reviewer · 2h ago", "deleted user · 1h ago"]);
  expect(screen.getByText("3 earlier comments are on GitHub.")).toBeTruthy();
});

it("shows the comment and close in the Issue's Conversation after the core saves them", async () => {
  await shown(view);
  const changed = () =>
    core.listen.mock.calls[0]?.[0]({ payload: { repository: "python/cpython", items: [7] } });
  const content = view.content!;
  const withComment = {
    ...content,
    comments: [
      ...content.comments,
      {
        id: 2,
        author: "some-reviewer",
        body_html: "<p>Issue comment</p>",
        body: "Issue comment",
        created_at: NOW.toISOString(),
        hidden: null,
      },
    ],
  };
  core.saveUnsentText.mockResolvedValue(done);
  const submittedAt = NOW.toISOString();
  core.postComment.mockImplementationOnce(() => {
    core.issue.mockResolvedValue(ok({ ...view, content: withComment }));
    changed();
    return ok(submittedAt);
  });
  core.closeOnGithub.mockImplementationOnce(() => {
    core.issue.mockResolvedValue(ok({ ...view, state: "CLOSED", content: withComment }));
    changed();
    return done;
  });
  const draft = screen.getByRole("textbox", { name: "Comment" });
  await fireEvent.input(draft, { target: { value: "Issue comment" } });
  await fireEvent.click(screen.getByRole("button", { name: "Comment and close" }));
  await fireEvent.click(screen.getByRole("button", { name: "Comment and close" }));

  await waitFor(() =>
    expect(core.postComment).toHaveBeenCalledExactlyOnceWith(
      {
        repository: "python/cpython",
        number: 7,
        body: "Issue comment",
        revision: 1,
        close: { kind: "completed" },
      },
      expect.anything(),
    ),
  );
  await waitFor(() =>
    expect(core.closeOnGithub).toHaveBeenCalledExactlyOnceWith(
      { repository: "python/cpython", number: 7, action: { kind: "completed" }, submitted_at: submittedAt },
      expect.anything(),
    ),
  );
  expect(await screen.findByText("Issue comment")).toBeTruthy();
  expect(await screen.findByText("Comment posted. Issue closed.")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Close issue" })).toBeNull();
});

it("edits the viewer's own posted comment in the Issue's Conversation", async () => {
  const own = {
    id: 3,
    author: "octocat",
    created_at: "2026-11-04T10:30:00Z",
    body_html: "<p>Old text</p>",
    body: "Old text",
    hidden: null,
    node: "IC_1",
  };
  await shown({
    ...view,
    viewer: "octocat",
    content: { ...view.content!, comments: [own] },
  });
  core.saveUnsentText.mockResolvedValue(done);
  core.updatePostedComment.mockResolvedValue(ok("2026-11-04T10:00:00Z"));

  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  const box = screen.getByRole("textbox", { name: "Edit comment" }) as HTMLTextAreaElement;
  expect(box.value).toBe("Old text");
  await fireEvent.input(box, { target: { value: "New text" } });
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));

  await waitFor(() =>
    expect(core.updatePostedComment).toHaveBeenCalledExactlyOnceWith(
      {
        repository: "python/cpython",
        number: 7,
        comment: "IC_1",
        original_body: "Old text",
        body: "New text",
        revision: 2,
      },
      expect.anything(),
    ),
  );
});

it("names a deleted author on the byline where the login is gone", async () => {
  await shown({ ...view, author: null });

  expect(document.querySelector("p.byline b")?.textContent).toBe("deleted user");
});

it("names a deleted author of a PR in its tree", async () => {
  const pull_requests = view.pull_requests.map((entry) =>
    entry.kind === "pr" ? { ...entry, author: null } : entry,
  );
  await shown({ ...view, pull_requests });

  expect([...document.querySelectorAll(".who")].map((who) => who.textContent)).toContain("deleted user");
});

it("fills the Inbox's search box from a PR's author in the Issue's tree", async () => {
  const onperson = vi.fn();
  await shown(view, vi.fn(), vi.fn(), vi.fn(), vi.fn(), vi.fn(), vi.fn(), onperson);

  const authors = screen.getAllByRole("button", { name: "some-author" });
  expect(authors.length).toBeGreaterThan(0);
  await fireEvent.click(authors[0] as HTMLElement);

  expect(onperson).toHaveBeenCalledExactlyOnceWith("some-author");
});

it("fills the Inbox's search box from the Issue's author, and does nothing unless the page listens", async () => {
  const onperson = vi.fn();
  await shown(view, vi.fn(), vi.fn(), vi.fn(), vi.fn(), vi.fn(), vi.fn(), onperson);

  await fireEvent.click(screen.getByRole("button", { name: "issue-author" }));
  expect(onperson).toHaveBeenCalledExactlyOnceWith("issue-author");
  cleanup();

  await shown(view);
  await fireEvent.click(screen.getByRole("button", { name: "issue-author" }));
});

it("offers Mark Seen in its header while something is new or it is Marked unseen, and Mark Unseen otherwise", async () => {
  const onmark = vi.fn();
  const seen = (state: "seen" | "new_activity" | "marked_unseen") => ({
    ...view,
    seen: { mark: { numbers: [7], up_to: "2026-11-04T10:00:00Z", findings: [] }, state },
  });

  await shown(seen("seen"), vi.fn(), onmark);
  await fireEvent.click(screen.getByRole("button", { name: "Mark Unseen" }));
  expect(onmark).toHaveBeenCalledOnce();
  cleanup();
  await shown(seen("new_activity"));
  expect(screen.getByRole("button", { name: "Mark Seen" })).toBeTruthy();
  cleanup();
  await shown(seen("marked_unseen"));
  expect(screen.getByRole("button", { name: "Mark Seen" })).toBeTruthy();
});

it("offers Archive beside Mark Seen, and Unarchive on an Archived Issue", async () => {
  const onarchive = vi.fn();

  await shown(view, vi.fn(), vi.fn(), onarchive);
  const buttons = screen.getAllByRole("button").map((button) => button.textContent);
  expect(buttons).toEqual(expect.arrayContaining(["Archive", "Mark Unseen"]));
  await fireEvent.click(screen.getByRole("button", { name: "Archive" }));
  expect(onarchive).toHaveBeenCalledExactlyOnceWith(view);
  cleanup();
  await shown({ ...view, hidden: "archived" });
  expect(screen.getByRole("button", { name: "Unarchive" })).toBeTruthy();
});

it("offers Mute beside Archive, and on a Muted Issue Unmute and Mute author", async () => {
  const onmute = vi.fn();

  await shown(view, vi.fn(), vi.fn(), vi.fn(), onmute);
  expect(headerButtons()).toEqual(["Archive", "Mute", "Mute issue-author", "Mark Unseen"]);
  await fireEvent.click(screen.getByRole("button", { name: "Mute" }));
  expect(onmute).toHaveBeenCalledExactlyOnceWith(view);
  cleanup();
  const muted = { ...view, hidden: "muted" as const };
  await shown(muted, vi.fn(), vi.fn(), vi.fn(), onmute);
  expect(headerButtons()).toEqual(["Unmute", "Mute issue-author"]);
  await fireEvent.click(screen.getByRole("button", { name: "Unmute" }));
  expect(onmute).toHaveBeenLastCalledWith(muted);
});

it("offers Pin, and Unpin on a Pinned issue, whether Muted or not", async () => {
  const onpin = vi.fn();
  const pinned = { ...view, pinned: true };

  await shown(view, vi.fn(), vi.fn(), vi.fn(), vi.fn(), vi.fn(), onpin);
  await fireEvent.click(screen.getByRole("button", { name: "☆ Pin" }));
  expect(onpin).toHaveBeenCalledExactlyOnceWith(view);
  cleanup();
  await shown({ ...pinned, hidden: "muted" }, vi.fn(), vi.fn(), vi.fn(), vi.fn(), vi.fn(), onpin);
  await fireEvent.click(screen.getByRole("button", { name: "★ Unpin" }));
  expect(onpin).toHaveBeenLastCalledWith({ ...pinned, hidden: "muted" });
});

it("offers Mute author for the Issue's author, only Unmute author for a Muted author, and none for the user", async () => {
  const onmuteauthor = vi.fn();
  const byMuted: IssueView = {
    ...view,
    hidden: "muted_author",
    mute_author: { kind: "unmute", login: "issue-author" },
  };

  await shown(view, vi.fn(), vi.fn(), vi.fn(), vi.fn(), onmuteauthor);
  await fireEvent.click(screen.getByRole("button", { name: "Mute issue-author" }));
  expect(onmuteauthor).toHaveBeenCalledExactlyOnceWith(view);
  cleanup();
  await shown(byMuted, vi.fn(), vi.fn(), vi.fn(), vi.fn(), onmuteauthor);
  expect(headerButtons()).toEqual(["Unmute issue-author"]);
  await fireEvent.click(screen.getByRole("button", { name: "Unmute issue-author" }));
  expect(onmuteauthor).toHaveBeenLastCalledWith(byMuted);
  cleanup();
  await shown({ ...view, author: "me", mute_author: { kind: "off" } });
  const off = screen.getByRole("button", { name: "Mute author" });
  expect((off as HTMLButtonElement).disabled).toBe(true);
});

/** The line under the title, and the part of it that names who opened the Issue, in the text colour. */
const authorLine = () => {
  const author = screen.getByText((_, element) => element?.matches("p.byline b") ?? false);
  return { author, opened: author.parentElement as HTMLElement, line: author.closest("p") as HTMLElement };
};

it("says under the title who opened the Issue and when, and how many comments it has", async () => {
  await shown(view);

  const { author, opened, line } = authorLine();
  const when = new Date("2026-10-22T10:00:00Z").toLocaleString([], {
    dateStyle: "medium",
    timeStyle: "short",
  });
  expect(author.textContent).toBe("issue-author");
  expect(opened.getAttribute("title")).toBe(when);
  expect(line.textContent).toBe("issue-author opened this 13d ago · 5 comments");
});

it("says whom the Issue is assigned to", async () => {
  await shown({ ...view, assignees: ["some-assignee", "other-assignee"] });

  expect(authorLine().line.textContent).toBe(
    "issue-author opened this 13d ago · 5 comments · assigned to some-assignee, other-assignee",
  );
});

it("shows the Issue's labels as chips in the order the core gives", async () => {
  await shown({ ...view, labels: ["3.14", "type-bug"] });

  const labels = screen.getByRole("list", { name: "Labels" });
  const chips = within(labels).getAllByRole("listitem");
  expect(chips.map((chip) => chip.textContent)).toEqual(["3.14", "type-bug"]);
  expect(chips.every((chip) => chip.classList.contains("chip"))).toBe(true);
});

it("shows no row of chips for an Issue with no labels", async () => {
  await shown(view);

  expect(screen.queryByRole("list", { name: "Labels" })).toBeNull();
  expect(screen.getByRole("button", { name: "Mark Unseen" })).toBeTruthy();
});

it("counts one comment as one, and leaves out when a read from before Tsugiki asked was opened", async () => {
  await shown({ ...view, content: content("<p>Short</p>", 1) });

  const { opened, line } = authorLine();
  expect(opened.getAttribute("title")).toBeNull();
  expect(line.textContent).toBe("issue-author · 1 comment");
  expect(screen.getByText("1 earlier comment is on GitHub.")).toBeTruthy();
});

it("says nothing about earlier comments when it shows them all", async () => {
  await shown({ ...view, content: content("<p>Short</p>", 0) });

  expect(screen.queryByText(/earlier comment/)).toBeNull();
});

it("shows each Origin PR's state, CI and review state, and folds its Backports into one line", async () => {
  await shown(view);

  const words = [...document.querySelectorAll(".words")].map((line) => line.textContent);
  expect(words.filter((line) => line === "Merged · CI passed · Reviewed")).toHaveLength(2);
  expect(words).toContain("Open · CI passed");
  const backports = screen.getByText(/Backports:/);
  expect(backports.textContent).toContain("3.14 Merged");
  expect(backports.textContent).toContain("3.13 Open");
});

it("says Draft on an Origin PR's line only while the PR is open", async () => {
  const openDraft: TreeEntry = { ...opened, is_draft: true, number: 21 };
  const closedDraft: TreeEntry = { ...opened, is_draft: true, number: 22, state: "CLOSED" };
  await shown({ ...view, pull_requests: [openDraft, closedDraft] });

  const words = [...document.querySelectorAll(".words")].map((line) => line.textContent);
  expect(words).toContain("Open · Draft · CI passed");
  expect(words).toContain("Closed · CI passed");
  expect(words).not.toContain("Closed · Draft · CI passed");
});

it("gives each PR in the Origin PRs table its update in a tooltip, and each Backport its own", async () => {
  await shown(view);

  const prs = [...document.querySelectorAll(".pr")].map((pr) => pr.getAttribute("title"));
  expect(prs).toEqual([
    `Updated ${stampOf("2026-11-04T10:00:00Z")}`,
    `Updated ${stampOf("2026-11-04T10:00:00Z")}`,
    `Updated ${stampOf("2026-11-04T10:00:00Z")}`,
  ]);
  const backports = [
    screen.getByRole("button", { name: "3.14 Merged" }),
    screen.getByRole("button", { name: "3.13 Open" }),
  ];
  for (const backport of backports) {
    expect(backport.parentElement?.getAttribute("title")).toBe(`Updated ${stampOf("2026-11-04T10:00:00Z")}`);
  }
});

it("says in the folded line's tooltip the latest update of the merged PRs", async () => {
  const late = { ...row(20), updated_at: "2026-11-04T12:00:00Z" };
  await shown({
    ...withMerged,
    merged: [
      { kind: "pr", ...late, title: "gh-7: First fix", backports: [] },
      { kind: "pr", ...row(22), title: "gh-7: Second fix", backports: [] },
    ],
  });

  const line = screen.getByRole("button", { name: "Show 3 merged PRs" });

  expect(line.getAttribute("title")).toBe(`Latest update of these PRs: ${stampOf("2026-11-04T12:00:00Z")}`);
});

it("shows a Stale review in the danger tone, with the files changed since the Review in its hover", async () => {
  const files = [{ path: "Lib/ast.py", whitespace_only: true }];
  await shown({
    ...view,
    pull_requests: [{ ...opened, your_review: { kind: "stale_review", ...REVIEWED, files } }],
  });

  const stale = screen.getByText("Stale review");
  expect(stale.classList).toContain("bad");
  expect(stale.title).toBe("Changed since your Review: 1 file\nLib/ast.py (whitespace only)");
});

it("keeps the Stale review of a merged PR, whose check froze with it, with the changed files", async () => {
  const files = [{ path: "Lib/ast.py", whitespace_only: false }];
  const review = { kind: "stale_review" as const, ...REVIEWED, files };
  const merged: TreeEntry = { kind: "pr", ...row(15), your_review: review, backports: [] };
  await shown({ ...view, pull_requests: [merged] });

  const words = [...document.querySelectorAll(".words")].map((line) => line.textContent);
  expect(words).toContain("Merged · CI passed · Stale review");
  expect(screen.getByText("Stale review").title).toBe("Changed since your Review: 1 file\nLib/ast.py");
});

/** The row above the tree, which counts its PRs by state. */
const countRow = () => screen.getByRole("list", { name: "PR counts" });

/** Each entry of the row as a screen reader reads it: without what is hidden from one. */
const counts = () =>
  within(countRow())
    .getAllByRole("listitem")
    .map((entry) => {
      const copy = entry.cloneNode(true) as HTMLElement;
      for (const hidden of copy.querySelectorAll("[aria-hidden='true']")) hidden.remove();
      return copy.textContent.trim();
    });

it("counts the PRs of each state in a row between the heading and the tree, Backports included", async () => {
  await shown(view);

  const heading = screen.getByRole("heading", { level: 3, name: /^Origin PRs/ });
  expect(heading.textContent).toBe("Origin PRs");
  expect(counts()).toEqual(["Open, 2", "Draft, 0", "Merged, 3", "Closed, 0", "Needs attention, 0"]);
  const tree = screen.getByRole("list", { name: "PRs" });
  expect(heading.compareDocumentPosition(countRow()) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(countRow().compareDocumentPosition(tree) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
});

it("counts each PR under the state its icon shows: an open draft as Draft, a merged one as Merged", async () => {
  const draft: TreeEntry = { ...opened, is_draft: true };
  const closed: TreeEntry = { ...orphan, state: "CLOSED" };
  await shown({ ...view, pull_requests: [draft, closed, { ...orphan, number: 15, is_draft: true }] });

  expect(counts()).toEqual(["Open, 0", "Draft, 1", "Merged, 1", "Closed, 1", "Needs attention, 0"]);
});

it("mutes each count at 0, and keeps it in its place", async () => {
  await shown({ ...view, needs_attention: [13] });

  const muted = within(countRow())
    .getAllByRole("listitem")
    .map((entry) => entry.classList.contains("none"));
  expect(muted).toEqual([false, true, false, true, false]);
  cleanup();

  await shown(view);
  expect(within(countRow()).getAllByRole("listitem")[4]?.classList.contains("none")).toBe(true);
});

it("shows each state's icon in the row, hidden from a screen reader, and no legend under the tree", async () => {
  await shown(view);

  const icons = within(countRow()).getAllByRole("img", { hidden: true });
  expect(icons.map((icon) => icon.getAttribute("title"))).toEqual([
    "Open PR",
    "Draft PR",
    "Merged PR",
    "Closed PR",
  ]);
  expect(icons.every((icon) => icon.parentElement?.getAttribute("aria-hidden") === "true")).toBe(true);
  expect(screen.getAllByText("Needs attention", { exact: false })).toHaveLength(1);
});

it("says on screen what the bold means, but not to a screen reader", async () => {
  await shown(view);

  const attention = within(countRow()).getAllByRole("listitem").at(-1);
  expect(attention?.textContent).toBe("Bold: Needs attention, 0");
  expect(counts().at(-1)).toBe("Needs attention, 0");
});

it("starts each PR's line with its branch and ends it with its author", async () => {
  await shown({ ...view, pull_requests: [opened, { ...orphan, author: null }] });

  const lines = within(screen.getByRole("list", { name: "PRs" }))
    .getAllByRole("listitem")
    .map((item) => item.firstElementChild?.textContent?.trim());
  expect(lines).toEqual([
    "main #13 gh-7: Fix it some-author Open · CI passed",
    "3.12 #14 gh-7: Fix it deleted user Merged · CI passed · Reviewed",
  ]);
});

it("shows in bold each PR and Backport that Needs attention, and only those", async () => {
  await shown({ ...view, needs_attention: [12, 13] });

  const bold = (name: string) => screen.getByRole("button", { name }).classList.contains("attention");

  expect(bold("#13 gh-7: Fix it")).toBe(true);
  expect(bold("3.13 Open")).toBe(true);
  expect(bold("#10 gh-7: Fix it")).toBe(false);
  expect(bold("3.14 Merged")).toBe(false);
  expect(counts().at(-1)).toBe("Needs attention, 2");
});

/** The Issue with two Origin PRs that merged with their Backport, three PRs in all, folded away. */
const withMerged: IssueView = {
  ...view,
  merged: [
    {
      kind: "pr",
      ...row(20),
      title: "gh-7: First fix",
      backports: [{ ...row(21), target_branch: "3.14", backport: "bot" }],
    },
    { kind: "pr", ...row(22), title: "gh-7: Second fix", backports: [] },
  ],
  merged_count: 3,
};

it("counts the merged PRs folded away, and gives an Issue with only those its row", async () => {
  await shown(withMerged);
  expect(counts()).toEqual(["Open, 2", "Draft, 0", "Merged, 6", "Closed, 0", "Needs attention, 0"]);
  cleanup();

  await shown({ ...withMerged, pull_requests: [] });
  expect(counts()).toEqual(["Open, 0", "Draft, 0", "Merged, 3", "Closed, 0", "Needs attention, 0"]);
});

it("folds the fully merged PRs into one line that unfolds and folds them again", async () => {
  await shown(withMerged);

  const line = screen.getByRole("button", { name: "Show 3 merged PRs" });
  expect(line.getAttribute("aria-expanded")).toBe("false");
  expect(screen.queryByRole("list", { name: "Merged PRs" })).toBeNull();

  await fireEvent.click(line);
  const merged = screen.getByRole("list", { name: "Merged PRs" });
  expect(within(merged).getByRole("button", { name: "#20 gh-7: First fix" })).toBeTruthy();
  expect(within(merged).getByText(/Backports:/).textContent).toContain("3.14 Merged");
  expect(line.textContent?.trim()).toBe("Hide 3 merged PRs");
  expect(line.getAttribute("aria-expanded")).toBe("true");

  await fireEvent.click(line);
  expect(screen.queryByRole("list", { name: "Merged PRs" })).toBeNull();
  expect(line.textContent?.trim()).toBe("Show 3 merged PRs");
});

it("shows only the line for an Issue whose PRs have all merged, and names one PR as one", async () => {
  await shown({ ...withMerged, pull_requests: [], merged: withMerged.merged.slice(1), merged_count: 1 });

  expect(screen.queryByRole("list", { name: "PRs" })).toBeNull();
  expect(screen.getByRole("button", { name: "Show 1 merged PR" })).toBeTruthy();
});

it("leaves the line out when nothing has fully merged", async () => {
  await shown(view);

  expect(screen.queryByRole("button", { name: /merged PR/ })).toBeNull();
});

it("marks the Issue, each PR in its tree and each Backport with the icon of its state", async () => {
  await shown({ ...view, state: "CLOSED" });

  const heading = screen.getByRole("heading", { level: 2 });
  const tree = screen.getByRole("list", { name: "PRs" });
  const icons = within(tree)
    .getAllByRole("img")
    .map((icon) => icon.getAttribute("title"));

  expect(heading.querySelector("[role=img]")?.getAttribute("title")).toBe("Closed issue");
  expect(icons).toEqual(["Merged PR", "Merged PR", "Open PR", "Open PR", "Merged PR"]);
});

it("leaves the icon out for an Issue Tsugiki stored before it kept states", async () => {
  await shown({ ...view, state: null });

  expect(within(screen.getByRole("heading", { level: 2 })).queryByRole("img")).toBeNull();
});

it("opens the title on GitHub", async () => {
  await shown(view);

  await fireEvent.click(screen.getByRole("button", { name: "#7 It crashes" }));

  expect(core.openOnGithub).toHaveBeenCalledExactlyOnceWith("python/cpython", { kind: "issue", number: 7 });
});

it("opens a PR row and a Backport in the PR view", async () => {
  const onopenpr = vi.fn();
  await shown(view, onopenpr);

  await fireEvent.click(screen.getByRole("button", { name: "#10 gh-7: Fix it" }));
  await fireEvent.click(screen.getByRole("button", { name: "3.13 Open" }));
  await fireEvent.click(screen.getByRole("button", { name: "#14 gh-7: Fix it" }));

  expect(onopenpr.mock.calls).toEqual([[10], [12], [14]]);
  expect(core.openOnGithub).not.toHaveBeenCalled();
});

it("sends a link in a comment to the browser, and says if that fails", async () => {
  core.openLink.mockResolvedValue(refused("Tsugiki couldn't open the system browser."));
  await shown(view);

  await fireEvent.click(screen.getByRole("link", { name: "A link" }));

  expect(core.openLink).toHaveBeenCalledExactlyOnceWith("https://github.com/python/cpython/issues/1");
  expect((await screen.findByRole("alert")).textContent).toContain(
    "Tsugiki couldn't open the system browser.",
  );
});

it("sends a link in the description to the browser", async () => {
  await shown({
    ...view,
    content: content('<a href="https://github.com/">Home</a>', 0),
  });

  await fireEvent.click(screen.getByRole("link", { name: "Home" }));

  expect(core.openLink).toHaveBeenCalledExactlyOnceWith("https://github.com/");
});

it("shows the tree before Tsugiki has read what the Issue says", async () => {
  await shown({ ...view, content: null, author: null, assignees: ["some-assignee"], pull_requests: [] });

  expect(screen.getByText(/hasn't read what this Issue says/)).toBeTruthy();
  expect(authorLine().line.textContent).toBe("deleted user · assigned to some-assignee");
  expect(screen.queryByRole("list")).toBeNull();
});

it("says so for an Issue Tsugiki doesn't hold", async () => {
  await shown(null);

  expect(screen.getByText("Tsugiki doesn't hold Issue #7.")).toBeTruthy();
});

it.each([
  ["no_token", "Tsugiki can't ask GitHub what this Issue says without a token. The status bar says why."],
  ["waits_on_github", "What this Issue says comes once GitHub answers."],
  ["not_on_github", "GitHub doesn't have this Issue, or your token can't see it."],
  ["other", "Tsugiki couldn't read what this Issue says from GitHub. tsugiki.log says why."],
] as const)("says why it hasn't read what the Issue says: %s", async (why, words) => {
  const state = await shown({ ...view, content: null });

  state.failedRead = why;

  await vi.waitFor(() => expect(screen.getByText(words)).toBeTruthy());
  expect(screen.queryByText(/hasn't read what this Issue says/)).toBeNull();
  expect(screen.getByRole("list", { name: "PRs" })).toBeTruthy();
});

it.each([
  [
    "no_token",
    "Tsugiki doesn't hold Issue #7, and can't ask GitHub for it without a token. The status bar says why.",
  ],
  ["waits_on_github", "Tsugiki doesn't hold Issue #7. It comes once GitHub answers."],
  ["not_on_github", "GitHub doesn't have Issue #7, or your token can't see it."],
  ["other", "Tsugiki doesn't hold Issue #7, and couldn't read it from GitHub. tsugiki.log says why."],
] as const)("says why it doesn't hold the Issue: %s", async (why, words) => {
  const state = await shown(null);

  state.failedRead = why;

  await vi.waitFor(() => expect(screen.getByText(words)).toBeTruthy());
  expect(screen.queryByText("Tsugiki doesn't hold Issue #7.")).toBeNull();
});

it("shows what the Issue says once a later read saves it", async () => {
  const state = await shown({ ...view, content: null });
  state.failedRead = "waits_on_github";

  state.view = view;

  await vi.waitFor(() => expect(screen.getByText("The description")).toBeTruthy());
  expect(screen.queryByText("What this Issue says comes once GitHub answers.")).toBeNull();
});

// jsdom doesn't keep `scrollTop`, so `e2e/issue-view.spec.ts` checks that the pane comes back there.
it("keeps how far down the user scrolled its pane", async () => {
  const state = await shown(view);
  const pane = screen.getByRole("region", { name: "Issue view" });
  Object.defineProperty(pane, "scrollTop", { value: 300 });

  await fireEvent.scroll(pane);

  expect(state.scroll.top).toBe(300);
});

it("keeps the saved scroll position while the Issue is unavailable", async () => {
  const state = await shown(null);
  state.scroll = { top: 300 };

  await fireEvent.scroll(screen.getByRole("region", { name: "Issue view" }));

  expect(state.scroll.top).toBe(300);
});

it("says why it can't show the Issue", async () => {
  core.issue.mockResolvedValue(refused("no database"));
  const state = new IssueViewState("python/cpython", 7);
  await state.load();
  render(IssueDetail, {
    repository: "python/cpython",
    issue: state,
    now: NOW,
    onopenpr: vi.fn(),
    onmark: vi.fn(),
    onarchive: vi.fn(),
    onmute: vi.fn(),
    onmuteauthor: vi.fn(),
    onpin: vi.fn(),
  });
  state.stop();

  expect(screen.getByRole("alert").textContent).toContain("Tsugiki can't show this Issue: no database");
});

it("says atop the view why a Repository is Read-only, with a link for the user's choice, and nothing otherwise", async () => {
  core.issue.mockResolvedValue(ok(null));
  const state = new IssueViewState("python/cpython", 7);
  await state.load();
  const props = {
    repository: "python/cpython",
    issue: state,
    now: NOW,
    onopenpr: vi.fn(),
    onmark: vi.fn(),
    onarchive: vi.fn(),
    onmute: vi.fn(),
    onmuteauthor: vi.fn(),
    onpin: vi.fn(),
  };
  const words = "Read-only: your token can't write to python/cpython";
  const { rerender } = render(IssueDetail, {
    ...props,
    repositoryState: { read_only: ["token"], connection: "online" },
  });
  state.stop();

  const pane = screen.getByRole("region", { name: "Issue view" });
  expect(pane.querySelector("p")?.textContent).toBe(words);
  expect(within(pane.querySelector("p") ?? pane).queryByRole("button")).toBeNull();
  await rerender({ ...props, repositoryState: { read_only: [], connection: "offline" } });
  expect(screen.queryByText(words)).toBeNull();

  // The user's choice links to the Repository's page in Settings, which switches it.
  await rerender({ ...props, repositoryState: { read_only: ["chosen"], connection: "online" } });
  const chosen = pane.querySelector("p");
  expect(chosen?.textContent).toBe("Read-only: you chose it in this Repository's settings");
  await fireEvent.click(within(pane).getByRole("button", { name: "this Repository's settings" }));
  expect(settingsAsk.take()).toEqual({ repository: "python/cpython" });
});

/** An Issue view whose item the viewer may edit, with the raw description `body`. */
const editableView = (body: string): IssueView => ({
  ...view,
  content: { ...view.content!, body, can_edit: true },
});

it("offers Edit beside the title only when the viewer may edit the Issue, and saves the new title", async () => {
  core.updateItem.mockResolvedValue(ok("2026-11-04T10:00:00Z"));
  core.saveUnsentText.mockResolvedValue(done);
  await shown(editableView("The raw description"));

  expect(screen.queryByRole("form", { name: "Edit title" })).toBeNull();
  const heading = screen.getByRole("heading", { level: 2 });
  await fireEvent.click(within(heading).getByRole("button", { name: "Edit" }));

  const form = await screen.findByRole("form", { name: "Edit title" });
  const box = within(form).getByRole("textbox", { name: "Title" }) as HTMLInputElement;
  expect(box.type).toBe("text");
  expect(box.value).toBe("It crashes");
  await fireEvent.input(box, { target: { value: "It crashes on Tuesdays" } });
  // Typing hands the saved text to the pane as it goes.
  const description = within(form).getByRole("textbox", { name: "Description" }) as HTMLTextAreaElement;
  await fireEvent.input(description, { target: { value: "A new description" } });
  await fireEvent.blur(description);
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));

  await waitFor(() =>
    expect(core.updateItem).toHaveBeenCalledWith(
      {
        repository: "python/cpython",
        number: 7,
        original_title: "It crashes",
        original_body: "The raw description",
        title: "It crashes on Tuesdays",
        body: "A new description",
        title_revision: 2,
        body_revision: 2,
      },
      expect.anything(),
    ),
  );
});

it("offers Edit beside the description, and saves Unsent text through the pane as it is typed", async () => {
  core.updateItem.mockResolvedValue(ok("2026-11-04T10:00:00Z"));
  core.saveUnsentText.mockResolvedValue(done);
  await shown(editableView("The raw description"));

  const heading = screen.getByRole("heading", { name: "Description Edit" });
  await fireEvent.click(within(heading).getByRole("button", { name: "Edit" }));

  const form = await screen.findByRole("form", { name: "Edit description" });
  const box = within(form).getByRole("textbox", { name: "Description" }) as HTMLTextAreaElement;
  expect(box.value).toBe("The raw description");
  await fireEvent.input(box, { target: { value: "A new description" } });
  const title = within(form).getByRole("textbox", { name: "Title" }) as HTMLInputElement;
  await fireEvent.input(title, { target: { value: "It crashes on Tuesdays" } });
  await fireEvent.click(within(form).getByRole("button", { name: "Save" }));

  await waitFor(() =>
    expect(core.updateItem).toHaveBeenCalledWith(
      {
        repository: "python/cpython",
        number: 7,
        original_title: "It crashes",
        original_body: "The raw description",
        title: "It crashes on Tuesdays",
        body: "A new description",
        title_revision: 2,
        body_revision: 2,
      },
      expect.anything(),
    ),
  );
});

it("keeps the title edit open, over an empty description, when a refresh brings no content", async () => {
  core.updateItem.mockResolvedValue(ok("2026-11-04T10:00:00Z"));
  core.saveUnsentText.mockResolvedValue(done);
  const state = await shown(editableView("The raw description"));

  const heading = screen.getByRole("heading", { level: 2 });
  await fireEvent.click(within(heading).getByRole("button", { name: "Edit" }));
  const form = await screen.findByRole("form", { name: "Edit title" });
  expect(within(form).getByRole("textbox", { name: "Title" })).toBeTruthy();

  // A refresh that holds no content yet keeps the composer, reading the description as empty.
  core.issue.mockResolvedValue(ok({ ...editableView(""), content: null }));
  await state.open();
  await waitFor(() => expect(state.view?.content).toBeNull());
  expect(await screen.findByRole("form", { name: "Edit title" })).toBeTruthy();
});

it("offers no title Edit on an Issue another author opened that the viewer may not edit", async () => {
  await shown(view);

  const heading = screen.getByRole("heading", { level: 2 });
  expect(within(heading).queryByRole("button", { name: "Edit" })).toBeNull();
});

it("keeps Save disabled with a reason while the title is empty, and saves Unsent text offline", async () => {
  core.saveUnsentText.mockResolvedValue(done);
  const state = new IssueViewState("python/cpython", 7);
  core.issue.mockResolvedValue(ok(editableView("The raw description")));
  await state.load();
  const { rerender } = render(IssueDetail, {
    repository: "python/cpython",
    issue: state,
    now: NOW,
    onopenpr: vi.fn(),
    onmark: vi.fn(),
    onarchive: vi.fn(),
    onmute: vi.fn(),
    onmuteauthor: vi.fn(),
    onpin: vi.fn(),
    repositoryState: { read_only: [], connection: "offline" },
  });
  state.stop();

  await fireEvent.click(
    within(screen.getByRole("heading", { level: 2 })).getByRole("button", { name: "Edit" }),
  );
  const form = await screen.findByRole("form", { name: "Edit title" });
  const box = within(form).getByRole("textbox", { name: "Title" }) as HTMLInputElement;
  expect(within(form).getByText("Offline · send it once the connection is back")).toBeTruthy();
  expect(within(form).getByRole("button", { name: "Save" })).toHaveProperty("disabled", true);

  await rerender({
    repository: "python/cpython",
    issue: state,
    now: NOW,
    onopenpr: vi.fn(),
    onmark: vi.fn(),
    onarchive: vi.fn(),
    onmute: vi.fn(),
    onmuteauthor: vi.fn(),
    onpin: vi.fn(),
    repositoryState: { read_only: [], connection: "online" },
  } as never);
  await fireEvent.input(box, { target: { value: "   " } });
  await fireEvent.blur(box);
  expect(within(form).getByText("Write a title before saving.")).toBeTruthy();
  expect(within(form).getByRole("button", { name: "Save" })).toHaveProperty("disabled", true);
  expect(core.updateItem).not.toHaveBeenCalled();
});

it("shows no title or description Edit on a Read-only Repository, and opens saved text with Copy and Discard", async () => {
  core.saveUnsentText.mockResolvedValue(done);
  const state = new IssueViewState("python/cpython", 7);
  core.issue.mockResolvedValue(
    ok({
      ...editableView("The raw description"),
      unsent_title: {
        revision: 1,
        state: { kind: "draft", body: "Saved title", not_sent: false, needs_placement: false },
      },
    }),
  );
  await state.load();
  render(IssueDetail, {
    repository: "python/cpython",
    issue: state,
    now: NOW,
    onopenpr: vi.fn(),
    onmark: vi.fn(),
    onarchive: vi.fn(),
    onmute: vi.fn(),
    onmuteauthor: vi.fn(),
    onpin: vi.fn(),
    repositoryState: { read_only: ["token"], connection: "online" },
  });
  state.stop();

  const heading = screen.getByRole("heading", { level: 2 });
  await fireEvent.click(within(heading).getByRole("button", { name: "Edit" }));
  const form = await screen.findByRole("form", { name: "Edit title" });
  const box = within(form).getByRole("textbox", { name: "Title" }) as HTMLInputElement;
  expect(box.value).toBe("Saved title");
  expect(box.readOnly).toBe(true);
  expect(screen.getByRole("button", { name: "Copy and open on GitHub" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Discard" })).toBeTruthy();

  // The read-only fields reject input and keep what they hold.
  const description = within(form).getByRole("textbox", { name: "Description" }) as HTMLTextAreaElement;
  await fireEvent.input(box, { target: { value: "Typed over" } });
  expect(box.value).toBe("Saved title");
  await fireEvent.input(description, { target: { value: "Typed over" } });
  expect(description.value).toBe("The raw description");
});

it("links the title to GitHub on a Read-only Repository with no saved edit text", async () => {
  core.saveUnsentText.mockResolvedValue(done);
  const state = new IssueViewState("python/cpython", 7);
  core.issue.mockResolvedValue(ok(editableView("The raw description")));
  await state.load();
  render(IssueDetail, {
    repository: "python/cpython",
    issue: state,
    now: NOW,
    onopenpr: vi.fn(),
    onmark: vi.fn(),
    onarchive: vi.fn(),
    onmute: vi.fn(),
    onmuteauthor: vi.fn(),
    onpin: vi.fn(),
    repositoryState: { read_only: ["token"], connection: "online" },
  });
  state.stop();

  const heading = screen.getByRole("heading", { level: 2 });
  expect(within(heading).queryByRole("button", { name: "Edit" })).toBeNull();
  const link = within(heading).getByRole("button", { name: "Open on GitHub to edit" });
  await fireEvent.click(link);
  expect(core.openOnGithub).toHaveBeenCalledWith("python/cpython", { kind: "issue", number: 7 });
});

it("shows an accessible merge-conflicts warning on open PR tree rows and folded backports only", async () => {
  const conflictingView: IssueView = {
    ...view,
    pull_requests: [
      {
        kind: "pr",
        ...row(10),
        state: "OPEN",
        is_draft: true,
        merge_conflicts: true,
        backports: [
          { ...row(11), state: "MERGED", target_branch: "3.14", backport: "bot", merge_conflicts: true },
          { ...row(12), state: "OPEN", target_branch: "3.13", backport: "manual", merge_conflicts: true },
        ],
      },
      {
        kind: "pr",
        ...row(13),
        state: "CLOSED",
        merge_conflicts: true,
        backports: [],
      },
      {
        kind: "backport",
        ...row(14),
        state: "OPEN",
        target_branch: "3.12",
        backport: "manual",
        merge_conflicts: true,
      },
    ],
  };

  await shown(conflictingView);

  // Open draft Origin PR (#10), open folded Backport (#12), and open orphan Backport (#14) each show it;
  // merged folded Backport (#11) and closed PR (#13) hide it.
  const warnings = screen.getAllByRole("note", { name: "Merge conflicts" });
  expect(warnings).toHaveLength(3);
  for (const warning of warnings) {
    expect(warning.textContent).toBe("Merge conflicts");
  }
});
