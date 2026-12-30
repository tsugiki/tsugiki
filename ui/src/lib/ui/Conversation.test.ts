import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { afterEach, expect, it, vi } from "vitest";
import type { IssueContent, IssueEvent } from "$lib/state/issue-view.svelte";
import {
  setThreadResolution,
  updateItem,
  updatePostedComment,
  updateSubmittedComment,
} from "$lib/state/item-write";
import type { PrFilesState } from "$lib/state/pr-files.svelte";
import type { RepositoryState } from "$lib/state/repository-state.svelte";
import type { SavedUnsent } from "$lib/state/item-write";
import type { PullRequestContent, Review } from "$lib/state/pr-view.svelte";
import { openOnGitHub } from "$lib/state/browser";
import {
  conversationThread,
  done,
  ok,
  ownOpeningComment,
  refused,
  reviewOf,
  reviewedThread,
  saved,
} from "$lib/testing/fixtures";
import { openOnGitHubFrom } from "$lib/testing/helpers";
import Conversation from "./Conversation.svelte";
import { stampOf } from "./time";

vi.mock("$lib/state/browser", () => ({ openOnGitHub: vi.fn() }));

vi.mock("$lib/state/item-write", async (importOriginal) => {
  const actual = await importOriginal<typeof import("$lib/state/item-write")>();
  return {
    ...actual,
    setThreadResolution: vi.fn(),
    updatePostedComment: vi.fn(),
    updateSubmittedComment: vi.fn(),
    updateItem: vi.fn(),
    saveUnsentText: vi.fn(),
  };
});

const resolve = vi.mocked(setThreadResolution);
const updatePosted = vi.mocked(updatePostedComment);
const updateSubmitted = vi.mocked(updateSubmittedComment);
const updateItemMock = vi.mocked(updateItem);
const saveUnsent = vi.mocked(
  (await import("$lib/state/item-write"))
    .saveUnsentText as typeof import("$lib/state/item-write").saveUnsentText,
);

afterEach(() => cleanup());

const NOW = new Date("2026-11-04T12:00:00Z");

/** A thread line of this file's Reviews: the shared place, with the words this file reads. */
const thread = (changes: Parameters<typeof conversationThread>[0] = {}) =>
  conversationThread({
    ...(changes.opening === undefined
      ? { opening: { kind: "words", words: "Why not a set?" } as const }
      : {}),
    ...changes,
  });

/** A Review of this file: the shared one, with no threads unless `changes` says otherwise. */
const review = (changes: Partial<Review> = {}) => reviewOf(changes);

const reviewed = (reviews: Review[], changes: Partial<PullRequestContent> = {}): PullRequestContent => ({
  body: "The description",
  can_edit: false,
  body_html: "<p>The description</p>",
  comments: [],
  earlier_comments: 0,
  events: [],
  earlier_events: 0,
  opened_at: null,
  reviews,
  earlier_reviews: 0,
  ...changes,
});

const shown = (content: IssueContent | PullRequestContent, onthread?: (id: string) => void) => {
  const onlink = vi.fn();
  const props = { content, now: NOW, onlink };
  const { container } = render(Conversation, onthread === undefined ? props : { ...props, onthread });
  return container;
};

/** Each block's first line, top to bottom. */
const blocks = (container: HTMLElement) =>
  [...container.querySelectorAll("article > header")].map((line) => line.textContent.trim());

it("heads the description, and says when there is none", () => {
  const container = shown(reviewed([]));
  expect(screen.getByRole("heading", { name: "Description" })).toBeTruthy();
  expect(container.querySelector(".post")?.textContent.trim()).toBe("The description");
  cleanup();

  shown(reviewed([], { body_html: "" }));
  expect(screen.getByText("No description.")).toBeTruthy();
});

it("gives a comment's and a Review's time the date and time in a tooltip", () => {
  const container = shown(
    reviewed([review({})], {
      comments: [
        {
          id: 1,
          author: "some-author",
          created_at: "2026-11-04T09:00:00Z",
          body_html: "<p>Hi</p>",
          body: "Hi",
          hidden: null,
        },
      ],
    }),
  );

  const times = [...container.querySelectorAll(".muted")].map((muted) => [
    muted.textContent,
    muted.getAttribute("title"),
  ]);
  expect(times).toEqual([
    [" · 3h ago", stampOf("2026-11-04T09:00:00Z")],
    [" at 0123abc · 2h ago", stampOf("2026-11-04T10:00:00Z")],
  ]);
});

it("fills the Inbox's search box from a Review's author, and does nothing unless the page listens", async () => {
  const content = reviewed([review({ author: "review-author" })], {
    comments: [
      {
        id: 1,
        author: "comment-author",
        created_at: "2026-11-04T09:00:00Z",
        body_html: "<p>Hi</p>",
        body: "Hi",
        hidden: null,
      },
    ],
  });
  const onperson = vi.fn();
  const first = render(Conversation, { content, now: NOW, onlink: vi.fn(), onperson });

  await fireEvent.click(within(first.container).getByRole("button", { name: "review-author" }));
  expect(onperson).toHaveBeenCalledExactlyOnceWith("review-author");
  first.unmount();

  render(Conversation, { content, now: NOW, onlink: vi.fn() });
  await fireEvent.click(screen.getByRole("button", { name: "comment-author" }));
});

it("puts a Review's state in a chip, green for an approval and red for changes requested", () => {
  const container = shown(reviewed([review({ state: "APPROVED" }), review({ state: "CHANGES_REQUESTED" })]));

  const chips = [...container.querySelectorAll(".chip")];
  expect(
    chips.map((chip) => [
      chip.textContent,
      chip.classList.contains(chip.textContent === "approved" ? "approved" : "changes_requested"),
    ]),
  ).toEqual([
    ["approved", true],
    ["requested changes", true],
  ]);
});

it("shows each Review as a block in time order among the comments, with a line for each thread", () => {
  const container = shown(
    reviewed(
      [
        review({
          author: "other-reviewer",
          state: "CHANGES_REQUESTED",
          submitted_at: "2026-11-04T11:00:00Z",
          body_html: "<p>A few notes</p>",
          threads: [
            thread({ replies: 2, resolution: "resolved" }),
            thread({
              path: "Lib/test/test_ast.py",
              subject: { kind: "file" },
              replies: 1,
              anchor: "outdated",
            }),
          ],
        }),
        review({
          submitted_at: "2026-11-04T09:00:00Z",
          threads: [thread({ subject: { kind: "line", side: "LEFT", line: 30, original: 28, start: null } })],
        }),
      ],
      {
        comments: [
          {
            id: 1,
            author: "pr-author",
            created_at: "2026-11-04T10:00:00Z",
            body_html: "<p>Done</p>",
            body: "Done",
            hidden: null,
          },
        ],
      },
    ),
  );

  expect(blocks(container)).toEqual([
    "some-reviewer reviewed at 0123abc · 3h ago",
    "pr-author · 2h ago",
    "other-reviewer requested changes at 0123abc · 1h ago",
  ]);
  expect(screen.getByText("A few notes").tagName).toBe("P");
  const lines = screen.getAllByRole("listitem").map((line) => line.textContent.replace(/\s+/g, " ").trim());
  expect(lines).toEqual([
    "Lib/ast.py:30 Why not a set?",
    "Lib/ast.py:12 Why not a set? 2 replies Resolved",
    "Lib/test/test_ast.py Why not a set? 1 reply Outdated",
  ]);
});

it("opens a thread from its place, for a PR", async () => {
  const onthread = vi.fn();
  shown(reviewed([review({ threads: [thread({ id: "T7" })] })]), onthread);

  await fireEvent.click(screen.getByRole("button", { name: "Lib/ast.py:12" }));

  expect(onthread).toHaveBeenCalledExactlyOnceWith("T7");
});

it("links every thread to Files, an Outdated one and one on the whole file too", () => {
  const moved = { kind: "line", side: "RIGHT", line: null, original: 7, start: null } as const;
  const container = shown(
    reviewed([
      review({
        threads: [
          thread({ anchor: "outdated", subject: moved }),
          thread({ subject: moved }),
          thread({ subject: { kind: "file" } }),
          thread({ subject: { kind: "line", side: "RIGHT", line: null, original: null, start: null } }),
        ],
      }),
    ]),
    vi.fn(),
  );

  expect([...container.querySelectorAll("button.place")].map((place) => place.textContent)).toEqual([
    "Lib/ast.py:7",
    "Lib/ast.py:7",
    "Lib/ast.py",
    "Lib/ast.py",
  ]);
});

it("shows a Review with no body and no threads as one line", () => {
  const container = shown(
    reviewed([review({ state: "APPROVED", commit: null, author: null }), review({ state: "DISMISSED" })]),
  );

  expect(blocks(container)).toEqual([]);
  const lines = [...container.querySelectorAll("p.review")].map((line) => line.textContent.trim());
  expect(lines).toEqual([
    "deleted user approved · 2h ago",
    "some-reviewer reviewed at 0123abc, since dismissed · 2h ago",
  ]);
});

it("says a dismissed Review was dismissed when GitHub no longer has its commit", () => {
  const container = shown(reviewed([review({ state: "DISMISSED", commit: null })]));

  expect(container.querySelector("p.review")?.textContent.trim()).toBe(
    "some-reviewer reviewed, since dismissed · 2h ago",
  );
});

it("folds a hidden comment or Review to its reason, and shows it on a click", async () => {
  shown(
    reviewed(
      [
        review({
          body_html: "<p>Buy now</p>",
          hidden: "spam",
          threads: [thread({ opening: { kind: "hidden", reason: "abuse" } })],
        }),
      ],
      {
        comments: [
          {
            id: 2,
            author: "some-author",
            created_at: "2026-11-04T11:00:00Z",
            body_html: "<p>Unrelated</p>",
            body: "Unrelated",
            hidden: "off_topic",
          },
          {
            id: 3,
            author: "other-author",
            created_at: "2026-11-04T11:30:00Z",
            body_html: "<p>Who knows</p>",
            body: "Who knows",
            hidden: "unstated",
          },
        ],
      },
    ),
  );

  expect(screen.queryByText("Buy now")).toBeNull();
  expect(screen.queryByText("Unrelated")).toBeNull();
  expect(screen.getByRole("listitem").textContent).toContain("Hidden as abuse");
  const offTopic = screen.getByRole("button", { name: "Hidden as off-topic" });
  expect(offTopic.getAttribute("aria-expanded")).toBe("false");

  await fireEvent.click(offTopic);

  expect(screen.getByText("Unrelated")).toBeTruthy();
  expect(offTopic.getAttribute("aria-expanded")).toBe("true");
  expect(screen.queryByText("Buy now")).toBeNull();

  await fireEvent.click(screen.getByRole("button", { name: "Hidden as spam" }));
  await fireEvent.click(screen.getByRole("button", { name: "Hidden" }));

  expect(screen.getByText("Buy now")).toBeTruthy();
  expect(screen.getByText("Who knows")).toBeTruthy();

  await fireEvent.click(offTopic);

  expect(screen.queryByText("Unrelated")).toBeNull();
});

it("says how many earlier comments only GitHub shows, and that it holds older Reviews", () => {
  shown(reviewed([review({ state: "APPROVED" })], { earlier_comments: 1, earlier_reviews: 3 }));

  expect(screen.getByText("1 earlier comment is on GitHub.")).toBeTruthy();
  // GitHub's count takes in the Reviews that only replied in threads, which it doesn't show.
  expect(screen.getByText("Older Reviews are on GitHub.")).toBeTruthy();
});

it("says nothing of Reviews for an Issue", () => {
  const container = shown({
    body: "",
    can_edit: false,
    body_html: "<p>It crashes</p>",
    comments: [],
    earlier_comments: 0,
    events: [],
    earlier_events: 0,
    opened_at: null,
  });

  expect(container.textContent).not.toContain("Review");
});

it("shows the events the Issue view draws among the comments, naming what each changes", () => {
  const container = shown({
    body: "",
    can_edit: false,
    body_html: "<p>It crashes</p>",
    comments: [
      {
        id: 1,
        author: "some-reviewer",
        created_at: "2026-11-04T09:00:00Z",
        body_html: "<p>Which build?</p>",
        body: "Which build?",
        hidden: null,
      },
    ],
    earlier_comments: 0,
    opened_at: null,
    earlier_events: 0,
    events: [
      {
        actor: "some-author",
        created_at: "2026-11-04T07:00:00Z",
        kind: "labeled",
        label: "type-bug",
      },
      {
        actor: "some-author",
        created_at: "2026-11-04T10:00:00Z",
        kind: "closed",
        completed: true,
      },
      {
        actor: "some-author",
        created_at: "2026-11-04T10:30:00Z",
        kind: "closed",
        completed: false,
      },
      {
        actor: "some-author",
        created_at: "2026-11-04T10:45:00Z",
        kind: "assigned",
        assignee: "some-assignee",
      },
      {
        actor: null,
        created_at: "2026-11-04T11:00:00Z",
        kind: "renamed",
        previous_title: "Old title",
      },
    ],
  });

  const lines = [...container.querySelectorAll(".event, article > header")].map((line) =>
    line.textContent.replace(/\s+/g, " ").trim(),
  );
  expect(lines).toEqual([
    "some-author added the type-bug label · 5h ago",
    "some-reviewer · 3h ago",
    "some-author closed this as completed · 2h ago",
    "some-author closed this as not planned · 1h ago",
    "some-author assigned some-assignee · 1h ago",
    'deleted user renamed this from "Old title" · 1h ago',
  ]);
  // Each event's own time keeps its date and time in the tooltip.
  expect(container.querySelector(".event .muted")?.getAttribute("title")).toBe(
    stampOf("2026-11-04T07:00:00Z"),
  );
});

it("opens a cross-reference, a hand link and a commit as any link does, with its address in the tooltip", async () => {
  const reference = (number: number, title: string, url: string) => ({
    repository: "python/cpython",
    number,
    title,
    url,
  });
  const onlink = vi.fn();
  render(Conversation, {
    now: NOW,
    onlink,
    content: {
      body: "",
      can_edit: false,
      body_html: "",
      comments: [],
      earlier_comments: 0,
      opened_at: null,
      earlier_events: 0,
      events: [
        {
          actor: "some-author",
          created_at: "2026-11-04T09:00:00Z",
          kind: "cross-referenced",
          reference: reference(12, "Fix it", "https://github.com/python/cpython/pull/12"),
        },
        {
          actor: "some-author",
          created_at: "2026-11-04T10:00:00Z",
          kind: "connected",
          reference: reference(13, "Link it", "https://github.com/python/cpython/pull/13"),
        },
        {
          actor: "some-author",
          created_at: "2026-11-04T11:00:00Z",
          kind: "referenced",
          commit: {
            sha: "0123abc",
            message: "Fix the crash",
            url: "https://github.com/python/cpython/commit/0123abcd",
          },
        },
      ],
    },
  });

  expect(
    [...document.querySelectorAll(".event")].map((line) => line.textContent.replace(/\s+/g, " ").trim()),
  ).toEqual([
    "some-author mentioned this in python/cpython#12 Fix it · 3h ago",
    "some-author connected this to python/cpython#13 Link it · 2h ago",
    "some-author added a commit that references this: 0123abc Fix the crash · 1h ago",
  ]);
  const links = screen.getAllByRole("link");
  expect(links.map((link) => [link.textContent, link.getAttribute("href")])).toEqual([
    ["python/cpython#12", "https://github.com/python/cpython/pull/12"],
    ["python/cpython#13", "https://github.com/python/cpython/pull/13"],
    ["0123abc", "https://github.com/python/cpython/commit/0123abcd"],
  ]);
  for (const link of links) {
    expect(link.getAttribute("title")).toBe(`Open in the browser: ${link.getAttribute("href") ?? ""}`);
  }

  await fireEvent.click(links[0]!);
  await fireEvent.click(links[2]!);

  expect(onlink).toHaveBeenNthCalledWith(1, "https://github.com/python/cpython/pull/12");
  expect(onlink).toHaveBeenNthCalledWith(2, "https://github.com/python/cpython/commit/0123abcd");
});

it("shows every event kind in its own words", () => {
  const reference = (number: number, title: string) => ({
    repository: "python/cpython",
    number,
    title,
    url: `https://github.com/python/cpython/pull/${String(number)}`,
  });
  const at = (hour: number, minute = 0) =>
    `2026-11-04T${String(hour).padStart(2, "0")}:${String(minute).padStart(2, "0")}:00Z`;
  const events: IssueEvent[] = [
    { actor: "some-author", created_at: at(0), kind: "cross-referenced", reference: reference(1, "One") },
    {
      actor: "some-author",
      created_at: at(1),
      kind: "referenced",
      commit: {
        sha: "abc1234",
        message: "Fix it",
        url: "https://github.com/python/cpython/commit/abc1234",
      },
    },
    { actor: "some-author", created_at: at(2), kind: "connected", reference: reference(3, "Three") },
    { actor: "some-author", created_at: at(3), kind: "disconnected", reference: reference(4, "Four") },
    { actor: "some-author", created_at: at(4), kind: "labeled", label: "type-bug" },
    { actor: "some-author", created_at: at(5), kind: "unlabeled", label: "type-bug" },
    { actor: "some-author", created_at: at(6), kind: "assigned", assignee: "some-assignee" },
    { actor: "some-author", created_at: at(7), kind: "assigned", assignee: null },
    { actor: "some-author", created_at: at(8), kind: "unassigned", assignee: "some-assignee" },
    { actor: "some-author", created_at: at(9), kind: "unassigned", assignee: null },
    { actor: "some-author", created_at: at(10), kind: "closed", completed: true },
    { actor: "some-author", created_at: at(10, 30), kind: "closed", completed: false },
    { actor: "some-author", created_at: at(11), kind: "reopened" },
    { actor: "some-author", created_at: at(11, 30), kind: "renamed", previous_title: "Old title" },
  ];
  const container = shown({
    body: "",
    can_edit: false,
    body_html: "",
    comments: [],
    earlier_comments: 0,
    opened_at: null,
    earlier_events: 0,
    events,
  });

  const lines = [...container.querySelectorAll(".event")].map((line) =>
    line.textContent.replace(/\s+/g, " ").trim(),
  );
  expect(lines).toEqual([
    "some-author mentioned this in python/cpython#1 One · 12h ago",
    "some-author added a commit that references this: abc1234 Fix it · 11h ago",
    "some-author connected this to python/cpython#3 Three · 10h ago",
    "some-author disconnected this from python/cpython#4 Four · 9h ago",
    "some-author added the type-bug label · 8h ago",
    "some-author removed the type-bug label · 7h ago",
    "some-author assigned some-assignee · 6h ago",
    "some-author assigned deleted user · 5h ago",
    "some-author unassigned some-assignee · 4h ago",
    "some-author unassigned deleted user · 3h ago",
    "some-author closed this as completed · 2h ago",
    "some-author closed this as not planned · 1h ago",
    "some-author reopened this · 1h ago",
    'some-author renamed this from "Old title" · 30m ago',
  ]);
});

it("follows an event's links on a middle click, and only with its button", async () => {
  const onlink = vi.fn();
  render(Conversation, {
    now: NOW,
    onlink,
    content: {
      body: "",
      can_edit: false,
      body_html: "",
      comments: [],
      earlier_comments: 0,
      opened_at: null,
      earlier_events: 0,
      events: [
        {
          actor: "some-author",
          created_at: "2026-11-04T09:00:00Z",
          kind: "cross-referenced",
          reference: {
            repository: "python/cpython",
            number: 12,
            title: "Fix it",
            url: "https://github.com/python/cpython/pull/12",
          },
        },
        {
          actor: "some-author",
          created_at: "2026-11-04T10:00:00Z",
          kind: "referenced",
          commit: {
            sha: "abc1234",
            message: "Fix it",
            url: "https://github.com/python/cpython/commit/abc1234",
          },
        },
      ],
    },
  });
  const [reference, commit] = screen.getAllByRole("link");
  const auxclick = (link: Element, button: number) => {
    link.dispatchEvent(new MouseEvent("auxclick", { bubbles: true, cancelable: true, button }));
  };
  // Another button's auxclick leaves the link alone.
  auxclick(reference!, 0);
  auxclick(commit!, 0);
  auxclick(reference!, 1);
  auxclick(commit!, 1);

  expect(onlink).toHaveBeenNthCalledWith(1, "https://github.com/python/cpython/pull/12");
  expect(onlink).toHaveBeenNthCalledWith(2, "https://github.com/python/cpython/commit/abc1234");
});

it("says how many earlier events only GitHub shows", () => {
  shown({
    body: "",
    can_edit: false,
    body_html: "",
    comments: [],
    earlier_comments: 0,
    opened_at: null,
    events: [],
    earlier_events: 2,
  });

  expect(screen.getByText("2 earlier events are on GitHub.")).toBeTruthy();
  cleanup();
  shown({
    body: "",
    can_edit: false,
    body_html: "",
    comments: [],
    earlier_comments: 0,
    opened_at: null,
    events: [],
    earlier_events: 1,
  });
  expect(screen.getByText("1 earlier event is on GitHub.")).toBeTruthy();
});

it("keeps a hidden comment open through a read that brings a newer comment", async () => {
  const offTopic = {
    id: 4,
    author: "some-author",
    created_at: "2026-11-04T10:00:00Z",
    body_html: "<p>Unrelated</p>",
    body: "Unrelated",
    hidden: "off_topic",
  } as const;
  const spam = {
    ...offTopic,
    id: 5,
    created_at: "2026-11-04T10:30:00Z",
    body_html: "<p>Buy now</p>",
    hidden: "spam",
  } as const;
  const onlink = vi.fn();
  const { rerender } = render(Conversation, {
    content: reviewed([], { comments: [offTopic, spam] }),
    now: NOW,
    onlink,
  });
  await fireEvent.click(screen.getByRole("button", { name: "Hidden as off-topic" }));

  // The window of recent comments moves on by one, so each comment takes the place of the one before.
  await rerender({
    content: reviewed([], { comments: [spam, { ...spam, created_at: "2026-11-04T11:00:00Z" }] }),
  });

  expect(screen.queryByText("Buy now")).toBeNull();
  await rerender({ content: reviewed([], { comments: [offTopic, spam] }) });
  expect(screen.getByText("Unrelated")).toBeTruthy();
});

const savedDraft = (body: string): SavedUnsent => ({
  revision: 1,
  state: { kind: "draft", body, not_sent: false },
});

const ownComment = {
  id: 1,
  author: "octocat",
  created_at: "2026-11-04T10:00:00Z",
  body_html: "<p>Old text</p>",
  body: "Old text",
  hidden: null,
  node: "IC_1",
} as const;

it("offers Edit on the viewer's own posted comment and saves the edit, and none on another author's", async () => {
  updatePosted.mockReset();
  updatePosted.mockResolvedValue(ok("2026-11-04T10:00:00Z"));
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);
  const notes = vi.fn();
  const content = reviewed([], {
    comments: [ownComment, { ...ownComment, id: 2, author: "some-reviewer", node: "IC_2" }],
  });
  render(Conversation, {
    content,
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "issue",
    viewer: "OctoCat",
    postedEditUnsent: () => undefined,
    notePostedEditUnsent: notes,
  });

  expect(screen.getAllByRole("button", { name: "Edit" })).toHaveLength(1);
  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));

  const box = screen.getByRole("textbox", { name: "Edit comment" });
  expect((box as HTMLTextAreaElement).value).toBe("Old text");
  await fireEvent.input(box, { target: { value: "New text" } });
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));

  await waitFor(() =>
    expect(updatePosted).toHaveBeenCalledWith(
      {
        repository: "owner/project",
        number: 11,
        comment: "IC_1",
        original_body: "Old text",
        body: "New text",
        revision: 2,
      },
      expect.any(Function),
    ),
  );
});

it("saves an untouched posted edit at revision 1", async () => {
  updatePosted.mockReset();
  updatePosted.mockResolvedValue(ok("2026-11-04T10:00:00Z"));
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);
  render(Conversation, {
    content: reviewed([], { comments: [ownComment] }),
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "issue",
    viewer: "octocat",
    postedEditUnsent: () => undefined,
    notePostedEditUnsent: vi.fn(),
  });

  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  const box = screen.getByRole("textbox", { name: "Edit comment" }) as HTMLTextAreaElement;
  expect(box.value).toBe("Old text");
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));

  await waitFor(() =>
    expect(updatePosted).toHaveBeenCalledWith(
      {
        repository: "owner/project",
        number: 11,
        comment: "IC_1",
        original_body: "Old text",
        body: "Old text",
        revision: 1,
      },
      expect.any(Function),
    ),
  );
});

it("keeps a posted edit open when Save is refused, and ignores other keys", async () => {
  updatePosted.mockReset();
  updatePosted.mockResolvedValue(refused("Turned down"));
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);
  render(Conversation, {
    content: reviewed([], { comments: [ownComment] }),
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "issue",
    viewer: "octocat",
    postedEditUnsent: () => undefined,
    notePostedEditUnsent: vi.fn(),
  });
  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  const box = screen.getByRole("textbox", { name: "Edit comment" }) as HTMLTextAreaElement;
  await fireEvent.input(box, { target: { value: "New text" } });
  await fireEvent.keyDown(box, { key: "a" });
  expect(updatePosted).not.toHaveBeenCalled();
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(updatePosted).toHaveBeenCalledOnce());
  await waitFor(() => expect(screen.getByText("Turned down")).toBeTruthy());
  expect(box.value).toBe("New text");
  expect(screen.getByRole("textbox", { name: "Edit comment" })).toBeTruthy();
});

it("names a posted comment changed elsewhere and keeps its edit open", async () => {
  const { rerender } = render(Conversation, {
    content: reviewed([], { comments: [ownComment] }),
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "issue",
    viewer: "octocat",
    postedEditUnsent: () => undefined,
    notePostedEditUnsent: vi.fn(),
  });
  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  const box = screen.getByRole("textbox", { name: "Edit comment" }) as HTMLTextAreaElement;
  await fireEvent.input(box, { target: { value: "My edit" } });

  await rerender({
    content: reviewed([], {
      comments: [{ ...ownComment, body: "Elsewhere", body_html: "<p>Elsewhere</p>" }],
    }),
  });

  expect(box.value).toBe("My edit");
  expect(screen.getByText(/has changed on GitHub since you opened it/)).toBeTruthy();
  expect(screen.getByRole("button", { name: "Save" })).toHaveProperty("disabled", true);
});

it("keeps a posted edit open above the Conversation when its comment goes away", async () => {
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);
  const notes = vi.fn();
  const { rerender } = render(Conversation, {
    content: reviewed([], { comments: [ownComment] }),
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "issue",
    viewer: "octocat",
    postedEditUnsent: () => undefined,
    notePostedEditUnsent: notes,
  });
  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  const box = screen.getByRole("textbox", { name: "Edit comment" }) as HTMLTextAreaElement;
  await fireEvent.input(box, { target: { value: "My edit" } });
  await fireEvent.blur(box);
  const draft = notes.mock.calls.at(-1)?.[1] as SavedUnsent;
  expect(draft.state.kind === "draft" && draft.state.body).toBe("My edit");

  await rerender({
    content: reviewed([], { comments: [] }),
    postedEditUnsent: () => draft,
  });

  const orphanBox = screen.getByRole("textbox", { name: "Edit comment" }) as HTMLTextAreaElement;
  expect(orphanBox.value).toBe("My edit");
  expect(screen.getByText(/no longer in the Conversation/)).toBeTruthy();
  expect(screen.getByRole("button", { name: "Save" })).toHaveProperty("disabled", true);
  expect(screen.getAllByRole("button", { name: "Discard" })).toHaveLength(1);
  await fireEvent.click(screen.getByRole("button", { name: "Discard" }));
  expect(screen.queryByRole("textbox", { name: "Edit comment" })).toBeNull();
});

it("opens a saved posted edit in a Read-only Repository, and links a comment with none to GitHub", async () => {
  const readOnly: RepositoryState = { read_only: ["token"], connection: "online" };
  const base = {
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "issue" as const,
    viewer: "octocat",
    repositoryState: readOnly,
    notePostedEditUnsent: vi.fn(),
  };
  const { unmount } = render(Conversation, {
    ...base,
    content: reviewed([], { comments: [ownComment] }),
    postedEditUnsent: () => undefined,
  });
  expect(screen.queryByRole("button", { name: "Edit" })).toBeNull();
  expect(screen.getByRole("button", { name: "Open on GitHub to edit" })).toBeTruthy();
  await fireEvent.click(screen.getByRole("button", { name: "Open on GitHub to edit" }));
  expect(vi.mocked(openOnGitHub)).toHaveBeenCalledExactlyOnceWith("owner/project", {
    kind: "issue",
    number: 11,
  });
  unmount();

  render(Conversation, {
    ...base,
    content: reviewed([], { comments: [ownComment] }),
    postedEditUnsent: (comment) => (comment === "IC_1" ? savedDraft("Saved edit") : undefined),
  });
  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  const box = screen.getByRole("textbox", { name: "Edit comment" }) as HTMLTextAreaElement;
  expect(box.value).toBe("Saved edit");
  expect(box.readOnly).toBe(true);
  expect(screen.getByRole("button", { name: "Copy and open on GitHub" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Discard" })).toBeTruthy();
});

it("opens a saved submitted edit in a Read-only Repository, and links a comment with none to GitHub", async () => {
  const readOnly: RepositoryState = { read_only: ["token"], connection: "online" };
  const shown = () => reviewed([reviewedThread(ownOpeningComment(), { words: "Why not a set?" })]);
  const files = fakeFiles(ownOpeningComment());
  const { unmount } = render(Conversation, {
    content: shown(),
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "pull_request",
    viewer: "octocat",
    repositoryState: readOnly,
    diff: files,
    submittedEditUnsent: () => undefined,
  });
  expect(screen.queryByRole("button", { name: "Edit" })).toBeNull();
  expect(screen.getByRole("button", { name: "Open on GitHub to edit" })).toBeTruthy();
  await fireEvent.click(screen.getByRole("button", { name: "Open on GitHub to edit" }));
  expect(vi.mocked(openOnGitHub)).toHaveBeenCalledExactlyOnceWith("owner/project", {
    kind: "pull_request",
    number: 11,
  });
  unmount();

  files.unsentSubmitted = () => savedDraft("Saved edit");
  render(Conversation, {
    content: shown(),
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "pull_request",
    viewer: "octocat",
    repositoryState: readOnly,
    diff: files,
    submittedEditUnsent: () => savedDraft("Saved edit"),
  });
  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  const form = await screen.findByRole("form", { name: "Edit comment" });
  const box = within(form).getByRole("textbox") as HTMLTextAreaElement;
  expect(box.value).toBe("Saved edit");
  expect(box.readOnly).toBe(true);
  expect(within(form).getByRole("button", { name: "Copy and open on GitHub" })).toBeTruthy();
  expect(within(form).getByRole("button", { name: "Discard" })).toBeTruthy();
});

it("saves a posted edit on Ctrl+Enter and closes it on Escape", async () => {
  updatePosted.mockReset();
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);
  let settle: (value: { status: "ok"; data: string }) => void = () => {};
  updatePosted.mockImplementation(
    () =>
      new Promise((resolve) => {
        settle = resolve;
      }),
  );
  render(Conversation, {
    content: reviewed([], { comments: [ownComment] }),
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "issue",
    viewer: "octocat",
    postedEditUnsent: () => undefined,
    notePostedEditUnsent: vi.fn(),
  });
  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  const box = screen.getByRole("textbox", { name: "Edit comment" }) as HTMLTextAreaElement;
  await fireEvent.input(box, { target: { value: "New text" } });
  await fireEvent.keyDown(box, { key: "Enter", metaKey: true });
  await waitFor(() => expect(updatePosted).toHaveBeenCalledOnce());

  // Escape while the send is in flight is ignored; the composer stays open.
  await fireEvent.keyDown(box, { key: "Escape" });
  expect(box.isConnected).toBe(true);

  settle(ok("2026-11-04T10:00:00Z"));
  await waitFor(() => expect(screen.queryByRole("textbox", { name: "Edit comment" })).toBeNull());

  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  const reopened = screen.getByRole("textbox", { name: "Edit comment" }) as HTMLTextAreaElement;
  await fireEvent.input(reopened, { target: { value: " typed again" } });
  await fireEvent.keyDown(reopened, { key: "Escape" });
  expect(screen.queryByRole("textbox", { name: "Edit comment" })).toBeNull();
});

it("keeps a posted edit editable offline, saving its Unsent text with Save disabled", async () => {
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);
  const notes = vi.fn();
  render(Conversation, {
    content: reviewed([], { comments: [ownComment] }),
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "issue",
    viewer: "octocat",
    repositoryState: { read_only: [], connection: "offline" },
    postedEditUnsent: () => undefined,
    notePostedEditUnsent: notes,
  });
  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  const box = screen.getByRole("textbox", { name: "Edit comment" }) as HTMLTextAreaElement;
  expect(box.readOnly).toBe(false);
  await fireEvent.input(box, { target: { value: "Offline edit" } });
  await fireEvent.blur(box);
  await waitFor(() =>
    expect(saveUnsent).toHaveBeenCalledWith(
      expect.objectContaining({ kind: "posted_edit", comment: "IC_1" }),
      "Offline edit",
      2,
      0,
    ),
  );
  expect(screen.getByText("Offline · send it once the connection is back")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Save" })).toHaveProperty("disabled", true);
});

type ThreadComment = ReturnType<typeof ownOpeningComment>;

const fakeFiles = (opening: ThreadComment) => {
  const files = {
    isOwnSubmitted: (comment: { author: string | null; submission: string }) =>
      comment.submission === "submitted" &&
      comment.author !== null &&
      comment.author.toLowerCase() === "octocat",
    submittedEditProblem: () => undefined,
    unsentSubmitted: () => undefined,
    noteSubmittedUnsent: vi.fn(),
    editSubmitted: undefined as
      { comment: string; original: string; where?: { thread: string; at?: number } } | undefined,
    openSubmittedEdit: vi.fn(
      // eslint-disable-next-line @typescript-eslint/no-unused-vars -- The fake takes the open's whole shape.
      (comment: string, original: string, readOnly = false, where?: { thread: string; at?: number }) => {
        files.editSubmitted = { comment, original, ...(where === undefined ? {} : { where }) };
      },
    ),
    closeSubmittedEdit: vi.fn(() => {
      files.editSubmitted = undefined;
    }),
    threads: [{ comments: [opening] }],
    view: { state: "ready" },
    repository: "owner/project",
    number: 11,
  };
  return files as unknown as PrFilesState;
};

it("offers Edit on the viewer's own submitted comment in the Conversation and saves it", async () => {
  updateSubmitted.mockReset();
  updateSubmitted.mockResolvedValue(ok("2026-11-04T10:00:00Z"));
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);
  const content = reviewed([reviewedThread(ownOpeningComment(), { words: "Why not a set?" })]);
  const files = fakeFiles(ownOpeningComment());
  render(Conversation, {
    content,
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "pull_request",
    viewer: "octocat",
    diff: files,
  });

  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  // The open carries the comment's thread, so the Files tab finds its place (#1348).
  expect(files.editSubmitted).toEqual({
    comment: "PRRC_9",
    original: "Old text",
    where: { thread: "T1" },
  });
  const form = await screen.findByRole("form", { name: "Edit comment" });
  const box = within(form).getByRole("textbox") as HTMLTextAreaElement;
  expect(box.value).toBe("Old text");
  await fireEvent.input(box, { target: { value: "New text" } });
  await fireEvent.click(within(form).getByRole("button", { name: "Save" }));

  await waitFor(() =>
    expect(updateSubmitted).toHaveBeenCalledWith(
      {
        repository: "owner/project",
        number: 11,
        comment: "PRRC_9",
        original_body: "Old text",
        body: "New text",
        revision: 2,
      },
      expect.any(Function),
    ),
  );
});

it("saves an untouched submitted edit in the Conversation at revision 1", async () => {
  updateSubmitted.mockReset();
  updateSubmitted.mockResolvedValue(ok("2026-11-04T10:00:00Z"));
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);
  const content = reviewed([reviewedThread(ownOpeningComment(), { words: "Why not a set?" })]);
  render(Conversation, {
    content,
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "pull_request",
    viewer: "octocat",
    diff: fakeFiles(ownOpeningComment()),
  });

  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  const form = await screen.findByRole("form", { name: "Edit comment" });
  const box = within(form).getByRole("textbox") as HTMLTextAreaElement;
  expect(box.value).toBe("Old text");
  await fireEvent.click(within(form).getByRole("button", { name: "Save" }));

  await waitFor(() =>
    expect(updateSubmitted).toHaveBeenCalledWith(
      {
        repository: "owner/project",
        number: 11,
        comment: "PRRC_9",
        original_body: "Old text",
        body: "Old text",
        revision: 1,
      },
      expect.any(Function),
    ),
  );
});

it("closes the Files tab's submitted edit when the Conversation's save succeeds", async () => {
  updateSubmitted.mockReset();
  updateSubmitted.mockResolvedValue(ok("2026-11-04T10:00:00Z"));
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);
  const files = fakeFiles(ownOpeningComment());
  files.editSubmitted = { comment: "PRRC_9", original: "Old text" };
  const content = reviewed([reviewedThread(ownOpeningComment(), { words: "Why not a set?" })]);
  render(Conversation, {
    content,
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "pull_request",
    viewer: "octocat",
    diff: files,
  });

  // The preset open edit renders on mount; no Edit button shows for it.
  const form = await screen.findByRole("form", { name: "Edit comment" });
  const box = within(form).getByRole("textbox") as HTMLTextAreaElement;
  await fireEvent.input(box, { target: { value: "New text" } });
  await fireEvent.click(within(form).getByRole("button", { name: "Save" }));

  await waitFor(() => expect(files.editSubmitted).toBeUndefined());
  expect(files.closeSubmittedEdit).toHaveBeenCalled();
});

it("offers no Edit or GitHub link while that submitted comment's edit is open", async () => {
  const files = fakeFiles(ownOpeningComment());
  files.editSubmitted = { comment: "PRRC_9", original: "Old text" };
  const content = reviewed([reviewedThread(ownOpeningComment(), { words: "Why not a set?" })]);
  const { unmount } = render(Conversation, {
    content,
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "pull_request",
    viewer: "octocat",
    diff: files,
    repositoryState: { read_only: ["token"], connection: "online" },
    submittedEditUnsent: () => savedDraft("Saved edit"),
  });
  await screen.findByRole("form", { name: "Edit comment" });
  expect(screen.queryByRole("button", { name: "Edit" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Open on GitHub to edit" })).toBeNull();
  expect(document.querySelector(".post-actions-row")).toBeNull();
  unmount();

  // A writable Repository omits the row too, rather than rendering it empty (#1350). The edit
  // opens by clicking Edit here, as the ticket's fail scenario does, with the closed row as the
  // positive control for the same setup.
  const writable = fakeFiles(ownOpeningComment());
  render(Conversation, {
    content: reviewed([reviewedThread(ownOpeningComment(), { words: "Why not a set?" })]),
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "pull_request",
    viewer: "octocat",
    diff: writable,
  });
  expect(screen.getByRole("button", { name: "Edit" })).toBeTruthy();
  expect(document.querySelector(".post-actions-row")).toBeTruthy();
  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  await screen.findByRole("form", { name: "Edit comment" });
  expect(screen.queryByRole("button", { name: "Edit" })).toBeNull();
  expect(document.querySelector(".post-actions-row")).toBeNull();
});

it("offers no Edit or GitHub link while that posted comment's edit is open, on an Issue or a PR", async () => {
  // One case stands for both kinds: the posted branch renders the same in a mounted Issue pane
  // and a mounted PR pane, differences only in the update call it would send.
  const { unmount } = render(Conversation, {
    content: reviewed([], { comments: [ownComment] }),
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "issue",
    viewer: "octocat",
    repositoryState: { read_only: ["token"], connection: "online" },
    postedEditUnsent: () => savedDraft("Saved edit"),
    notePostedEditUnsent: vi.fn(),
  });
  // The closed comment carries its action row, as the positive control.
  expect(document.querySelector(".post-actions")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Open on GitHub to edit" })).toBeTruthy();
  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  await screen.findByRole("textbox", { name: "Edit comment" });
  expect(screen.queryByRole("button", { name: "Edit" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Open on GitHub to edit" })).toBeNull();
  expect(document.querySelector(".post-actions")).toBeNull();
  unmount();

  render(Conversation, {
    content: reviewed([], { comments: [ownComment] }),
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "pull_request",
    viewer: "octocat",
    repositoryState: { read_only: ["token"], connection: "online" },
    postedEditUnsent: () => savedDraft("Saved edit"),
    notePostedEditUnsent: vi.fn(),
  });
  expect(screen.getByRole("button", { name: "Open on GitHub to edit" })).toBeTruthy();
  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  await screen.findByRole("textbox", { name: "Edit comment" });
  expect(screen.queryByRole("button", { name: "Edit" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Open on GitHub to edit" })).toBeNull();
  expect(document.querySelector(".post-actions")).toBeNull();
});

it("shows no Edit on a submitted comment by another author in the Conversation", () => {
  const content = reviewed([
    reviewedThread(ownOpeningComment({ author: "some-reviewer" }), { words: "Why not a set?" }),
  ]);
  render(Conversation, {
    content,
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "pull_request",
    viewer: "octocat",
    diff: fakeFiles(ownOpeningComment({ author: "some-reviewer" })),
  });
  expect(screen.queryByRole("button", { name: "Edit" })).toBeNull();
});

it("keeps one edit composer open at a time between posted and submitted edits", async () => {
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);
  const files = fakeFiles(ownOpeningComment());
  const content = reviewed([reviewedThread(ownOpeningComment(), { words: "Why not a set?" })], {
    comments: [ownComment],
  });
  render(Conversation, {
    content,
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "pull_request",
    viewer: "octocat",
    postedEditUnsent: () => undefined,
    notePostedEditUnsent: vi.fn(),
    diff: files,
  });

  const editButtons = () => screen.getAllByRole("button", { name: "Edit" });
  await fireEvent.click(editButtons()[0]!);
  await screen.findByRole("textbox", { name: "Edit comment" });
  // Opening the submitted edit closes the posted one.
  await fireEvent.click(editButtons()[0]!);
  await screen.findByRole("form", { name: "Edit comment" });
  await waitFor(() => expect(screen.queryByRole("textbox", { name: "Edit comment" })).toBeNull());
  // Opening the posted edit closes the submitted one here and on the Files tab.
  await vi.waitFor(() => expect(editButtons()).toHaveLength(1));
  await fireEvent.click(editButtons()[0]!);
  await screen.findByRole("textbox", { name: "Edit comment" });
  expect(files.closeSubmittedEdit).toHaveBeenCalled();
});

it("picks up the Files tab's open submitted edit when the Conversation mounts", async () => {
  const files = fakeFiles(ownOpeningComment());
  files.editSubmitted = { comment: "PRRC_9", original: "Old text" };
  const content = reviewed([reviewedThread(ownOpeningComment(), { words: "Why not a set?" })]);
  render(Conversation, {
    content,
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "pull_request",
    viewer: "octocat",
    diff: files,
  });
  const form = await screen.findByRole("form", { name: "Edit comment" });
  const box = within(form).getByRole("textbox") as HTMLTextAreaElement;
  expect(box.value).toBe("Old text");
});

it("keeps a submitted edit open above the Conversation when its thread goes away", async () => {
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);
  const shown = () => reviewed([reviewedThread(ownOpeningComment(), { words: "Why not a set?" })]);
  const files = fakeFiles(ownOpeningComment());
  const { rerender } = render(Conversation, {
    content: shown(),
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "pull_request",
    viewer: "octocat",
    diff: files,
  });
  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  const form = await screen.findByRole("form", { name: "Edit comment" });
  const box = within(form).getByRole("textbox") as HTMLTextAreaElement;
  await fireEvent.input(box, { target: { value: "My edit" } });
  await fireEvent.blur(box);
  const draft = vi.mocked(files.noteSubmittedUnsent).mock.calls.at(-1)?.[1] as SavedUnsent;
  expect(draft.state.kind === "draft" && draft.state.body).toBe("My edit");
  files.unsentSubmitted = () => vi.mocked(files.noteSubmittedUnsent).mock.calls.at(-1)?.[1] as SavedUnsent;
  files.submittedEditProblem = () =>
    "This comment is no longer in the PR. Your edit is kept; reopen the PR to see it.";

  await rerender({
    content: reviewed([]),
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "pull_request",
    viewer: "octocat",
    diff: files,
  });

  const orphanForm = await screen.findByRole("form", { name: "Edit comment" });
  const orphanBox = within(orphanForm).getByRole("textbox") as HTMLTextAreaElement;
  expect(orphanBox.value).toBe("My edit");
  expect(within(orphanForm).getByRole("button", { name: "Save" })).toHaveProperty("disabled", true);
  const discard = within(orphanForm).getByRole("button", { name: "Discard" });
  expect(discard).toHaveProperty("disabled", false);
  await fireEvent.click(discard);
  await waitFor(() => expect(screen.queryByRole("form", { name: "Edit comment" })).toBeNull());
  expect(files.unsentSubmitted("PRRC_9")?.state.kind).toBe("empty");
});

it("blocks a posted edit over GitHub's byte limit and lifts the block when it shortens", async () => {
  render(Conversation, {
    content: reviewed([], { comments: [ownComment] }),
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "issue",
    viewer: "octocat",
    postedEditUnsent: () => undefined,
    notePostedEditUnsent: vi.fn(),
  });
  await fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  const box = screen.getByRole("textbox", { name: "Edit comment" }) as HTMLTextAreaElement;
  const tooLong = "x".repeat(262_145);
  await fireEvent.input(box, { target: { value: tooLong } });
  const save = screen.getByRole("button", { name: "Save" });
  expect(save).toHaveProperty("disabled", true);
  expect(screen.getByRole("alert").textContent).toContain("262,145 of 262,144 bytes");
  expect(save.textContent).toBe("Save");

  await fireEvent.input(box, { target: { value: "Short" } });
  expect(screen.queryByRole("alert")).toBeNull();
  expect(save).toHaveProperty("disabled", false);
});

it("offers Edit beside the description only when the viewer may edit the item, and saves both fields", async () => {
  updateItemMock.mockReset();
  updateItemMock.mockResolvedValue(ok("2026-11-04T10:00:00Z"));
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);
  const titleNotes = vi.fn();
  const bodyNotes = vi.fn();
  let editing: "title" | "body" | undefined;
  const renderIt = () =>
    render(Conversation, {
      content: reviewed([], { body: "The raw description", can_edit: true }),
      now: NOW,
      onlink: vi.fn(),
      repository: "owner/project",
      number: 11,
      kind: "issue",
      itemTitle: "It crashes",
      itemUnsentTitle: null,
      itemUnsentBody: null,
      noteItemTitleUnsent: titleNotes,
      noteItemBodyUnsent: bodyNotes,
      itemEditing: editing,
      itemOriginalTitle: "It crashes",
      itemOriginalBody: "The raw description",
      onOpenItemEdit: (mode) => {
        editing = mode;
      },
      onCloseItemEdit: () => {
        editing = undefined;
      },
    });
  const { rerender } = renderIt();
  const heading = screen.getByRole("heading", { name: "Description Edit" });
  await fireEvent.click(within(heading).getByRole("button", { name: "Edit" }));
  expect(editing).toBe("body");
  await rerender({
    content: reviewed([], { body: "The raw description", can_edit: true }),
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "issue",
    itemTitle: "It crashes",
    itemUnsentTitle: null,
    itemUnsentBody: null,
    noteItemTitleUnsent: titleNotes,
    noteItemBodyUnsent: bodyNotes,
    itemEditing: editing,
    itemOriginalTitle: "It crashes",
    itemOriginalBody: "The raw description",
    onOpenItemEdit: () => {},
    onCloseItemEdit: () => {},
  });

  const form = await screen.findByRole("form", { name: "Edit description" });
  const box = within(form).getByRole("textbox", { name: "Description" }) as HTMLTextAreaElement;
  expect(box.value).toBe("The raw description");
  await fireEvent.input(box, { target: { value: "A new description" } });
  const titleBox = within(form).getByRole("textbox", { name: "Title" }) as HTMLInputElement;
  await fireEvent.input(titleBox, { target: { value: "A new title" } });
  await fireEvent.click(within(form).getByRole("button", { name: "Save" }));

  await waitFor(() =>
    expect(updateItemMock).toHaveBeenCalledWith(
      {
        repository: "owner/project",
        number: 11,
        original_title: "It crashes",
        original_body: "The raw description",
        title: "A new title",
        body: "A new description",
        title_revision: 2,
        body_revision: 2,
      },
      expect.any(Function),
    ),
  );
});

it("offers no description Edit on an item the viewer may not edit", () => {
  render(Conversation, {
    content: reviewed([], { can_edit: false }),
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "issue",
    itemTitle: "It crashes",
    itemEditing: undefined,
    onOpenItemEdit: vi.fn(),
    onCloseItemEdit: vi.fn(),
  });
  const heading = screen.getByRole("heading", { name: "Description" });
  expect(within(heading).queryByRole("button", { name: "Edit" })).toBeNull();
});

it("blocks a description edit over GitHub's byte limit and lifts the block when it shortens", async () => {
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);
  let editing: "title" | "body" | undefined = "body";
  render(Conversation, {
    content: reviewed([], { body: "Short", can_edit: true }),
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "issue",
    itemTitle: "It crashes",
    itemUnsentTitle: null,
    itemUnsentBody: null,
    noteItemTitleUnsent: vi.fn(),
    noteItemBodyUnsent: vi.fn(),
    itemEditing: editing,
    itemOriginalTitle: "It crashes",
    itemOriginalBody: "Short",
    onOpenItemEdit: () => {},
    onCloseItemEdit: () => {
      editing = undefined;
    },
  });
  const form = await screen.findByRole("form", { name: "Edit description" });
  const box = within(form).getByRole("textbox", { name: "Description" }) as HTMLTextAreaElement;
  await fireEvent.input(box, { target: { value: "x".repeat(262_145) } });
  expect(within(form).getByRole("alert").textContent).toContain("262,145 of 262,144 bytes");
  expect(within(form).getByRole("button", { name: "Save" })).toHaveProperty("disabled", true);
  expect(updateItemMock).not.toHaveBeenCalled();

  await fireEvent.input(box, { target: { value: "Short again" } });
  expect(within(form).queryByRole("alert")).toBeNull();
  expect(within(form).getByRole("button", { name: "Save" })).toHaveProperty("disabled", false);
});

it("links a description with no saved edit to GitHub on a Read-only Repository, and opens saved text", async () => {
  const readOnly: RepositoryState = { read_only: ["token"], connection: "online" };
  const base = {
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
    kind: "pull_request" as const,
    viewer: "octocat",
    repositoryState: readOnly,
    itemTitle: "It crashes",
    itemEditing: undefined,
    onOpenItemEdit: vi.fn(),
    onCloseItemEdit: vi.fn(),
    noteItemTitleUnsent: vi.fn(),
    noteItemBodyUnsent: vi.fn(),
  };
  const { unmount } = render(Conversation, {
    ...base,
    content: reviewed([], { body: "The raw description", can_edit: true }),
    itemUnsentTitle: null,
    itemUnsentBody: null,
  });
  const heading = screen.getByRole("heading", { name: "Description Open on GitHub to edit" });
  await openOnGitHubFrom(heading);
  expect(vi.mocked(openOnGitHub)).toHaveBeenCalledWith("owner/project", {
    kind: "pull_request",
    number: 11,
  });
  unmount();

  render(Conversation, {
    ...base,
    content: reviewed([], { body: "The raw description", can_edit: false }),
    itemUnsentTitle: null,
    itemUnsentBody: savedDraft("Saved description"),
  });
  const savedHeading = screen.getByRole("heading", { name: "Description Edit" });
  const edit = within(savedHeading).getByRole("button", { name: "Edit" });
  expect(edit).toBeTruthy();
  await fireEvent.click(edit);
});

it("resolves a thread from the Conversation and shows the refreshed store state", async () => {
  resolve.mockReset();
  resolve.mockResolvedValueOnce(done);
  const content = reviewed([review({ threads: [thread({ action: "resolve" })] })]);
  const props = {
    content,
    now: NOW,
    onlink: vi.fn(),
    repository: "owner/project",
    number: 11,
  };
  const { rerender } = render(Conversation, props);

  await fireEvent.click(screen.getByRole("button", { name: "Resolve" }));
  expect(resolve).toHaveBeenCalledExactlyOnceWith(
    { repository: "owner/project", number: 11, thread: "T1", action: "resolve" },
    expect.any(Function),
  );
  await waitFor(() => expect(screen.getByRole("status").textContent).toBe("Resolved."));

  await rerender({
    ...props,
    content: reviewed([review({ threads: [thread({ resolution: "resolved", action: "unresolve" })] })]),
  });
  expect(screen.getByText("Resolved")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Unresolve" })).toBeTruthy();
});
