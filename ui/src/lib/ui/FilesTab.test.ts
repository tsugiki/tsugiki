import { cleanup, fireEvent, render, screen, within } from "@testing-library/svelte";
import { tick } from "svelte";
import { beforeEach, describe, expect, it, onTestFinished, vi } from "vitest";
import { remapKeys } from "$lib/state/keymap.svelte";
import { chooseMirrorSource, mirrorCost, pickClone } from "$lib/state/mirror-source";
import { PanesState } from "$lib/state/panes.svelte";
import type { PeekLayout } from "$lib/state/peek";
import type { RepositoryState } from "$lib/state/repository-state.svelte";
import {
  CHUNK,
  COMPOSER_ID,
  COMPOSER_ROWS,
  DiffViewChoice,
  newThreadKey,
  PrFilesState,
  strandedId,
  type DiffFile,
  type DiffRow,
  type DiffThread,
  type NewsEntry,
  type PrFiles,
} from "$lib/state/pr-files.svelte";
import type { YourReview } from "$lib/state/workbench.svelte";
import { copyText, openOnGitHub } from "$lib/state/browser";
import {
  moveUnsentText,
  postReviewThread,
  replyToReviewThread,
  saveUnsentText,
  setFileViewed,
  setThreadResolution,
  updateReviewComment,
  updateSubmittedComment,
  type SavedUnsent,
} from "$lib/state/item-write";
type SavedThreadUnsent = Extract<PrFiles, { state: "ready" }>["unsent"][number];
type SavedReplyUnsent = Extract<PrFiles, { state: "ready" }>["unsent_replies"][number];
type SavedDraftUnsent = Extract<PrFiles, { state: "ready" }>["unsent_edits"][number];
type SavedSubmittedUnsent = Extract<PrFiles, { state: "ready" }>["unsent_submitted_edits"][number];
import {
  diffFile,
  diffThread,
  done,
  fileLines,
  foundText,
  newsEntry,
  ok,
  readyFiles,
  refused,
  reviewComment,
  saved,
  strandedGone,
} from "$lib/testing/fixtures";
import { clickAt, nextTask, pickedWords, pressed } from "$lib/testing/helpers";
import { bareDetail } from "$lib/testing/state";
import { ChordAction } from "./chord.svelte";
import FilesTab from "./FilesTab.svelte";

const core = vi.hoisted(() => ({
  pullRequestFiles: vi.fn(),
  acceptDiff: vi.fn(),
  pullRequestRows: vi.fn<(chunk: { start: number }) => Promise<unknown>>(),
  pullRequestSpans: vi.fn(),
  pullRequestLines: vi.fn<(lines: { file: number; start: number; end: number }) => Promise<unknown>>(),
  pullRequestFind: vi.fn(),
  definitions: vi.fn(),
  cancelDefinitions: vi.fn(() => Promise.resolve()),
  documentHighlights: vi.fn<() => Promise<unknown>>(() => Promise.resolve(ok([]))),
  cancelHighlights: vi.fn(() => Promise.resolve()),
  definitionCode: vi.fn<(code: { start: number; end: number }) => Promise<unknown>>(),
  definitionSpans: vi.fn<(code: { start: number; end: number }) => Promise<unknown>>(),
  pullRequestRow: vi.fn(),
  cloning: vi.fn(),
  mirrorStates: vi.fn(),
  mirrorsHeld: vi.fn(),
  savePaneLayout: vi.fn(),
  listen: vi.fn(),
}));

vi.mock("$lib/data/bindings", async () => {
  const { prFilesEvents } = await import("$lib/testing/fixtures");
  return {
    commands: {
      pullRequestFiles: core.pullRequestFiles,
      pullRequestRows: core.pullRequestRows,
      pullRequestSpans: core.pullRequestSpans,
      pullRequestLines: core.pullRequestLines,
      pullRequestFind: core.pullRequestFind,
      definitions: core.definitions,
      cancelDefinitions: core.cancelDefinitions,
      documentHighlights: core.documentHighlights,
      cancelHighlights: core.cancelHighlights,
      definitionCode: core.definitionCode,
      definitionSpans: core.definitionSpans,
      pullRequestRow: core.pullRequestRow,
      acceptDiff: core.acceptDiff,
      cloning: core.cloning,
      mirrorStates: core.mirrorStates,
      mirrorsHeld: core.mirrorsHeld,
      savePaneLayout: core.savePaneLayout,
    },
    events: prFilesEvents(() => core.listen),
  };
});

// A lookup hears what it waits for on a channel, which these tests leave quiet.
vi.mock("$lib/data/channel", () => ({
  Channel: class {
    onmessage = () => {};
  },
}));

vi.mock("$lib/state/browser", () => ({
  copyText: vi.fn(),
  openOnGitHub: vi.fn(),
}));

vi.mock("$lib/state/item-write", () => ({
  saveUnsentText: vi.fn(),
  moveUnsentText: vi.fn(),
  postReviewThread: vi.fn(),
  replyToReviewThread: vi.fn(),
  setFileViewed: vi.fn(),
  setThreadResolution: vi.fn(),
  updateReviewComment: vi.fn(),
  updateSubmittedComment: vi.fn(),
}));

vi.mock("$lib/state/mirror-source", () => ({
  pickClone: vi.fn(),
  chooseMirrorSource: vi.fn(),
  mirrorCost: vi.fn(),
}));

/** A diff of three files: a rename with an edit, a binary file, and a file that lost its last newline. */
const rows: DiffRow[] = [
  { kind: "file", path: "news.txt", old_path: "notes.txt", change: { kind: "lines", added: 1, removed: 1 } },
  { kind: "hunk", text: "@@ -1,2 +1,2 @@" },
  { kind: "context", old: 1, new: 1, text: "Notes" },
  { kind: "removed", old: 2, text: "old line" },
  { kind: "added", new: 2, text: "new line" },
  { kind: "file", path: "logo.png", old_path: null, change: { kind: "binary" } },
  { kind: "note", text: "Binary files differ" },
  { kind: "file", path: "ast.py", old_path: null, change: { kind: "lines", added: 0, removed: 0 } },
];

const ready = (
  count: number,
  more: Partial<{
    files: DiffFile[];
    news: NewsEntry[];
    threads: DiffThread[];
    waiting: number;
    unsent: SavedThreadUnsent[];
    unsent_replies: SavedReplyUnsent[];
    unsent_edits: SavedDraftUnsent[];
    unsent_submitted_edits: SavedSubmittedUnsent[];
    pending_review: boolean;
  }> = {},
): PrFiles =>
  readyFiles(count, {
    news: more.news ?? [],
    threads:
      more.waiting === undefined
        ? { kind: "shown", threads: more.threads ?? [] }
        : { kind: "held_back", newer: "def5678def", count: more.waiting },
    pending_review: more.pending_review ?? false,
    files: more.files ?? [
      diffFile("news.txt", 0, {
        old_path: "notes.txt",
        change: { kind: "lines", added: 1, removed: 1 },
        columns: 8,
      }),
      diffFile("logo.png", 5, { change: { kind: "binary" }, columns: 19 }),
    ],
    unsent: more.unsent ?? [],
    unsent_replies: more.unsent_replies ?? [],
    unsent_edits: more.unsent_edits ?? [],
    unsent_submitted_edits: more.unsent_submitted_edits ?? [],
  });

const onlink = vi.fn();
const onperson = vi.fn();
const NOW = new Date("2026-11-04T12:00:00Z");

/** A HUD that times nothing, as these tests don't look at the jumps. */
const untimed = { jumped: () => ({ rowsShown: () => undefined, spansShown: () => undefined }) };

/** The Files tab of PR 11 once the core answered `answer`, in the view `choice` holds, with the user's
 * Review `review`, and each Definition peek where `peekLayout` says as it opens. */
const shownView = async (
  answer: PrFiles | null,
  choice = new DiffViewChoice(),
  review?: YourReview,
  peekLayout?: () => PeekLayout,
  repositoryState?: RepositoryState,
  prState?: "OPEN" | "CLOSED" | "MERGED",
  number = 11,
) => {
  core.pullRequestFiles.mockResolvedValue(ok(answer));
  const files = new PrFilesState(
    "python/cpython",
    number,
    new PanesState(),
    bareDetail("python/cpython", number),
    untimed,
    choice,
    "all",
    undefined,
    peekLayout,
  );
  files.followReview(review);
  await files.load();
  const view = render(FilesTab, {
    files,
    now: NOW,
    onlink,
    onperson,
    repositoryState,
    state: prState,
  });
  return { files, ...view };
};

const shown = async (
  answer: PrFiles | null,
  choice = new DiffViewChoice(),
  review?: YourReview,
  peekLayout?: () => PeekLayout,
  repositoryState?: RepositoryState,
  number = 11,
) => (await shownView(answer, choice, review, peekLayout, repositoryState, undefined, number)).files;

const lines = () => [...document.querySelectorAll(".row")].map((row) => row.textContent);

beforeEach(() => {
  vi.resetAllMocks();
  core.listen.mockResolvedValue(vi.fn());
  core.cloning.mockResolvedValue(null);
  core.mirrorStates.mockResolvedValue([]);
  core.mirrorsHeld.mockResolvedValue(false);
  core.pullRequestRows.mockResolvedValue(ok(rows));
  core.pullRequestSpans.mockReturnValue(new Promise(() => {}));
  core.definitionSpans.mockResolvedValue(ok([]));
  core.documentHighlights.mockResolvedValue(ok([]));
  core.cancelHighlights.mockResolvedValue();
  vi.mocked(saveUnsentText).mockResolvedValue(saved);
  vi.mocked(moveUnsentText).mockResolvedValue(ok(2));
  vi.mocked(postReviewThread).mockResolvedValue(ok("2026-11-04T10:00:00Z"));
  vi.mocked(replyToReviewThread).mockResolvedValue(ok("2026-11-04T10:00:00Z"));
  vi.mocked(updateReviewComment).mockResolvedValue(ok("2026-11-04T10:00:00Z"));
  vi.mocked(updateSubmittedComment).mockResolvedValue(ok("2026-11-04T10:00:00Z"));
  vi.mocked(copyText).mockResolvedValue(undefined);
  vi.mocked(openOnGitHub).mockResolvedValue(undefined);
});

it("waits for the mirror's clone, and says how far it got", async () => {
  core.cloning.mockResolvedValue({
    repository: "python/cpython",
    progress: { stage: "receiving", percent: 40 },
  });
  await shown({ state: "cloning" });
  expect(screen.getByText("Cloning python/cpython 40%")).toBeTruthy();
});

it("waits for the mirror's clone before it hears how far it got", async () => {
  await shown({ state: "cloning" });
  expect(screen.getByText("Cloning the Repository's mirror…")).toBeTruthy();
});

describe("the question of where the mirror gets its objects", () => {
  const lender = String.raw`D:\cpython`;
  const cost = { mirror_mb: 891, download_seconds: 209, borrow_seconds: 36 };
  const start = () => screen.getByRole("button", { name: "Start the clone" });

  beforeEach(() => {
    vi.mocked(mirrorCost).mockResolvedValue(cost);
  });

  it("asks it instead of saying it is cloning, with the time and disk of each way", async () => {
    await shown({ state: "asking" });

    expect(screen.getByText(/its own copy of python\/cpython, its mirror, which waits for you/)).toBeTruthy();
    expect(screen.queryByText(/Cloning/)).toBeNull();
    expect(mirrorCost).toHaveBeenCalledWith("python/cpython");
    expect(await screen.findByText("Mirror, for the diff: 891 MB on the disk either way.")).toBeTruthy();
    expect(screen.getByRole("radio", { name: "Download it from GitHub, about 3 minutes" })).toBeTruthy();
    expect(
      screen.getByRole("radio", { name: "Borrow objects from a clone you have, about 1 minute" }),
    ).toBeTruthy();
  });

  it("offers both ways without their cost when GitHub can't say it", async () => {
    vi.mocked(mirrorCost).mockResolvedValue(null);
    await shown({ state: "asking" });

    expect(await screen.findByText("Mirror, for the diff")).toBeTruthy();
    expect(screen.getByRole("radio", { name: "Download it from GitHub" })).toBeTruthy();
  });

  it("starts the clone with Download", async () => {
    await shown({ state: "asking" });

    await fireEvent.click(start());

    expect(chooseMirrorSource).toHaveBeenCalledWith("python/cpython", { kind: "download" });
    await vi.waitFor(() => {
      expect((start() as HTMLButtonElement).disabled).toBe(true);
    });
  });

  it("says why a folder can't lend, and starts nothing until the user picks another or Download", async () => {
    vi.mocked(pickClone).mockResolvedValueOnce({
      kind: "refused",
      folder: lender,
      refusal: { kind: "no_remote" },
    });
    await shown({ state: "asking" });

    await fireEvent.click(screen.getByRole("radio", { name: /^Borrow objects/ }));

    expect(await screen.findByText(String.raw`D:\cpython has no remote for python/cpython.`)).toBeTruthy();
    expect((start() as HTMLButtonElement).disabled).toBe(true);
    vi.mocked(pickClone).mockResolvedValueOnce({ kind: "lends", folder: lender });
    await fireEvent.click(screen.getByRole("button", { name: "Choose another clone…" }));
    await vi.waitFor(() => {
      expect((start() as HTMLButtonElement).disabled).toBe(false);
    });
    await fireEvent.click(start());
    expect(chooseMirrorSource).toHaveBeenCalledWith("python/cpython", { kind: "borrow", folder: lender });
  });

  it("says why the answer didn't take", async () => {
    vi.mocked(chooseMirrorSource).mockResolvedValue("machine.toml, line 1: expected a value");
    await shown({ state: "asking" });

    await fireEvent.click(start());

    expect((await screen.findByRole("alert")).textContent).toBe("machine.toml, line 1: expected a value");
  });
});

it("waits for the PR's commits", async () => {
  await shown({ state: "fetching" });
  expect(screen.getByText("Fetching the PR's commits…")).toBeTruthy();
});

it("shows the read of the Conversation that names the PR's head as a fetch of its commits", async () => {
  await shown({ state: "finding_head" });
  expect(screen.getByText("Fetching the PR's commits…")).toBeTruthy();
});

it("says why the Conversation that names the PR's head didn't come, as the Conversation tab does", async () => {
  await shown({ state: "unread", why: "not_on_github" });

  expect(screen.getByRole("alert").textContent).toBe(
    "GitHub doesn't have this PR, or your token can't see it.",
  );
  expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
});

it("says the PR's commits wait for the network while the mirror holds back git, over a failed fetch", async () => {
  core.mirrorsHeld.mockResolvedValue(true);
  const files = await shown({ state: "fetching" });
  expect(screen.getByRole("status").textContent).toBe("The PR's commits come once GitHub answers.");

  files.unfetched = { kind: "git", words: "fatal: unable to access" };
  await tick();
  expect(screen.getByRole("status").textContent).toBe("The PR's commits come once GitHub answers.");
  expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
});

it("says why the PR's commits didn't come while the mirror holds back git, when the network doesn't explain it", async () => {
  core.mirrorsHeld.mockResolvedValue(true);
  const files = await shown(ready(rows.length, { waiting: 2 }));
  files.unfetched = { kind: "not_on_github" };
  await tick();

  expect(screen.getByRole("alert").textContent).toBe(
    "Showing abc · GitHub has no copy of this PR's branch. 2 threads wait for it. Try again",
  );
});

it("says the newer head waits for the network over the diff before, with its threads counted", async () => {
  core.mirrorsHeld.mockResolvedValue(true);
  const files = await shown(ready(rows.length, { waiting: 2 }));
  files.unfetched = { kind: "git", words: "" };
  await tick();

  expect(screen.getByRole("status").textContent).toBe(
    "Showing abc · the newer def5678 comes once GitHub answers. 2 threads wait for it.",
  );
  expect(screen.queryByRole("alert")).toBeNull();
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾notes.txt → news.txt+1 −1");
  });
});

it("counts no threads beside a newer head that waits for the network when none wait", async () => {
  core.mirrorsHeld.mockResolvedValue(true);
  await shown(ready(rows.length, { waiting: 0 }));

  expect(screen.getByRole("status").textContent).toBe(
    "Showing abc · the newer def5678 comes once GitHub answers. ",
  );
});

it("says the mirror's clone waits for the network", async () => {
  core.mirrorStates.mockResolvedValue([{ repository: "python/cpython", state: { state: "offline" } }]);
  await shown({ state: "cloning" });
  expect(screen.getByText("Cloning python/cpython starts once GitHub answers.")).toBeTruthy();
});

it("shows nothing for a PR Tsugiki doesn't hold", async () => {
  await shown(null);
  expect(document.body.textContent.trim()).toBe("");
});

it("says why it can't show the files", async () => {
  core.pullRequestFiles.mockResolvedValue({ status: "error", error: { message: "The mirror has no main" } });
  const files = new PrFilesState(
    "python/cpython",
    11,
    new PanesState(),
    bareDetail("python/cpython", 11),
    untimed,
  );
  await files.load();
  render(FilesTab, { files, now: NOW, onlink, onperson });

  expect(screen.getByRole("alert").textContent).toBe(
    "Tsugiki can't show this PR's files: The mirror has no main",
  );
});

it("draws each kind of row once the core sends them", async () => {
  await shown(ready(rows.length));

  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾notes.txt → news.txt+1 −1");
  });

  expect(lines()).toEqual([
    "▾notes.txt → news.txt+1 −1",
    "@@ -1,2 +1,2 @@",
    "11 Notes",
    "2-old line",
    "2+new line",
    "▾logo.pngbinary",
    "Binary files differ",
    "ast.py+0 −0",
  ]);
  expect(document.querySelector('[aria-label="1 addition"]')?.textContent).toBe("+1");
  expect(document.querySelector('[aria-label="0 additions"]')?.textContent).toBe("+0");
  expect(core.pullRequestRows).toHaveBeenCalledExactlyOnceWith({
    repository: "python/cpython",
    number: 11,
    head: "abc",
    base: "base",
    start: 0,
    end: CHUNK,
  });
  const diff = screen.getByRole("region", { name: "Diff" });
  const spacer = diff.querySelector(".spacer") as HTMLElement;
  expect(spacer.style.height).toBe(`${String(rows.length * 20)}px`);
  expect(spacer.style.minWidth).toBe("calc(19ch + 112px)");
});

it("draws rows near what shows, and asks for the chunks there as it scrolls", async () => {
  // The chunk after those that show waits for their spans.
  core.pullRequestSpans.mockResolvedValue(ok([]));
  await shown(ready(10 * CHUNK));
  // Nothing is visible in a test, so it draws only the rows above and below.
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾notes.txt → news.txt+1 −1");
  });
  expect(lines()).toHaveLength(41);
  expect(lines()[40]).toBe("");

  const diff = screen.getByRole("region", { name: "Diff" });
  diff.scrollTop = 4 * CHUNK * 20;
  await fireEvent.scroll(diff);

  await vi.waitFor(() => {
    expect(core.pullRequestRows).toHaveBeenCalledTimes(5);
  });
  const starts = core.pullRequestRows.mock.calls.map(([chunk]) => chunk.start / CHUNK);
  expect(starts).toEqual([0, 1, 3, 4, 5]);
  expect(lines()).toHaveLength(81);
});

it("paints each line of code in its spans' colors once they come", async () => {
  const spans = [
    [],
    [],
    [{ start: 0, end: 5, highlight: "constant" }],
    [{ start: 4, end: 8, highlight: "keyword" }],
    [{ start: 0, end: 3, highlight: "function" }],
  ];
  core.pullRequestSpans.mockResolvedValue(ok(spans));

  await shown(ready(rows.length));

  await vi.waitFor(() => {
    expect(document.querySelector(".hl-keyword")?.textContent).toBe("line");
  });
  expect(document.querySelector(".hl-constant")?.textContent).toBe("Notes");
  expect(document.querySelector(".hl-function")?.textContent).toBe("new");
  // The text reads as it did before the spans came.
  expect(lines()[3]).toBe("2-old line");
});

it("starts a Generated file collapsed to its header, and collapses or opens any file on a click", async () => {
  const plain = { change: { kind: "lines" as const, added: 0, removed: 0 }, columns: 8 };
  const files = [
    diffFile("news.txt", 0, plain),
    diffFile("logo.png", 5, { ...plain, generated: true }),
    diffFile("ast.py", 7, plain),
  ];
  await shown(ready(rows.length, { files }));
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾notes.txt → news.txt+1 −1");
  });
  const toggle = screen.getByRole("button", { name: "▸logo.png" });
  const collapsed = [lines(), toggle.getAttribute("aria-expanded")];

  await fireEvent.click(toggle);

  expect(collapsed).toEqual([
    [
      "▾notes.txt → news.txt+1 −1",
      "@@ -1,2 +1,2 @@",
      "11 Notes",
      "2-old line",
      "2+new line",
      "▸logo.pngbinaryGenerated",
      "▾ast.py+0 −0",
    ],
    "false",
  ]);
  expect(lines().slice(5)).toEqual(["▾logo.pngbinaryGenerated", "Binary files differ", "▾ast.py+0 −0"]);
  expect(toggle.getAttribute("aria-expanded")).toBe("true");
  const first = screen.getByRole("button", { name: "▾notes.txt → news.txt" });
  await fireEvent.click(first);
  expect(lines()).toEqual([
    "▸notes.txt → news.txt+1 −1",
    "▾logo.pngbinaryGenerated",
    "Binary files differ",
    "▾ast.py+0 −0",
  ]);
  expect(first.getAttribute("aria-expanded")).toBe("false");
});

it("shows a Viewed checkbox in each file header and counts Viewed files in the header", async () => {
  const plain = { change: { kind: "lines" as const, added: 0, removed: 0 }, columns: 8 };
  const files = [
    diffFile("news.txt", 0, plain),
    diffFile("logo.png", 5, { ...plain, generated: true }),
    diffFile("ast.py", 7, plain),
  ];
  await shown(
    readyFiles(rows.length, {
      files,
      viewed: ["viewed", "viewed", "unviewed"],
    }),
  );

  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▸notes.txt → news.txt+1 −1Viewed");
  });
  const boxes = screen.getAllByRole("checkbox");
  expect(boxes.map((box) => (box as HTMLInputElement).checked)).toEqual([true, true, false]);
  expect(boxes.every((box) => (box as HTMLInputElement).disabled)).toBe(false);
  expect(boxes.map((box) => box.title)).toEqual(["", "", ""]);
  expect(screen.getByText("2 of 3 viewed")).toBeTruthy();
  expect(boxes.map((box) => box.closest(".row")?.textContent)).toEqual([
    "▸notes.txt → news.txt+1 −1Viewed",
    "▸logo.pngbinaryGeneratedViewed",
    "▾ast.py+0 −0Viewed",
  ]);
});

it("leaves a Generated file that changed since viewed collapsed and labels it", async () => {
  const plain = { change: { kind: "lines" as const, added: 0, removed: 0 }, columns: 8 };
  const files = [
    diffFile("news.txt", 0, plain),
    diffFile("logo.png", 5, { ...plain, generated: true }),
    diffFile("ast.py", 7, plain),
  ];
  await shown(
    readyFiles(rows.length, {
      files,
      viewed: ["unviewed", "changed_since_viewed", "unviewed"],
    }),
  );

  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾notes.txt → news.txt+1 −1Viewed");
  });
  const logo = screen.getByRole("button", { name: "▸logo.png" }).closest(".row");
  expect(logo?.textContent).toBe("▸logo.pngbinaryGeneratedChanged since viewedViewed");
  const boxes = within(logo as HTMLElement).getAllByRole("checkbox");
  expect(boxes.map((box) => (box as HTMLInputElement).checked)).toEqual([false]);
  expect(screen.getByText("0 of 3 viewed")).toBeTruthy();
});

it("marks a file Viewed on a click at once, collapsing it, and opens it again if GitHub refuses", async () => {
  const setViewed = vi.mocked(setFileViewed);
  const plain = { change: { kind: "lines" as const, added: 0, removed: 0 }, columns: 8 };
  const files = [
    diffFile("news.txt", 0, plain),
    diffFile("logo.png", 5, { ...plain, generated: true }),
    diffFile("ast.py", 7, plain),
  ];
  let answer!: (value: Awaited<ReturnType<typeof setFileViewed>>) => void;
  setViewed.mockReturnValueOnce(
    new Promise((resolve) => {
      answer = resolve;
    }),
  );
  await shown(
    readyFiles(rows.length, {
      files,
      viewed: ["unviewed", "unviewed", "unviewed"],
    }),
  );
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾notes.txt → news.txt+1 −1Viewed");
  });
  const box = screen.getAllByRole("checkbox")[0] as HTMLInputElement;

  await fireEvent.click(box);

  expect(setViewed).toHaveBeenCalledExactlyOnceWith(
    { repository: "python/cpython", number: 11, path: "news.txt", action: "mark" },
    expect.any(Function),
  );
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▸notes.txt → news.txt+1 −1Viewed");
  });
  expect(box.checked).toBe(true);
  expect(box.disabled).toBe(true);
  expect(screen.getByText("1 of 3 viewed")).toBeTruthy();
  answer(done);
  await vi.waitFor(() => {
    expect(box.disabled).toBe(false);
  });
  expect(box.checked).toBe(true);

  cleanup();
  let refusal!: (value: Awaited<ReturnType<typeof setFileViewed>>) => void;
  setViewed.mockReturnValueOnce(
    new Promise((resolve) => {
      refusal = resolve;
    }),
  );
  await shown(
    readyFiles(rows.length, {
      files,
      viewed: ["unviewed", "unviewed", "unviewed"],
    }),
  );
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾notes.txt → news.txt+1 −1Viewed");
  });
  const refusedBox = screen.getAllByRole("checkbox")[0] as HTMLInputElement;
  await fireEvent.click(refusedBox);
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▸notes.txt → news.txt+1 −1Viewed");
  });
  expect(refusedBox.checked).toBe(true);
  refusal(refused("GitHub said: Resource not accessible"));
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾notes.txt → news.txt+1 −1Viewed");
  });
  expect(refusedBox.checked).toBe(false);
  expect(screen.getByText("0 of 3 viewed")).toBeTruthy();
});

it("unticks a Viewed file on a click and opens it", async () => {
  const setViewed = vi.mocked(setFileViewed);
  setViewed.mockResolvedValue(done);
  const plain = { change: { kind: "lines" as const, added: 0, removed: 0 }, columns: 8 };
  const files = [
    diffFile("news.txt", 0, plain),
    diffFile("logo.png", 5, { ...plain, generated: true }),
    diffFile("ast.py", 7, plain),
  ];
  await shown(
    readyFiles(rows.length, {
      files,
      viewed: ["viewed", "unviewed", "unviewed"],
    }),
  );
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▸notes.txt → news.txt+1 −1Viewed");
  });
  const box = screen.getAllByRole("checkbox")[0] as HTMLInputElement;

  await fireEvent.click(box);

  expect(setViewed).toHaveBeenCalledExactlyOnceWith(
    { repository: "python/cpython", number: 11, path: "news.txt", action: "unmark" },
    expect.any(Function),
  );
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾notes.txt → news.txt+1 −1Viewed");
  });
  expect(box.checked).toBe(false);
  expect(screen.getByText("0 of 3 viewed")).toBeTruthy();
});

it("disables the Viewed checkbox with its reason offline and on a Read-only Repository", async () => {
  const setViewed = vi.mocked(setFileViewed);
  const plain = { change: { kind: "lines" as const, added: 0, removed: 0 }, columns: 8 };
  const files = [
    diffFile("news.txt", 0, plain),
    diffFile("logo.png", 5, { ...plain, generated: true }),
    diffFile("ast.py", 7, plain),
  ];
  const answer = readyFiles(rows.length, {
    files,
    viewed: ["unviewed", "unviewed", "unviewed"],
  });
  await shown(answer, new DiffViewChoice(), undefined, undefined, {
    read_only: [],
    connection: "offline",
  });
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾notes.txt → news.txt+1 −1Viewed");
  });
  const offline = screen.getAllByRole("checkbox")[0] as HTMLInputElement;
  expect(offline.disabled).toBe(true);
  expect(offline.title).toBe("Offline · mark it once the connection is back");
  await fireEvent.click(offline);
  expect(setViewed).not.toHaveBeenCalled();

  cleanup();
  await shown(answer, new DiffViewChoice(), undefined, undefined, {
    read_only: ["token"],
    connection: "online",
  });
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾notes.txt → news.txt+1 −1Viewed");
  });
  const readOnly = screen.getAllByRole("checkbox")[0] as HTMLInputElement;
  expect(readOnly.disabled).toBe(true);
  expect(readOnly.title).toBe("Read-only · change the token on the Account page");
  await fireEvent.click(readOnly);
  expect(setViewed).not.toHaveBeenCalled();
});

it("shows no Viewed checkboxes or count while the snapshot is unknown or held back", async () => {
  const files = [diffFile("news.txt", 0), diffFile("logo.png", 5), diffFile("ast.py", 7)];
  await shown(ready(rows.length, { files }));
  expect(screen.queryAllByRole("checkbox")).toEqual([]);
  expect(screen.queryByText(/viewed$/)).toBeNull();

  cleanup();
  await shown(
    readyFiles(rows.length, {
      files,
      viewed: ["viewed", "viewed", "unviewed"],
      threads: { kind: "held_back", newer: "def5678def", count: 0 },
    }),
  );
  expect(screen.queryAllByRole("checkbox")).toEqual([]);
  expect(screen.queryByText(/viewed$/)).toBeNull();
});

it("says in their headers which files changed since a Stale review, and starts the rest folded", async () => {
  const plain = { change: { kind: "lines" as const, added: 0, removed: 0 }, columns: 8 };
  const files = [
    diffFile("news.txt", 0, { ...plain, old_path: "notes.txt" }),
    diffFile("logo.png", 5, plain),
    diffFile("ast.py", 7, plain),
  ];
  const review: YourReview = {
    kind: "stale_review",
    reviewed: "1".repeat(40),
    head: "abc",
    files: [
      { path: "news.txt", whitespace_only: false },
      { path: "ast.py", whitespace_only: true },
    ],
  };
  await shown(ready(rows.length, { files }), new DiffViewChoice(), review);

  await vi.waitFor(() => {
    expect(lines()).toEqual([
      "▾notes.txt → news.txt+1 −1Changed since your Review",
      "@@ -1,2 +1,2 @@",
      "11 Notes",
      "2-old line",
      "2+new line",
      "▸logo.pngbinary",
      "▾ast.py+0 −0Whitespace only",
    ]);
  });
});

it("renders the PR's NEWS entries above its rows, and follows their links in the browser", async () => {
  const news: NewsEntry[] = [
    newsEntry(),
    {
      path: "Misc/NEWS.d/next/C_API/notes.rst",
      section: "C API",
      issue: null,
      blocks: [{ kind: "paragraph", pieces: [{ kind: "text", text: "Changed." }] }],
    },
  ];
  await shown(ready(rows.length, { news }));

  const entries = screen.getByRole("region", { name: "NEWS entries" });
  const library = screen.getByRole("article", { name: "NEWS entry in Library" });
  await fireEvent.click(screen.getByRole("link", { name: "PEP 8" }));
  await fireEvent.click(screen.getByRole("link", { name: "gh-1" }));
  // A middle click follows a link too, and a right click or a click beside a link doesn't.
  await fireEvent(
    screen.getByRole("link", { name: "PEP 8" }),
    new MouseEvent("auxclick", { bubbles: true, button: 1 }),
  );
  await fireEvent(
    screen.getByRole("link", { name: "PEP 8" }),
    new MouseEvent("auxclick", { bubbles: true, button: 2 }),
  );
  await fireEvent.click(screen.getByText("Library"));

  // Each piece, as the tag that shows it and its text.
  const paragraph = library.querySelector("p:not(.about)");
  const pieces = [...(paragraph?.childNodes ?? [])]
    .filter((node) => node.nodeType !== Node.COMMENT_NODE && node.textContent !== "")
    .map((node) => [node.nodeName, node.textContent]);
  expect(pieces).toEqual([
    ["#text", "Fix "],
    ["CODE", "ast.parse()"],
    ["#text", " with "],
    ["EM", "care"],
    ["#text", " and "],
    ["STRONG", "force"],
    ["#text", "; see "],
    ["A", "PEP 8"],
    ["#text", "."],
  ]);
  expect(library.querySelector("li")?.textContent).toBe("One");
  expect(library.querySelector("pre")?.textContent).toBe("x = 1");
  const capi = screen.getByRole("article", { name: "NEWS entry in C API" });
  expect(capi.querySelector(".about")?.textContent.replace(/\s+/g, " ").trim()).toBe("C API Show file");
  expect(entries.lastElementChild).toBe(capi);
  expect(onlink.mock.calls).toEqual([
    ["https://peps.python.org/pep-0008/"],
    ["https://github.com/python/cpython/issues/1"],
    ["https://peps.python.org/pep-0008/"],
  ]);
});

it("shows no NEWS entries for a PR that has none", async () => {
  await shown(ready(rows.length));

  expect(screen.queryByRole("region", { name: "NEWS entries" })).toBeNull();
});

/** A file whose hunks leave out 49 lines above the first, 53 between the two, and maybe more after, which
 * has 150 lines at the head. */
const gapped: DiffRow[] = [
  { kind: "file", path: "a.py", old_path: null, change: { kind: "lines", added: 1, removed: 1 } },
  { kind: "hunk", text: "@@ -50,3 +50,3 @@" },
  { kind: "context", old: 50, new: 50, text: "a" },
  { kind: "removed", old: 51, text: "b" },
  { kind: "added", new: 51, text: "B" },
  { kind: "context", old: 52, new: 52, text: "c" },
  { kind: "hunk", text: "@@ -106,3 +106,3 @@" },
  { kind: "context", old: 106, new: 106, text: "d" },
  { kind: "context", old: 107, new: 107, text: "e" },
  { kind: "context", old: 108, new: 108, text: "f" },
];
const gappedFile = diffFile("a.py", 0, {
  change: { kind: "lines", added: 1, removed: 1 },
  columns: 8,
  gaps: [
    { row: 1, old: 1, new: 1, lines: 49 },
    { row: 6, old: 53, new: 53, lines: 53 },
  ],
  rest: { old: 109, new: 109 },
});

/** The fake core sends `gapped`'s rows, and its lines with their first word a keyword. */
const setUpGapped = () => {
  core.pullRequestRows.mockResolvedValue(ok(gapped));
  core.pullRequestLines.mockImplementation(({ start, end }) =>
    Promise.resolve(
      ok(
        Array.from({ length: Math.min(end, 151) - start }, (_, at) => ({
          text: `def f${String(start + at)}`,
          spans: [{ start: 0, end: 3, highlight: "keyword" }],
        })),
      ),
    ),
  );
};

it("offers to show the lines each gap leaves out, and draws them highlighted once they come", async () => {
  setUpGapped();
  const files = await shown(ready(gapped.length, { files: [gappedFile] }));
  await vi.waitFor(() => {
    expect(lines()[1]).toBe("↑Whole file@@ -50,3 +50,3 @@");
  });
  const named = (name: string) => screen.getAllByRole("button", { name });
  const before = lines();

  await fireEvent.click(named("Show 20 more lines")[0] as HTMLElement);
  await vi.waitFor(() => {
    expect(lines()).toContain("109109 def f109");
  });
  await fireEvent.click(named("Show 20 lines below")[0] as HTMLElement);
  await vi.waitFor(() => {
    expect(lines()[6]).toBe("5353 def f53");
  });
  // The first gap's comes first.
  await fireEvent.click(named("Show 20 lines above")[1] as HTMLElement);
  await fireEvent.click((await screen.findByRole("button", { name: "Show 13 hidden lines" })) as HTMLElement);
  await vi.waitFor(() => {
    expect(files.layout.gapAt(6)).toBeUndefined();
  });
  await fireEvent.click(named("Show 20 lines above")[0] as HTMLElement);
  await fireEvent.click(named("Whole file")[0] as HTMLElement);
  await vi.waitFor(() => {
    expect(screen.queryByRole("button", { name: "Whole file" })).toBeNull();
  });

  expect(before.slice(6)).toEqual([
    "↑↓Whole file@@ -106,3 +106,3 @@",
    "106106 d",
    "107107 e",
    "108108 f",
    "↓Whole file",
  ]);
  expect(document.querySelector(".expanded .hl-keyword")?.textContent).toBe("def");
  expect(core.pullRequestLines.mock.calls.map(([lines]) => [lines.file, lines.start, lines.end])).toEqual([
    [0, 109, 129],
    [0, 53, 73],
    [0, 86, 106],
    [0, 73, 86],
    [0, 30, 50],
    [0, 1, 2 ** 32 - 1],
  ]);
});

it("opens the lines around a thread on a line no hunk shows, with buttons for those hidden around them", async () => {
  setUpGapped();
  const threads = [
    diffThread("T1", { kind: "outside", file: 0, line: 80, head_line: 80, side: "RIGHT" }, "open"),
    diffThread("T2", { kind: "gone", path: "Lib/old.py", code: null }, "open"),
  ];
  await shown(ready(gapped.length, { files: [gappedFile], threads }));
  await vi.waitFor(() => {
    expect(lines()).toContain("8080 def f80");
  });

  // Lines 53 to 76 hide above the window, and 84 to 105 below it, under the hunk's row.
  const above = lines().indexOf("7777 def f77");
  expect(lines()[above - 1]).toBe("↑↓Whole file");
  expect(lines().at(-1)).toBe("On files no longer in the diff");
  expect(screen.getAllByRole("group", { name: "Review thread" })).toHaveLength(2);
  await fireEvent.click(screen.getAllByRole("button", { name: "Show 20 lines below" })[0] as HTMLElement);
  await vi.waitFor(() => {
    expect(lines()).toContain("5353 def f53");
  });
  expect(core.pullRequestLines.mock.calls.map(([lines]) => [lines.start, lines.end])).toEqual([
    [77, 84],
    [53, 73],
  ]);
});

it("goes to a definition on a line no hunk shows: opens the lines around it, scrolls there and marks it", async () => {
  setUpGapped();
  const place = { kind: "repository", path: "a.py", side: "head", commit: "abc" };
  const hit = { place, line: 80, column: 4, text: "def f80" };
  core.definitions.mockResolvedValue(ok({ state: "found", hits: [hit] }));
  core.pullRequestRow.mockResolvedValue(ok({ kind: "hidden", file: 0, head_line: 80 }));
  const files = await shown(ready(gapped.length, { files: [gappedFile] }));
  await vi.waitFor(() => {
    expect(lines()[2]).toBe("5050 a");
  });
  await clickAt(codeOf(2), 1);

  await files.goToDefinition();
  await vi.waitFor(() => {
    expect(mark()).not.toBeNull();
  });

  // Lines 77 to 83 show, under the buttons for 53 to 76, and the line sits 3 rows from the top.
  const diff = screen.getByRole("region", { name: "Diff" });
  expect(mark()?.style.top).toBe(rowAt("8080 def f80")?.style.top);
  expect(mark()?.style.top).toBe(`${String(10 * 20)}px`);
  expect(diff.scrollTop).toBe((10 - 3) * 20);
  expect(lines()[lines().indexOf("7777 def f77") - 1]).toBe("↑↓Whole file");
  await fireEvent.click(screen.getAllByRole("button", { name: "Show 20 lines below" })[0] as HTMLElement);
  await vi.waitFor(() => {
    expect(lines()).toContain("5353 def f53");
  });
  expect(core.pullRequestLines.mock.calls.map(([lines]) => [lines.start, lines.end])).toEqual([
    [77, 84],
    [53, 73],
  ]);
});

it("shows the diff before a moved head under a line that says so, with its threads counted", async () => {
  await shown(ready(rows.length, { waiting: 2 }));

  expect(screen.getByRole("status").textContent).toBe(
    "Showing abc · fetching the newer def5678. 2 threads wait for it.",
  );
});

it("says one thread waits for the newer diff, and counts none when there are none", async () => {
  await shown(ready(rows.length, { waiting: 1 }));
  await shown(ready(rows.length, { waiting: 0 }));

  expect(screen.getAllByRole("status").map((status) => status.textContent)).toEqual([
    "Showing abc · fetching the newer def5678. 1 thread waits for it.",
    "Showing abc · fetching the newer def5678. ",
  ]);
});

it("says why the newer head failed to come over the diff before, and fetches it again on Try again", async () => {
  const files = await shown(ready(rows.length, { waiting: 2 }));
  files.unfetched = {
    kind: "git",
    words: "fatal: unable to access 'https://github.com/python/cpython.git/'",
  };
  await tick();

  expect(screen.getByRole("alert").textContent).toBe(
    "Showing abc · Tsugiki couldn't fetch the newer def5678 " +
      "(fatal: unable to access 'https://github.com/python/cpython.git/'). 2 threads wait for it. Try again",
  );
  await vi.waitFor(() => {
    expect(lines()).toContain("2+new line");
  });
  await fireEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect(core.pullRequestFiles).toHaveBeenCalledTimes(2);
  expect(screen.getByRole("status").textContent).toBe(
    "Showing abc · fetching the newer def5678. 2 threads wait for it.",
  );
});

it("counts no threads beside a failed fetch of the newer head when none wait", async () => {
  const files = await shown(ready(rows.length, { waiting: 0 }));
  files.unfetched = { kind: "git", words: "" };
  await tick();

  expect(screen.getByRole("alert").textContent).toBe(
    "Showing abc · Tsugiki couldn't fetch the newer def5678.  Try again",
  );
});

it("says GitHub's copy of the branch isn't at the newer head, or isn't there, over the diff before", async () => {
  const files = await shown(ready(rows.length, { waiting: 2 }));
  const alerts: (string | null)[] = [];
  for (const why of [{ kind: "behind" }, { kind: "not_on_github" }] as const) {
    files.unfetched = why;
    await tick();
    alerts.push(screen.getByRole("alert").textContent);
  }

  expect(alerts).toEqual([
    "Showing abc · GitHub's copy of this PR's branch isn't at def5678. 2 threads wait for it. Try again",
    "Showing abc · GitHub has no copy of this PR's branch. 2 threads wait for it. Try again",
  ]);
});

it("says why the PR's commits failed to come, and fetches them again on Try again", async () => {
  const files = await shown({ state: "fetching" });
  files.unfetched = { kind: "git", words: "" };
  await tick();

  expect(screen.getByRole("alert").textContent).toBe("Tsugiki couldn't fetch the PR's commits. Try again");
  await fireEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect(screen.getByText("Fetching the PR's commits…")).toBeTruthy();
});

it("says GitHub's copy of the branch isn't at the PR's head, or isn't there, in place of fetching", async () => {
  const files = await shown({ state: "fetching" });
  const alerts: (string | null)[] = [];
  for (const why of [{ kind: "behind" }, { kind: "not_on_github" }] as const) {
    files.unfetched = why;
    await tick();
    alerts.push(screen.getByRole("alert").textContent);
  }

  expect(alerts).toEqual([
    "GitHub's copy of this PR's branch isn't at the commit Tsugiki last synced. Try again",
    "GitHub has no copy of this PR's branch. Try again",
  ]);
});

it("shows the whole file from the row after its last hunk", async () => {
  setUpGapped();
  await shown(ready(gapped.length, { files: [gappedFile] }));
  await vi.waitFor(() => {
    expect(lines()[10]).toBe("↓Whole file");
  });

  await fireEvent.click(screen.getAllByRole("button", { name: "Whole file" }).at(-1) as HTMLElement);

  await vi.waitFor(() => {
    expect(screen.queryByRole("button", { name: "Whole file" })).toBeNull();
  });
  expect(core.pullRequestLines.mock.calls.map(([lines]) => [lines.start, lines.end])).toEqual([
    [1, 2 ** 32 - 1],
  ]);
});

/** A file that replaces 2 lines with 1, the second without a newline, removes a line, and adds one. */
const changed: DiffRow[] = [
  { kind: "file", path: "a.py", old_path: null, change: { kind: "lines", added: 2, removed: 3 } },
  { kind: "hunk", text: "@@ -1,6 +1,5 @@" },
  { kind: "context", old: 1, new: 1, text: "a" },
  { kind: "removed", old: 2, text: "b" },
  { kind: "removed", old: 3, text: "c" },
  { kind: "note", text: "No newline at end of file" },
  { kind: "added", new: 2, text: "B" },
  { kind: "context", old: 4, new: 3, text: "d" },
  { kind: "removed", old: 5, text: "e" },
  { kind: "context", old: 6, new: 4, text: "f" },
  { kind: "added", new: 5, text: "g" },
];
const changedFile = diffFile("a.py", 0, {
  change: { kind: "lines", added: 2, removed: 3 },
  columns: 8,
  pairs: [
    { row: 3, removed: 3, added: 1 },
    { row: 8, removed: 1, added: 0 },
    { row: 10, removed: 0, added: 1 },
  ],
});

/** A file whose one hunk replaces line 12 at the base with line 13 at the head, then shares line 14. */
const ranged: DiffRow[] = [
  { kind: "file", path: "news.txt", old_path: null, change: { kind: "lines", added: 1, removed: 1 } },
  { kind: "hunk", text: "@@ -12,2 +13,2 @@" },
  { kind: "removed", old: 12, text: "old" },
  { kind: "added", new: 13, text: "new" },
  { kind: "context", old: 13, new: 14, text: "same" },
];
const rangedFile = diffFile("news.txt", 0, {
  change: { kind: "lines", added: 1, removed: 1 },
  columns: 10,
  pairs: [{ row: 2, removed: 1, added: 1 }],
});

/** A file whose one hunk removes lines 2 and 3, then shares line 4. */
const boundary: DiffRow[] = [
  { kind: "file", path: "a.py", old_path: null, change: { kind: "lines", added: 0, removed: 2 } },
  { kind: "hunk", text: "@@ -1,4 +1,2 @@" },
  { kind: "context", old: 1, new: 1, text: "a" },
  { kind: "removed", old: 2, text: "b" },
  { kind: "removed", old: 3, text: "c" },
  { kind: "context", old: 4, new: 2, text: "d" },
];
const boundaryFile = diffFile("a.py", 0, {
  change: { kind: "lines", added: 0, removed: 2 },
  columns: 8,
  pairs: [{ row: 3, removed: 2, added: 0 }],
});

/** Two files, each with one hunk adding a line after a context line. */
const acrossFiles: DiffRow[] = [
  { kind: "file", path: "a.py", old_path: null, change: { kind: "lines", added: 1, removed: 0 } },
  { kind: "hunk", text: "@@ -1 +1,2 @@" },
  { kind: "context", old: 1, new: 1, text: "a" },
  { kind: "added", new: 2, text: "b" },
  { kind: "file", path: "b.py", old_path: null, change: { kind: "lines", added: 1, removed: 0 } },
  { kind: "hunk", text: "@@ -1 +1,2 @@" },
  { kind: "context", old: 1, new: 1, text: "c" },
  { kind: "added", new: 2, text: "d" },
];
const acrossFilesFiles = [diffFile("a.py", 0), diffFile("b.py", 4)];

/** A choice of the side-by-side view. */
const sideBySide = () => {
  const choice = new DiffViewChoice();
  choice.toggle();
  return choice;
};

it("draws a change's removed rows beside its added ones side by side, and context on both sides", async () => {
  core.pullRequestRows.mockResolvedValue(ok(changed));
  await shown(ready(changed.length, { files: [changedFile] }), sideBySide());
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾a.py+2 −3");
  });

  expect(lines()).toEqual([
    "▾a.py+2 −3",
    "@@ -1,6 +1,5 @@",
    "1 a1 a",
    "2-b2+B",
    "3-c",
    "No newline at end of file",
    "4 d3 d",
    "5-e",
    "6 f4 f",
    "5+g",
  ]);
  /** What each side of row `row` shows: a removed line, an added one, or nothing. */
  const sides = (row: number) =>
    [...(document.querySelectorAll(".row")[row]?.children ?? [])].map(
      (side) =>
        ["removed", "added"].find((kind) => side.classList.contains(kind)) ?? (side.textContent || "nothing"),
    );
  expect([3, 4, 5, 7, 9].map(sides)).toEqual([
    ["removed", "added"],
    ["removed", "nothing"],
    ["No newline at end of file", "nothing"],
    ["removed", "nothing"],
    ["nothing", "added"],
  ]);
  const diff = screen.getByRole("region", { name: "Side-by-side diff" });
  const spacer = diff.querySelector(".spacer") as HTMLElement;
  expect(spacer.style.height).toBe(`${String(10 * 20)}px`);
  // As wide as the tab, which jsdom makes 0 wide, and as far again as a side's longest line runs past
  // its half.
  const expectedStyle = document.createElement("div").style;
  expectedStyle.minWidth = "calc(0px + max(0px, 9ch - 0px + 56px))";
  expect(expectedStyle.minWidth).not.toBe("");
  expect(spacer.style.minWidth).toBe(expectedStyle.minWidth);
});

it("keeps a thread on a line in its side's column side by side, and the whole width otherwise", async () => {
  core.pullRequestRows.mockResolvedValue(ok(changed));
  const choice = sideBySide();
  const threads = [
    diffThread("whole", { kind: "file", file: 0 }, "resolved"),
    diffThread("left", { kind: "row", row: 3, side: "LEFT" }, "resolved"),
    diffThread("right", { kind: "row", row: 6, side: "RIGHT" }, "resolved"),
  ];
  await shown(ready(changed.length, { files: [changedFile], threads }), choice);
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾a.py+2 −3");
  });

  const [whole, left, right] = threadBoxes().map((box) => box.classList);
  expect([whole?.contains("left"), whole?.contains("right")]).toEqual([false, false]);
  expect([left?.contains("left"), left?.contains("right")]).toEqual([true, false]);
  expect([right?.contains("left"), right?.contains("right")]).toEqual([false, true]);

  // The unified view takes the whole width, whichever side GitHub stores the thread on.
  choice.toggle();
  await vi.waitFor(() => {
    expect(screen.getByRole("region", { name: "Diff" })).toBeTruthy();
  });
  expect(
    threadBoxes().map((box) => box.classList.contains("left") || box.classList.contains("right")),
  ).toEqual([false, false, false]);
});

it("keeps the Definition peek in the column of the side the word was picked in, side by side", async () => {
  core.pullRequestRows.mockResolvedValue(ok(changed));
  core.definitions.mockResolvedValue(ok({ state: "found", hits: [] }));
  const choice = sideBySide();
  const files = await shown(ready(changed.length, { files: [changedFile] }), choice);
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾a.py+2 −3");
  });

  // Row 6 is the context line "d", on both sides, so a pick on either half names its column.
  await clickAt(codeOf(6, 0), 2);
  const left = files.peekDefinition();
  await tick();
  expect(peekBox()?.classList).toContain("left");
  expect(peekBox()?.classList).not.toContain("right");
  await left;

  await clickAt(codeOf(6, 1), 2);
  const right = files.peekDefinition();
  await tick();
  expect(peekBox()?.classList).toContain("right");
  expect(peekBox()?.classList).not.toContain("left");
  await right;

  // The unified view takes the whole width.
  choice.toggle();
  await vi.waitFor(() => {
    expect(screen.getByRole("region", { name: "Diff" })).toBeTruthy();
  });
  expect(peekBox()?.classList).not.toContain("left");
  expect(peekBox()?.classList).not.toContain("right");
});

it("puts a peek picked in the unified view in its line's commit's column when the view switches", async () => {
  core.pullRequestRows.mockResolvedValue(ok(changed));
  core.definitions.mockResolvedValue(ok({ state: "found", hits: [] }));
  const choice = new DiffViewChoice();
  const files = await shown(ready(changed.length, { files: [changedFile] }), choice);
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾a.py+2 −3");
  });

  // Row 6 is the added line "B", on the head, so a pick made unified has no column until the switch.
  await clickAt(codeOf(6), 2);
  const looking = files.peekDefinition();
  await tick();
  expect(peekBox()?.classList).not.toContain("left");
  expect(peekBox()?.classList).not.toContain("right");
  await looking;

  choice.toggle();
  await vi.waitFor(() => {
    expect(screen.getByRole("region", { name: "Side-by-side diff" })).toBeTruthy();
  });
  expect(peekBox()?.classList).toContain("right");
  expect(peekBox()?.classList).not.toContain("left");
});

it("draws the lines a gap left out on both sides, side by side", async () => {
  setUpGapped();
  const paired = { ...gappedFile, pairs: [{ row: 3, removed: 1, added: 1 }] };
  await shown(ready(gapped.length, { files: [paired] }), sideBySide());
  await vi.waitFor(() => {
    expect(lines()).toContain("↓Whole file");
  });

  await fireEvent.click(screen.getByRole("button", { name: "Show 20 more lines" }));

  await vi.waitFor(() => {
    expect(lines()).toContain("109 def f109109 def f109");
  });
  expect(lines()).toContain("51-b51+B");
});

it("keeps the row at the top in view as the view switches", async () => {
  core.pullRequestRows.mockResolvedValue(ok(changed));
  const choice = new DiffViewChoice();
  await shown(ready(changed.length, { files: [changedFile] }), choice);
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾a.py+2 −3");
  });
  const diff = screen.getByRole("region", { name: "Diff" });
  // Five pixels into row 7, the context line "d", which shows at place 6 side by side.
  diff.scrollTop = 7 * 20 + 5;
  await fireEvent.scroll(diff);

  choice.toggle();
  await vi.waitFor(() => {
    expect(diff.scrollTop).toBe(6 * 20 + 5);
  });
  await fireEvent.scroll(diff);
  choice.toggle();
  await vi.waitFor(() => {
    expect(diff.scrollTop).toBe(7 * 20 + 5);
  });
  // At the top, the tab stays there.
  diff.scrollTop = 0;
  await fireEvent.scroll(diff);
  choice.toggle();
  await vi.waitFor(() => {
    expect(screen.getByRole("region", { name: "Side-by-side diff" })).toBe(diff);
  });
  expect(diff.scrollTop).toBe(0);
});

/** The diff of `rows` with an open thread of two comments under row 2, which takes 7 places until it's
 * measured, and a resolved one under row 4, folded to one place: row 5 shows at place 13. */
const threadedDiff = () =>
  ready(rows.length, { threads: [diffThread("T1", 2, "open", 2), diffThread("T2", 4, "resolved")] });

const threadBoxes = () => screen.getAllByRole("group", { name: "Review thread" });

it("draws each thread under its line, and a resolved one folded until a click opens it", async () => {
  await shown(threadedDiff());
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾notes.txt → news.txt+1 −1");
  });

  expect(threadBoxes().map((box) => box.style.top)).toEqual([`${String(3 * 20)}px`, `${String(12 * 20)}px`]);
  const rowAt = (text: string) =>
    [...document.querySelectorAll<HTMLElement>(".row")].find((row) => row.textContent === text);
  expect(rowAt("2-old line")?.style.top).toBe(`${String(10 * 20)}px`);
  const folded = screen.getByRole("button", { name: "some-reviewer · 1 comment, Resolved" });
  expect(folded.getAttribute("aria-expanded")).toBe("false");

  await fireEvent.click(folded);

  expect(folded.getAttribute("aria-expanded")).toBe("true");
  expect(threadBoxes()[1]?.textContent).toContain("Why?");
});

it("measures each open thread, and keeps the row at the top in view as a thread above it shrinks", async () => {
  const observed: { element: Element; heard: () => void }[] = [];
  onTestFinished(() => {
    vi.unstubAllGlobals();
  });
  vi.stubGlobal(
    "ResizeObserver",
    class {
      readonly #heard: () => void;
      constructor(heard: () => void) {
        this.#heard = heard;
      }
      observe(element: Element) {
        observed.push({ element, heard: this.#heard });
      }
      unobserve() {}
      disconnect() {}
    },
  );
  await shown(threadedDiff());
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾notes.txt → news.txt+1 −1");
  });
  const diff = screen.getByRole("region", { name: "Diff" });
  // A thread below the top that opens leaves the tab where it is.
  diff.scrollTop = 20 + 5;
  await fireEvent.scroll(diff);
  await fireEvent.click(screen.getByRole("button", { name: "some-reviewer · 1 comment, Resolved" }));
  await nextTask();
  expect(diff.scrollTop).toBe(20 + 5);
  await fireEvent.click(screen.getByRole("button", { name: "some-reviewer · 1 comment, Resolved" }));
  // Five pixels into row 5, the second file's header.
  diff.scrollTop = 13 * 20 + 5;
  await fireEvent.scroll(diff);
  const [open] = threadBoxes();
  Object.defineProperty(open, "offsetHeight", { value: 95 });

  // The open thread now takes 5 places, and the folded one stays at one.
  for (const { heard } of observed) heard();

  await vi.waitFor(() => {
    expect(diff.scrollTop).toBe(11 * 20 + 5);
  });
  expect(threadBoxes()[1]?.style.top).toBe(`${String(10 * 20)}px`);
});

it("scrolls to the thread it moves to, with a few rows of its code above it", async () => {
  const files = await shown(threadedDiff());
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾notes.txt → news.txt+1 −1");
  });
  const diff = screen.getByRole("region", { name: "Diff" });

  // The resolved thread opens, and takes 4 places from place 12.
  files.reveal("T2");
  await vi.waitFor(() => {
    expect(diff.scrollTop).toBe((12 - 3) * 20);
  });
  expect(files.jump).toBeUndefined();
  // A thread the layout doesn't show leaves the tab where it is.
  files.jump = { id: "gone" };
  await nextTask();
  expect(diff.scrollTop).toBe((12 - 3) * 20);
  expect(files.jump).toBeUndefined();
});

it("scrolls to the change it moves to, with a few rows of code above it", async () => {
  core.pullRequestRows.mockResolvedValue(ok(changed));
  const files = await shown(ready(changed.length, { files: [changedFile] }));
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾a.py+2 −3");
  });

  files.nextChange(1);
  files.nextChange(1);

  await vi.waitFor(() => {
    expect(screen.getByRole("region", { name: "Diff" }).scrollTop).toBe((8 - 3) * 20);
  });
});

/** The text of each match the rows mark, and whether it is the one the tab is on. */
const marks = () =>
  [...document.querySelectorAll(".row .match, .row .current")].map((mark) => [
    mark.textContent,
    mark.classList.contains("current"),
  ]);

/** The Files tab of `changed`, in the view `choice` holds, with its search open, once its rows came. */
const searching = async (choice = new DiffViewChoice()) => {
  core.pullRequestRows.mockResolvedValue(ok(changed));
  const files = await shown(ready(changed.length, { files: [changedFile] }), choice);
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾a.py+2 −3");
  });
  files.openSearch();
  return { files, box: await screen.findByRole("textbox", { name: "Find" }) };
};

it("searches every row from its box, marks the matches, and moves between them with Enter and its buttons", async () => {
  core.pullRequestFind.mockResolvedValue(
    foundText([
      [3, 0, 1],
      [6, 0, 1],
    ]),
  );
  const { box } = await searching();
  const status = () => screen.getByRole("search").querySelector(".count")?.textContent;

  await fireEvent.input(box, { target: { value: "b" } });
  await vi.waitFor(() => {
    expect(status()).toBe("1 of 2");
  });
  expect(marks()).toEqual([
    ["b", true],
    ["B", false],
  ]);
  await fireEvent.keyDown(box, { key: "Enter" });
  expect([status(), marks()]).toEqual([
    "2 of 2",
    [
      ["b", false],
      ["B", true],
    ],
  ]);
  await fireEvent.keyDown(box, { key: "Enter", shiftKey: true });
  expect(status()).toBe("1 of 2");
  await fireEvent.click(screen.getByRole("button", { name: "Next match" }));
  expect(status()).toBe("2 of 2");
  await fireEvent.click(screen.getByRole("button", { name: "Previous match" }));
  expect(status()).toBe("1 of 2");
  await fireEvent.keyDown(box, { key: "a" });
  expect(status()).toBe("1 of 2");
});

it("says when it finds nothing, with nowhere to move, and when the core stopped counting", async () => {
  core.pullRequestFind.mockResolvedValueOnce(foundText([]));
  const { box } = await searching();
  const status = () => screen.getByRole("search").querySelector(".count")?.textContent;

  await fireEvent.input(box, { target: { value: "zz" } });
  await vi.waitFor(() => {
    expect(status()).toBe("No results");
  });
  const moves = ["Previous match", "Next match"].map((name) => screen.getByRole("button", { name }));
  expect(moves.map((button) => (button as HTMLButtonElement).disabled)).toEqual([true, true]);
  core.pullRequestFind.mockResolvedValueOnce(foundText([[3, 0, 1]], true));
  await fireEvent.input(box, { target: { value: "b" } });
  await vi.waitFor(() => {
    expect(status()).toBe("1 of 1+");
  });
});

it("closes the search on Escape or its button, handing the diff its focus back", async () => {
  const { files, box } = await searching();

  await fireEvent.keyDown(box, { key: "Escape" });
  expect(screen.queryByRole("search")).toBeNull();
  expect(document.activeElement).toBe(screen.getByRole("region", { name: "Diff" }));
  files.openSearch();
  await fireEvent.click(await screen.findByRole("button", { name: "Close" }));
  expect(screen.queryByRole("search")).toBeNull();
});

it("marks the matches side by side, a line of context's on both sides", async () => {
  core.pullRequestFind.mockResolvedValue(
    foundText([
      [2, 0, 1],
      [3, 0, 1],
      [6, 0, 1],
    ]),
  );
  const { box } = await searching(sideBySide());

  await fireEvent.input(box, { target: { value: "x" } });

  await vi.waitFor(() => {
    expect(marks()).toEqual([
      ["a", true],
      ["a", true],
      ["b", false],
      ["B", false],
    ]);
  });
});

it("says in the box why it couldn't search", async () => {
  core.pullRequestFind.mockResolvedValue(refused("gone"));
  const { box } = await searching();

  await fireEvent.input(box, { target: { value: "b" } });

  await vi.waitFor(() => {
    expect(screen.getByRole("search").querySelector(".count")?.textContent).toBe("Can't search: gone");
  });
  expect(screen.queryByRole("alert")).toBeNull();
});

it("leaves a match it shows in place, and scrolls to one it doesn't", async () => {
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(100);
  core.pullRequestFind.mockResolvedValue(
    foundText([
      [3, 0, 1],
      [10, 0, 1],
    ]),
  );
  const { box } = await searching();
  const diff = screen.getByRole("region", { name: "Diff" });

  // Rows 0 to 4 show in 100 pixels, and the tab draws the rest near them.
  await fireEvent.input(box, { target: { value: "x" } });
  await vi.waitFor(() => {
    expect(marks()).toEqual([
      ["b", true],
      ["g", false],
    ]);
  });
  expect(diff.scrollTop).toBe(0);
  await fireEvent.keyDown(box, { key: "Enter" });
  await vi.waitFor(() => {
    expect(diff.scrollTop).toBe((10 - 3) * 20);
  });
});

/** The Files tab of PR 11 once the core answered `answer`, one file at a time. */
const shownOne = async (answer: PrFiles) => {
  core.pullRequestFiles.mockResolvedValue(ok(answer));
  const files = new PrFilesState(
    "python/cpython",
    11,
    new PanesState(),
    bareDetail("python/cpython", 11),
    untimed,
    new DiffViewChoice(),
    "one",
  );
  await files.load();
  render(FilesTab, { files, now: NOW, onlink, onperson });
  return files;
};

const bar = () => screen.getByRole("navigation", { name: "File on show" });
const previousFile = () => screen.getByRole<HTMLButtonElement>("button", { name: "Previous file" });
const nextFile = () => screen.getByRole<HTMLButtonElement>("button", { name: "Next file" });
/** The segments of the header's switch, All files then One file. */
const segments = (): [HTMLElement, HTMLElement] => {
  const group = within(screen.getByRole("group", { name: "Files" }));
  return [group.getByRole("button", { name: "All files" }), group.getByRole("button", { name: "One file" })];
};

it("shows one file at a time under a bar that counts the files, and walks them with its arrows", async () => {
  await shownOne(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾notes.txt → news.txt+1 −1");
  });

  expect(bar().textContent.replace(/\s+/g, " ").trim()).toBe("‹1 of 2› news.txt");
  expect(lines()).toHaveLength(5);
  expect(previousFile().disabled).toBe(true);
  expect(nextFile().title).toBe("Next file (Alt+PageDown)");
  expect(pressed()).toEqual(["false", "true"]);
  await fireEvent.click(nextFile());
  await vi.waitFor(() => {
    expect(lines()).toEqual(["▾logo.pngbinary", "Binary files differ", "ast.py+0 −0"]);
  });
  expect(bar().textContent.replace(/\s+/g, " ").trim()).toBe("‹2 of 2› logo.png");
  expect(nextFile().disabled).toBe(true);
  await fireEvent.click(previousFile());
  expect(bar().textContent).toContain("1 of 2");
});

it("switches between all the files and one at a time from the header's switch, keeping the row at the top", async () => {
  const files = await shown(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾notes.txt → news.txt+1 −1");
  });
  const diff = screen.getByRole("region", { name: "Diff" });
  const [all, one] = segments();
  expect(pressed()).toEqual(["true", "false"]);
  // Only the segment that switches has a tooltip, and it names the key that does the same.
  expect([all.title, one.title]).toEqual(["", "One file (Ctrl+K O)"]);
  expect(screen.queryByRole("navigation", { name: "File on show" })).toBeNull();
  // A click on the segment on show leaves the tab as it is.
  await fireEvent.click(all);
  expect([files.mode, pressed()]).toEqual(["all", ["true", "false"]]);
  // Five pixels into row 6, of the second file, which shows at its page's place 1.
  diff.scrollTop = 6 * 20 + 5;
  await fireEvent.scroll(diff);

  await fireEvent.click(one);
  await vi.waitFor(() => {
    expect(diff.scrollTop).toBe(20 + 5);
  });
  expect([files.mode, bar().textContent.includes("2 of 2"), pressed()]).toEqual([
    "one",
    true,
    ["false", "true"],
  ]);
  expect([all.title, one.title]).toEqual(["All files (Ctrl+K O)", ""]);
  await fireEvent.click(one);
  expect([files.mode, bar().textContent.includes("2 of 2")]).toEqual(["one", true]);
  await fireEvent.scroll(diff);
  await fireEvent.click(all);
  await vi.waitFor(() => {
    expect(diff.scrollTop).toBe(6 * 20 + 5);
  });
  expect(pressed()).toEqual(["true", "false"]);
});

it("names a remapped key in the tooltip of the segment that switches", async () => {
  await shown(ready(rows.length));
  try {
    remapKeys({ toggle_files_mode: "ctrl+alt+o" });
    await tick();
    const remapped = segments()[1].title;
    remapKeys({ toggle_files_mode: "" });
    await tick();

    expect([remapped, segments()[1].title]).toEqual(["One file (Ctrl+Alt+O)", "One file"]);
  } finally {
    remapKeys({});
  }
});

it("scrolls to the header of the next file with all the files, and to the very top for the NEWS entries", async () => {
  const news: NewsEntry[] = [{ path: "logo.png", section: "Library", issue: null, blocks: [] }];
  const files = await shown(ready(rows.length, { news }));
  await vi.waitFor(() => {
    expect(lines()[0]).toBe("▾notes.txt → news.txt+1 −1");
  });
  const diff = screen.getByRole("region", { name: "Diff" });

  files.nextFile(1);
  files.nextFile(1);
  await vi.waitFor(() => {
    expect(diff.scrollTop).toBe(5 * 20);
  });
  await fireEvent.scroll(diff);
  files.nextFile(-1);
  await vi.waitFor(() => {
    expect(diff.scrollTop).toBe(0);
  });
  await fireEvent.scroll(diff);
  files.nextFile(-1);
  await vi.waitFor(() => {
    expect(files.jump).toBeUndefined();
  });
  // A page the layout doesn't show leaves the tab where it is.
  diff.scrollTop = 40;
  files.jump = { page: { kind: "file", file: 9 } };
  await nextTask();
  expect([diff.scrollTop, files.jump]).toEqual([40, undefined]);
});

it("puts the NEWS entries on a page of their own, and a NEWS entry's Show file goes to its file", async () => {
  const news: NewsEntry[] = [{ path: "logo.png", section: "Library", issue: null, blocks: [] }];
  await shownOne(ready(rows.length, { news }));

  expect(bar().textContent.replace(/\s+/g, " ").trim()).toBe("‹› NEWS entries");
  screen.getByRole("article", { name: "NEWS entry in Library" });
  expect(lines()).toEqual([]);
  await fireEvent.click(screen.getByRole("button", { name: "Show file" }));

  await vi.waitFor(() => {
    expect(bar().textContent).toContain("2 of 2");
  });
  expect(screen.queryByRole("region", { name: "NEWS entries" })).toBeNull();
});

it("gives the threads on files no longer in the diff a last page of their own", async () => {
  const files = await shownOne(
    ready(rows.length, {
      threads: [diffThread("lost", { kind: "gone", path: "Lib/old.py", code: null }, "open")],
    }),
  );
  files.showFile(1);
  await fireEvent.click(nextFile());

  await vi.waitFor(() => {
    expect(lines()).toEqual(["On files no longer in the diff"]);
  });
  expect(bar().textContent.replace(/\s+/g, " ").trim()).toBe("‹› On files no longer in the diff");
  expect(threadBoxes()).toHaveLength(1);
});

/** The `.side` halves of the row at DOM index `rowIndex`, side by side. */
const sidesOf = (rowIndex: number) => [
  ...(document.querySelectorAll(".row")[rowIndex]?.querySelectorAll(".side") ?? []),
];

/** The DOM index of the row showing diff row `row`, side by side. */
const rowIndexOf = (row: number) =>
  [...document.querySelectorAll(".row")].findIndex(
    (element) => element.querySelector(`.text[data-row="${String(row)}"]`) !== null,
  );

/** The code of the row `row` of the tab, on its `half` side by side. */
const codeOf = (row: number, half = 0) =>
  document.querySelectorAll(".row")[row]?.querySelectorAll(".text")[half] as Element;

/** The button in the header of the diff's second file, which a click collapses below the rows these tests
 * click. */
const secondHeader = () => screen.getByRole("button", { name: "▾logo.png" });

/** The picked word on each line of code that has one, as its pieces join up around the caret, and the text
 * of the row it is on. */
const picked = () =>
  [...document.querySelectorAll(".text")]
    .filter((code) => code.querySelector(".picked") !== null)
    .map((code) => [
      [...code.querySelectorAll(".picked")].map((piece) => piece.textContent).join(""),
      code.closest(".row")?.textContent,
    ]);

/** The elements carrying the picked-line highlight, with their text content. */
const pickedLines = () => [...document.querySelectorAll(".picked-line")].map((line) => line.textContent);

it("puts the caret on the word a click lands on and highlights that word and its unified row", async () => {
  const files = await shown(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[4]).toBe("2+new line");
  });

  // Six characters in, past the marker and inside "line".
  await clickAt(codeOf(4), 6);

  expect(picked()).toEqual([["line", "2+new line"]]);
  expect(pickedLines()).toEqual(["2+new line"]);
  const addedRow = document.querySelectorAll(".row")[4];
  expect(addedRow?.matches(".code-lines .row.added.picked-line")).toBe(true);
  expect(codeOf(4).querySelectorAll(".caret")).toHaveLength(1);
  expect(lines()[4]).toBe("2+new line");
  expect(files.picked).toMatchObject({ word: "line", side: "head", line: 2 });
  await clickAt(codeOf(3), 2);
  expect(picked()).toEqual([["old", "2-old line"]]);
  expect(pickedLines()).toEqual(["2-old line"]);
  expect(addedRow?.classList.contains("picked-line")).toBe(false);
  expect(document.querySelectorAll(".row")[3]?.matches(".code-lines .row.removed.picked-line")).toBe(true);
  expect(files.picked).toMatchObject({ word: "old", side: "base", line: 2 });
});

it("keeps the picked-line highlight when a picked unified row scrolls out of view and returns", async () => {
  await shown(ready(10 * CHUNK));
  await vi.waitFor(() => {
    expect(lines()[4]).toBe("2+new line");
  });

  await clickAt(codeOf(4), 6);
  expect(pickedLines()).toEqual(["2+new line"]);

  const diff = screen.getByRole("region", { name: "Diff" });
  diff.scrollTop = 4 * CHUNK * 20;
  await fireEvent.scroll(diff);
  expect(pickedLines()).toEqual([]);

  diff.scrollTop = 0;
  await fireEvent.scroll(diff);
  await vi.waitFor(() => {
    expect(lines()[4]).toBe("2+new line");
  });
  expect(pickedLines()).toEqual(["2+new line"]);
  expect(document.querySelectorAll(".row")[4]?.matches(".code-lines .row.added.picked-line")).toBe(true);
});

it("highlights an expanded context row when a word is picked in unified mode", async () => {
  setUpGapped();
  await shown(ready(gapped.length, { files: [gappedFile] }));
  await vi.waitFor(() => {
    expect(lines()[2]).toBe("5050 a");
  });

  await fireEvent.click(screen.getAllByRole("button", { name: "Show 20 more lines" })[0] as HTMLElement);
  await vi.waitFor(() => {
    expect(lines()).toContain("109109 def f109");
  });
  const expanded = lines().indexOf("109109 def f109");
  await clickAt(codeOf(expanded), 6);

  expect(pickedLines()).toEqual(["109109 def f109"]);
  expect(
    document.querySelectorAll(".row")[expanded]?.matches(".code-lines .row.context.expanded.picked-line"),
  ).toBe(true);
});

it("drops the pick on a click on no word, keeps it through a drag or a button, and never picks a hunk", async () => {
  const files = await shown(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[4]).toBe("2+new line");
  });
  await clickAt(codeOf(4), 2);
  expect(pickedLines()).toEqual(["2+new line"]);

  const range = document.createRange();
  range.selectNodeContents(codeOf(3));
  getSelection()?.removeAllRanges();
  getSelection()?.addRange(range);
  await fireEvent.click(codeOf(3));
  expect(files.picked?.word).toBe("new");
  expect(pickedLines()).toEqual(["2+new line"]);
  await clickAt(secondHeader(), 0);
  expect(files.picked?.word).toBe("new");
  expect(pickedLines()).toEqual(["2+new line"]);

  // Before the row's marker.
  await clickAt(codeOf(4), 0);
  expect([files.picked, picked(), pickedLines()]).toEqual([undefined, [], []]);
  await clickAt(codeOf(4), 2);
  await clickAt(codeOf(1), 4);
  expect([files.picked, pickedLines()]).toEqual([undefined, []]);
  await clickAt(codeOf(4), 2);
  await clickAt(document.querySelectorAll(".row")[4]?.querySelector(".number") as Element, 0);
  expect([files.picked, pickedLines()]).toEqual([undefined, []]);

  // Past the end of a line, or on a number the user can't select, the browser leaves the caret in code.
  const row = document.querySelectorAll(".row")[4] as Element;
  for (const target of [row, row.querySelector(".number") as Element]) {
    await clickAt(codeOf(4), 9);
    expect(files.picked?.word).toBe("line");
    expect(pickedLines()).toEqual(["2+new line"]);
    await fireEvent.click(target);
    expect([files.picked, pickedLines()]).toEqual([undefined, []]);
  }
});

it("selects nothing on a double-click whose first click picked no word", async () => {
  const files = await shown(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[4]).toBe("2+new line");
  });
  await clickAt(codeOf(4), 6);
  getSelection()?.removeAllRanges();

  await clickAt(secondHeader(), 0);
  await fireEvent.dblClick(codeOf(4), { detail: 2 });
  await tick();

  expect(files.picked?.caret).toBe(5);
  expect(getSelection()?.toString()).toBe("");
  // Nor on one whose word went before the double-click came, as with a newer diff.
  await clickAt(codeOf(4), 6);
  files.dropPick();
  await fireEvent.dblClick(codeOf(4), { detail: 2 });
  await tick();
  expect([files.picked, getSelection()?.toString()]).toEqual([undefined, ""]);
});

it("selects the word on a double-click, however far the browser's own word runs", async () => {
  const files = await shown(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[4]).toBe("2+new line");
  });

  await clickAt(codeOf(4), 6);
  // The browser selects the whole line, as its word runs through the space.
  getSelection()?.selectAllChildren(codeOf(4));
  await fireEvent.click(codeOf(4), { detail: 2 });
  await fireEvent.dblClick(codeOf(4), { detail: 2 });

  await vi.waitFor(() => {
    expect(getSelection()?.toString()).toBe("line");
  });
  expect(files.picked).toMatchObject({ word: "line", caret: null });
  expect(picked()).toEqual([["line", "2+new line"]]);
  expect(codeOf(4).querySelectorAll(".caret")).toHaveLength(0);
});

/** ty's one hit, at line `line` of news.txt at `side`. */
/** A hit in the renamed file at `side`, which names it by its old path at the base. */
const oneHit = (side: "base" | "head", line: number) => {
  const path = side === "base" ? "notes.txt" : "news.txt";
  return ok({
    state: "found",
    hits: [{ place: { kind: "repository", path, side, commit: side }, line, column: 0, text: "" }],
  });
};
const mark = () => document.querySelector<HTMLElement>(".mark");

it("goes to the definition on a Ctrl+click, and marks the whole line it lands on", async () => {
  core.definitions.mockResolvedValue(oneHit("head", 2));
  core.pullRequestRow.mockResolvedValue(ok({ kind: "row", row: 4 }));
  const files = await shown(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[2]).toBe("11 Notes");
  });

  // A plain click only picks the word.
  await clickAt(codeOf(2), 2);
  expect(core.definitions).not.toHaveBeenCalled();
  expect(files.picked).toMatchObject({ word: "Notes", line: 1 });
  await clickAt(codeOf(2), 2, { ctrlKey: true });
  await vi.waitFor(() => {
    expect(mark()).not.toBeNull();
  });

  // Landing moves the caret to the definition's word so the user can follow another from there.
  expect(files.picked).toMatchObject({ word: "new", line: 2 });
  expect(mark()?.style.top).toBe(rowAt("2+new line")?.style.top);
  expect(mark()?.className).toMatch(/^mark\b/);
  // The diff's code takes window.css's size, and the mark its colour, which only a mark inside code takes.
  expect(screen.getByRole("region", { name: "Diff" }).classList).toContain("code-lines");
  expect(mark()?.matches(".code-lines .landed")).toBe(true);
  expect(mark()?.classList).not.toContain("head");
  // Once faded the mark goes, so the line isn't marked again when it shows again, while the picked line
  // stays highlighted.
  expect(rowAt("2+new line")?.classList.contains("picked-line")).toBe(true);
  await fireEvent.animationEnd(mark() as HTMLElement);
  expect(mark()).toBeNull();
  expect(files.marked).toBeUndefined();
  expect(rowAt("2+new line")?.classList.contains("picked-line")).toBe(true);
});

it("goes to the definition on a Cmd+click on macOS, where Ctrl+click is the system's", async () => {
  const platform = vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  core.definitions.mockResolvedValue(oneHit("head", 2));
  core.pullRequestRow.mockResolvedValue(ok({ kind: "row", row: 4 }));
  await shown(ready(rows.length));
  // The tab read the platform as it was drawn.
  platform.mockRestore();
  await vi.waitFor(() => {
    expect(lines()[2]).toBe("11 Notes");
  });

  await clickAt(codeOf(2), 2, { ctrlKey: true });
  const afterCtrl = core.definitions.mock.calls.length;
  await clickAt(codeOf(2), 2, { metaKey: true });

  expect(afterCtrl).toBe(0);
  expect(core.definitions).toHaveBeenCalledOnce();
});

it("marks only the half of the hit's side side by side", async () => {
  core.definitions.mockResolvedValueOnce(oneHit("base", 2));
  core.pullRequestRow.mockResolvedValueOnce(ok({ kind: "row", row: 3 }));
  const files = await shown(ready(rows.length), sideBySide());
  await vi.waitFor(() => {
    expect(lines()[2]).toBe("1 Notes1 Notes");
  });
  await clickAt(codeOf(2, 1), 2);

  await files.goToDefinition();
  await tick();

  expect(mark()?.classList).toContain("base");
});

it("says Go to definition found nothing beside the toggle", async () => {
  core.definitions.mockResolvedValue(ok({ state: "found", hits: [] }));
  const files = await shown(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[2]).toBe("11 Notes");
  });
  await clickAt(codeOf(2), 2);

  await files.goToDefinition();
  await tick();

  expect(
    screen.getByText("No definition of Notes at abc. Ctrl+Shift+F searches for it.").getAttribute("role"),
  ).toBe("status");
});

it("opens a file the PR doesn't change read-only at the hit's commit, and Back returns to the diff where it was", async () => {
  const place = { kind: "repository", path: "Objects/unicodeobject.c", side: "base", commit: "fedcba987654" };
  core.definitions.mockResolvedValue(
    ok({ state: "found", hits: [{ place, line: 900, column: 4, text: "" }] }),
  );
  core.definitionCode.mockImplementation((code) => {
    const lines = [];
    for (let line = code.start; line < Math.min(code.end, 2001); line++) lines.push(`line ${String(line)}`);
    return Promise.resolve(ok({ count: 2000, lines }));
  });
  // Each line's word `line` is a keyword, as the core highlights the file parsed whole.
  core.definitionSpans.mockImplementation((code) =>
    Promise.resolve(
      ok(Array.from({ length: code.end - code.start }, () => [{ start: 0, end: 4, highlight: "keyword" }])),
    ),
  );
  const files = await shown(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[2]).toBe("11 Notes");
  });
  const diff = screen.getByRole("region", { name: "Diff" });
  diff.scrollTop = 40;
  await clickAt(codeOf(2), 2);

  await files.goToDefinition();
  const view = await vi.waitFor(() => screen.getByRole("region", { name: "File view" }));
  const code = screen.getByRole("region", { name: "Definition's code" });
  await vi.waitFor(() => {
    expect(view.querySelector(".landed")?.textContent).toBe("900line 900");
  });
  expect(view.querySelector(".landed .hl-keyword")?.textContent).toBe("line");
  // The code takes the diff's size and its landed line the diff's colour, from window.css (#754).
  expect(code.classList).toContain("code-lines");
  expect(view.querySelector(".landed")?.matches(".code-lines .landed")).toBe(true);

  expect(view.querySelector(".header")?.textContent.replace(/\s+/g, " ").trim()).toBe(
    "← Back to PR #11's diff Objects/unicodeobject.c at fedcba9 · the PR's base of PR #11 Read-only",
  );
  // The hit's line sits three rows from the top, and the keys scroll the file, not the diff under it.
  expect(code.scrollTop).toBe((900 - 1 - 3) * 20);
  expect(document.activeElement).toBe(code);
  // Only the chunks near what shows are read, at the hit's commit.
  expect(core.definitionCode.mock.calls.map(([asked]) => asked)).toEqual([
    {
      repository: "python/cpython",
      file: { kind: "repository", path: "Objects/unicodeobject.c", commit: "fedcba987654" },
      start: 801,
      end: 1001,
    },
  ]);
  expect(core.pullRequestRow).not.toHaveBeenCalled();
  expect(screen.queryByRole("group", { name: "Definition peek" })).toBeNull();
  // What the view covers takes no focus and no keys, and leaves the tree a screen reader reads.
  const segment = screen.getByRole("button", { name: "One file", hidden: true });
  expect([diff.closest("[inert]"), segment.closest("[inert]")]).toEqual([
    expect.any(HTMLElement),
    expect.any(HTMLElement),
  ]);
  expect(view.closest("[inert]")).toBeNull();

  await fireEvent.click(screen.getByRole("button", { name: "← Back to PR #11's diff" }));

  expect(screen.queryByRole("region", { name: "File view" })).toBeNull();
  expect(diff.closest("[inert]")).toBeNull();
  expect(screen.getByRole("region", { name: "Diff" })).toBe(diff);
  expect(diff.scrollTop).toBe(40);
  expect(document.activeElement).toBe(diff);
});

it("keeps the focus in the file view when its file can't be read, and says why there", async () => {
  const place = { kind: "repository", path: "Lib/gone.py", side: "base", commit: "fedcba987654" };
  core.definitions.mockResolvedValue(ok({ state: "found", hits: [{ place, line: 7, column: 4, text: "" }] }));
  const problem = "Tsugiki can't read Lib/gone.py at fedcba9: not in the mirror";
  core.definitionCode.mockResolvedValue({ status: "error", error: { kind: "not_found", message: problem } });
  const files = await shown(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[2]).toBe("11 Notes");
  });
  await clickAt(codeOf(2), 2);

  await files.goToDefinition();
  const view = await vi.waitFor(() => screen.getByRole("region", { name: "File view" }));
  const alert = await vi.waitFor(() => within(view).getByRole("alert"));

  expect(alert.textContent).toBe(problem);
  expect(document.activeElement).toBe(within(view).getByRole("region", { name: "Definition's code" }));
});

/** A hit at line `line` of `path`, at the diff's base, where the file view of `intoFileView` is too. */
const baseHit = (path: string, line: number) => ({
  place: { kind: "repository", path, side: "base", commit: "base" },
  line,
  column: 4,
  text: "",
});

/** The file view on show. */
const fileView = () => screen.getByRole("region", { name: "File view" });

/** The code of line `line` of the file view's file, once it has come, and not of a peek in the view. */
const viewLine = (line: number) =>
  vi.waitFor(() => {
    const code = fileView().querySelector(`[data-code-line="${String(line)}"]`);
    expect(code?.textContent).toBe(`line ${String(line)}`);
    return code as Element;
  });

/** The top of line `line` in the file view's code. */
const topOf = (line: number) =>
  fileView().querySelector(`[data-code-line="${String(line)}"]`)?.parentElement?.style.top;

/** Opens the file view of `Objects/unicodeobject.c` at the base, on its line 900, as Go to definition from
 * the diff does. Each of the file's 2000 lines reads `line N`, as does every other file's. Each Definition
 * peek opens where `peekLayout` says. */
const intoFileView = async (peekLayout?: () => PeekLayout) => {
  core.definitions.mockResolvedValueOnce(
    ok({ state: "found", hits: [baseHit("Objects/unicodeobject.c", 900)] }),
  );
  core.definitionCode.mockImplementation((code) => {
    const lines = [];
    for (let line = code.start; line < Math.min(code.end, 2001); line++) lines.push(`line ${String(line)}`);
    return Promise.resolve(ok({ count: 2000, lines }));
  });
  const files = await shown(ready(rows.length), undefined, undefined, peekLayout);
  await vi.waitFor(() => {
    expect(lines()[2]).toBe("11 Notes");
  });
  await clickAt(codeOf(2), 2);
  await files.goToDefinition();
  await viewLine(900);
  return { files, view: fileView() };
};

it("picks a word in the file view, and Ctrl+click goes to its definition at the view's commit, in a new view", async () => {
  const { files, view } = await intoFileView();
  const first = files.fileView;

  await clickAt(await viewLine(901), 2);
  // The pieces of the word picked join up around the caret, and its line takes the picked-line tint apart
  // from the landed line.
  const pickedThere = [...view.querySelectorAll(".picked")].map((piece) => piece.textContent).join("");
  const pickedRowThere = [...view.querySelectorAll(".picked-line")].map((line) => line.textContent);
  const landedRowThere = [...view.querySelectorAll(".landed")].map((line) => line.textContent);
  core.definitions.mockResolvedValueOnce(ok({ state: "found", hits: [baseHit("Objects/abstract.c", 30)] }));
  await clickAt(await viewLine(901), 2, { ctrlKey: true });
  await vi.waitFor(() => {
    expect(fileView().querySelector(".path")?.textContent).toBe("Objects/abstract.c");
  });

  expect(pickedThere).toBe("line");
  expect(pickedRowThere).toEqual(["901line 901"]);
  expect(landedRowThere).toEqual(["900line 900"]);
  expect(core.definitions.mock.calls[1]?.[0]).toMatchObject({
    path: "Objects/unicodeobject.c",
    side: "base",
    line: 901,
    column: 0,
  });
  expect(files.fileView).not.toBe(first);
  // The new view draws afresh, and its code takes the focus.
  expect(fileView()).not.toBe(view);
  expect(document.activeElement).toBe(within(fileView()).getByRole("region", { name: "Definition's code" }));
});

it("goes to the diff from the file view on a hit in a file the PR changes, and marks the line there", async () => {
  const { files } = await intoFileView();
  await clickAt(await viewLine(900), 2);
  core.definitions.mockResolvedValueOnce(oneHit("head", 2));
  core.pullRequestRow.mockResolvedValue(ok({ kind: "row", row: 4 }));

  await files.goToDefinition();
  await vi.waitFor(() => {
    expect(mark()).not.toBeNull();
  });

  expect(screen.queryByRole("region", { name: "File view" })).toBeNull();
  expect(mark()?.style.top).toBe(rowAt("2+new line")?.style.top);
  expect(document.activeElement).toBe(screen.getByRole("region", { name: "Diff" }));
});

it("scrolls to a definition in the file view's own file and marks it, each time Go to definition lands there", async () => {
  const { files, view } = await intoFileView();
  const first = files.fileView;
  const code = within(view).getByRole("region", { name: "Definition's code" });
  await clickAt(await viewLine(901), 2);
  core.definitions.mockResolvedValue(ok({ state: "found", hits: [baseHit("Objects/unicodeobject.c", 120)] }));

  await files.goToDefinition();
  await vi.waitFor(() => {
    expect(view.querySelector(".landed")?.textContent).toBe("120line 120");
  });
  const landed = code.scrollTop;
  code.scrollTop = 0;
  await fireEvent.scroll(code);
  await clickAt(await viewLine(5), 2);
  await files.goToDefinition();
  await tick();

  // The line sits three rows from the top, though it is the one marked.
  expect([landed, code.scrollTop]).toEqual([(120 - 1 - 3) * 20, (120 - 1 - 3) * 20]);
  expect(view.querySelectorAll(".landed")).toHaveLength(1);
  // The caret moves to the word the hit names, as its line has come by now, so the next F12 asks from it.
  expect(files.fileView?.code.pick).toMatchObject({ line: 120, word: "line", caret: 4 });
  await tick();
  expect(view.querySelector('[data-code-line="5"] .picked')).toBeNull();
  expect(files.fileView).toBe(first);
  expect(fileView()).toBe(view);
});

it("says in the file view's header what Go to definition does there, and that it found nothing", async () => {
  const { files, view } = await intoFileView();
  await clickAt(await viewLine(900), 2);
  core.definitions.mockResolvedValueOnce(ok({ state: "found", hits: [] }));

  await files.goToDefinition();
  await tick();

  expect(within(view).getByRole("status").textContent).toBe(
    "No definition of line at base. Ctrl+Shift+F searches for it.",
  );
});

it("opens the peek under the file view's line, pushing the lines after it down, and closes it before the view", async () => {
  const { files, view } = await intoFileView();
  await clickAt(await viewLine(900), 2);
  core.definitions.mockResolvedValueOnce(ok({ state: "found", hits: [baseHit("Objects/abstract.c", 30)] }));

  await files.peekDefinition();
  const peek = await vi.waitFor(() => within(view).getByRole("group", { name: "Definition peek" }));
  const opened = [topOf(900), peek.style.top, topOf(901), files.peekOpened];
  // A click in the peek's code picks a word there, and leaves the word picked in the view.
  const inPeek = await vi.waitFor(() => {
    const code = peek.querySelector('[data-code-line="30"]');
    expect(code?.textContent).toBe("line 30");
    return code as Element;
  });
  await clickAt(inPeek, 2);
  const picks = [files.peek?.code?.pick?.line, files.fileView?.code.pick?.line];
  files.closePeek();
  await tick();

  expect(opened).toEqual([`${String(899 * 20)}px`, `${String(900 * 20)}px`, `${String(918 * 20)}px`, false]);
  expect(picks).toEqual([30, 900]);
  expect(within(view).queryByRole("group", { name: "Definition peek" })).toBeNull();
  expect(topOf(901)).toBe(`${String(900 * 20)}px`);
  expect(document.activeElement).toBe(within(view).getByRole("region", { name: "Definition's code" }));
});

it("scrolls a peek that opens on the file view's last lines on screen into view as it opens", async () => {
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(100);
  const { files, view } = await intoFileView();
  const code = within(view).getByRole("region", { name: "Definition's code" });
  core.definitions.mockReturnValue(new Promise(() => {}));
  const peekAt = async (line: number) => {
    await clickAt(await viewLine(line), 2);
    void files.peekDefinition();
    await tick();
    return code.scrollTop;
  };

  // Lines 897 to 901 show in 100 pixels. The peek under line 901 scrolls up as far as that line can go.
  const low = await peekAt(901);
  files.closePeek();
  code.scrollTop = (900 - 1 - 3) * 20;
  await fireEvent.scroll(code);
  // One under line 897, at the top already, scrolls nothing.
  const high = await peekAt(897);

  expect([low, high]).toEqual([900 * 20, (900 - 1 - 3) * 20]);
});

it("holds the file view's top line in place as a peek above it opens, shrinks, resizes and closes", async () => {
  const { files, view } = await intoFileView();
  const code = within(view).getByRole("region", { name: "Definition's code" });
  // Line 897 is at the top, and the peek opens under line 880, out of sight above it.
  await clickAt(await viewLine(880), 2);
  let answer: (found: unknown) => void = () => {};
  core.definitions.mockReturnValueOnce(
    new Promise((resolve) => {
      answer = resolve;
    }),
  );
  const top = 896 * 20;

  const looking = files.peekDefinition();
  await tick();
  const opened = code.scrollTop;
  answer(ok({ state: "found", hits: [] }));
  await looking;
  await tick();
  const shrunk = code.scrollTop;
  files.closePeek();
  await tick();
  const closed = code.scrollTop;

  expect([opened, shrunk, closed]).toEqual([top + 18 * 20, top + 2 * 20, top]);
});

it("keeps a top inside the file view's peek inside it as the peek's rows change", async () => {
  const { files, view } = await intoFileView();
  const code = within(view).getByRole("region", { name: "Definition's code" });
  await clickAt(await viewLine(880), 2);
  core.definitions.mockReturnValue(new Promise(() => {}));
  void files.peekDefinition();
  await tick();
  // The peek takes rows 880 to 897, from 17600 pixels down. The top goes 15 rows into it.
  code.scrollTop = (880 + 15) * 20;
  await fireEvent.scroll(code);

  files.panes.peek = 20;
  await tick();
  const grown = code.scrollTop;
  files.panes.peek = 5;
  await tick();

  // A top past the peek's new end goes to the end, where the line after the peek starts.
  expect([grown, code.scrollTop]).toEqual([(880 + 15) * 20, (880 + 5) * 20]);
});

it("clears the picked-line highlight in the file view while keeping its destination marker", async () => {
  const { view } = await intoFileView();

  await clickAt(await viewLine(900), 2);
  const landed = view.querySelector(".landed");
  expect(landed?.textContent).toBe("900line 900");
  expect(landed?.matches(".code-lines .line.landed.picked-line")).toBe(true);

  await clickAt(landed?.querySelector(".number") as Element, 0);
  expect(view.querySelectorAll(".picked-line")).toHaveLength(0);
  expect(view.querySelector(".landed")?.textContent).toBe("900line 900");
});

it("picks a word side by side on the half it was clicked on, and on the lines a gap left out", async () => {
  setUpGapped();
  const paired = { ...gappedFile, pairs: [{ row: 3, removed: 1, added: 1 }] };
  const files = await shown(ready(gapped.length, { files: [paired] }), sideBySide());
  await vi.waitFor(() => {
    expect(lines()[2]).toBe("50 a50 a");
  });

  // A line of context shows on both halves, and only the one clicked on takes the pick and line tint.
  await clickAt(codeOf(2, 1), 1);
  expect(files.picked).toMatchObject({ word: "a", side: "head", line: 50, column: "right" });
  expect(codeOf(2, 0).querySelector(".picked")).toBeNull();
  expect(codeOf(2, 1).querySelector(".picked")?.textContent).toBe("a");
  expect(document.querySelectorAll(".row")[2]?.classList.contains("picked-line")).toBe(false);
  expect(sidesOf(2).map((side) => side.classList.contains("picked-line"))).toEqual([false, true]);
  expect(pickedLines()).toEqual(["50 a"]);

  // Removed and added halves retain their diff classes and highlight only the clicked side.
  await clickAt(codeOf(3, 0), 1);
  expect(files.picked).toMatchObject({ word: "b", side: "base", line: 51 });
  expect(sidesOf(2).map((side) => side.classList.contains("picked-line"))).toEqual([false, false]);
  expect(sidesOf(3)[0]?.matches(".code-lines .side.removed.picked-line")).toBe(true);
  expect(sidesOf(3)[1]?.classList.contains("picked-line")).toBe(false);
  expect(sidesOf(3)[1]?.classList.contains("added")).toBe(true);

  await clickAt(codeOf(3, 1), 1);
  expect(files.picked).toMatchObject({ word: "B", side: "head", line: 51 });
  expect(sidesOf(3)[0]?.classList.contains("picked-line")).toBe(false);
  expect(sidesOf(3)[0]?.classList.contains("removed")).toBe(true);
  expect(sidesOf(3)[1]?.matches(".code-lines .side.added.picked-line")).toBe(true);

  await fireEvent.click(screen.getAllByRole("button", { name: "Show 20 more lines" })[0] as HTMLElement);
  await vi.waitFor(() => {
    expect(lines()).toContain("109 def f109109 def f109");
  });
  const expanded = lines().indexOf("109 def f109109 def f109");
  await clickAt(codeOf(expanded, 0), 6);
  expect(files.picked).toMatchObject({ word: "f109", side: "head", line: 109, column: "left" });
  expect(picked()).toEqual([["f109", "109 def f109109 def f109"]]);
  expect(sidesOf(expanded)[0]?.matches(".code-lines .side.context.expanded.picked-line")).toBe(true);
  expect(sidesOf(expanded)[1]?.classList.contains("picked-line")).toBe(false);
  expect(pickedLines()).toEqual(["109 def f109"]);

  await clickAt(sidesOf(expanded)[0]?.querySelector(".number") as Element, 0);
  expect([files.picked, pickedLines()]).toEqual([undefined, []]);
});

const peekBox = () => screen.queryByRole("group", { name: "Definition peek" });
/** The words of the peek's header, and of the line under it. */
const peekText = () =>
  [".header", ".body"].map((part) => peekBox()?.querySelector(part)?.textContent.replace(/\s+/g, " ").trim());
const rowAt = (text: string) =>
  [...document.querySelectorAll<HTMLElement>(".row")].find((row) => row.textContent === text);
/** The peek's code lines that show: each line's number and text, marked with `*` for the hit's. */
const peekCode = () =>
  [...(peekBox()?.querySelectorAll<HTMLElement>(".line") ?? [])].map(
    (line) => `${line.classList.contains("landed") ? "*" : ""}${line.textContent}`,
  );

/** A file of `count` lines, line N of which reads `line N`, as the core reads a hit's file. */
const fileOf = (count: number) => core.definitionCode.mockImplementation(fileLines(count));

it("opens the Definition peek under the picked line, names the hit, shows its code and pushes the rows after it down", async () => {
  const hit = (path: string, line: number, text: string) => ({
    place: { kind: "repository" as const, path, side: "head" as const, commit: "abc" },
    line,
    column: 4,
    text,
  });
  core.definitions.mockResolvedValue(
    ok({
      state: "found",
      hits: [hit("Lib/news.py", 12, "def new(text):"), hit("Lib/old.py", 3, "new = make()")],
    }),
  );
  fileOf(30);
  const files = await shown(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[4]).toBe("2+new line");
  });
  await clickAt(codeOf(4), 2);

  const looking = files.peekDefinition();
  await tick();
  expect(peekText()).toEqual(["new at abc · the PR's head ✕", "Searching for the definition of new…"]);
  await looking;
  await vi.waitFor(() => {
    expect(peekCode()).toContain("*12line 12");
  });

  expect(peekText()[0]).toBe("new Lib/news.py:12 at abc · the PR's head 1 of 2 Open ✕");
  expect(peekCode().slice(0, 3)).toEqual(["1line 1", "2line 2", "3line 3"]);
  expect(core.definitionCode).toHaveBeenCalledWith({
    repository: "python/cpython",
    file: { kind: "repository", path: "Lib/news.py", commit: "abc" },
    start: 1,
    end: 201,
  });
  expect(peekBox()?.style.top).toBe(`${String(5 * 20)}px`);
  expect(peekBox()?.style.height).toBe(`${String(18 * 20)}px`);
  expect(rowAt("▾logo.pngbinary")?.style.top).toBe(`${String(23 * 20)}px`);
});

it("lists the hits beside the code, and shows the one a click or ↑ ↓ picks", async () => {
  const hit = (path: string, line: number) => ({
    place: { kind: "repository" as const, path, side: "head" as const, commit: "abc" },
    line,
    column: 4,
    text: `new = ${String(line)}`,
  });
  core.definitions.mockResolvedValue(
    ok({ state: "found", hits: [hit("Lib/news.py", 12), hit("Lib/old.py", 3), hit("Lib/odd.py", 5)] }),
  );
  fileOf(30);
  const files = await shown(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[4]).toBe("2+new line");
  });
  await clickAt(codeOf(4), 2);
  await files.peekDefinition();
  const list = await vi.waitFor(() => screen.getByRole("listbox", { name: "Definitions" }));
  const options = within(list).getAllByRole("option");
  expect(options.map((option) => option.textContent)).toEqual([
    "Lib/news.py:12 new = 12",
    "Lib/old.py:3 new = 3",
    "Lib/odd.py:5 new = 5",
  ]);

  await fireEvent.click(options[2] as HTMLElement);
  await vi.waitFor(() => {
    expect(peekCode()).toContain("*5line 5");
  });
  expect(peekText()[0]).toBe("new Lib/odd.py:5 at abc · the PR's head 3 of 3 Open ✕");
  expect(core.definitionCode).toHaveBeenLastCalledWith(
    expect.objectContaining({ file: { kind: "repository", path: "Lib/odd.py", commit: "abc" } }),
  );

  await fireEvent.keyDown(list, { key: "ArrowUp" });
  await vi.waitFor(() => {
    expect(peekText()[0]).toBe("new Lib/old.py:3 at abc · the PR's head 2 of 3 Open ✕");
  });
  expect(options.map((option) => option.getAttribute("aria-selected"))).toEqual(["false", "true", "false"]);
  // The list scrolls itself to the hit shown, and leaves the diff around the peek where it was.
  expect(screen.getByRole("region", { name: "Diff" }).scrollTop).toBe(0);
});

it("gives the list the focus when Go to definition opens the peek on several hits, and Enter goes", async () => {
  const hit = (path: string, line: number) => ({
    place: { kind: "repository" as const, path, side: "head" as const, commit: "head" },
    line,
    column: 0,
    text: `new = ${String(line)}`,
  });
  core.definitions.mockResolvedValue(
    ok({ state: "found", hits: [hit("Lib/odd.py", 5), hit("news.txt", 2)] }),
  );
  core.pullRequestRow.mockResolvedValue(ok({ kind: "row", row: 4 }));
  fileOf(30);
  const files = await shown(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[2]).toBe("11 Notes");
  });
  await clickAt(codeOf(2), 2);

  await files.goToDefinition();
  const list = await vi.waitFor(() => screen.getByRole("listbox", { name: "Definitions" }));
  await tick();
  expect(document.activeElement).toBe(list);
  expect(files.peekFocus).toBeUndefined();
  await fireEvent.keyDown(list, { key: "ArrowDown" });
  await fireEvent.keyDown(list, { key: "Enter" });
  await vi.waitFor(() => {
    expect(mark()).not.toBeNull();
  });

  expect(core.pullRequestRow).toHaveBeenCalledWith(expect.objectContaining({ path: "news.txt", line: 2 }));
  expect(peekBox()).toBeNull();
  expect(document.activeElement).toBe(screen.getByRole("region", { name: "Diff" }));
});

/** ty's hit at line `line` of `path` at the PR's head, whose text reads `line N`, as `fileOf` reads it. */
const lineHit = (path: string, line: number) => ({
  place: { kind: "repository" as const, path, side: "head" as const, commit: "abc" },
  line,
  column: 4,
  text: `line ${String(line)}`,
});

/** The tab with the peek open on `new`, whose one hit is line 12 of Lib/news.py, and that line's code in the
 * peek. The next lookup answers only when the test calls `answer`. */
const peekOnTwelve = async () => {
  core.definitions.mockResolvedValueOnce(ok({ state: "found", hits: [lineHit("Lib/news.py", 12)] }));
  fileOf(30);
  const files = await shown(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[4]).toBe("2+new line");
  });
  await clickAt(codeOf(4), 2);
  await files.peekDefinition();
  const twelve = await vi.waitFor(() => {
    const code = peekBox()?.querySelector('[data-code-line="12"]');
    expect(code?.textContent).toBe("line 12");
    return code as Element;
  });
  let answered: (answer: unknown) => void = () => {};
  core.definitions.mockReturnValueOnce(
    new Promise((resolve) => {
      answered = resolve;
    }),
  );
  const answer = (with_: unknown) => {
    answered(with_);
  };
  return { files, twelve, answer };
};

/** The peek's header once the lookup of `line` from line 12 found line 4 of Lib/lines.py. */
const FOLLOWED = "new › line Lib/lines.py:4 at abc · the PR's head 1 of 1 Open ✕";

it("looks up a word picked in the peek's code on Alt+F12, and a click on the crumb brings the peek back", async () => {
  const { files, twelve, answer } = await peekOnTwelve();

  await clickAt(twelve, 2);
  const region = screen.getByRole("region", { name: "Definition's code" });
  region.focus();
  await fireEvent.keyDown(region, { key: "F12", altKey: true });
  await tick();
  const looking = [peekText(), document.activeElement === peekBox()];
  answer(ok({ state: "found", hits: [lineHit("Lib/lines.py", 4)] }));
  const list = await vi.waitFor(() => {
    expect(peekText()[0]).toBe(FOLLOWED);
    return screen.getByRole("listbox", { name: "Definitions" });
  });
  await tick();
  const focused = document.activeElement === list;
  await fireEvent.click(screen.getByRole("button", { name: "new" }));

  expect(core.definitions.mock.calls[1]?.[0]).toMatchObject({ path: "Lib/news.py", side: "head", line: 12 });
  expect(core.definitions.mock.calls[1]?.[0]).toMatchObject({ column: 0 });
  const words = ["new › line at abc · the PR's head ✕", "Searching for the definition of line…"];
  expect(looking).toEqual([words, true]);
  expect(focused).toBe(true);
  await vi.waitFor(() => {
    expect(peekText()[0]).toBe("new Lib/news.py:12 at abc · the PR's head 1 of 1 Open ✕");
  });
  expect(peekCode()).toContain("*12line 12");
  // A click in the peek leaves the diff's word picked.
  expect(files.picked?.word).toBe("new");
});

it("leaves the focus where the user moved it while a lookup from inside the peek ran", async () => {
  const { files, twelve, answer } = await peekOnTwelve();
  await clickAt(twelve, 2);

  await fireEvent.keyDown(screen.getByRole("listbox", { name: "Definitions" }), { key: "F12", altKey: true });
  await tick();
  const diff = screen.getByRole("region", { name: "Diff" });
  diff.focus();
  answer(ok({ state: "found", hits: [lineHit("Lib/lines.py", 4)] }));
  await vi.waitFor(() => {
    expect(peekText()[0]).toBe(FOLLOWED);
  });
  await tick();

  expect(document.activeElement).toBe(diff);
  expect(files.peekFocus).toBeUndefined();
});

it("follows the peek's word on Alt+F12 from its header too, once, and leaves Alt+F12 with none to the window", async () => {
  const { files, twelve } = await peekOnTwelve();
  const heard = vi.fn<(e: KeyboardEvent) => void>();
  window.addEventListener("keydown", heard);
  const box = peekBox() as HTMLElement;

  // With no word picked in the peek, the window looks up the diff's.
  await fireEvent.keyDown(box.querySelector(".header") as HTMLElement, { key: "F12", altKey: true });
  await clickAt(twelve, 2);
  // A click on the header leaves the focus on the peek itself.
  box.focus();
  // A held key would ask the server again and again.
  await fireEvent.keyDown(box, { key: "F12", altKey: true, repeat: true });
  await fireEvent.keyDown(box, { key: "F12", altKey: true });
  window.removeEventListener("keydown", heard);

  expect(heard).toHaveBeenCalledOnce();
  expect(core.definitions).toHaveBeenCalledTimes(2);
  expect(files.peek?.symbol).toBe("line");
});

it("follows the peek's word on a chord on Peek definition, and leaves the page the chord with no word picked", async () => {
  const { files, twelve } = await peekOnTwelve();
  const box = peekBox() as HTMLElement;
  const before = box.dispatchEvent(new ChordAction("peek_definition"));
  await clickAt(twelve, 2);
  const other = box.dispatchEvent(new ChordAction("toggle_files_mode"));
  const picked = box.dispatchEvent(new ChordAction("peek_definition"));

  expect([before, other, picked]).toEqual([true, true, false]);
  expect(core.definitions).toHaveBeenCalledTimes(2);
  await vi.waitFor(() => {
    expect(files.peek?.symbol).toBe("line");
  });
});

it("selects only the diff's word on a double-click in the diff while a word is picked in the peek", async () => {
  const { files, twelve } = await peekOnTwelve();
  await clickAt(twelve, 2);

  await clickAt(codeOf(4), 3);
  await fireEvent.dblClick(codeOf(4), { detail: 2 });

  await vi.waitFor(() => {
    expect(getSelection()?.toString()).toBe("new");
  });
  expect(files.peek?.code?.pick?.word).toBe("line");
});

it("opens the peek on Go to definition with several hits, and Open goes to the hit picked", async () => {
  const hit = (path: string, line: number) => ({
    place: { kind: "repository" as const, path, side: "head" as const, commit: "head" },
    line,
    column: 0,
    text: `new = ${String(line)}`,
  });
  core.definitions.mockResolvedValue(
    ok({ state: "found", hits: [hit("Lib/odd.py", 5), hit("news.txt", 2)] }),
  );
  core.pullRequestRow.mockResolvedValue(ok({ kind: "row", row: 4 }));
  fileOf(30);
  const files = await shown(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[2]).toBe("11 Notes");
  });
  await clickAt(codeOf(2), 2);

  await files.goToDefinition();
  const list = await vi.waitFor(() => screen.getByRole("listbox", { name: "Definitions" }));
  expect(core.pullRequestRow).not.toHaveBeenCalled();
  await fireEvent.click(within(list).getAllByRole("option")[1] as HTMLElement);
  await fireEvent.click(screen.getByRole("button", { name: "Open" }));
  await vi.waitFor(() => {
    expect(mark()).not.toBeNull();
  });

  expect(peekBox()).toBeNull();
  expect(mark()?.style.top).toBe(rowAt("2+new line")?.style.top);
  expect(document.activeElement).toBe(screen.getByRole("region", { name: "Diff" }));
});

it("scrolls the peek's code inside it, and the diff's rows after it stay where they are", async () => {
  const place = { kind: "repository" as const, path: "Objects/big.c", side: "base" as const, commit: "abc" };
  core.definitions.mockResolvedValue(
    ok({ state: "found", hits: [{ place, line: 900, column: 0, text: "" }] }),
  );
  fileOf(2000);
  const files = await shown(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[4]).toBe("2+new line");
  });
  await clickAt(codeOf(4), 2);
  await files.peekDefinition();
  const code = await vi.waitFor(() => screen.getByRole("region", { name: "Definition's code" }));

  // The hit's line sits three rows from the top.
  expect(code.scrollTop).toBe((900 - 1 - 3) * 20);
  await vi.waitFor(() => {
    expect(peekCode()).toContain("*900line 900");
  });
  code.scrollTop = 1500 * 20;
  await fireEvent.scroll(code);
  await vi.waitFor(() => {
    expect(peekCode()).toContain("1500line 1500");
  });

  // Only the chunks near what shows are read, not the whole file.
  expect(core.definitionCode.mock.calls.map(([asked]) => asked.start)).toEqual([801, 1401]);
  expect(rowAt("▾logo.pngbinary")?.style.top).toBe(`${String(23 * 20)}px`);
});

it("drags the peek's bottom edge, saves its height for the next peek, and gives 18 rows back on a double-click", async () => {
  const place = { kind: "repository" as const, path: "Lib/news.py", side: "head" as const, commit: "abc" };
  core.definitions.mockResolvedValue(
    ok({ state: "found", hits: [{ place, line: 12, column: 4, text: "" }] }),
  );
  core.savePaneLayout.mockResolvedValue(done);
  fileOf(30);
  const files = await shown(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[4]).toBe("2+new line");
  });
  await clickAt(codeOf(4), 2);
  await files.peekDefinition();
  const edge = () => screen.getByRole("separator", { name: "Definition peek height" });
  const saved = () => core.savePaneLayout.mock.calls.map(([layout]) => layout.peek);

  await fireEvent.pointerDown(edge(), { button: 0, clientY: 300, pointerId: 1 });
  await fireEvent.pointerMove(edge(), { clientY: 300 + 6 * 20 + 7 });
  await fireEvent.pointerUp(edge());
  // The click that ends the drag leaves the word picked, for the next peek.
  await fireEvent.click(edge());
  const dragged = [peekBox()?.style.height, edge().parentElement?.style.top, saved()];
  files.closePeek();
  await tick();
  await files.peekDefinition();
  const reopened = peekBox()?.style.height;
  // Along the edge, ← and → move nothing.
  await fireEvent.keyDown(edge(), { key: "ArrowLeft" });
  await fireEvent.keyDown(edge(), { key: "ArrowUp" });
  await fireEvent.keyUp(edge(), { key: "ArrowUp" });
  const shorter = [peekBox()?.style.height, saved()];
  await fireEvent.dblClick(edge());

  expect(dragged).toEqual([`${String(24 * 20)}px`, `${String((5 + 24) * 20 - 4)}px`, [24]]);
  expect(reopened).toBe(`${String(24 * 20)}px`);
  expect(shorter).toEqual([`${String(23 * 20)}px`, [24, 23]]);
  expect(peekBox()?.style.height).toBe(`${String(18 * 20)}px`);
  await vi.waitFor(() => {
    expect(saved()).toEqual([24, 23, null]);
  });
});

it("saves the height of a drag that the peek's answer cuts short, as the peek drops its edge", async () => {
  let answer: (found: unknown) => void = () => {};
  core.definitions.mockReturnValue(
    new Promise((resolve) => {
      answer = resolve;
    }),
  );
  core.savePaneLayout.mockResolvedValue(done);
  const files = await shown(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[4]).toBe("2+new line");
  });
  await clickAt(codeOf(4), 2);
  const looking = files.peekDefinition();
  await tick();
  const edge = screen.getByRole("separator", { name: "Definition peek height" });
  await fireEvent.pointerDown(edge, { button: 0, clientY: 300, pointerId: 1 });
  await fireEvent.pointerMove(edge, { clientY: 300 + 6 * 20 });

  // An answer with no hit has only words to say, in 2 rows with no edge.
  answer(ok({ state: "found", hits: [] }));
  await looking;
  await tick();

  expect(screen.queryByRole("separator", { name: "Definition peek height" })).toBeNull();
  await vi.waitFor(() => {
    expect(core.savePaneLayout.mock.calls.map(([layout]) => layout.peek)).toEqual([24]);
  });
});

it("scrolls a peek that opens on the last rows on screen into view, once, as it opens", async () => {
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(100);
  fileOf(30);
  const files = await shown(ready(rows.length));
  let answer: (found: unknown) => void = () => {};
  const lookUp = () => {
    core.definitions.mockReturnValueOnce(
      new Promise((resolve) => {
        answer = resolve;
      }),
    );
    return files.peekDefinition();
  };
  await vi.waitFor(() => {
    expect(lines()[4]).toBe("2+new line");
  });
  await clickAt(codeOf(4), 2);
  const diff = () => screen.getByRole("region", { name: "Diff" });
  const scrolledBack = async () => {
    const top = diff().scrollTop;
    diff().scrollTop = 0;
    await fireEvent.scroll(diff());
    return top;
  };

  // Rows 0 to 4 show in 100 pixels. The peek under row 4 scrolls up as far as that row can go.
  const looking = lookUp();
  await tick();
  const opened = await scrolledBack();
  // Its answer, with only words to say, scrolls nothing.
  answer(ok({ state: "found", hits: [] }));
  await looking;
  await tick();
  const answered = diff().scrollTop;
  // A new peek on the same line opens again, and one more there, already in view, scrolls nothing.
  void lookUp();
  await tick();
  void lookUp();
  await tick();
  const again = await scrolledBack();
  // The diff drawn again, as the Files tab shows again, leaves that peek where it is.
  cleanup();
  render(FilesTab, { files, now: NOW, onlink, onperson });
  await tick();
  const drawnAgain = diff().scrollTop;
  // A peek on a collapsed file has no place to scroll to.
  files.closePeek();
  files.toggle(0);
  await tick();
  void lookUp();
  await tick();

  expect([opened, answered, again, drawnAgain, diff().scrollTop]).toEqual([4 * 20, 0, 4 * 20, 0, 0]);
  expect(files.peek?.at).toEqual({ kind: "row", row: 4 });
});

it("says why it can't read the hit's file, and shrinks the peek to that line", async () => {
  const place = { kind: "outside" as const, path: "C:/gone/builtins.pyi" };
  core.definitions.mockResolvedValue(ok({ state: "found", hits: [{ place, line: 7, column: 4, text: "" }] }));
  const problem = "Tsugiki can't read C:/gone/builtins.pyi: not found";
  core.definitionCode.mockResolvedValue({ status: "error", error: { kind: "not_found", message: problem } });
  const files = await shown(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[4]).toBe("2+new line");
  });
  await clickAt(codeOf(4), 2);

  await files.peekDefinition();

  await vi.waitFor(() => {
    expect(peekBox()?.style.height).toBe(`${String(2 * 20)}px`);
  });
  expect(peekBox()?.querySelector("[role=alert]")?.textContent).toBe(problem);
  expect(rowAt("▾logo.pngbinary")?.style.top).toBe(`${String(7 * 20)}px`);
});

it("names a hit outside the Repository by its whole path on disk, in place of a commit", async () => {
  const place = { kind: "outside" as const, path: "C:/ty/typeshed/stdlib/builtins.pyi" };
  core.definitions.mockResolvedValue(
    ok({ state: "found", hits: [{ place, line: 7, column: 4, text: "def print(" }] }),
  );
  fileOf(10);
  const files = await shown(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[4]).toBe("2+new line");
  });
  await clickAt(codeOf(4), 2);

  await files.peekDefinition();
  await vi.waitFor(() => {
    expect(peekCode()).toContain("*7line 7");
  });

  expect(peekText()[0]).toBe("new C:/ty/typeshed/stdlib/builtins.pyi:7 1 of 1 ✕");
  expect(core.definitionCode).toHaveBeenCalledWith({
    repository: "python/cpython",
    file: { kind: "outside", path: "C:/ty/typeshed/stdlib/builtins.pyi" },
    start: 1,
    end: 201,
  });
});

it("says how to set ty up, and when no server knows the file's language", async () => {
  core.definitions.mockResolvedValueOnce(ok({ state: "not_set_up", server: "ty" }));
  core.definitions.mockResolvedValueOnce(ok({ state: "no_server" }));
  const files = await shown(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[4]).toBe("2+new line");
  });
  await clickAt(codeOf(4), 2);

  await files.peekDefinition();
  await tick();
  const notSetUp = peekText();
  await files.peekDefinition();
  await tick();

  expect(notSetUp).toEqual([
    "new at abc · the PR's head ✕",
    "Set up ty to go to definitions in Python Open Settings › Advanced",
  ]);
  expect(peekText()).toEqual([
    "new at abc · the PR's head ✕",
    "Tsugiki can't go to definitions in this file's language yet",
  ]);
});

it("says when a lookup found no definition, at the base for a removed line, or why it failed", async () => {
  core.definitions.mockResolvedValueOnce(ok({ state: "found", hits: [] }));
  core.definitions.mockResolvedValueOnce(refused("ty couldn't answer: the server ended before it answered"));
  const files = await shown(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[4]).toBe("2+new line");
  });

  await clickAt(codeOf(3), 2);
  await files.peekDefinition();
  await tick();
  expect(peekText()).toEqual([
    "old at base · the PR's base ✕",
    "No definition of old. Ctrl+Shift+F searches for it.",
  ]);
  await clickAt(codeOf(4), 2);
  await files.peekDefinition();
  await tick();
  expect(peekText()).toEqual([
    "new at abc · the PR's head ✕",
    "ty couldn't answer: the server ended before it answered",
  ]);
});

it("closes the Definition peek with its ✕, and gives the diff the focus", async () => {
  core.definitions.mockResolvedValue(ok({ state: "found", hits: [] }));
  const files = await shown(ready(rows.length));
  await vi.waitFor(() => {
    expect(lines()[4]).toBe("2+new line");
  });
  await clickAt(codeOf(4), 2);
  await files.peekDefinition();
  await tick();
  const close = peekBox()?.querySelector("button") as HTMLButtonElement;
  close.focus();

  await fireEvent.click(close);

  expect(peekBox()).toBeNull();
  expect(document.activeElement).toBe(screen.getByRole("region", { name: "Diff" }));
  expect(rowAt("▾logo.pngbinary")?.style.top).toBe(`${String(5 * 20)}px`);
});

describe("the split Definition peek", () => {
  /** A hit at line `line` of `path` at the PR's head, whose line reads `new = line`. */
  const headHit = (path: string, line: number) => ({
    place: { kind: "repository" as const, path, side: "head" as const, commit: "abc" },
    line,
    column: 4,
    text: `new = ${String(line)}`,
  });
  /** The place below the code the split peek takes. */
  const under = () => peekBox()?.parentElement;
  const edge = () => screen.getByRole("separator", { name: "Definition peek height" });
  const diff = () => screen.getByRole("region", { name: "Diff" });

  /** The Files tab with each peek where `layout.now` says as it opens, the word `new` picked in row 4, and
   * the Files tab and the peek 1000 pixels tall together. */
  const splitTab = async (layout: { now: PeekLayout }) => {
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(1000);
    core.definitions.mockResolvedValue(
      ok({ state: "found", hits: [headHit("Lib/news.py", 12), headHit("Lib/old.py", 3)] }),
    );
    core.savePaneLayout.mockResolvedValue(done);
    fileOf(30);
    const files = await shown(ready(rows.length), undefined, undefined, () => layout.now);
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await clickAt(codeOf(4), 2);
    return files;
  };

  it("opens below the diff, with the hits on its left, and leaves the diff where it was", async () => {
    const files = await splitTab({ now: "split" });
    diff().scrollTop = 20;
    await fireEvent.scroll(diff());

    await files.peekDefinition();
    await vi.waitFor(() => {
      expect(peekCode()).toContain("*12line 12");
    });

    // Outside the diff's rows, which keep their places and their scroll.
    expect(diff().contains(peekBox())).toBe(false);
    expect(rowAt("▾logo.pngbinary")?.style.top).toBe(`${String(5 * 20)}px`);
    expect([diff().scrollTop, files.peekOpened]).toEqual([20, false]);
    // 42% of the 1000 pixels to start.
    expect(under()?.style.height).toBe("420px");
    const list = screen.getByRole("listbox", { name: "Definitions" });
    const code = within(peekBox() as HTMLElement).getByRole("region", { name: "Definition's code" });
    expect(list.compareDocumentPosition(code) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(peekText()[0]).toBe("new Lib/news.py:12 at abc · the PR's head 1 of 2 Open ✕");
  });

  it("scrolls the diff as little as it takes to keep the line it opened under in view", async () => {
    const files = await splitTab({ now: "split" });
    // The peek leaves the diff's rows 60 pixels.
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(function (this: HTMLElement) {
      return this.getAttribute("aria-label") === "Diff" ? 60 : 1000;
    });

    await files.peekDefinition();
    await tick();

    // Row 4 ends 100 pixels down, so the rows scroll 40 to show it, and no further.
    expect([diff().scrollTop, files.peekOpened]).toEqual([40, false]);
    expect(rowAt("▾logo.pngbinary")?.style.top).toBe(`${String(5 * 20)}px`);
  });

  it("scrolls the file view's code as little as it takes to keep the line it opened under in view", async () => {
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(100);
    const { files, view } = await intoFileView(() => "split");
    const code = within(view).getByRole("region", { name: "Definition's code" });
    core.definitions.mockReturnValue(new Promise(() => {}));
    const peekAt = async (line: number) => {
      await clickAt(await viewLine(line), 2);
      void files.peekDefinition();
      await tick();
      return code.scrollTop;
    };

    // Lines 897 to 901 show in 100 pixels. Line 898 stays in view, and line 905 scrolls up to the bottom.
    const shown = await peekAt(898);
    files.closePeek();
    const low = await peekAt(905);

    expect([shown, low, files.peekOpened]).toEqual([(900 - 1 - 3) * 20, 905 * 20 - 100, false]);
  });

  it("resizes by its top edge, no lower than 160 px, saves its height for the next peek, and resets", async () => {
    const files = await splitTab({ now: "split" });
    await files.peekDefinition();
    const saved = () => core.savePaneLayout.mock.calls.map(([layout]) => layout.split_peek);

    // Up makes it taller.
    await fireEvent.pointerDown(edge(), { button: 0, clientY: 580, pointerId: 1 });
    await fireEvent.pointerMove(edge(), { clientY: 480 });
    await fireEvent.pointerUp(edge());
    const dragged = [under()?.style.height, saved()];
    files.closePeek();
    await tick();
    await files.peekDefinition();
    const reopened = under()?.style.height;
    await fireEvent.keyDown(edge(), { key: "ArrowDown" });
    await fireEvent.keyUp(edge(), { key: "ArrowDown" });
    const shorter = under()?.style.height;
    await fireEvent.pointerDown(edge(), { button: 0, clientY: 500, pointerId: 1 });
    await fireEvent.pointerMove(edge(), { clientY: 1000 });
    await fireEvent.pointerUp(edge());
    const least = under()?.style.height;
    await fireEvent.dblClick(edge());

    expect(dragged).toEqual(["520px", [520]]);
    expect([reopened, shorter, least]).toEqual(["520px", "504px", "160px"]);
    expect(under()?.style.height).toBe("420px");
    await vi.waitFor(() => {
      expect(saved()).toEqual([520, 504, 160, null]);
    });
  });

  it("keeps its 2 rows and no edge with only words to say", async () => {
    const files = await splitTab({ now: "split" });
    core.definitions.mockResolvedValue(ok({ state: "found", hits: [] }));

    await files.peekDefinition();
    await tick();

    expect(peekText()).toEqual([
      "new at abc · the PR's head ✕",
      "No definition of new. Ctrl+Shift+F searches for it.",
    ]);
    expect(under()?.style.height).toBe("40px");
    expect(screen.queryByRole("separator", { name: "Definition peek height" })).toBeNull();
  });

  it("takes a change to the setting at the next peek, and leaves the one on show where it is", async () => {
    const layout: { now: PeekLayout } = { now: "split" };
    const files = await splitTab(layout);
    await files.peekDefinition();

    layout.now = "inline";
    await files.followPick();
    await tick();
    const followed = diff().contains(peekBox());
    files.closePeek();
    await tick();
    await files.peekDefinition();
    await tick();

    expect(followed).toBe(false);
    expect(diff().contains(peekBox())).toBe(true);
    expect(peekBox()?.style.top).toBe(`${String(5 * 20)}px`);
  });

  it("opens below the file view's code there, which stays where it was, and Esc gives that code the focus", async () => {
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(1000);
    const { files, view } = await intoFileView(() => "split");
    const code = within(view).getByRole("region", { name: "Definition's code" });
    const before = code.scrollTop;
    await clickAt(await viewLine(900), 2);
    core.definitions.mockResolvedValueOnce(ok({ state: "found", hits: [baseHit("Objects/abstract.c", 30)] }));

    await files.peekDefinition();
    const peek = await vi.waitFor(() => within(view).getByRole("group", { name: "Definition peek" }));

    expect(code.contains(peek)).toBe(false);
    expect([topOf(901), code.scrollTop]).toEqual([`${String(900 * 20)}px`, before]);
    expect(peek.parentElement?.style.height).toBe("420px");
    // The diff under the file view shows no peek.
    expect(diff().contains(peekBox())).toBe(false);
    files.closePeek();
    await tick();
    expect(within(view).queryByRole("group", { name: "Definition peek" })).toBeNull();
    expect(document.activeElement).toBe(code);
  });
});

describe("symbol occurrence highlights", () => {
  const scopeRows: DiffRow[] = [
    { kind: "file", path: "scope.py", old_path: null, change: { kind: "lines", added: 1, removed: 1 } },
    { kind: "hunk", text: "@@ -3,3 +3,3 @@" },
    { kind: "context", old: 3, new: 3, text: "    i = 1" },
    { kind: "removed", old: 4, text: "    return i" },
    { kind: "added", new: 4, text: "    return i + 1" },
  ];
  const scopeFiles = readyFiles(scopeRows.length, {
    base: "base-sha",
    head: "head-sha",
    files: [
      diffFile("scope.py", 0, {
        gaps: [{ row: 1, old: 1, new: 1, lines: 2 }],
        pairs: [{ row: 3, removed: 1, added: 1 }],
      }),
    ],
  });

  const occurrences = () => [...document.querySelectorAll(".occurrence")].map((el) => el.textContent);

  it("marks other occurrences in unified and split diffs, reveals ranges when a gap expands, and drops stale replies", async () => {
    core.pullRequestRows.mockResolvedValue(ok(scopeRows));
    core.pullRequestLines.mockResolvedValue(
      ok([
        { text: "def f():", spans: [] },
        { text: "    i = 0", spans: [] },
      ]),
    );
    const choice = new DiffViewChoice();
    const files = await shown(scopeFiles, choice);
    const addedLine = await vi.waitFor(() => {
      const el = document.querySelector<HTMLElement>('.text[data-row="4"]');
      expect(el).not.toBeNull();
      return el as HTMLElement;
    });

    // Click `i` on the added row (head line 4): marks context line 3 and gap line 2 (once expanded).
    core.documentHighlights.mockResolvedValueOnce(
      ok([
        { line: 2, start: 4, end: 5 },
        { line: 3, start: 4, end: 5 },
        { line: 4, start: 11, end: 12 },
      ]),
    );
    // Marker "+" takes offset 0, so `i` at text index 11 is at caret 12.
    await clickAt(addedLine, 12);
    await vi.waitFor(() => {
      expect(occurrences()).toEqual(["i"]);
    });
    expect(pickedWords()).toEqual(["i"]);
    // Removed row (base) is not marked for a head pick.
    expect(document.querySelector('.text[data-row="3"] .occurrence')).toBeNull();
    // Picked word itself is marked `.picked` and not `.occurrence`.
    expect(addedLine.querySelector(".occurrence")).toBeNull();

    // Expanding the collapsed gap reveals the occurrence on line 2.
    await fireEvent.click(screen.getByRole("button", { name: "Show 2 hidden lines" }));
    await vi.waitFor(() => {
      expect(occurrences()).toEqual(["i", "i"]);
    });
    expect(document.querySelector('.text[data-line="2"] .occurrence')?.textContent).toBe("i");

    // Switching to split diff keeps head occurrences on the right half only.
    choice.toggle();
    await tick();
    expect(document.querySelector('.text[data-row="2"][data-column="left"] .occurrence')).toBeNull();
    expect(document.querySelector('.text[data-row="2"][data-column="right"] .occurrence')?.textContent).toBe(
      "i",
    );
    expect(document.querySelector('.text[data-line="2"][data-column="left"] .occurrence')).toBeNull();
    expect(document.querySelector('.text[data-line="2"][data-column="right"] .occurrence')?.textContent).toBe(
      "i",
    );

    // Picking a removed row (base) in split diff marks base occurrences on the left half only.
    let resolveBase: (value: unknown) => void = () => {};
    core.documentHighlights.mockReturnValueOnce(new Promise((resolve) => (resolveBase = resolve)));
    const removedLine = document.querySelector<HTMLElement>('.text[data-row="3"][data-column="left"]');
    await clickAt(removedLine as HTMLElement, 12);
    // Old occurrences clear on the new pick.
    expect(occurrences()).toEqual([]);
    resolveBase(
      ok([
        { line: 2, start: 4, end: 5 },
        { line: 3, start: 4, end: 5 },
        { line: 4, start: 11, end: 12 },
      ]),
    );
    await vi.waitFor(() => {
      expect(occurrences()).toEqual(["i", "i"]);
    });
    expect(document.querySelector('.text[data-row="2"][data-column="left"] .occurrence')?.textContent).toBe(
      "i",
    );
    expect(document.querySelector('.text[data-row="2"][data-column="right"] .occurrence')).toBeNull();
    expect(document.querySelector('.text[data-line="2"][data-column="left"] .occurrence')?.textContent).toBe(
      "i",
    );
    expect(document.querySelector('.text[data-line="2"][data-column="right"] .occurrence')).toBeNull();

    // Clearing the pick clears occurrences and ignores a late reply.
    let resolveStale: (value: unknown) => void = () => {};
    core.documentHighlights.mockReturnValueOnce(new Promise((resolve) => (resolveStale = resolve)));
    await clickAt(removedLine as HTMLElement, 12);
    files.dropPick();
    resolveStale(ok([{ line: 3, start: 4, end: 5 }]));
    await nextTask();
    await tick();
    expect(occurrences()).toEqual([]);
  });
});

describe("keyboard caret navigation (#1240)", () => {
  it("focuses the diff from the keyboard, moves to a word, clears picks on punctuation/empty lines, and asks F12 at file, line and revision", async () => {
    const caretRows: DiffRow[] = [
      {
        kind: "file",
        path: "news.txt",
        old_path: "notes.txt",
        change: { kind: "lines", added: 2, removed: 1 },
      },
      { kind: "hunk", text: "@@ -1,2 +1,3 @@" },
      { kind: "context", old: 1, new: 1, text: "a + beta" },
      { kind: "removed", old: 2, text: "old_sym()" },
      { kind: "added", new: 2, text: "" },
      { kind: "added", new: 3, text: "  new_sym" },
    ];
    core.pullRequestRows.mockResolvedValue(ok(caretRows));
    core.definitions.mockResolvedValue(ok({ state: "found", hits: [] }));
    const files = await shown(
      ready(caretRows.length, {
        files: [diffFile("news.txt", 0, { old_path: "notes.txt", columns: 10 })],
      }),
    );
    await vi.waitFor(() => {
      expect(lines()[2]).toBe("11 a + beta");
    });

    const diff = screen.getByRole("region", { name: "Diff" });
    diff.focus();
    expect(document.activeElement).toBe(diff);

    // First arrow places the caret at column 0 of the first visible code line ("a + beta").
    await fireEvent.keyDown(diff, { key: "ArrowDown" });
    expect(files.caret).toMatchObject({ at: { kind: "row", row: 2 }, offset: 0, preferred: 0 });
    expect(files.picked).toMatchObject({ word: "a", side: "head", line: 1, start: 0 });
    expect(codeOf(2).querySelectorAll(".caret")).toHaveLength(1);
    // Left at column 0 stops at the start of the line.
    await fireEvent.keyDown(diff, { key: "ArrowLeft" });
    expect(files.caret).toMatchObject({ at: { kind: "row", row: 2 }, offset: 0 });

    // Stepping right onto '+' keeps the caret visible, clears the word pick, and keeps the line tinted.
    await fireEvent.keyDown(diff, { key: "ArrowRight" });
    await fireEvent.keyDown(diff, { key: "ArrowRight" });
    expect(files.caret).toMatchObject({ at: { kind: "row", row: 2 }, offset: 2 });
    expect(files.picked).toBeUndefined();
    expect(pickedLines()).toEqual(["11 a + beta"]);
    expect(codeOf(2).querySelectorAll(".caret")).toHaveLength(1);
    await files.goToDefinition();
    expect(core.definitions).not.toHaveBeenCalled();

    // Stepping onto "beta" picks it; moving down lands on the removed row ("old_sym()") at base revision,
    // moving the tint with the caret.
    await fireEvent.keyDown(diff, { key: "ArrowRight" });
    await fireEvent.keyDown(diff, { key: "ArrowRight" });
    expect(files.picked).toMatchObject({ word: "beta", side: "head", line: 1, start: 4 });
    await fireEvent.keyDown(diff, { key: "ArrowDown" });
    expect(files.caret).toMatchObject({ at: { kind: "row", row: 3 }, offset: 4, preferred: 4 });
    expect(files.picked).toMatchObject({ word: "old_sym", side: "base", line: 2, start: 0 });
    expect(pickedLines()).toEqual(["2-old_sym()"]);
    await files.goToDefinition();
    expect(core.definitions).toHaveBeenLastCalledWith(
      expect.objectContaining({
        path: "notes.txt",
        side: "base",
        line: 2,
        column: 0,
      }),
      expect.anything(),
      expect.anything(),
    );

    // Moving down onto an empty line keeps the caret visible, clears the word pick, and moves the tint.
    await fireEvent.keyDown(diff, { key: "ArrowDown" });
    expect(files.caret).toMatchObject({ at: { kind: "row", row: 4 }, offset: 0, preferred: 4 });
    expect(files.picked).toBeUndefined();
    expect(pickedLines()).toEqual(["2+"]);
    expect(codeOf(4).querySelectorAll(".caret")).toHaveLength(1);

    // Moving down again restores preferred column 4 inside "  new_sym" at head revision.
    await fireEvent.keyDown(diff, { key: "ArrowDown" });
    expect(files.caret).toMatchObject({ at: { kind: "row", row: 5 }, offset: 4, preferred: 4 });
    expect(files.picked).toMatchObject({ word: "new_sym", side: "head", line: 3, start: 2 });
    expect(pickedLines()).toEqual(["3+  new_sym"]);
    await files.goToDefinition();
    expect(core.definitions).toHaveBeenLastCalledWith(
      expect.objectContaining({
        path: "news.txt",
        side: "head",
        line: 3,
        column: 2,
      }),
      expect.anything(),
      expect.anything(),
    );

    // Keys targeted at child controls inside the scroller (such as a file toggle button) pass through.
    const toggle = screen.getByRole("button", { name: "▾notes.txt → news.txt" });
    const caretBefore = files.caret;
    await fireEvent.keyDown(toggle, { key: "ArrowUp" });
    expect(files.caret).toBe(caretBefore);
  });

  it("moves vertically past a short line, expanded context, collapsed gap, thread and file header, and scrolls the caret into view", async () => {
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(100);
    const navRows: DiffRow[] = [
      { kind: "file", path: "a.py", old_path: null, change: { kind: "lines", added: 1, removed: 0 } },
      { kind: "hunk", text: "@@ -10,3 +10,3 @@" },
      { kind: "context", old: 10, new: 10, text: "first_long_identifier" },
      { kind: "context", old: 11, new: 11, text: "xy" },
      { kind: "hunk", text: "@@ -50,2 +50,2 @@" },
      { kind: "context", old: 50, new: 50, text: "after_gap_identifier" },
      { kind: "file", path: "b.py", old_path: null, change: { kind: "lines", added: 1, removed: 0 } },
      { kind: "hunk", text: "@@ -1,1 +1,1 @@" },
      { kind: "added", new: 1, text: "second_file_identifier" },
    ];
    core.pullRequestRows.mockResolvedValue(ok(navRows));
    core.pullRequestLines.mockImplementation(({ start, end }) =>
      Promise.resolve(
        ok(
          Array.from({ length: end - start }, (_, i) => ({
            text: `expanded_line_${String(start + i)}_ident`,
            spans: [],
          })),
        ),
      ),
    );
    const navFiles: DiffFile[] = [
      diffFile("a.py", 0, {
        gaps: [{ row: 4, old: 12, new: 12, lines: 38 }],
        columns: 25,
      }),
      diffFile("b.py", 6, { columns: 25 }),
    ];
    const files = await shown(
      ready(navRows.length, {
        files: navFiles,
        threads: [diffThread("t1", { kind: "row", row: 2, side: "RIGHT" }, "resolved")],
      }),
    );
    await vi.waitFor(() => {
      expect(lines()[2]).toBe("1010 first_long_identifier");
    });

    // Expand 20 lines above the gap (lines 30..49), leaving a collapsed gap of 18 lines above them.
    await fireEvent.click(screen.getByRole("button", { name: "Show 20 lines above" }));
    await vi.waitFor(() => {
      expect(lines()).toContain("3030 expanded_line_30_ident");
    });

    const diff = screen.getByRole("region", { name: "Diff" });
    diff.focus();

    // Mouse click places the caret on column 12 of row 2 ("first_long_identifier"), ready for arrows.
    await clickAt(codeOf(2), 13);
    expect(files.caret).toMatchObject({ at: { kind: "row", row: 2 }, offset: 12, preferred: 12 });

    // Down skips the review thread under row 2 and clamps to "xy" (offset 2), keeping preferred 12.
    await fireEvent.keyDown(diff, { key: "ArrowDown" });
    expect(files.caret).toMatchObject({ at: { kind: "row", row: 3 }, offset: 2, preferred: 12 });

    // Down skips the collapsed gap row and lands on the first expanded context line (line 30) at column 12.
    await fireEvent.keyDown(diff, { key: "ArrowDown" });
    expect(files.caret).toMatchObject({
      at: { kind: "line", file: 0, line: 30 },
      offset: 12,
      preferred: 12,
    });
    expect(files.picked).toMatchObject({ word: "expanded_line_30_ident", side: "head", line: 30 });
    expect(document.querySelector(".row.context.expanded.picked-line")?.textContent).toBe(
      "3030 expanded_line_30_ident",
    );
    // Moving past the 100 px (5-row) visible window scrolled the diff down so the caret is in view.
    expect(diff.scrollTop).toBeGreaterThan(0);

    // Step through the remaining expanded lines, into row 5, and across b.py's header and hunk into row 8.
    for (let i = 0; i < 20; i++) await fireEvent.keyDown(diff, { key: "ArrowDown" });
    expect(files.caret).toMatchObject({ at: { kind: "row", row: 5 }, offset: 12, preferred: 12 });
    expect(pickedLines()).toEqual(["5050 after_gap_identifier"]);
    await fireEvent.keyDown(diff, { key: "ArrowDown" });
    expect(files.caret).toMatchObject({ at: { kind: "row", row: 8 }, offset: 12, preferred: 12 });
    expect(pickedLines()).toEqual(["1+second_file_identifier"]);

    // Scroll far up so row 8 is off screen, then press ArrowUp: continues from row 8 and reveals row 5.
    diff.scrollTop = 0;
    await fireEvent.scroll(diff);
    await fireEvent.keyDown(diff, { key: "ArrowUp" });
    expect(files.caret).toMatchObject({ at: { kind: "row", row: 5 }, offset: 12 });
    expect(diff.scrollTop).toBeGreaterThan(0);

    // Move back to row 8, scroll past it so it is above the viewport, then press ArrowLeft to reveal it.
    const row8Scroll = diff.scrollTop;
    await fireEvent.keyDown(diff, { key: "ArrowDown" });
    expect(files.caret).toMatchObject({ at: { kind: "row", row: 8 } });
    diff.scrollTop = row8Scroll + 200;
    await fireEvent.scroll(diff);
    await fireEvent.keyDown(diff, { key: "ArrowLeft" });
    expect(files.caret).toMatchObject({ at: { kind: "row", row: 8 }, offset: 11 });
    expect(diff.scrollTop).toBeLessThan(row8Scroll + 200);
  });

  it("keeps vertical movement on the current side in a split diff and skips rows with no code on that side", async () => {
    const splitRows: DiffRow[] = [
      { kind: "file", path: "a.py", old_path: "old_a.py", change: { kind: "lines", added: 2, removed: 1 } },
      { kind: "hunk", text: "@@ -1,3 +1,4 @@" },
      { kind: "context", old: 1, new: 1, text: "ctx_top" },
      { kind: "removed", old: 2, text: "removed_sym" },
      { kind: "added", new: 2, text: "added_one" },
      { kind: "added", new: 3, text: "added_only_row" },
      { kind: "context", old: 3, new: 4, text: "ctx_bottom" },
    ];
    core.pullRequestRows.mockResolvedValue(ok(splitRows));
    core.definitions.mockResolvedValue(ok({ state: "found", hits: [] }));
    const choice = new DiffViewChoice();
    choice.toggle();
    const files = await shown(
      ready(splitRows.length, {
        files: [
          diffFile("a.py", 0, {
            old_path: "old_a.py",
            pairs: [{ row: 3, removed: 1, added: 2 }],
            columns: 20,
          }),
        ],
      }),
      choice,
    );
    await vi.waitFor(() => {
      expect(document.querySelector('.text[data-row="2"][data-column="right"]')).not.toBeNull();
    });

    const diff = screen.getByRole("region", { name: "Side-by-side diff" });
    diff.focus();

    // Initial placement on a two-sided context row chooses the right side.
    await fireEvent.keyDown(diff, { key: "ArrowDown" });
    expect(files.caret).toMatchObject({ at: { kind: "row", row: 2 }, column: "right", offset: 0 });
    expect(files.picked).toMatchObject({ word: "ctx_top", column: "right", side: "head", line: 1 });
    const tinted = (row: number) =>
      sidesOf(rowIndexOf(row)).map((side) => side.classList.contains("picked-line"));
    expect(tinted(2)).toEqual([false, true]);

    // Place the caret on the left side (removed row 3), then move down: skips added-only row 5 and lands on
    // the left side of context row 6.
    const removedCode = document.querySelector<HTMLElement>('.text[data-row="3"][data-column="left"]');
    await clickAt(removedCode as HTMLElement, 3);
    expect(files.caret).toMatchObject({ at: { kind: "row", row: 3 }, column: "left", offset: 2 });
    expect(files.picked).toMatchObject({ word: "removed_sym", column: "left", side: "base", line: 2 });
    expect(tinted(2)).toEqual([false, false]);
    expect(tinted(3)).toEqual([true, false]);

    await fireEvent.keyDown(diff, { key: "ArrowDown" });
    expect(files.caret).toMatchObject({ at: { kind: "row", row: 6 }, column: "left", offset: 2 });
    expect(files.picked).toMatchObject({ word: "ctx_bottom", column: "left", side: "head", line: 4 });
    expect(tinted(6)).toEqual([true, false]);
    // Moving back up skips added-only row 5 and returns to removed row 3 on the left, keeping base identity.
    await fireEvent.keyDown(diff, { key: "ArrowUp" });
    expect(files.caret).toMatchObject({ at: { kind: "row", row: 3 }, column: "left", offset: 2 });
    expect(tinted(6)).toEqual([false, false]);
    expect(tinted(3)).toEqual([true, false]);
    await files.goToDefinition();
    expect(core.definitions).toHaveBeenLastCalledWith(
      expect.objectContaining({ path: "old_a.py", side: "base", line: 2, column: 0 }),
      expect.anything(),
      expect.anything(),
    );
  });

  it("starts from a visible double-click pick, falls back to scrolling when no code is visible, and supports modified scroll keys", async () => {
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(100);
    const files = await shown(ready(rows.length));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    const diff = screen.getByRole("region", { name: "Diff" });
    const scrollBy = vi.fn();
    Object.defineProperty(diff, "scrollBy", { value: scrollBy });
    diff.focus();

    // Double-clicking selects "line" (no caret, visible pick); ArrowRight starts from that visible pick.
    await clickAt(codeOf(4), 6);
    await fireEvent.click(codeOf(4), { detail: 2 });
    await fireEvent.dblClick(codeOf(4), { detail: 2 });
    await tick();
    expect(files.caret).toBeUndefined();
    expect(files.picked).toMatchObject({ word: "line", caret: null, start: 4 });
    expect(pickedLines()).toEqual(["2+new line"]);
    await fireEvent.keyDown(diff, { key: "ArrowRight" });
    expect(files.caret).toMatchObject({ at: { kind: "row", row: 4 }, offset: 5 });

    // Ctrl+Down and Ctrl+Up scroll the viewport on Windows/Linux without moving the caret or pick.
    await fireEvent.keyDown(diff, { key: "ArrowDown", ctrlKey: true });
    await fireEvent.keyDown(diff, { key: "ArrowUp", ctrlKey: true });
    expect(scrollBy.mock.calls).toEqual([[{ top: 40 }], [{ top: -40 }]]);
    expect(files.caret).toMatchObject({ at: { kind: "row", row: 4 }, offset: 5 });
    expect(files.picked).toMatchObject({ word: "line" });

    // With no caret and no visible code (all files collapsed / empty diff), Up and Down fall back to scroll.
    files.dropPick();
    files.toggle(0);
    files.toggle(1);
    await tick();
    scrollBy.mockClear();
    await fireEvent.keyDown(diff, { key: "ArrowDown" });
    await fireEvent.keyDown(diff, { key: "ArrowUp" });
    await fireEvent.keyDown(diff, { key: "ArrowLeft" });
    expect(scrollBy.mock.calls).toEqual([[{ top: 40 }], [{ top: -40 }]]);
    expect(files.caret).toBeUndefined();
  });
});

it("offers a thread's action in Files and sends its node ID to its Repository and PR", async () => {
  const resolve = vi.mocked(setThreadResolution);
  resolve.mockReset();
  resolve.mockResolvedValueOnce(done);
  const threads = [{ ...diffThread("T1", 2), action: "resolve" as const }];

  await shown(ready(rows.length, { threads }));
  await fireEvent.click(screen.getByRole("button", { name: "Resolve" }));

  expect(resolve).toHaveBeenCalledExactlyOnceWith(
    { repository: "python/cpython", number: 11, thread: "T1", action: "resolve" },
    expect.any(Function),
  );
});

describe("the new review thread composer", () => {
  const addedTarget = {
    kind: "line",
    path: "news.txt",
    side: "RIGHT",
    line: 2,
    start: null,
    head: "abc",
  } as const;
  const removedTarget = {
    kind: "line",
    path: "news.txt",
    side: "LEFT",
    line: 2,
    start: null,
    head: "abc",
  } as const;
  const contextTarget = {
    kind: "line",
    path: "news.txt",
    side: "RIGHT",
    line: 1,
    start: null,
    head: "abc",
  } as const;
  let nextPr = 11;
  const nextNumber = () => (nextPr += 1);
  const tab = (number: number) => ({
    shown: (answer: PrFiles, repositoryState?: RepositoryState) =>
      shown(answer, undefined, undefined, undefined, repositoryState, number),
    view: (answer: PrFiles, repositoryState?: RepositoryState, prState?: "OPEN" | "CLOSED" | "MERGED") =>
      shownView(answer, undefined, undefined, undefined, repositoryState, prState, number),
  });
  const keyFor = (number: number, target: SavedThreadUnsent["target"]) => ({
    repository: "python/cpython",
    kind: "new_thread" as const,
    number,
    target,
  });
  const rowByText = (text: string) =>
    [...document.querySelectorAll<HTMLElement>(".row")].find((row) => row.textContent === text);
  const numberIn = (rowText: string, at = 0) =>
    rowByText(rowText)?.querySelectorAll<HTMLElement>(".number")[at];
  const commentButton = (rowText: string, at = 0) =>
    rowByText(rowText)?.querySelectorAll<HTMLButtonElement>("button.number")[at];
  /** The plain number span of `rowText` showing `shown`, for a line whose number is no button (#1366). */
  const plainNumber = (rowText: string, shown: string) =>
    [...(rowByText(rowText)?.querySelectorAll<HTMLElement>("span.number") ?? [])].find(
      (one) => one.textContent === shown,
    );
  const composer = () => document.querySelector<HTMLElement>(".composer");
  const box = () => screen.queryByRole<HTMLTextAreaElement>("textbox", { name: "Comment" });

  it("opens one inline composer under a clicked added, removed, or context line and sends its target", async () => {
    const post = vi.mocked(postReviewThread);
    const number = nextNumber();
    const files = await tab(number).shown(ready(rows.length));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });

    // Either number of a context line counts as RIGHT on its new line.
    await fireEvent.click(commentButton("11 Notes", 0)!);
    expect(files.composer?.target).toEqual(contextTarget);
    await fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await tick();
    expect(composer()).toBeNull();

    const beforeLogo = Number.parseInt(rowByText("▾logo.pngbinary")!.style.top, 10);
    const cases = [
      { row: "2+new line", at: 0, target: addedTarget, body: "Added comment" },
      { row: "2-old line", at: 0, target: removedTarget, body: "Removed comment" },
      { row: "11 Notes", at: 1, target: contextTarget, body: "Context comment" },
    ];
    for (const one of cases) {
      post.mockClear();
      const row = rowByText(one.row)!;
      const rowTop = Number.parseInt(row.style.top, 10);
      await fireEvent.click(commentButton(one.row, one.at)!);
      await tick();
      const block = document.querySelector<HTMLElement>(".composer-block");
      expect(block?.style.top).toBe(`${String(rowTop + 20)}px`);
      if (one === cases[0]) {
        expect(Number.parseInt(rowByText("▾logo.pngbinary")!.style.top, 10)).toBe(
          beforeLogo + COMPOSER_ROWS * 20,
        );
      }

      const textbox = box()!;
      expect(textbox.value).toBe("");
      await fireEvent.input(textbox, { target: { value: one.body } });
      await fireEvent.click(screen.getByRole("button", { name: "Start a review" }));
      await vi.waitFor(() => expect(post).toHaveBeenCalledTimes(1));
      expect(post).toHaveBeenCalledExactlyOnceWith(
        { repository: "python/cpython", number, target: one.target, body: one.body, revision: 1 },
        expect.any(Function),
      );
      await vi.waitFor(() => expect(composer()).toBeNull());
    }
  });

  it("opens no composer on an expanded line", async () => {
    setUpGapped();
    await tab(nextNumber()).shown(ready(gapped.length, { files: [gappedFile] }));
    await vi.waitFor(() => {
      expect(lines()[2]).toBe("5050 a");
    });
    await fireEvent.click(screen.getAllByRole("button", { name: "Show 20 more lines" })[0]!);
    await vi.waitFor(() => {
      expect(lines()).toContain("109109 def f109");
    });
    const expanded = [...document.querySelectorAll<HTMLElement>(".row.expanded")];
    expect(expanded.length).toBeGreaterThan(0);
    expect(expanded.every((row) => row.querySelector("button.number") === null)).toBe(true);

    await fireEvent.click(expanded[0]!.querySelector<HTMLElement>(".number")!);
    await tick();
    expect(composer()).toBeNull();

    // Side by side they keep their plain numbers too.
    cleanup();
    const choice = sideBySide();
    await shown(ready(gapped.length, { files: [gappedFile] }), choice);
    await vi.waitFor(() => {
      expect(lines()).toContain("↓Whole file");
    });
    await fireEvent.click(screen.getByRole("button", { name: "Show 20 more lines" }));
    await vi.waitFor(() => {
      expect(lines()).toContain("109 def f109109 def f109");
    });
    const splitExpanded = [...document.querySelectorAll<HTMLElement>(".side.expanded")];
    expect(splitExpanded.length).toBeGreaterThan(0);
    expect(splitExpanded.every((row) => row.querySelector("button.number") === null)).toBe(true);
  });

  it("starts a review with Ctrl+Enter, and adds to a Pending review begun on github.com", async () => {
    const post = vi.mocked(postReviewThread);
    const number = nextNumber();
    await tab(number).shown(ready(rows.length));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(commentButton("2+new line")!);
    const textbox = box()!;
    expect(screen.getByRole("button", { name: "Start a review" })).toBeTruthy();
    expect(screen.queryByText("joins your Pending review")).toBeNull();
    await fireEvent.input(textbox, { target: { value: "First note" } });
    await fireEvent.keyDown(textbox, { key: "Enter", ctrlKey: true });
    await vi.waitFor(() => expect(post).toHaveBeenCalledTimes(1));
    expect(post).toHaveBeenCalledExactlyOnceWith(
      { repository: "python/cpython", number, target: addedTarget, body: "First note", revision: 1 },
      expect.any(Function),
    );
    await vi.waitFor(() => expect(composer()).toBeNull());

    cleanup();
    post.mockClear();
    const githubPending = {
      ...diffThread("T1", 4),
      comments: [reviewComment({ submission: "pending" })],
    };
    await tab(number).shown(ready(rows.length, { threads: [githubPending] }));
    await vi.waitFor(() => {
      expect(screen.getByText("Pending, yours")).toBeTruthy();
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(commentButton("2+new line")!);
    expect(screen.getByRole("button", { name: "Add to review" })).toBeTruthy();
    expect(screen.getByText("joins your Pending review")).toBeTruthy();
    const boxHere = box()!;
    await fireEvent.input(boxHere, { target: { value: "Joins the review" } });
    await fireEvent.click(screen.getByRole("button", { name: "Add to review" }));
    await vi.waitFor(() => expect(post).toHaveBeenCalledTimes(1));
    expect(post).toHaveBeenCalledExactlyOnceWith(
      {
        repository: "python/cpython",
        number,
        target: addedTarget,
        body: "Joins the review",
        revision: 1,
      },
      expect.any(Function),
    );
  });

  it("comments now beside Start a review, on Ctrl+Shift+Enter, and hides it once a Pending review is known", async () => {
    const post = vi.mocked(postReviewThread);
    const number = nextNumber();
    const offline = { read_only: [], connection: "offline" as const };
    const { files, rerender } = await tab(number).view(ready(rows.length), offline);
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(commentButton("2+new line")!);
    const textbox = box()!;

    // Offline disables Comment now as it disables the first action.
    const commentNow = screen.getByRole<HTMLButtonElement>("button", { name: "Comment now" });
    expect(commentNow.disabled).toBe(true);
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Start a review" }).disabled).toBe(true);
    await fireEvent.input(textbox, { target: { value: "Sent at once" } });
    await rerender({
      files,
      now: NOW,
      onlink,
      onperson,
      repositoryState: { read_only: [], connection: "online" },
    });
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Comment now" }).disabled).toBe(false);

    // Shift+Enter alone sends nothing; the shortcut selects Comment now as the button does, on
    // Cmd+Shift+Enter too.
    await fireEvent.keyDown(textbox, { key: "Enter", shiftKey: true });
    await tick();
    expect(post).not.toHaveBeenCalled();
    await fireEvent.keyDown(textbox, { key: "Enter", metaKey: true, shiftKey: true });
    await vi.waitFor(() => expect(post).toHaveBeenCalledTimes(1));
    expect(post).toHaveBeenCalledExactlyOnceWith(
      {
        repository: "python/cpython",
        number,
        target: addedTarget,
        body: "Sent at once",
        revision: 1,
        mode: { kind: "comment_now" },
      },
      expect.any(Function),
    );
    await vi.waitFor(() => expect(composer()).toBeNull());

    // Once a Pending review is known, Comment now is gone and the shortcut sends nothing.
    cleanup();
    post.mockClear();
    const githubPending = {
      ...diffThread("T1", 4),
      comments: [reviewComment({ submission: "pending" })],
    };
    await tab(number).shown(ready(rows.length, { threads: [githubPending] }));
    await vi.waitFor(() => {
      expect(screen.getByText("Pending, yours")).toBeTruthy();
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(commentButton("2+new line")!);
    expect(screen.getByRole("button", { name: "Add to review" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Comment now" })).toBeNull();
    const pendingBox = box()!;
    await fireEvent.input(pendingBox, { target: { value: "Joins the review" } });
    await fireEvent.keyDown(pendingBox, { key: "Enter", ctrlKey: true, shiftKey: true });
    await tick();
    expect(post).not.toHaveBeenCalled();
    expect(composer()).not.toBeNull();
    // Ctrl+Shift+Enter on the online composer selects Comment now as the button does.
    cleanup();
    post.mockClear();
    await tab(number).shown(ready(rows.length));
    await vi.waitFor(() => expect(lines()[4]).toBe("2+new line"));
    await fireEvent.click(commentButton("2+new line")!);
    const onlineBox = box()!;
    await fireEvent.input(onlineBox, { target: { value: "Sent at once" } });
    await fireEvent.keyDown(onlineBox, { key: "Enter", ctrlKey: true, shiftKey: true });
    await vi.waitFor(() => expect(post).toHaveBeenCalledTimes(1));
    expect(post).toHaveBeenCalledExactlyOnceWith(
      {
        repository: "python/cpython",
        number,
        target: addedTarget,
        body: "Sent at once",
        revision: 1,
        mode: { kind: "comment_now" },
      },
      expect.any(Function),
    );
  });

  it("ignores rows that take no comment and keeps one composer open on a second click", async () => {
    const files = await tab(nextNumber()).shown(ready(rows.length));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    expect(files.lineTarget(0)).toBeUndefined();
    expect(files.lineTarget(1)).toBeUndefined();
    expect(files.lineTarget(99)).toBeUndefined();
    files.openLine(0);
    files.openLine(4, true);
    expect(files.composer).toBeUndefined();

    await fireEvent.click(commentButton("2+new line")!);
    const first = files.composer;
    await fireEvent.click(commentButton("2+new line")!);
    expect(files.composer).toEqual(first);
    expect(composer()).not.toBeNull();

    const view = files.view;
    if (view?.state === "ready") files.view = { ...view, files: [] };
    expect(files.lineTarget(4)).toBeUndefined();
    files.view = view;
    await tick();

    const number = nextNumber();
    const bare = new PrFilesState(
      "python/cpython",
      number,
      new PanesState(),
      bareDetail("python/cpython", number),
      untimed,
    );
    expect(bare.lineTarget(4)).toBeUndefined();
    expect(bare.unsentFor(addedTarget)).toBeUndefined();
    expect(newThreadKey({ kind: "file", path: "news.txt" })).toBe('["file","news.txt"]');
    expect(
      newThreadKey({
        kind: "line",
        path: "news.txt",
        side: "RIGHT",
        line: 2,
        start: { side: "LEFT", line: 1 },
        head: "abc",
      }),
    ).toContain('"LEFT",1');
  });

  it("makes a mixed-side range with Shift+click, names it, and sends both sides", async () => {
    const post = vi.mocked(postReviewThread);
    const number = nextNumber();
    core.pullRequestRows.mockResolvedValue(ok(ranged));
    const files = await tab(number).shown(ready(ranged.length, { files: [rangedFile] }));
    await vi.waitFor(() => {
      expect(lines()[2]).toBe("12-old");
    });
    const rangeTarget = {
      kind: "line",
      path: "news.txt",
      side: "RIGHT",
      line: 14,
      start: { side: "LEFT", line: 12 },
      head: "abc",
    } as const;

    await fireEvent.click(commentButton("12-old")!);
    expect(files.composer?.target).toEqual({
      kind: "line",
      path: "news.txt",
      side: "LEFT",
      line: 12,
      start: null,
      head: "abc",
    });
    await fireEvent.click(commentButton("1314 same", 1)!, { shiftKey: true });
    await tick();
    expect(files.composer).toEqual({ row: 4, target: rangeTarget });
    expect(screen.getByText("Lines −12 to +14")).toBeTruthy();
    const block = document.querySelector<HTMLElement>(".composer-block");
    expect(Number.parseInt(block!.style.top, 10)).toBe(
      Number.parseInt(rowByText("1314 same")!.style.top, 10) + 20,
    );

    const textbox = box()!;
    await fireEvent.input(textbox, { target: { value: "Spans both sides" } });
    await fireEvent.click(screen.getByRole("button", { name: "Start a review" }));
    await vi.waitFor(() => expect(post).toHaveBeenCalledTimes(1));
    expect(post).toHaveBeenCalledExactlyOnceWith(
      { repository: "python/cpython", number, target: rangeTarget, body: "Spans both sides", revision: 1 },
      expect.any(Function),
    );
    await vi.waitFor(() => expect(composer()).toBeNull());
  });

  it("makes a range by dragging across line numbers and stops at the hunk's edge", async () => {
    const number = nextNumber();
    core.pullRequestRows.mockResolvedValue(ok(ranged));
    const files = await tab(number).shown(ready(ranged.length, { files: [rangedFile] }));
    await vi.waitFor(() => {
      expect(lines()[2]).toBe("12-old");
    });
    files.dragLines(0, undefined, 4, undefined);
    expect(files.composer).toBeUndefined();
    files.dragLines(2, undefined, 2, undefined);
    expect(files.composer?.target).toEqual({
      kind: "line",
      path: "news.txt",
      side: "LEFT",
      line: 12,
      start: null,
      head: "abc",
    });
    await fireEvent.click(commentButton("12-old")!);
    await fireEvent.click(commentButton("12-old")!, { shiftKey: true });
    await tick();
    expect(files.composer?.target).toEqual({
      kind: "line",
      path: "news.txt",
      side: "LEFT",
      line: 12,
      start: null,
      head: "abc",
    });
    await fireEvent.pointerOver(commentButton("12-old")!);
    await fireEvent.pointerDown(commentButton("12-old")!, { button: 2 });
    await fireEvent.pointerDown(commentButton("12-old")!, { shiftKey: true });
    await fireEvent.pointerUp(window);
    await fireEvent.pointerDown(commentButton("12-old")!, { button: 0 });
    await fireEvent.pointerOver(commentButton("12-old")!);
    await fireEvent.pointerUp(window);
    await fireEvent.pointerDown(commentButton("12-old")!, { button: 0 });
    await fireEvent.pointerOver(commentButton("1314 same", 0)!);
    await fireEvent.pointerCancel(window);
    await fireEvent.pointerUp(window);
    expect(files.composer?.target).toEqual({
      kind: "line",
      path: "news.txt",
      side: "LEFT",
      line: 12,
      start: null,
      head: "abc",
    });
    await fireEvent.pointerDown(commentButton("12-old")!, { button: 0 });
    await fireEvent.pointerOver(commentButton("1314 same", 0)!);
    await fireEvent.pointerUp(window);
    await tick();
    expect(files.composer?.target).toEqual({
      kind: "line",
      path: "news.txt",
      side: "RIGHT",
      line: 14,
      start: { side: "LEFT", line: 12 },
      head: "abc",
    });
    expect(screen.getByText("Lines −12 to +14")).toBeTruthy();
    await fireEvent.pointerDown(commentButton("1314 same", 0)!, { button: 0 });
    await fireEvent.pointerOver(commentButton("12-old")!);
    await fireEvent.pointerUp(window);
    await tick();
    expect(files.composer).toEqual({
      row: 4,
      target: {
        kind: "line",
        path: "news.txt",
        side: "RIGHT",
        line: 14,
        start: { side: "LEFT", line: 12 },
        head: "abc",
      },
    });

    cleanup();
    setUpGapped();
    core.pullRequestRows.mockResolvedValue(ok(gapped));
    const gappedFiles = await tab(nextNumber()).shown(ready(gapped.length, { files: [gappedFile] }));
    await vi.waitFor(() => {
      expect(lines()[3]).toBe("51-b");
    });
    await fireEvent.pointerDown(commentButton("51-b")!, { button: 0 });
    await fireEvent.pointerOver(commentButton("106106 d")!);
    await fireEvent.pointerUp(window);
    await tick();
    expect(gappedFiles.composer?.target).toEqual({
      kind: "line",
      path: "a.py",
      side: "RIGHT",
      line: 52,
      start: { side: "LEFT", line: 51 },
      head: "abc",
    });

    await fireEvent.click(commentButton("51-b")!);
    await fireEvent.click(commentButton("106106 d")!, { shiftKey: true });
    await tick();
    expect(gappedFiles.composer?.target).toEqual({
      kind: "line",
      path: "a.py",
      side: "RIGHT",
      line: 106,
      start: null,
      head: "abc",
    });
  });

  it("drags a range across a note row", async () => {
    const number = nextNumber();
    core.pullRequestRows.mockResolvedValue(ok(changed));
    const files = await tab(number).shown(ready(changed.length, { files: [changedFile] }));
    await vi.waitFor(() => {
      expect(lines()[2]).toBe("11 a");
    });
    await fireEvent.pointerDown(commentButton("11 a")!, { button: 0 });
    await fireEvent.pointerOver(commentButton("43 d")!);
    await fireEvent.pointerUp(window);
    await tick();
    expect(files.composer).toEqual({
      row: 7,
      target: {
        kind: "line",
        path: "a.py",
        side: "RIGHT",
        line: 3,
        start: { side: "RIGHT", line: 1 },
        head: "abc",
      },
    });
  });

  it("keeps a range in its file, and Shift+click across an edge starts a new single-line anchor", async () => {
    const number = nextNumber();
    core.pullRequestRows.mockResolvedValue(ok(acrossFiles));
    const files = await tab(number).shown(ready(acrossFiles.length, { files: acrossFilesFiles }));
    await vi.waitFor(() => {
      expect(lines()[2]).toBe("11 a");
    });
    await fireEvent.pointerDown(commentButton("11 a", 0)!, { button: 0 });
    await fireEvent.pointerOver(commentButton("2+d")!);
    await fireEvent.pointerUp(window);
    await tick();
    expect(files.composer?.target).toEqual({
      kind: "line",
      path: "a.py",
      side: "RIGHT",
      line: 2,
      start: { side: "RIGHT", line: 1 },
      head: "abc",
    });
    expect(screen.getByText("Lines +1–2")).toBeTruthy();
    await fireEvent.pointerDown(commentButton("2+b")!, { button: 0 });
    await fireEvent.pointerOver(commentButton("2+d")!);
    await fireEvent.pointerUp(window);
    await tick();
    expect(files.composer).toEqual({
      row: 3,
      target: {
        kind: "line",
        path: "a.py",
        side: "RIGHT",
        line: 2,
        start: null,
        head: "abc",
      },
    });

    await fireEvent.click(commentButton("11 c", 0)!, { shiftKey: true });
    await tick();
    expect(files.composer?.target).toEqual({
      kind: "line",
      path: "b.py",
      side: "RIGHT",
      line: 1,
      start: null,
      head: "abc",
    });
    expect(screen.queryByText(/^Lines /)).toBeNull();
  });

  it("stops a LEFT drag before a context line side by side, and Shift+click starts a new RIGHT anchor", async () => {
    const choice = sideBySide();
    const number = nextNumber();
    core.pullRequestRows.mockResolvedValue(ok(boundary));
    const files = (
      await shownView(
        ready(boundary.length, { files: [boundaryFile] }),
        choice,
        undefined,
        undefined,
        undefined,
        undefined,
        number,
      )
    ).files;
    await vi.waitFor(() => {
      expect(lines()[2]).toBe("1 a1 a");
    });
    const removed = (text: string) => rowByText(text)!.querySelector<HTMLButtonElement>("button.number")!;
    const context = () => rowByText("4 d2 d")!.querySelectorAll<HTMLButtonElement>("button.number")[0]!;

    await fireEvent.click(removed("2-b"));
    await fireEvent.click(removed("3-c"), { shiftKey: true });
    await tick();
    expect(files.composer?.target).toEqual({
      kind: "line",
      path: "a.py",
      side: "LEFT",
      line: 3,
      start: { side: "LEFT", line: 2 },
      head: "abc",
    });
    expect(screen.getByText("Lines −2–3")).toBeTruthy();

    await fireEvent.pointerDown(removed("2-b"), { button: 0 });
    await fireEvent.pointerOver(context());
    await fireEvent.pointerUp(window);
    await tick();
    expect(files.composer?.target).toEqual({
      kind: "line",
      path: "a.py",
      side: "LEFT",
      line: 3,
      start: { side: "LEFT", line: 2 },
      head: "abc",
    });
    expect(screen.getByText("Lines −2–3")).toBeTruthy();
    const block = document.querySelector<HTMLElement>(".composer-block");
    expect(block?.classList.contains("left")).toBe(true);
    expect(block?.classList.contains("right")).toBe(false);

    await fireEvent.click(context(), { shiftKey: true });
    await tick();
    expect(files.composer?.target).toEqual({
      kind: "line",
      path: "a.py",
      side: "RIGHT",
      line: 2,
      start: null,
      head: "abc",
    });
    expect(screen.queryByText(/^Lines /)).toBeNull();
    expect(block?.classList.contains("right")).toBe(true);
    expect(block?.classList.contains("left")).toBe(false);

    await fireEvent.click(removed("3-c"));
    await fireEvent.click(removed("2-b"), { shiftKey: true });
    await tick();
    expect(files.composer).toEqual({
      row: 4,
      target: {
        kind: "line",
        path: "a.py",
        side: "LEFT",
        line: 3,
        start: { side: "LEFT", line: 2 },
        head: "abc",
      },
    });
    await fireEvent.pointerDown(removed("3-c"), { button: 0 });
    await fireEvent.pointerOver(context());
    await fireEvent.pointerUp(window);
    await tick();
    expect(files.composer).toEqual({
      row: 4,
      target: {
        kind: "line",
        path: "a.py",
        side: "LEFT",
        line: 3,
        start: null,
        head: "abc",
      },
    });

    await fireEvent.pointerDown(removed("3-c"), { button: 0 });
    await fireEvent.pointerOver(removed("2-b"));
    await fireEvent.pointerUp(window);
    await tick();
    expect(files.composer).toEqual({
      row: 4,
      target: {
        kind: "line",
        path: "a.py",
        side: "LEFT",
        line: 3,
        start: { side: "LEFT", line: 2 },
        head: "abc",
      },
    });
  });

  it("drags and Shift+clicks a RIGHT range across paired removed lines side by side", async () => {
    const choice = sideBySide();
    const number = nextNumber();
    core.pullRequestRows.mockResolvedValue(ok(changed));
    const files = (
      await shownView(
        ready(changed.length, {
          files: [changedFile],
          threads: [diffThread("T1", 7, "resolved")],
        }),
        choice,
        undefined,
        undefined,
        undefined,
        undefined,
        number,
      )
    ).files;
    await vi.waitFor(() => {
      expect(lines()[3]).toBe("2-b2+B");
    });
    const right = (text: string) =>
      rowByText(text)!.querySelector<HTMLButtonElement>(
        ".side.added button.number, .side.context button.number",
      )!;
    const left = (text: string) =>
      rowByText(text)!.querySelector<HTMLButtonElement>(".side.removed button.number")!;
    const fromContext = {
      kind: "line",
      path: "a.py",
      side: "RIGHT",
      line: 2,
      start: { side: "RIGHT", line: 1 },
      head: "abc",
    } as const;

    await fireEvent.pointerDown(right("1 a1 a"), { button: 0 });
    await fireEvent.pointerOver(right("2-b2+B"));
    await fireEvent.pointerUp(window);
    await tick();
    expect(files.composer).toEqual({ row: 6, target: fromContext });

    await fireEvent.click(right("1 a1 a"));
    await fireEvent.click(right("2-b2+B"), { shiftKey: true });
    await tick();
    expect(files.composer).toEqual({ row: 6, target: fromContext });
    expect(screen.getByText("Lines +1–2")).toBeTruthy();

    await fireEvent.pointerDown(right("4 d3 d"), { button: 0 });
    await fireEvent.pointerOver(right("5+g"));
    await fireEvent.pointerUp(window);
    await tick();
    const fromLine3 = {
      kind: "line",
      path: "a.py",
      side: "RIGHT",
      line: 5,
      start: { side: "RIGHT", line: 3 },
      head: "abc",
    } as const;
    expect(files.composer).toEqual({ row: 10, target: fromLine3 });
    expect(screen.getByText("Lines +3–5")).toBeTruthy();

    await fireEvent.pointerDown(left("2-b2+B"), { button: 0 });
    await fireEvent.pointerOver(right("2-b2+B"));
    await fireEvent.pointerUp(window);
    await tick();
    expect(files.composer).toEqual({
      row: 3,
      target: {
        kind: "line",
        path: "a.py",
        side: "LEFT",
        line: 2,
        start: null,
        head: "abc",
      },
    });

    await fireEvent.click(right("4 d3 d"));
    await fireEvent.click(right("5+g"), { shiftKey: true });
    await tick();
    expect(files.composer).toEqual({ row: 10, target: fromLine3 });

    await fireEvent.click(left("2-b2+B"));
    await fireEvent.click(left("5-e"), { shiftKey: true });
    await tick();
    expect(files.composer).toEqual({
      row: 8,
      target: {
        kind: "line",
        path: "a.py",
        side: "LEFT",
        line: 5,
        start: null,
        head: "abc",
      },
    });
  });

  it("stops a side-by-side drag at its file edge", async () => {
    const choice = sideBySide();
    const number = nextNumber();
    core.pullRequestRows.mockResolvedValue(ok(acrossFiles));
    const files = (
      await shownView(
        ready(acrossFiles.length, { files: acrossFilesFiles }),
        choice,
        undefined,
        undefined,
        undefined,
        undefined,
        number,
      )
    ).files;
    await vi.waitFor(() => {
      expect(lines()[2]).toBe("1 a1 a");
    });
    const button = (text: string, at = 0) =>
      rowByText(text)!.querySelectorAll<HTMLButtonElement>("button.number")[at]!;

    await fireEvent.pointerDown(button("1 a1 a"), { button: 0 });
    await fireEvent.pointerOver(button("2+d"));
    await fireEvent.pointerUp(window);
    await tick();
    expect(files.composer).toEqual({
      row: 3,
      target: {
        kind: "line",
        path: "a.py",
        side: "RIGHT",
        line: 2,
        start: { side: "RIGHT", line: 1 },
        head: "abc",
      },
    });
  });

  it("opens a dragged range in a Read-only Repository only when its Unsent text is saved", async () => {
    const readOnly = { read_only: ["token" as const], connection: "online" as const };
    const saved = (body: string): SavedUnsent => ({
      revision: 1,
      state: { kind: "draft", body, not_sent: false },
    });
    const rangeTarget = {
      kind: "line",
      path: "news.txt",
      side: "LEFT",
      line: 2,
      start: { side: "RIGHT" as const, line: 1 },
      head: "abc",
    } as const;
    const endpoints = [
      { target: contextTarget, saved: saved("Context note") },
      { target: removedTarget, saved: saved("Old note") },
    ];
    const number = nextNumber();
    await tab(number).shown(ready(rows.length, { unsent: endpoints }), readOnly);
    await vi.waitFor(() => {
      expect(lines()[3]).toBe("2-old line");
    });
    await fireEvent.pointerDown(commentButton("11 Notes")!, { button: 0 });
    await fireEvent.pointerOver(commentButton("2-old line")!);
    await fireEvent.pointerUp(window);
    await tick();
    expect(composer()).toBeNull();

    cleanup();
    const files = await tab(number).shown(
      ready(rows.length, { unsent: [...endpoints, { target: rangeTarget, saved: saved("Range note") }] }),
      readOnly,
    );
    await vi.waitFor(() => {
      expect(lines()[3]).toBe("2-old line");
    });
    await fireEvent.pointerDown(commentButton("11 Notes")!, { button: 0 });
    await fireEvent.pointerOver(commentButton("2-old line")!);
    await fireEvent.pointerUp(window);
    await tick();
    expect(files.composer?.target).toEqual(rangeTarget);
    expect(box()!.value).toBe("Range note");
  });

  it("shows a range on its draft card after sending", async () => {
    const post = vi.mocked(postReviewThread);
    const number = nextNumber();
    core.pullRequestRows.mockResolvedValue(ok(ranged));
    const files = await tab(number).shown(ready(ranged.length, { files: [rangedFile] }));
    await vi.waitFor(() => {
      expect(lines()[2]).toBe("12-old");
    });
    await fireEvent.click(commentButton("12-old")!);
    await fireEvent.click(commentButton("1314 same", 1)!, { shiftKey: true });
    await fireEvent.input(box()!, { target: { value: "Range note" } });
    const pending = {
      ...diffThread("T1", 4),
      range: { start: { side: "LEFT" as const, line: 12 }, end: { side: "RIGHT" as const, line: 14 } },
      comments: [reviewComment({ submission: "pending", body_html: "<p>Range note</p>" })],
    };
    core.pullRequestFiles.mockResolvedValueOnce(
      ok(ready(ranged.length, { files: [rangedFile], threads: [pending] })),
    );
    await fireEvent.click(screen.getByRole("button", { name: "Start a review" }));
    await vi.waitFor(() => expect(post).toHaveBeenCalledTimes(1));
    await vi.waitFor(() => expect(composer()).toBeNull());
    await files.ask();
    await vi.waitFor(() => expect(screen.getByText("Range note")).toBeTruthy());
    expect(screen.getByText("Lines −12 to +14")).toBeTruthy();
    expect(screen.getByText("Pending, yours")).toBeTruthy();
  });

  it("adds to a Pending review while the diff's threads are held back", async () => {
    await tab(nextNumber()).shown(ready(rows.length, { waiting: 1, pending_review: true }));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(commentButton("2+new line")!);
    expect(screen.getByRole("button", { name: "Add to review" })).toBeTruthy();
    expect(screen.getByText("joins your Pending review")).toBeTruthy();
  });

  it("keeps an open composer and its text through a round trip between the views", async () => {
    const choice = new DiffViewChoice();
    const files = (
      await shownView(ready(rows.length), choice, undefined, undefined, undefined, undefined, nextNumber())
    ).files;
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    const composerBlock = () => document.querySelector<HTMLElement>(".composer-block");
    await fireEvent.click(commentButton("2+new line")!);
    expect(composer()).not.toBeNull();
    const textbox = box()!;
    await fireEvent.input(textbox, { target: { value: "Round trip" } });

    choice.toggle();
    await tick();
    expect(composer()).not.toBeNull();
    expect(files.composer?.target).toEqual(addedTarget);
    expect(composerBlock()?.classList.contains("right")).toBe(true);

    choice.toggle();
    await tick();
    expect(composer()).not.toBeNull();
    expect(box()!.value).toBe("Round trip");
    expect(files.composer?.target).toEqual(addedTarget);
    expect(composerBlock()?.classList.contains("right")).toBe(false);

    // A removed line's LEFT composer takes the same round trip.
    await fireEvent.click(commentButton("2-old line")!);
    expect(files.composer?.target).toEqual(removedTarget);
    await fireEvent.input(box()!, { target: { value: "Left round trip" } });

    choice.toggle();
    await tick();
    expect(composer()).not.toBeNull();
    expect(files.composer?.target).toEqual(removedTarget);
    expect(composerBlock()?.classList.contains("left")).toBe(true);
    expect(composerBlock()?.classList.contains("right")).toBe(false);

    choice.toggle();
    await tick();
    expect(composer()).not.toBeNull();
    expect(box()!.value).toBe("Left round trip");
    expect(files.composer?.target).toEqual(removedTarget);
    expect(composerBlock()?.classList.contains("left")).toBe(false);
  });

  it("opens the composer from a left or right number side by side, in its side's column", async () => {
    const post = vi.mocked(postReviewThread);
    const choice = sideBySide();
    const number = nextNumber();
    core.pullRequestRows.mockResolvedValue(ok(changed));
    const files = (
      await shownView(
        ready(changed.length, { files: [changedFile] }),
        choice,
        undefined,
        undefined,
        undefined,
        undefined,
        number,
      )
    ).files;
    await vi.waitFor(() => {
      expect(lines()[0]).toBe("▾a.py+2 −3");
    });
    const composerBlock = () => document.querySelector<HTMLElement>(".composer-block");
    const addedSbs = {
      kind: "line",
      path: "a.py",
      side: "RIGHT",
      line: 2,
      start: null,
      head: "abc",
    } as const;
    const removedSbs = {
      kind: "line",
      path: "a.py",
      side: "LEFT",
      line: 2,
      start: null,
      head: "abc",
    } as const;
    const contextSbs = {
      kind: "line",
      path: "a.py",
      side: "RIGHT",
      line: 3,
      start: null,
      head: "abc",
    } as const;

    // A right number on an added line targets RIGHT and opens in the right column.
    await fireEvent.click(commentButton("2-b2+B", 1)!);
    await tick();
    expect(files.composer?.target).toEqual(addedSbs);
    expect(composerBlock()?.classList.contains("right")).toBe(true);
    expect(composerBlock()?.classList.contains("left")).toBe(false);
    await fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await tick();
    expect(composer()).toBeNull();

    // A left number on a removed line targets LEFT and opens in the left column.
    await fireEvent.click(commentButton("2-b2+B", 0)!);
    await tick();
    expect(files.composer?.target).toEqual(removedSbs);
    expect(composerBlock()?.classList.contains("left")).toBe(true);
    expect(composerBlock()?.classList.contains("right")).toBe(false);
    await fireEvent.input(box()!, { target: { value: "Left side note" } });
    await fireEvent.click(screen.getByRole("button", { name: "Start a review" }));
    await vi.waitFor(() => expect(post).toHaveBeenCalledTimes(1));
    expect(post).toHaveBeenCalledExactlyOnceWith(
      { repository: "python/cpython", number, target: removedSbs, body: "Left side note", revision: 1 },
      expect.any(Function),
    );
    await vi.waitFor(() => expect(composer()).toBeNull());

    // A context line's left number counts as RIGHT on its new line, in the right column, and its button
    // is labelled with the new line it opens on, not the old number it shows.
    expect(commentButton("4 d3 d", 0)?.getAttribute("aria-label")).toBe("Comment on line 3");
    await fireEvent.click(commentButton("4 d3 d", 0)!);
    await tick();
    expect(files.composer?.target).toEqual(contextSbs);
    expect(composerBlock()?.classList.contains("right")).toBe(true);
    expect(composerBlock()?.classList.contains("left")).toBe(false);

    // The unified view takes the whole width again.
    choice.toggle();
    await tick();
    expect(composer()).not.toBeNull();
    expect(composerBlock()?.classList.contains("left")).toBe(false);
    expect(composerBlock()?.classList.contains("right")).toBe(false);
  });

  it("keeps a switched-to composer open and returns to an empty one after an accepted send finishes away", async () => {
    const post = vi.mocked(postReviewThread);
    const answer = Promise.withResolvers<Awaited<ReturnType<typeof postReviewThread>>>();
    post.mockReturnValueOnce(answer.promise);
    await tab(nextNumber()).shown(ready(rows.length));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(commentButton("2+new line")!);
    await fireEvent.input(box()!, { target: { value: "Sent elsewhere" } });
    await fireEvent.click(screen.getByRole("button", { name: "Start a review" }));
    await vi.waitFor(() => expect(post).toHaveBeenCalledTimes(1));

    await fireEvent.click(commentButton("2-old line")!);
    await tick();
    expect(composer()).not.toBeNull();
    expect(box()!.value).toBe("");

    answer.resolve(ok("2026-11-04T10:00:00Z"));
    await nextTask();
    expect(composer()).not.toBeNull();

    await fireEvent.click(commentButton("2+new line")!);
    await tick();
    expect(composer()).not.toBeNull();
    expect(box()!.value).toBe("");
    await tick();
    expect(composer()).not.toBeNull();
  });

  it("shows the saved draft as a pending thread card in place when the Files data refreshes after a write", async () => {
    const post = vi.mocked(postReviewThread);
    const files = await tab(nextNumber()).shown(ready(rows.length));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(commentButton("2+new line")!);
    await fireEvent.input(box()!, { target: { value: "Looks good" } });
    const pending = {
      ...diffThread("T1", 4),
      comments: [reviewComment({ submission: "pending", body_html: "<p>Looks good</p>" })],
    };
    core.pullRequestFiles.mockResolvedValueOnce(ok(ready(rows.length, { threads: [pending] })));
    await fireEvent.click(screen.getByRole("button", { name: "Start a review" }));
    await vi.waitFor(() => expect(post).toHaveBeenCalledTimes(1));
    await vi.waitFor(() => expect(composer()).toBeNull());

    await files.ask();
    await vi.waitFor(() => expect(screen.getByText("Looks good")).toBeTruthy());
    expect(screen.getByText("Pending, yours")).toBeTruthy();
    const threadBox = document.querySelector<HTMLElement>(".thread")!;
    expect(Number.parseInt(threadBox.style.top, 10)).toBe(
      Number.parseInt(rowByText("2+new line")!.style.top, 10) + 20,
    );
  });

  it("keeps text on Escape or Cancel and restores it when the line opens again or after a reload", async () => {
    const save = vi.mocked(saveUnsentText);
    const number = nextNumber();
    const files = await tab(number).shown(ready(rows.length));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(commentButton("2+new line")!);
    await fireEvent.input(box()!, { target: { value: "Remember me" } });
    await fireEvent.keyDown(box()!, { key: "Escape" });
    await tick();
    expect(composer()).toBeNull();
    expect(save).toHaveBeenCalledWith(keyFor(number, addedTarget), "Remember me", 1, 0);

    await fireEvent.click(commentButton("2+new line")!);
    expect(box()!.value).toBe("Remember me");
    await fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await tick();
    expect(composer()).toBeNull();
    await fireEvent.click(commentButton("2+new line")!);
    expect(box()!.value).toBe("Remember me");

    const newer: SavedUnsent = {
      revision: 4,
      state: { kind: "draft", body: "From store", not_sent: false },
    };
    core.pullRequestFiles.mockResolvedValueOnce(
      ok(ready(rows.length, { unsent: [{ target: addedTarget, saved: newer }] })),
    );
    await files.ask();
    await vi.waitFor(() => expect(box()!.value).toBe("From store"));

    cleanup();
    const saved: SavedUnsent = {
      revision: 3,
      state: { kind: "draft", body: "From store", not_sent: false },
    };
    await tab(number).shown(ready(rows.length, { unsent: [{ target: addedTarget, saved }] }));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(commentButton("2+new line")!);
    expect(box()!.value).toBe("From store");
  });

  it("locks the text and buttons with Sending… until the command accepts it", async () => {
    const post = vi.mocked(postReviewThread);
    const save = vi.mocked(saveUnsentText);
    const answer = Promise.withResolvers<Awaited<ReturnType<typeof postReviewThread>>>();
    post.mockReturnValueOnce(answer.promise);
    const number = nextNumber();
    await tab(number).shown(ready(rows.length));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(commentButton("2+new line")!);
    await fireEvent.input(box()!, { target: { value: "Looks good" } });
    const send = screen.getByRole<HTMLButtonElement>("button", { name: "Start a review" });
    await fireEvent.click(send);
    await vi.waitFor(() => expect(post).toHaveBeenCalledTimes(1));
    expect(save).toHaveBeenCalledWith(keyFor(number, addedTarget), "Looks good", 1, 0);
    expect(box()!.readOnly).toBe(true);
    expect(send.disabled).toBe(true);
    expect(screen.getByRole("status").textContent).toBe("Sending…");
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Cancel" }).disabled).toBe(true);

    answer.resolve(ok("2026-11-04T10:00:00Z"));
    await vi.waitFor(() => expect(composer()).toBeNull());
  });

  it("shows a known refusal with the reason, keeps the text, and offers Try again", async () => {
    const post = vi.mocked(postReviewThread);
    post.mockResolvedValueOnce({
      status: "error",
      error: { kind: "write_refused", message: "GitHub refused this comment." },
    });
    post.mockResolvedValueOnce(ok("2026-11-04T10:00:00Z"));
    const number = nextNumber();
    await tab(number).shown(ready(rows.length));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(commentButton("2+new line")!);
    await fireEvent.input(box()!, { target: { value: "Keep me" } });
    await fireEvent.click(screen.getByRole("button", { name: "Start a review" }));
    await vi.waitFor(() => {
      expect(screen.getByRole("alert").textContent).toContain("GitHub refused this comment.");
    });
    expect(box()!.value).toBe("Keep me");
    expect(box()!.readOnly).toBe(false);
    const retry = screen.getByRole<HTMLButtonElement>("button", { name: "Try again" });
    expect(retry.disabled).toBe(false);

    await fireEvent.click(retry);
    await vi.waitFor(() => expect(post).toHaveBeenCalledTimes(2));
    expect(post).toHaveBeenLastCalledWith(
      { repository: "python/cpython", number, target: addedTarget, body: "Keep me", revision: 1 },
      expect.any(Function),
    );
    await vi.waitFor(() => expect(composer()).toBeNull());
  });

  it("places the stranded text whose composer the user edited last, not the first stranded one, on a line click", async () => {
    const move = vi.mocked(moveUnsentText);
    const number = nextNumber();
    const first = {
      kind: "line",
      path: "news.txt",
      side: "RIGHT",
      line: 3,
      start: null,
      head: "def5678",
    } as const;
    const second = {
      kind: "line",
      path: "news.txt",
      side: "RIGHT",
      line: 4,
      start: null,
      head: "def5678",
    } as const;
    // The first entry's revision counts edits at its own place, so it sits above the second's edited
    // revision; recency of use, not that magnitude, picks (#1331).
    const savedFirst: SavedUnsent = {
      revision: 9,
      state: { kind: "stranded", body: "First words", not_sent: false },
    };
    const savedSecond: SavedUnsent = {
      revision: 1,
      state: { kind: "stranded", body: "Second words", not_sent: false },
    };
    const files = await tab(number).shown(
      ready(rows.length, {
        unsent: [
          { target: first, saved: savedFirst },
          { target: second, saved: savedSecond },
        ],
      }),
    );
    await vi.waitFor(() => {
      expect(files.stranded).toHaveLength(2);
      expect(lines()[4]).toBe("2+new line");
      expect(
        screen.getAllByRole<HTMLTextAreaElement>("textbox", { name: "Comment" }).map((one) => one.value),
      ).toContain("Second words");
    });
    // The user edits the second stranded composer, then clicks a line: that text moves, not the first,
    // even though the first place's revision is higher.
    const secondBox = screen
      .getAllByRole<HTMLTextAreaElement>("textbox", { name: "Comment" })
      .find((one) => one.value === "Second words")!;
    await fireEvent.input(secondBox, { target: { value: "Second, edited" } });
    await tick();
    expect(
      files.stranded.find((entry) => entry.target.kind === "line" && entry.target.line === 4)?.saved.revision,
    ).toBe(2);

    await fireEvent.click(commentButton("2+new line")!);
    await vi.waitFor(() => expect(move).toHaveBeenCalledTimes(1));
    expect(move).toHaveBeenCalledWith(keyFor(number, second), keyFor(number, addedTarget), 2);
    await vi.waitFor(() => expect(files.composer?.target).toEqual(addedTarget));
    expect(
      screen.getAllByRole<HTMLTextAreaElement>("textbox", { name: "Comment" }).map((one) => one.value),
    ).toContain("Second, edited");
    expect(files.stranded).toHaveLength(1);
    expect(files.stranded[0]?.target).toEqual(first);
  });

  it("settles the stranded composer edited during a placement flight, saving nothing back (#1401)", async () => {
    const move = vi.mocked(moveUnsentText);
    const save = vi.mocked(saveUnsentText);
    const number = nextNumber();
    const source = {
      kind: "line",
      path: "news.txt",
      side: "RIGHT",
      line: 3,
      start: null,
      head: "def5678",
    } as const;
    const files = await tab(number).shown(
      ready(rows.length, {
        unsent: [
          {
            target: source,
            saved: { revision: 1, state: { kind: "stranded", body: "Words", not_sent: false } },
          },
        ],
      }),
    );
    await vi.waitFor(() => {
      expect(files.stranded).toHaveLength(1);
      expect(lines()[4]).toBe("2+new line");
      expect(
        screen.getAllByRole<HTMLTextAreaElement>("textbox", { name: "Comment" }).map((one) => one.value),
      ).toContain("Words");
    });

    // Hold the move in flight, then edit the still-mounted stranded composer: its edit lands at
    // the tombstone's own revision, where the guarded note would leave its pending save standing
    // to write the edited text back over the cleared source.
    let land!: (answer: { status: "ok"; data: number }) => void;
    move.mockImplementationOnce(() => new Promise((resolve) => (land = resolve)));
    await vi.waitFor(() => expect(commentButton("2+new line")).toBeTruthy());
    await fireEvent.click(commentButton("2+new line")!);
    await vi.waitFor(() => expect(move).toHaveBeenCalledTimes(1));
    expect(move).toHaveBeenCalledWith(keyFor(number, source), keyFor(number, addedTarget), 1);
    const strandedBox = screen
      .getAllByRole<HTMLTextAreaElement>("textbox", { name: "Comment" })
      .find((one) => one.value === "Words")!;
    await fireEvent.input(strandedBox, { target: { value: "Edited words" } });
    await tick();

    land(ok(2));
    await vi.waitFor(() => expect(files.composer?.target).toEqual(addedTarget));
    expect(
      screen.getAllByRole<HTMLTextAreaElement>("textbox", { name: "Comment" }).map((one) => one.value),
    ).toContain("Words");

    // The mounted stranded draft settled onto the tombstone through its landed settle, dropping
    // its pending save: past the debounce, nothing saves the during-flight edit back.
    await new Promise((resolve) => setTimeout(resolve, 700));
    expect(save).not.toHaveBeenCalledWith(keyFor(number, source), "Edited words", 2, 1);
  });

  it("places the stranded text whose composer the user edited last on a drag, not the first stranded one", async () => {
    const move = vi.mocked(moveUnsentText);
    const number = nextNumber();
    const first = {
      kind: "line",
      path: "news.txt",
      side: "RIGHT",
      line: 3,
      start: null,
      head: "def5678",
    } as const;
    const second = {
      kind: "line",
      path: "news.txt",
      side: "RIGHT",
      line: 4,
      start: null,
      head: "def5678",
    } as const;
    const saved = (body: string, revision: number): SavedUnsent => ({
      revision,
      state: { kind: "stranded", body, not_sent: false },
    });
    const files = await tab(number).shown(
      ready(rows.length, {
        unsent: [
          { target: first, saved: saved("First words", 9) },
          { target: second, saved: saved("Second words", 1) },
        ],
      }),
    );
    await vi.waitFor(() => {
      expect(files.stranded).toHaveLength(2);
      expect(lines()[4]).toBe("2+new line");
    });
    const secondBox = screen
      .getAllByRole<HTMLTextAreaElement>("textbox", { name: "Comment" })
      .find((one) => one.value === "Second words")!;
    await fireEvent.input(secondBox, { target: { value: "Second, edited" } });
    await tick();

    await fireEvent.pointerDown(commentButton("11 Notes", 1)!, { button: 0 });
    await fireEvent.pointerOver(commentButton("2+new line")!);
    await fireEvent.pointerUp(window);
    await vi.waitFor(() => expect(move).toHaveBeenCalledTimes(1));
    expect(move).toHaveBeenCalledWith(keyFor(number, second), keyFor(number, contextTarget), 2);
    await vi.waitFor(() => expect(files.composer?.target).toEqual(contextTarget));
    expect(files.stranded).toHaveLength(1);
    expect(files.stranded[0]?.target).toEqual(first);
  });

  it("claims a stranded composer on mount, so a click places it before any edit", async () => {
    const move = vi.mocked(moveUnsentText);
    const number = nextNumber();
    const first = {
      kind: "line",
      path: "news.txt",
      side: "RIGHT",
      line: 3,
      start: null,
      head: "def5678",
    } as const;
    const second = {
      kind: "line",
      path: "news.txt",
      side: "RIGHT",
      line: 4,
      start: null,
      head: "def5678",
    } as const;
    const saved = (body: string): SavedUnsent => ({
      revision: 1,
      state: { kind: "stranded", body, not_sent: false },
    });
    const files = await tab(number).shown(
      ready(rows.length, {
        unsent: [
          { target: first, saved: saved("First words") },
          { target: second, saved: saved("Second words") },
        ],
      }),
    );
    await vi.waitFor(() => {
      expect(files.stranded).toHaveLength(2);
      expect(lines()[4]).toBe("2+new line");
      expect(
        screen.getAllByRole<HTMLTextAreaElement>("textbox", { name: "Comment" }).map((one) => one.value),
      ).toContain("Second words");
    });

    // No edit: mounting claimed one of the two composers, so its text moves on the click. The tab
    // decides the last mount; either waiting draft may be placed, and one stays waiting.
    await fireEvent.click(commentButton("2+new line")!);
    await vi.waitFor(() => expect(move).toHaveBeenCalledTimes(1));
    const placedSource = move.mock.calls[0]?.[0];
    const placedTarget = placedSource?.kind === "new_thread" ? placedSource.target : undefined;
    expect(placedTarget).toEqual(expect.objectContaining({ line: expect.any(Number) }));
    expect(move).toHaveBeenCalledWith(expect.anything(), keyFor(number, addedTarget), 1);
    await vi.waitFor(() => expect(files.composer?.target).toEqual(addedTarget));
    expect(files.stranded).toHaveLength(1);
    expect(files.stranded[0]?.target).not.toEqual(placedTarget);
  });

  it("shows a refused placement's reason only in the stranded composer that was being placed (#1334)", async () => {
    const move = vi.mocked(moveUnsentText);
    const number = nextNumber();
    const first = {
      kind: "line",
      path: "news.txt",
      side: "RIGHT",
      line: 3,
      start: null,
      head: "def5678",
    } as const;
    const second = {
      kind: "line",
      path: "news.txt",
      side: "RIGHT",
      line: 4,
      start: null,
      head: "def5678",
    } as const;
    const savedFirst: SavedUnsent = {
      revision: 1,
      state: { kind: "stranded", body: "First words", not_sent: false },
    };
    const savedSecond: SavedUnsent = {
      revision: 1,
      state: { kind: "stranded", body: "Second words", not_sent: false },
    };
    const files = await tab(number).shown(
      ready(rows.length, {
        unsent: [
          { target: first, saved: savedFirst },
          { target: second, saved: savedSecond },
        ],
      }),
    );
    await vi.waitFor(() => {
      expect(files.stranded).toHaveLength(2);
      expect(lines()[4]).toBe("2+new line");
      expect(
        screen.getAllByRole<HTMLTextAreaElement>("textbox", { name: "Comment" }).map((one) => one.value),
      ).toContain("First words");
      expect(
        screen.getAllByRole<HTMLTextAreaElement>("textbox", { name: "Comment" }).map((one) => one.value),
      ).toContain("Second words");
    });
    // The user edits the first stranded composer, then clicks a line: placing it is refused, so its
    // reason shows at its composer alone, and the other stranded composer shows none (#1334).
    move.mockResolvedValueOnce(refused("That line already holds a draft."));
    const firstBox = screen
      .getAllByRole<HTMLTextAreaElement>("textbox", { name: "Comment" })
      .find((one) => one.value === "First words")!;
    await fireEvent.input(firstBox, { target: { value: "First, edited" } });
    await tick();

    await fireEvent.click(commentButton("2+new line")!);
    await vi.waitFor(() => expect(move).toHaveBeenCalledTimes(1));
    expect(move).toHaveBeenCalledWith(keyFor(number, first), keyFor(number, addedTarget), 2);

    const alerts = await vi.waitFor(() => screen.getAllByRole("alert"));
    expect(alerts).toHaveLength(1);
    expect(alerts[0]!.textContent).toBe("That line already holds a draft.");
    const alertBox = alerts[0]!.closest("form");
    expect((within(alertBox as HTMLElement).getByRole("textbox") as HTMLTextAreaElement).value).toBe(
      "First, edited",
    );
    expect(files.placementProblem(first)).toBe("That line already holds a draft.");
    expect(files.placementProblem(second)).toBeUndefined();
  });

  it("places the stranded composer the user focused last, not the last mounted, on a line click", async () => {
    const move = vi.mocked(moveUnsentText);
    const number = nextNumber();
    const first = {
      kind: "line",
      path: "news.txt",
      side: "RIGHT",
      line: 3,
      start: null,
      head: "def5678",
    } as const;
    const second = {
      kind: "line",
      path: "news.txt",
      side: "RIGHT",
      line: 4,
      start: null,
      head: "def5678",
    } as const;
    const saved = (body: string): SavedUnsent => ({
      revision: 1,
      state: { kind: "stranded", body, not_sent: false },
    });
    const files = await tab(number).shown(
      ready(rows.length, {
        unsent: [
          { target: first, saved: saved("First words") },
          { target: second, saved: saved("Second words") },
        ],
      }),
    );
    await vi.waitFor(() => {
      expect(files.stranded).toHaveLength(2);
      expect(lines()[4]).toBe("2+new line");
      expect(
        screen.getAllByRole<HTMLTextAreaElement>("textbox", { name: "Comment" }).map((one) => one.value),
      ).toContain("First words");
    });

    // Clicking into the first composer, without typing, claims it; the line click places its text.
    const firstBox = screen
      .getAllByRole<HTMLTextAreaElement>("textbox", { name: "Comment" })
      .find((one) => one.value === "First words")!;
    await fireEvent.focus(firstBox);
    await tick();

    await fireEvent.click(commentButton("2+new line")!);
    await vi.waitFor(() => expect(move).toHaveBeenCalledTimes(1));
    expect(move).toHaveBeenCalledWith(keyFor(number, first), keyFor(number, addedTarget), 1);
    await vi.waitFor(() => expect(files.composer?.target).toEqual(addedTarget));
    expect(files.stranded).toHaveLength(1);
    expect(files.stranded[0]?.target).toEqual(second);
  });

  it("places stranded text on a line click in a Read-only Repository with two stranded drafts", async () => {
    const move = vi.mocked(moveUnsentText);
    const readOnly = { read_only: ["token" as const], connection: "online" as const };
    const number = nextNumber();
    const first = strandedGone.target;
    const second = {
      kind: "line",
      path: "news.txt",
      side: "RIGHT",
      line: 3,
      start: null,
      head: "def5678",
    } as const;
    const saved = (body: string): SavedUnsent => ({
      ...strandedGone.saved,
      state: { ...strandedGone.saved.state, body },
    });
    const files = await tab(number).shown(
      ready(rows.length, {
        unsent: [
          { target: first, saved: saved("Orphan words") },
          { target: second, saved: saved("Second words") },
        ],
      }),
      readOnly,
    );
    await vi.waitFor(() => {
      expect(files.stranded).toHaveLength(2);
      expect(lines()[4]).toBe("2+new line");
    });

    // A Read-only composer takes no edit. The click still places a waiting draft.
    await fireEvent.click(commentButton("2+new line")!);
    await vi.waitFor(() => expect(move).toHaveBeenCalledTimes(1));
    expect(move).toHaveBeenCalledWith(expect.anything(), keyFor(number, addedTarget), 1);
    await vi.waitFor(() => expect(files.composer?.target).toEqual(addedTarget));
  });

  it("strands the text at its old lines after a changed-lines refusal, and places it on a clicked line", async () => {
    const post = vi.mocked(postReviewThread);
    const move = vi.mocked(moveUnsentText);
    post.mockResolvedValueOnce({
      status: "error",
      error: { kind: "conflict", message: "These lines changed in the newer push." },
    });
    const number = nextNumber();
    const files = await tab(number).shown(ready(rows.length));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(commentButton("2+new line")!);
    await fireEvent.input(box()!, { target: { value: "Keep me" } });
    await fireEvent.click(screen.getByRole("button", { name: "Start a review" }));

    // The inline composer gives way to the stranded one above the file's threads, at its header (#420).
    await vi.waitFor(() => {
      expect(files.stranded).toHaveLength(1);
    });
    expect(files.composer).toBeUndefined();
    expect(box()!.value).toBe("Keep me");
    const former = document.querySelector(".former");
    expect(former?.textContent).toContain("+2");
    expect(former?.querySelector("s")?.textContent).toBe("+2");
    expect(former?.textContent).toContain("· abc");
    expect(
      screen.getByText("These lines changed in the newer push. Click a line number to place it again."),
    ).toBeTruthy();
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Start a review" }).disabled).toBe(true);

    // A click on another line places the text there and opens the composer; Send still asks separately.
    await fireEvent.click(commentButton("11 Notes", 1)!);
    await vi.waitFor(() => expect(move).toHaveBeenCalledTimes(1));
    expect(move).toHaveBeenCalledWith(keyFor(number, addedTarget), keyFor(number, contextTarget), 1);
    await vi.waitFor(() => expect(files.composer?.target).toEqual(contextTarget));
    expect(files.stranded).toHaveLength(0);
    expect(box()!.value).toBe("Keep me");
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Start a review" }).disabled).toBe(false);

    await fireEvent.click(screen.getByRole("button", { name: "Start a review" }));
    await vi.waitFor(() => expect(post).toHaveBeenCalledTimes(2));
    expect(post).toHaveBeenLastCalledWith(
      { repository: "python/cpython", number, target: contextTarget, body: "Keep me", revision: 2 },
      expect.any(Function),
    );
    await vi.waitFor(() => expect(composer()).toBeNull());
  });

  it("shows stranded text from the read, above its file's threads, with its former range struck through", async () => {
    const number = nextNumber();
    const rangeTarget = {
      kind: "line",
      path: "news.txt",
      side: "RIGHT",
      line: 2,
      start: { side: "LEFT", line: 2 },
      head: "def5678",
    } as const;
    const saved: SavedUnsent = {
      revision: 3,
      state: { kind: "stranded", body: "Range words", not_sent: false },
    };
    const files = await tab(number).shown(ready(rows.length, { unsent: [{ target: rangeTarget, saved }] }));
    await vi.waitFor(() => {
      expect(box()!.value).toBe("Range words");
    });
    expect(files.stranded).toHaveLength(1);
    const former = document.querySelector(".former");
    expect(former?.querySelector("s")?.textContent).toBe("Lines −2 to +2");
    expect(former?.textContent).toContain("· def5678");
    const send = screen.getByRole<HTMLButtonElement>("button", { name: "Start a review" });
    expect(send.disabled).toBe(true);
  });

  it("keeps both drafts and explains when the clicked line is occupied", async () => {
    const move = vi.mocked(moveUnsentText);
    move.mockResolvedValueOnce({
      status: "error",
      error: {
        kind: "conflict",
        message: "That line already holds Unsent text or a comment being checked. Pick a different line.",
      },
    });
    const number = nextNumber();
    const saved: SavedUnsent = {
      revision: 1,
      state: { kind: "stranded", body: "Stranded words", not_sent: false },
    };
    const files = await tab(number).shown(ready(rows.length, { unsent: [{ target: addedTarget, saved }] }));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
      expect(box()!.value).toBe("Stranded words");
    });
    // Editing the stranded text keeps it stranded, at the edit's new revision.
    await fireEvent.input(box()!, { target: { value: "Stranded, edited" } });
    await tick();
    expect(files.stranded).toHaveLength(1);
    expect(files.stranded[0]?.saved.revision).toBe(2);

    await fireEvent.click(commentButton("11 Notes", 1)!);
    await vi.waitFor(() => {
      expect(
        screen.getByText(
          "That line already holds Unsent text or a comment being checked. Pick a different line.",
        ),
      ).toBeTruthy();
    });
    expect(move).toHaveBeenCalledWith(keyFor(number, addedTarget), keyFor(number, contextTarget), 2);
    expect(files.composer).toBeUndefined();
    expect(files.stranded).toHaveLength(1);
    expect(box()!.value).toBe("Stranded, edited");
  });

  it("shows stranded text on a file no longer in the diff above the diff, and places it by clicking a line", async () => {
    const move = vi.mocked(moveUnsentText);
    move.mockResolvedValue(ok(2));
    const number = nextNumber();
    const { target: goneTarget, saved } = strandedGone;
    const files = await tab(number).shown(ready(rows.length, { unsent: [{ target: goneTarget, saved }] }));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
      expect(box()!.value).toBe("Recovered words");
    });
    // A local edit wins over the read's saved text where the orphan composer renders it.
    files.noteLineUnsent(goneTarget, {
      revision: 2,
      state: { kind: "stranded", body: "Recovered, edited", not_sent: false },
    });
    await vi.waitFor(() => {
      expect(box()!.value).toBe("Recovered, edited");
    });
    expect(files.orphanStranded).toHaveLength(1);
    const former = document.querySelector(".former");
    expect(former?.querySelector("s")?.textContent).toBe("+9");
    expect(former?.textContent).toContain("· def5678");

    await fireEvent.click(commentButton("2+new line")!);
    await vi.waitFor(() => expect(move).toHaveBeenCalledTimes(1));
    expect(move).toHaveBeenCalledWith(keyFor(number, goneTarget), keyFor(number, addedTarget), 2);
    await vi.waitFor(() => expect(files.composer?.target).toEqual(addedTarget));
    expect(files.stranded).toHaveLength(0);
    expect(box()!.value).toBe("Recovered, edited");
  });

  it("hides a stranded composer on a file no longer in the diff on Cancel", async () => {
    const number = nextNumber();
    const goneTarget = { ...strandedGone.target, side: "LEFT" as const };
    const saved = strandedGone.saved;
    const files = await tab(number).shown(ready(rows.length, { unsent: [{ target: goneTarget, saved }] }));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
      expect(box()!.value).toBe("Recovered words");
    });
    expect(document.querySelector(".former s")?.textContent).toBe("−9");
    await fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await tick();
    expect(box()).toBeNull();
    expect(files.orphanStranded).toHaveLength(0);
  });

  it("hides a stranded composer on Cancel, keeping its text saved for the next read", async () => {
    const number = nextNumber();
    const saved: SavedUnsent = {
      revision: 1,
      state: { kind: "stranded", body: "Hidden words", not_sent: false },
    };
    const files = await tab(number).shown(ready(rows.length, { unsent: [{ target: addedTarget, saved }] }));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
      expect(box()!.value).toBe("Hidden words");
    });
    await fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await tick();
    expect(box()).toBeNull();
    expect(files.stranded).toHaveLength(0);
  });

  it("opens no second inline composer for a stranded draft's own line, on a click, Shift-click, or drag (#1333)", async () => {
    const move = vi.mocked(moveUnsentText);
    const number = nextNumber();
    const saved: SavedUnsent = {
      revision: 1,
      state: { kind: "stranded", body: "Here words", not_sent: false },
    };
    const files = await tab(number).shown(ready(rows.length, { unsent: [{ target: addedTarget, saved }] }));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
      expect(box()!.value).toBe("Here words");
    });
    expect(files.stranded).toHaveLength(1);
    expect(files.composer).toBeUndefined();

    // The stranded draft's own line number is plain text (#1366): no button there to click, and the
    // stranded composer above the file is the one place for that text.
    expect(commentButton("2+new line")).toBeUndefined();
    expect(plainNumber("2+new line", "2")?.textContent).toBe("2");
    expect(move).not.toHaveBeenCalled();
    expect(files.composer).toBeUndefined();
    expect(screen.getAllByRole<HTMLTextAreaElement>("textbox", { name: "Comment" })).toHaveLength(1);
    expect(box()!.value).toBe("Here words");

    // A click, Shift-click or drag on that plain number opens no second composer either (#1333).
    await fireEvent.click(plainNumber("2+new line", "2")!);
    await tick();
    expect(files.composer).toBeUndefined();
    await fireEvent.click(plainNumber("2+new line", "2")!, { shiftKey: true });
    await tick();
    expect(files.composer).toBeUndefined();
    await fireEvent.pointerDown(plainNumber("2+new line", "2")!, { button: 0 });
    await fireEvent.pointerUp(window);
    await tick();
    expect(files.composer).toBeUndefined();
    expect(screen.getAllByRole<HTMLTextAreaElement>("textbox", { name: "Comment" })).toHaveLength(1);

    // A click on a different line still places the text there in one move.
    await fireEvent.click(commentButton("11 Notes", 1)!);
    await vi.waitFor(() => expect(move).toHaveBeenCalledTimes(1));
    expect(move).toHaveBeenCalledWith(keyFor(number, addedTarget), keyFor(number, contextTarget), 1);
    await vi.waitFor(() => expect(files.composer?.target).toEqual(contextTarget));
    expect(files.stranded).toHaveLength(0);
  });

  it("never shows two stranded drafts on different files as two composers for one place (#1333)", async () => {
    const move = vi.mocked(moveUnsentText);
    const number = nextNumber();
    const changedRows: DiffRow[] = [
      {
        kind: "file",
        path: "news.txt",
        old_path: "notes.txt",
        change: { kind: "lines", added: 1, removed: 1 },
      },
      { kind: "hunk", text: "@@ -1,2 +1,2 @@" },
      { kind: "context", old: 1, new: 1, text: "Notes" },
      { kind: "removed", old: 2, text: "old line" },
      { kind: "added", new: 2, text: "new line" },
      { kind: "file", path: "ast.py", old_path: null, change: { kind: "lines", added: 1, removed: 0 } },
      { kind: "hunk", text: "@@ -8,1 +8,2 @@" },
      { kind: "added", new: 2, text: "ast line" },
    ];
    core.pullRequestRows.mockResolvedValue(ok(changedRows));
    const first = {
      kind: "line",
      path: "news.txt",
      side: "RIGHT",
      line: 2,
      start: null,
      head: "abc",
    } as const;
    const second = {
      kind: "line",
      path: "ast.py",
      side: "RIGHT",
      line: 2,
      start: null,
      head: "abc",
    } as const;
    const saved = (body: string): SavedUnsent => ({
      revision: 1,
      state: { kind: "stranded", body, not_sent: false },
    });
    const files = await tab(number).shown(
      ready(changedRows.length, {
        files: [
          diffFile("news.txt", 0, {
            old_path: "notes.txt",
            change: { kind: "lines", added: 1, removed: 1 },
            columns: 8,
          }),
          diffFile("ast.py", 5, { change: { kind: "lines", added: 1, removed: 0 }, columns: 8 }),
        ],
        unsent: [
          { target: first, saved: saved("First file words") },
          { target: second, saved: saved("Second file words") },
        ],
      }),
    );
    await vi.waitFor(() => {
      expect(files.stranded).toHaveLength(2);
      expect(lines()).toContain("2+new line");
      expect(lines()).toContain("2+ast line");
      expect(
        screen.getAllByRole<HTMLTextAreaElement>("textbox", { name: "Comment" }).map((one) => one.value),
      ).toContain("First file words");
    });

    // Claim the first file's composer, as its mount does when it is the last mounted; either way, its
    // own line is no placement for it.
    const firstBox = screen
      .getAllByRole<HTMLTextAreaElement>("textbox", { name: "Comment" })
      .find((one) => one.value === "First file words")!;
    await fireEvent.focus(firstBox);
    await tick();

    // Each file keeps its stranded composer; each stranded draft's own line number is plain text (#1366),
    // so no click there opens an inline one.
    expect(commentButton("2+new line")).toBeUndefined();
    expect(plainNumber("2+new line", "2")?.textContent).toBe("2");
    await fireEvent.click(plainNumber("2+new line", "2")!);
    await tick();
    expect(move).not.toHaveBeenCalled();
    expect(files.composer).toBeUndefined();
    expect(files.layout.threadAt(strandedId(newThreadKey(first)))).toBeDefined();
    expect(files.layout.threadAt(COMPOSER_ID)).toBeUndefined();

    // The second file's stranded line is the same: no inline composer opens there either.
    const secondBox = screen
      .getAllByRole<HTMLTextAreaElement>("textbox", { name: "Comment" })
      .find((one) => one.value === "Second file words")!;
    await fireEvent.focus(secondBox);
    await tick();
    expect(commentButton("2+ast line")).toBeUndefined();
    await fireEvent.click(plainNumber("2+ast line", "2")!);
    await tick();
    expect(move).not.toHaveBeenCalled();
    expect(files.composer).toBeUndefined();
    expect(files.layout.threadAt(strandedId(newThreadKey(second)))).toBeDefined();
    expect(files.layout.threadAt(COMPOSER_ID)).toBeUndefined();
    expect(
      screen.getAllByRole<HTMLTextAreaElement>("textbox", { name: "Comment" }).map((one) => one.value),
    ).toContain("First file words");
    expect(
      screen.getAllByRole<HTMLTextAreaElement>("textbox", { name: "Comment" }).map((one) => one.value),
    ).toContain("Second file words");
  });

  it("shows the stranded draft's own line as plain text in a Read-only Repository, and other lines as buttons (#1366)", async () => {
    const move = vi.mocked(moveUnsentText);
    const readOnly = { read_only: ["token" as const], connection: "online" as const };
    const number = nextNumber();
    const saved: SavedUnsent = {
      revision: 1,
      state: { kind: "stranded", body: "Here words", not_sent: false },
    };
    const files = await tab(number).shown(
      ready(rows.length, { unsent: [{ target: addedTarget, saved }] }),
      readOnly,
    );
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
      expect(box()!.value).toBe("Here words");
    });
    expect(files.stranded).toHaveLength(1);

    // The stranded draft's own line number is plain text: no button there for a click to do nothing on.
    expect(commentButton("2+new line")).toBeUndefined();
    expect(plainNumber("2+new line", "2")?.textContent).toBe("2");
    await fireEvent.click(plainNumber("2+new line", "2")!);
    await tick();
    expect(move).not.toHaveBeenCalled();
    expect(files.composer).toBeUndefined();

    // Another line still places the stranded text there in one move, from its button.
    expect(commentButton("11 Notes", 1)).toBeTruthy();
    await fireEvent.click(commentButton("11 Notes", 1)!);
    await vi.waitFor(() => expect(move).toHaveBeenCalledTimes(1));
    expect(move).toHaveBeenCalledWith(keyFor(number, addedTarget), keyFor(number, contextTarget), 1);
    await vi.waitFor(() => expect(files.composer?.target).toEqual(contextTarget));
    expect(files.stranded).toHaveLength(0);
  });

  it("shows a stranded draft's own line as plain text after a push moved the head (#1366)", async () => {
    const move = vi.mocked(moveUnsentText);
    const number = nextNumber();
    // The stranded entry keeps the head it was stranded at; the row's target is built at the view's
    // head, "abc". Head plays no part in whether the line is the draft's own.
    const atOldHead = { ...addedTarget, head: "def5678" } as const;
    const saved: SavedUnsent = {
      revision: 1,
      state: { kind: "stranded", body: "Pushed words", not_sent: false },
    };
    const files = await tab(number).shown(ready(rows.length, { unsent: [{ target: atOldHead, saved }] }));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
      expect(box()!.value).toBe("Pushed words");
    });
    expect(files.stranded).toHaveLength(1);

    expect(commentButton("2+new line")).toBeUndefined();
    expect(plainNumber("2+new line", "2")?.textContent).toBe("2");
    await fireEvent.click(plainNumber("2+new line", "2")!);
    await tick();
    expect(move).not.toHaveBeenCalled();
    expect(files.composer).toBeUndefined();

    // Another line still places the text there, in one move to the current head.
    await fireEvent.click(commentButton("11 Notes", 1)!);
    await vi.waitFor(() => expect(move).toHaveBeenCalledTimes(1));
    expect(move).toHaveBeenCalledWith(keyFor(number, atOldHead), keyFor(number, contextTarget), 1);
    await vi.waitFor(() => expect(files.composer?.target).toEqual(contextTarget));
    expect(files.stranded).toHaveLength(0);
  });

  it("shows both endpoint lines of a stranded range draft as plain text (#1366)", async () => {
    const move = vi.mocked(moveUnsentText);
    const number = nextNumber();
    const rangeTarget = {
      kind: "line",
      path: "news.txt",
      side: "RIGHT",
      line: 2,
      start: { side: "LEFT", line: 2 },
      head: "def5678",
    } as const;
    const saved: SavedUnsent = {
      revision: 1,
      state: { kind: "stranded", body: "Range words", not_sent: false },
    };
    const files = await tab(number).shown(ready(rows.length, { unsent: [{ target: rangeTarget, saved }] }));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
      expect(box()!.value).toBe("Range words");
    });
    expect(files.stranded).toHaveLength(1);

    // Each end of the stranded range is the draft's own line: plain number, no button, at either head.
    // The hunk's two rows are its ends, so neither row's number is a button.
    expect(commentButton("2+new line")).toBeUndefined();
    expect(plainNumber("2+new line", "2")?.textContent).toBe("2");
    expect(commentButton("2-old line")).toBeUndefined();
    expect(plainNumber("2-old line", "2")?.textContent).toBe("2");
    await fireEvent.click(plainNumber("2+new line", "2")!);
    await fireEvent.click(plainNumber("2-old line", "2")!);
    await tick();
    expect(move).not.toHaveBeenCalled();
    expect(files.composer).toBeUndefined();

    // Another line still places the text there, in one move to the current head.
    await fireEvent.click(commentButton("11 Notes", 1)!);
    await vi.waitFor(() => expect(move).toHaveBeenCalledTimes(1));
    expect(move).toHaveBeenCalledWith(keyFor(number, rangeTarget), keyFor(number, contextTarget), 1);
    await vi.waitFor(() => expect(files.composer?.target).toEqual(contextTarget));
    expect(files.stranded).toHaveLength(0);
  });

  it("gives way without asking the Store when the stranded text was cleared", async () => {
    const move = vi.mocked(moveUnsentText);
    const number = nextNumber();
    const saved: SavedUnsent = {
      revision: 1,
      state: { kind: "stranded", body: "Cleared words", not_sent: false },
    };
    const files = await tab(number).shown(ready(rows.length, { unsent: [{ target: addedTarget, saved }] }));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
      expect(box()!.value).toBe("Cleared words");
    });
    await fireEvent.input(box()!, { target: { value: "" } });
    await vi.waitFor(() => expect(files.stranded).toHaveLength(0));
    await fireEvent.click(commentButton("2+new line")!);
    await tick();

    expect(move).not.toHaveBeenCalled();
    expect(files.composer?.target).toEqual(addedTarget);
  });

  it("places stranded text only once for two quick clicks", async () => {
    const move = vi.mocked(moveUnsentText);
    let release!: (answer: { status: "ok"; data: number }) => void;
    move.mockReturnValueOnce(new Promise((resolve) => (release = resolve)));
    const number = nextNumber();
    const saved: SavedUnsent = {
      revision: 1,
      state: { kind: "stranded", body: "Once words", not_sent: false },
    };
    const files = await tab(number).shown(ready(rows.length, { unsent: [{ target: addedTarget, saved }] }));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
      expect(box()!.value).toBe("Once words");
    });
    await fireEvent.click(commentButton("11 Notes", 1)!);
    await fireEvent.click(commentButton("11 Notes", 1)!);
    release({ status: "ok", data: 2 });
    await vi.waitFor(() => expect(files.composer?.target).toEqual(contextTarget));

    expect(move).toHaveBeenCalledTimes(1);
  });

  it("places stranded text when a drag ends on another line", async () => {
    const move = vi.mocked(moveUnsentText);
    const number = nextNumber();
    const saved: SavedUnsent = {
      revision: 1,
      state: { kind: "stranded", body: "Dragged words", not_sent: false },
    };
    const files = await tab(number).shown(ready(rows.length, { unsent: [{ target: addedTarget, saved }] }));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
      expect(box()!.value).toBe("Dragged words");
    });
    // The stranded draft's own line is plain text now (#1366), so a drag over it lands nowhere: the
    // pointerover that used to end the drag there reaches no comment button.
    await fireEvent.pointerDown(commentButton("11 Notes", 1)!, { button: 0 });
    await fireEvent.pointerOver(plainNumber("2+new line", "2")!);
    await fireEvent.pointerUp(window);
    await tick();
    expect(move).not.toHaveBeenCalled();

    // A drag between ordinary lines still places the text on its starting line.
    await fireEvent.pointerDown(commentButton("11 Notes", 1)!, { button: 0 });
    await fireEvent.pointerOver(commentButton("2-old line")!);
    await fireEvent.pointerUp(window);
    await vi.waitFor(() => expect(move).toHaveBeenCalledTimes(1));
    expect(move).toHaveBeenCalledWith(keyFor(number, addedTarget), keyFor(number, contextTarget), 1);
    await vi.waitFor(() => expect(files.composer?.target).toEqual(contextTarget));
    expect(box()!.value).toBe("Dragged words");
  });

  it("re-places stranded text side by side at the clicked side's line and the current head", async () => {
    const move = vi.mocked(moveUnsentText);
    const number = nextNumber();
    const oldRight = {
      kind: "line",
      path: "a.py",
      side: "RIGHT",
      line: 2,
      start: null,
      head: "def5678",
    } as const;
    const saved: SavedUnsent = {
      revision: 1,
      state: { kind: "stranded", body: "Side words", not_sent: false },
    };
    core.pullRequestRows.mockResolvedValue(ok(changed));
    const files = (
      await shownView(
        ready(changed.length, { files: [changedFile], unsent: [{ target: oldRight, saved }] }),
        sideBySide(),
        undefined,
        undefined,
        undefined,
        undefined,
        number,
      )
    ).files;
    await vi.waitFor(() => {
      expect(lines()[0]).toBe("▾a.py+2 −3");
      expect(box()!.value).toBe("Side words");
    });
    expect(files.stranded).toHaveLength(1);
    const block = document.querySelector<HTMLElement>(".composer-block");
    expect(block?.classList.contains("right")).toBe(true);

    // The stranded entry is on the right at line 2, head aside (#1366): neither number of its paired
    // row is a comment button, so no click there places the text or opens a second composer.
    expect(commentButton("2-b2+B")).toBeUndefined();
    expect(rowByText("2-b2+B")?.querySelectorAll("span.number")[0]?.textContent).toBe("2");
    expect(rowByText("2-b2+B")?.querySelectorAll("span.number")[1]?.textContent).toBe("2");
    await fireEvent.click(plainNumber("2-b2+B", "2")!);
    await tick();
    expect(move).not.toHaveBeenCalled();
    expect(files.composer).toBeUndefined();

    // Clicking another row's number places the text there, at that side's line and the current head:
    // the context line below counts as RIGHT on its new line.
    await fireEvent.click(commentButton("4 d3 d", 1)!);
    const placed = {
      kind: "line",
      path: "a.py",
      side: "RIGHT",
      line: 3,
      start: null,
      head: "abc",
    } as const;
    await vi.waitFor(() => expect(move).toHaveBeenCalledTimes(1));
    expect(move).toHaveBeenCalledWith(keyFor(number, oldRight), keyFor(number, placed), 1);
    await vi.waitFor(() => expect(files.composer?.target).toEqual(placed));
    expect(files.stranded).toHaveLength(0);
    expect(box()!.value).toBe("Side words");
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Start a review" }).disabled).toBe(false);
  });

  it("shows a LEFT stranded composer in the left column side by side", async () => {
    const number = nextNumber();
    const oldLeft = {
      kind: "line",
      path: "a.py",
      side: "LEFT",
      line: 2,
      start: null,
      head: "def5678",
    } as const;
    const saved: SavedUnsent = {
      revision: 1,
      state: { kind: "stranded", body: "Left words", not_sent: false },
    };
    core.pullRequestRows.mockResolvedValue(ok(changed));
    const files = (
      await shownView(
        ready(changed.length, { files: [changedFile], unsent: [{ target: oldLeft, saved }] }),
        sideBySide(),
        undefined,
        undefined,
        undefined,
        undefined,
        number,
      )
    ).files;
    await vi.waitFor(() => {
      expect(lines()[0]).toBe("▾a.py+2 −3");
      expect(box()!.value).toBe("Left words");
    });
    expect(files.stranded).toHaveLength(1);
    const block = document.querySelector<HTMLElement>(".composer-block");
    expect(block?.classList.contains("left")).toBe(true);
    expect(block?.classList.contains("right")).toBe(false);

    // The entry is on the left at line 2, head aside (#1366): neither number of its paired row is a
    // comment button, left or right, so a click on either opens nothing.
    expect(commentButton("2-b2+B")).toBeUndefined();
    expect(rowByText("2-b2+B")?.querySelectorAll("span.number")[0]?.textContent).toBe("2");
    expect(rowByText("2-b2+B")?.querySelectorAll("span.number")[1]?.textContent).toBe("2");
    await fireEvent.click(rowByText("2-b2+B")!.querySelectorAll<HTMLElement>("span.number")[1]!);
    await tick();
    expect(files.composer).toBeUndefined();
  });

  it.each([
    ["unknown", { kind: "write_outcome_unknown", message: "GitHub hasn't confirmed the comment." }],
    ["unclassified", { message: "Lost the reply" }],
  ] as const)("blocks Send with Discard after an %s outcome", async (name, error) => {
    const post = vi.mocked(postReviewThread);
    const save = vi.mocked(saveUnsentText);
    post.mockResolvedValueOnce({ status: "error", error });
    const number = nextNumber();
    await tab(number).shown(ready(rows.length));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(commentButton("2+new line")!);
    await fireEvent.input(box()!, { target: { value: `Maybe ${name}` } });
    await fireEvent.click(screen.getByRole("button", { name: "Start a review" }));
    await vi.waitFor(() => {
      expect(screen.getByRole("status").textContent).toBe("May have been sent · check the PR on GitHub");
    });
    const send = screen.getByRole<HTMLButtonElement>("button", { name: "Start a review" });
    expect(send.disabled).toBe(true);
    expect(box()!.readOnly).toBe(true);
    expect(box()!.value).toBe(`Maybe ${name}`);

    await fireEvent.click(screen.getByRole("button", { name: "Discard" }));
    await vi.waitFor(() => expect(composer()).toBeNull());
    expect(save).toHaveBeenLastCalledWith(keyFor(number, addedTarget), null, 2, 1);
  });

  it("ignores Enter and other keys, and keeps Escape from closing a sending composer", async () => {
    const post = vi.mocked(postReviewThread);
    const answer = Promise.withResolvers<Awaited<ReturnType<typeof postReviewThread>>>();
    post.mockReturnValueOnce(answer.promise);
    await tab(nextNumber()).shown(ready(rows.length));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(commentButton("2+new line")!);
    const textbox = box()!;
    await fireEvent.input(textbox, { target: { value: "Wait for it" } });
    await fireEvent.keyDown(textbox, { key: "Enter" });
    await fireEvent.keyDown(textbox, { key: "a" });
    expect(post).not.toHaveBeenCalled();
    expect(composer()).not.toBeNull();

    await fireEvent.click(screen.getByRole("button", { name: "Start a review" }));
    await vi.waitFor(() => expect(post).toHaveBeenCalledTimes(1));
    await fireEvent.keyDown(textbox, { key: "Escape" });
    await tick();
    expect(composer()).not.toBeNull();
    expect(screen.getByRole("status").textContent).toBe("Sending…");

    answer.resolve(ok("2026-11-04T10:00:00Z"));
    await vi.waitFor(() => expect(composer()).toBeNull());
  });

  it("keeps the text locked while a Checking read-back waits, then uses the command's result", async () => {
    const post = vi.mocked(postReviewThread);
    const answer = Promise.withResolvers<Awaited<ReturnType<typeof postReviewThread>>>();
    post.mockImplementationOnce((_input, checking) => {
      checking();
      return answer.promise;
    });
    const number = nextNumber();
    await tab(number).shown(ready(rows.length));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(commentButton("2+new line")!);
    await fireEvent.input(box()!, { target: { value: "Waiting on read-back" } });
    await fireEvent.click(screen.getByRole("button", { name: "Start a review" }));
    await vi.waitFor(() => {
      expect(screen.getByRole("status").textContent).toBe(
        "May have been sent · checking when the connection is back",
      );
    });
    const send = screen.getByRole<HTMLButtonElement>("button", { name: "Start a review" });
    expect(send.disabled).toBe(true);
    expect(box()!.readOnly).toBe(true);
    expect(box()!.value).toBe("Waiting on read-back");

    answer.resolve({ status: "error", error: { kind: "write_refused", message: "Not sent" } });
    await vi.waitFor(() => {
      expect(screen.getByRole("alert").textContent?.trim()).toBe("Not sent");
    });
    expect(box()!.value).toBe("Waiting on read-back");
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();

    cleanup();
    const saved: SavedUnsent = {
      revision: 4,
      state: { kind: "checking", body: "Checking after restart" },
    };
    await tab(number).shown(ready(rows.length, { unsent: [{ target: addedTarget, saved }] }));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(commentButton("2+new line")!);
    expect(box()!.value).toBe("Checking after restart");
    expect(box()!.readOnly).toBe(true);
    expect(screen.getByRole("status").textContent).toBe(
      "May have been sent · checking when the connection is back",
    );
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Start a review" }).disabled).toBe(true);
  });

  it("keeps editing and saving Offline, with Send disabled until the connection is back", async () => {
    const post = vi.mocked(postReviewThread);
    const save = vi.mocked(saveUnsentText);
    const offline = { read_only: [], connection: "offline" as const };
    const number = nextNumber();
    const { files, rerender } = await tab(number).view(ready(rows.length), offline);
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(commentButton("2+new line")!);
    const textbox = box()!;
    await fireEvent.input(textbox, { target: { value: "Offline note" } });
    expect(textbox.readOnly).toBe(false);
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Start a review" }).disabled).toBe(true);
    expect(screen.getByRole("status").textContent).toBe("Offline · send it once the connection is back");
    await fireEvent.blur(textbox);
    expect(save).toHaveBeenCalledWith(keyFor(number, addedTarget), "Offline note", 1, 0);

    await rerender({
      files,
      now: NOW,
      onlink,
      onperson,
      repositoryState: { read_only: [], connection: "online" },
    });
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Start a review" }).disabled).toBe(false);
    await fireEvent.click(screen.getByRole("button", { name: "Start a review" }));
    await vi.waitFor(() => expect(post).toHaveBeenCalledTimes(1));
  });

  it("offers no new composer in a Read-only Repository, keeping saved Unsent text for Copy or Discard", async () => {
    const save = vi.mocked(saveUnsentText);
    const readOnly = { read_only: ["token" as const], connection: "online" as const };
    const saved: SavedUnsent = {
      revision: 2,
      state: { kind: "draft", body: "Saved note", not_sent: false },
    };
    const answer = ready(rows.length, { unsent: [{ target: addedTarget, saved }] });
    const number = nextNumber();
    await tab(number).shown(answer, readOnly);
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    expect(commentButton("2-old line")).toBeUndefined();
    expect(commentButton("11 Notes")).toBeUndefined();
    await fireEvent.click(numberIn("2-old line")!);
    await tick();
    expect(composer()).toBeNull();

    await fireEvent.click(commentButton("2+new line")!);
    const textbox = box()!;
    expect(textbox.value).toBe("Saved note");
    expect(textbox.readOnly).toBe(true);
    expect(screen.getByText("Read-only: your token can't write to python/cpython")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Start a review" })).toBeNull();
    await fireEvent.input(textbox, { target: { value: "Edited" } });
    expect(textbox.value).toBe("Saved note");

    vi.mocked(copyText).mockResolvedValueOnce("Tsugiki couldn't copy the comment to the clipboard.");
    await fireEvent.click(screen.getByRole("button", { name: "Copy and open on GitHub" }));
    expect(screen.getByRole("alert").textContent).toBe("Tsugiki couldn't copy the comment to the clipboard.");
    expect(textbox.value).toBe("Saved note");
    await fireEvent.click(screen.getByRole("button", { name: "Copy and open on GitHub" }));
    await vi.waitFor(() => expect(composer()).toBeNull());
    expect(copyText).toHaveBeenLastCalledWith("Saved note");
    expect(openOnGitHub).toHaveBeenLastCalledWith("python/cpython", { kind: "pull_request", number });
    expect(save).toHaveBeenLastCalledWith(keyFor(number, addedTarget), null, 3, 2);

    cleanup();
    await tab(number).shown(answer, readOnly);
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(commentButton("2+new line")!);
    await fireEvent.click(screen.getByRole("button", { name: "Discard" }));
    await vi.waitFor(() => expect(composer()).toBeNull());
    expect(save).toHaveBeenLastCalledWith(keyFor(number, addedTarget), null, 3, 2);
  });

  it.each([
    ["MERGED", "This PR is merged. GitHub still takes comments, though the author may no longer look."],
    ["CLOSED", "This PR is closed. GitHub still takes comments, though the author may no longer look."],
  ] as const)("shows the %s note and still sends when the Repository is writable", async (state, note) => {
    const post = vi.mocked(postReviewThread);
    const number = nextNumber();
    await tab(number).view(ready(rows.length), undefined, state);
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(commentButton("2+new line")!);
    expect(screen.getByText(note)).toBeTruthy();
    await fireEvent.input(box()!, { target: { value: `${state} note` } });
    const send = screen.getByRole<HTMLButtonElement>("button", { name: "Start a review" });
    expect(send.disabled).toBe(false);
    await fireEvent.click(send);
    await vi.waitFor(() => expect(post).toHaveBeenCalledTimes(1));
    expect(post).toHaveBeenCalledExactlyOnceWith(
      {
        repository: "python/cpython",
        number,
        target: addedTarget,
        body: `${state} note`,
        revision: 1,
      },
      expect.any(Function),
    );
  });
});

describe("the review thread reply composer", () => {
  let nextPr = 700;
  const nextNumber = () => (nextPr += 1);
  const threadAt = (id: string, row: number, body = "Why not a set?") => ({
    ...diffThread(id, row),
    comments: [reviewComment({ body_html: `<p>${body}</p>` })],
  });
  const threadBox = (body: string) => screen.getByText(body).closest<HTMLElement>(".thread")!;
  const composerIn = (box: HTMLElement) => box.querySelector<HTMLElement>(".composer");
  const replyButtonIn = (box: HTMLElement) =>
    within(box).queryByRole<HTMLButtonElement>("button", { name: "Reply" });
  const box = () => screen.queryByRole<HTMLTextAreaElement>("textbox", { name: "Comment" });
  const show = (number: number, answer: PrFiles, repositoryState?: RepositoryState) =>
    shown(answer, undefined, undefined, undefined, repositoryState, number);

  it("opens Reply under a thread's last comment, joins an open Pending review, and sends on Ctrl+Enter", async () => {
    const reply = vi.mocked(replyToReviewThread);
    const number = nextNumber();
    const thread = {
      ...diffThread("T1", 4, "open", 2),
      comments: [
        reviewComment({ body_html: "<p>Why not a set?</p>" }),
        reviewComment({ author: "another-reviewer", body_html: "<p>It reads better</p>" }),
      ],
    };
    await show(number, ready(rows.length, { threads: [thread], pending_review: true }));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    const boxHere = threadBox("It reads better");
    expect(composerIn(boxHere)).toBeNull();
    await fireEvent.click(replyButtonIn(boxHere)!);
    await tick();

    const composer = composerIn(boxHere)!;
    expect(composer).not.toBeNull();
    expect(boxHere.lastElementChild?.contains(composer)).toBe(true);
    const textbox = box()!;
    expect(document.activeElement).toBe(textbox);
    expect(screen.getByRole("form", { name: "Reply to review comment" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Add to review" })).toBeTruthy();
    expect(screen.getByText("joins your Pending review")).toBeTruthy();

    await fireEvent.input(textbox, { target: { value: "Thanks" } });
    await fireEvent.keyDown(textbox, { key: "Enter", ctrlKey: true });
    await vi.waitFor(() => expect(reply).toHaveBeenCalledTimes(1));
    expect(reply).toHaveBeenCalledExactlyOnceWith(
      { repository: "python/cpython", number, thread: "T1", body: "Thanks", revision: 1 },
      expect.any(Function),
    );
    await vi.waitFor(() => expect(composerIn(boxHere)).toBeNull());
    expect(replyButtonIn(boxHere)).toBeTruthy();
  });

  it("starts a review from a reply when none is open", async () => {
    const reply = vi.mocked(replyToReviewThread);
    const number = nextNumber();
    await show(number, ready(rows.length, { threads: [threadAt("T1", 4)] }));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    const boxHere = threadBox("Why not a set?");
    await fireEvent.click(replyButtonIn(boxHere)!);
    await tick();
    expect(screen.getByRole("button", { name: "Start a review" })).toBeTruthy();
    expect(screen.queryByText("joins your Pending review")).toBeNull();

    await fireEvent.input(box()!, { target: { value: "Looks good" } });
    await fireEvent.click(screen.getByRole("button", { name: "Start a review" }));
    await vi.waitFor(() => expect(reply).toHaveBeenCalledTimes(1));
    expect(reply).toHaveBeenCalledExactlyOnceWith(
      { repository: "python/cpython", number, thread: "T1", body: "Looks good", revision: 1 },
      expect.any(Function),
    );
  });

  it("replies at once with Comment now when no Pending review is open, and not when one is", async () => {
    const reply = vi.mocked(replyToReviewThread);
    const number = nextNumber();
    await show(number, ready(rows.length, { threads: [threadAt("T1", 4)] }));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    const boxHere = threadBox("Why not a set?");
    await fireEvent.click(replyButtonIn(boxHere)!);
    await tick();
    expect(screen.getByRole("button", { name: "Start a review" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Comment now" })).toBeTruthy();

    await fireEvent.input(box()!, { target: { value: "Sent at once" } });
    await fireEvent.click(screen.getByRole("button", { name: "Comment now" }));
    await vi.waitFor(() => expect(reply).toHaveBeenCalledTimes(1));
    expect(reply).toHaveBeenCalledExactlyOnceWith(
      {
        repository: "python/cpython",
        number,
        thread: "T1",
        body: "Sent at once",
        revision: 1,
        mode: { kind: "comment_now" },
      },
      expect.any(Function),
    );

    cleanup();
    reply.mockClear();
    await show(number, ready(rows.length, { threads: [threadAt("T1", 4)], pending_review: true }));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(replyButtonIn(threadBox("Why not a set?"))!);
    await tick();
    expect(screen.getByRole("button", { name: "Add to review" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Comment now" })).toBeNull();
  });

  it("shows no Reply in a Read-only Repository, keeping saved Unsent reply text for Copy or Discard", async () => {
    const readOnly = { read_only: ["token" as const], connection: "online" as const };
    const number = nextNumber();
    await show(number, ready(rows.length, { threads: [threadAt("T1", 4)] }), readOnly);
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    expect(replyButtonIn(threadBox("Why not a set?"))).toBeNull();

    cleanup();
    const saved: SavedUnsent = {
      revision: 2,
      state: { kind: "draft", body: "Saved reply", not_sent: false },
    };
    await show(
      nextNumber(),
      ready(rows.length, {
        threads: [threadAt("T1", 4)],
        unsent_replies: [{ thread: "T1", saved }],
      }),
      readOnly,
    );
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    const boxHere = threadBox("Why not a set?");
    await fireEvent.click(replyButtonIn(boxHere)!);
    await tick();
    expect(box()!.value).toBe("Saved reply");
    expect(box()!.readOnly).toBe(true);
    expect(screen.getByText("Read-only: your token can't write to python/cpython")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Start a review" })).toBeNull();
    expect(screen.getByRole("button", { name: "Copy and open on GitHub" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Discard" })).toBeTruthy();
  });

  it("keeps each thread's reply Unsent text apart and restores it after closing or reload", async () => {
    const save = vi.mocked(saveUnsentText);
    const number = nextNumber();
    const threads = [threadAt("T2", 2, "Second thread"), threadAt("T1", 4, "First thread")];
    await show(number, ready(rows.length, { threads }));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });

    await fireEvent.click(replyButtonIn(threadBox("First thread"))!);
    await fireEvent.input(box()!, { target: { value: "First draft" } });
    await fireEvent.click(replyButtonIn(threadBox("Second thread"))!);
    await tick();
    expect(composerIn(threadBox("First thread"))).toBeNull();
    expect(composerIn(threadBox("Second thread"))).not.toBeNull();
    expect(box()!.value).toBe("");
    await fireEvent.input(box()!, { target: { value: "Second draft" } });
    await vi.waitFor(() =>
      expect(save).toHaveBeenCalledWith(
        { repository: "python/cpython", kind: "reply", number, thread: "T2" },
        "Second draft",
        1,
        0,
      ),
    );
    await fireEvent.click(replyButtonIn(threadBox("First thread"))!);
    await tick();
    expect(box()!.value).toBe("First draft");
    expect(save).toHaveBeenCalledWith(
      { repository: "python/cpython", kind: "reply", number, thread: "T1" },
      "First draft",
      1,
      0,
    );
    await fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await tick();
    expect(composerIn(threadBox("First thread"))).toBeNull();
    await fireEvent.click(replyButtonIn(threadBox("First thread"))!);
    expect(box()!.value).toBe("First draft");

    cleanup();
    const restored: SavedUnsent = {
      revision: 3,
      state: { kind: "draft", body: "From store", not_sent: false },
    };
    await show(
      nextNumber(),
      ready(rows.length, { threads, unsent_replies: [{ thread: "T1", saved: restored }] }),
    );
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(replyButtonIn(threadBox("First thread"))!);
    expect(box()!.value).toBe("From store");
  });

  it("keeps one composer open at a time between a diff line and a thread reply", async () => {
    const number = nextNumber();
    const files = await shown(
      ready(rows.length, { threads: [threadAt("T1", 4)] }),
      undefined,
      undefined,
      undefined,
      undefined,
      number,
    );
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    const lineButton = () =>
      [...document.querySelectorAll<HTMLElement>(".row")]
        .find((row) => row.textContent === "2+new line")!
        .querySelector<HTMLButtonElement>("button.number")!;
    await fireEvent.click(lineButton());
    await tick();
    expect(files.composer).toBeDefined();

    const boxHere = threadBox("Why not a set?");
    await fireEvent.click(replyButtonIn(boxHere)!);
    await tick();
    expect(files.composer).toBeUndefined();
    expect(screen.queryByRole("form", { name: "New review comment" })).toBeNull();
    expect(composerIn(boxHere)).not.toBeNull();

    await fireEvent.click(lineButton());
    await tick();
    expect(files.replyThread).toBeUndefined();
    expect(composerIn(boxHere)).toBeNull();
    expect(screen.getByRole("form", { name: "New review comment" })).toBeTruthy();
  });

  it("shows a refused reply with Try again and keeps its text", async () => {
    const reply = vi.mocked(replyToReviewThread);
    reply.mockResolvedValueOnce(refused("GitHub said: Validation failed"));
    const number = nextNumber();
    await show(number, ready(rows.length, { threads: [threadAt("T1", 4)] }));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(replyButtonIn(threadBox("Why not a set?"))!);
    await fireEvent.input(box()!, { target: { value: "Thanks" } });
    await fireEvent.click(screen.getByRole("button", { name: "Start a review" }));
    await vi.waitFor(() =>
      expect(screen.getByRole("alert").textContent?.trim()).toBe("GitHub said: Validation failed"),
    );
    expect(box()!.value).toBe("Thanks");
    await fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await vi.waitFor(() => expect(reply).toHaveBeenCalledTimes(2));
    expect(reply).toHaveBeenLastCalledWith(
      { repository: "python/cpython", number, thread: "T1", body: "Thanks", revision: 1 },
      expect.any(Function),
    );
  });
});

describe("editing a draft comment", () => {
  let nextPr = 800;
  const nextNumber = () => (nextPr += 1);
  const draftAt = (
    id: string,
    draft: string,
    body = "Old draft",
    submission: "pending" | "submitted" = "pending",
    row = 4,
  ) => ({
    ...diffThread(id, row),
    comments: [
      reviewComment({
        id: 91,
        author: "octocat",
        body,
        body_html: `<p>${body}</p>`,
        submission,
        draft,
      }),
    ],
  });
  const draftBox = (body = "Old draft") => screen.getByText(body).closest<HTMLElement>(".thread")!;
  const editButtonIn = (box: HTMLElement) =>
    within(box).queryByRole<HTMLButtonElement>("button", { name: "Edit" });
  const box = () => screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Comment" });
  const show = (number: number, answer: PrFiles, repositoryState?: RepositoryState) =>
    shown(answer, undefined, undefined, undefined, repositoryState, number);

  it("opens the composer at a pending draft's place with its text and saves the edit", async () => {
    const update = vi.mocked(updateReviewComment);
    const number = nextNumber();
    await show(
      number,
      ready(rows.length, {
        threads: [draftAt("T1", "PRRC_1")],
        pending_review: true,
      }),
    );
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    const here = draftBox();
    expect(screen.queryByRole("form", { name: "Edit draft comment" })).toBeNull();
    await fireEvent.click(editButtonIn(here)!);
    await tick();

    expect(within(here).getByRole("form", { name: "Edit draft comment" })).toBeTruthy();
    expect(within(here).queryByRole("button", { name: "Edit" })).toBeNull();
    expect(box().value).toBe("Old draft");
    expect(document.activeElement).toBe(box());
    expect(screen.getByRole("button", { name: "Save" })).toBeTruthy();
    expect(screen.queryByText("joins your Pending review")).toBeNull();

    await fireEvent.input(box(), { target: { value: "New draft" } });
    await fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await vi.waitFor(() => expect(update).toHaveBeenCalledTimes(1));
    expect(update).toHaveBeenCalledExactlyOnceWith(
      {
        repository: "python/cpython",
        number,
        draft: "PRRC_1",
        original_body: "Old draft",
        body: "New draft",
        revision: 2,
      },
      expect.any(Function),
    );
    await vi.waitFor(() =>
      expect(within(here).queryByRole("form", { name: "Edit draft comment" })).toBeNull(),
    );
    expect(editButtonIn(here)).toBeTruthy();
  });

  it("keeps each draft's edit apart and restores it after closing or reload", async () => {
    const save = vi.mocked(saveUnsentText);
    const number = nextNumber();
    const threads = [
      { ...draftAt("T2", "PRRC_2", "Second draft", "pending", 2) },
      { ...draftAt("T1", "PRRC_1", "First draft") },
    ];
    await show(number, ready(rows.length, { threads }));
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });

    const first = draftBox("First draft");
    const second = draftBox("Second draft");
    await fireEvent.click(editButtonIn(first)!);
    await fireEvent.input(box(), { target: { value: "First edit" } });
    await fireEvent.click(editButtonIn(second)!);
    await tick();
    expect(within(first).queryByRole("form", { name: "Edit draft comment" })).toBeNull();
    expect(within(second).getByRole("form", { name: "Edit draft comment" })).toBeTruthy();
    expect(box().value).toBe("Second draft");
    await fireEvent.input(box(), { target: { value: "Second edit" } });
    await vi.waitFor(() =>
      expect(save).toHaveBeenCalledWith(
        { repository: "python/cpython", kind: "draft_edit", draft: "PRRC_2" },
        "Second edit",
        2,
        0,
      ),
    );
    await fireEvent.click(editButtonIn(first)!);
    await tick();
    expect(box().value).toBe("First edit");
    expect(save).toHaveBeenCalledWith(
      { repository: "python/cpython", kind: "draft_edit", draft: "PRRC_1" },
      "First edit",
      2,
      0,
    );
    await fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await tick();
    expect(within(first).queryByRole("form", { name: "Edit draft comment" })).toBeNull();
    await fireEvent.click(editButtonIn(first)!);
    expect(box().value).toBe("First edit");

    cleanup();
    const restored: SavedUnsent = {
      revision: 3,
      state: { kind: "draft", body: "From store", not_sent: false },
    };
    await show(
      nextNumber(),
      ready(rows.length, {
        threads,
        unsent_edits: [{ draft: "PRRC_1", saved: restored }],
      }),
    );
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(editButtonIn(draftBox("First draft"))!);
    expect(box().value).toBe("From store");
  });

  it("keeps one composer open at a time among a diff line, a reply and a draft edit", async () => {
    const number = nextNumber();
    const files = await shown(
      ready(rows.length, {
        threads: [draftAt("T2", "PRRC_2", "Other draft", "submitted", 2), draftAt("T1", "PRRC_1")],
      }),
      undefined,
      undefined,
      undefined,
      undefined,
      number,
    );
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    const lineButton = () =>
      [...document.querySelectorAll<HTMLElement>(".row")]
        .find((row) => row.textContent === "2+new line")!
        .querySelector<HTMLButtonElement>("button.number")!;
    const here = draftBox();
    await fireEvent.click(editButtonIn(here)!);
    await tick();
    expect(files.editDraft).toEqual({
      draft: "PRRC_1",
      original: "Old draft",
      where: { thread: "T1", at: 0 },
    });

    const other = draftBox("Other draft");
    await fireEvent.click(within(other).getByRole("button", { name: "Reply" }));
    await tick();
    expect(files.editDraft).toBeUndefined();
    expect(within(here).queryByRole("form", { name: "Edit draft comment" })).toBeNull();
    expect(within(other).getByRole("form", { name: "Reply to review comment" })).toBeTruthy();

    await fireEvent.click(editButtonIn(here)!);
    await tick();
    expect(files.replyThread).toBeUndefined();
    expect(within(other).queryByRole("form", { name: "Reply to review comment" })).toBeNull();
    expect(within(here).getByRole("form", { name: "Edit draft comment" })).toBeTruthy();

    await fireEvent.click(lineButton());
    await tick();
    expect(files.editDraft).toBeUndefined();
    expect(files.composer).toBeDefined();
    expect(within(here).queryByRole("form", { name: "Edit draft comment" })).toBeNull();
    expect(screen.getByRole("form", { name: "New review comment" })).toBeTruthy();
  });

  it("keeps the edit and disables Save when the draft changed or left the Pending review", async () => {
    const update = vi.mocked(updateReviewComment);
    const number = nextNumber();
    const { files } = await shownView(
      ready(rows.length, {
        threads: [draftAt("T1", "PRRC_1")],
        pending_review: true,
      }),
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      number,
    );
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    const here = draftBox();
    await fireEvent.click(editButtonIn(here)!);
    await fireEvent.input(box(), { target: { value: "My edit" } });

    core.pullRequestFiles.mockResolvedValue(
      ok(
        ready(rows.length, {
          threads: [draftAt("T1", "PRRC_1", "Changed on GitHub")],
          pending_review: true,
        }),
      ),
    );
    await files.ask();
    await vi.waitFor(() =>
      expect(
        screen.getByText(
          "This draft has changed on GitHub since you opened it. Your edit is kept; reopen the PR to see the change.",
        ),
      ).toBeTruthy(),
    );
    expect(box().value).toBe("My edit");
    const save = screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
    expect(save.disabled).toBe(true);
    await fireEvent.keyDown(box(), { key: "Enter", ctrlKey: true });
    expect(update).not.toHaveBeenCalled();

    core.pullRequestFiles.mockResolvedValue(
      ok(
        ready(rows.length, {
          threads: [draftAt("T1", "PRRC_1", "Changed on GitHub", "submitted")],
          pending_review: true,
        }),
      ),
    );
    await files.ask();
    await vi.waitFor(() =>
      expect(
        screen.getByText(
          "This draft is no longer in your Pending review. Your edit is kept; reopen the PR to see your drafts.",
        ),
      ).toBeTruthy(),
    );
    expect(box().value).toBe("My edit");
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Save" }).disabled).toBe(true);
    expect(update).not.toHaveBeenCalled();
  });

  it("keeps the edit in its thread when a refresh removes the draft from Pending", async () => {
    const number = nextNumber();
    const first = reviewComment({ body: "First comment", body_html: "<p>First comment</p>" });
    const pendingReply = reviewComment({
      id: 92,
      author: "octocat",
      body: "Old draft",
      body_html: "<p>Old draft</p>",
      submission: "pending",
      draft: "PRRC_1",
    });
    const { files } = await shownView(
      ready(rows.length, {
        threads: [{ ...diffThread("T1", 4), comments: [first, pendingReply] }],
        pending_review: true,
      }),
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      number,
    );
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(editButtonIn(draftBox())!);
    await fireEvent.input(box(), { target: { value: "My edit" } });

    core.pullRequestFiles.mockResolvedValue(
      ok(
        ready(rows.length, {
          threads: [{ ...diffThread("T1", 4), comments: [first] }],
          pending_review: true,
        }),
      ),
    );
    await files.ask();
    await vi.waitFor(() =>
      expect(
        screen.getByText(
          "This draft is no longer in your Pending review. Your edit is kept; reopen the PR to see your drafts.",
        ),
      ).toBeTruthy(),
    );
    expect(screen.getByRole("form", { name: "Edit draft comment" })).toBeTruthy();
    expect(box().value).toBe("My edit");
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Save" }).disabled).toBe(true);
    await fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await vi.waitFor(() => expect(screen.queryByRole("form", { name: "Edit draft comment" })).toBeNull());
  });

  it("keeps the edit when a refresh removes the draft's thread", async () => {
    const number = nextNumber();
    const { files } = await shownView(
      ready(rows.length, {
        threads: [draftAt("T1", "PRRC_1")],
        pending_review: true,
      }),
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      number,
    );
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(editButtonIn(draftBox())!);
    await fireEvent.input(box(), { target: { value: "My edit" } });

    core.pullRequestFiles.mockResolvedValue(ok(ready(rows.length, { threads: [] })));
    await files.ask();
    await vi.waitFor(() => expect(screen.getByRole("form", { name: "Edit draft comment" })).toBeTruthy());
    expect(
      screen.getByText(
        "This draft is no longer in your Pending review. Your edit is kept; reopen the PR to see your drafts.",
      ),
    ).toBeTruthy();
    expect(box().value).toBe("My edit");
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Save" }).disabled).toBe(true);
    await fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await vi.waitFor(() => expect(screen.queryByRole("form", { name: "Edit draft comment" })).toBeNull());
  });

  it("shows one composer when a refresh shifts the edited draft to another comment", async () => {
    const number = nextNumber();
    const first = reviewComment({ body: "First comment", body_html: "<p>First comment</p>" });
    const draft = draftAt("T1", "PRRC_1", "Old draft").comments[0]!;
    const last = reviewComment({
      id: 92,
      author: "octocat",
      body: "Last comment",
      body_html: "<p>Last comment</p>",
    });
    const { files } = await shownView(
      ready(rows.length, {
        threads: [{ ...diffThread("T1", 4), comments: [first, draft] }],
        pending_review: true,
      }),
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      number,
    );
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    const here = draftBox();
    await fireEvent.click(editButtonIn(here)!);
    await vi.waitFor(() => expect(files.editDraft?.where).toEqual({ thread: "T1", at: 1 }));

    core.pullRequestFiles.mockResolvedValue(
      ok(
        ready(rows.length, {
          threads: [{ ...diffThread("T1", 4), comments: [draft, last] }],
          pending_review: true,
        }),
      ),
    );
    await files.ask();
    await vi.waitFor(() => {
      expect(screen.getAllByRole("form", { name: "Edit draft comment" })).toHaveLength(1);
    });
    const articles = [...draftBox("Last comment").querySelectorAll("article")];
    expect(within(articles[0]!).getByRole("form", { name: "Edit draft comment" })).toBeTruthy();
    expect(within(articles[1]!).queryByRole("form", { name: "Edit draft comment" })).toBeNull();
  });

  it("saves an untouched draft edit with a positive revision", async () => {
    const update = vi.mocked(updateReviewComment);
    const number = nextNumber();
    await show(
      number,
      ready(rows.length, {
        threads: [draftAt("T1", "PRRC_1")],
        pending_review: true,
      }),
    );
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(editButtonIn(draftBox())!);
    await tick();
    expect(box().value).toBe("Old draft");
    await fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await vi.waitFor(() => expect(update).toHaveBeenCalledTimes(1));
    expect(update).toHaveBeenCalledExactlyOnceWith(
      {
        repository: "python/cpython",
        number,
        draft: "PRRC_1",
        original_body: "Old draft",
        body: "Old draft",
        revision: 1,
      },
      expect.any(Function),
    );
  });

  it("shows a refused edit with Try again and keeps its text", async () => {
    const update = vi.mocked(updateReviewComment);
    update.mockResolvedValueOnce(refused("GitHub said: Validation failed"));
    const number = nextNumber();
    await show(
      number,
      ready(rows.length, {
        threads: [draftAt("T1", "PRRC_1")],
        pending_review: true,
      }),
    );
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(editButtonIn(draftBox())!);
    await fireEvent.input(box(), { target: { value: "My edit" } });
    await fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await vi.waitFor(() =>
      expect(screen.getByRole("alert").textContent?.trim()).toBe("GitHub said: Validation failed"),
    );
    expect(box().value).toBe("My edit");
    expect(box().readOnly).toBe(false);
    await fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await vi.waitFor(() => expect(update).toHaveBeenCalledTimes(2));
    expect(update).toHaveBeenLastCalledWith(
      {
        repository: "python/cpython",
        number,
        draft: "PRRC_1",
        original_body: "Old draft",
        body: "My edit",
        revision: 2,
      },
      expect.any(Function),
    );
  });

  it("shows the checking status while a read-back waits on an edited draft", async () => {
    const update = vi.mocked(updateReviewComment);
    const pending = Promise.withResolvers<Awaited<ReturnType<typeof updateReviewComment>>>();
    update.mockImplementationOnce((_input, checking) => {
      checking();
      return pending.promise;
    });
    const number = nextNumber();
    await show(
      number,
      ready(rows.length, {
        threads: [draftAt("T1", "PRRC_1")],
        pending_review: true,
      }),
    );
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(editButtonIn(draftBox())!);
    await fireEvent.input(box(), { target: { value: "Waiting on read-back" } });
    await fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await vi.waitFor(() => {
      expect(screen.getByRole("status").textContent).toBe(
        "May have been sent · checking when the connection is back",
      );
    });
    expect(box().readOnly).toBe(true);
    expect(box().value).toBe("Waiting on read-back");
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Save" }).disabled).toBe(true);

    pending.resolve({ status: "error", error: { kind: "write_refused", message: "Not sent" } });
    await vi.waitFor(() => {
      expect(screen.getByRole("alert").textContent?.trim()).toBe("Not sent");
    });
    expect(box().value).toBe("Waiting on read-back");
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
  });

  it("shows no Edit on a Read-only Repository and links drafts to GitHub instead", async () => {
    const readOnly = { read_only: ["token" as const], connection: "online" as const };
    const number = nextNumber();
    await show(
      number,
      ready(rows.length, {
        threads: [draftAt("T1", "PRRC_1")],
        pending_review: true,
      }),
      readOnly,
    );
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    const here = draftBox();
    expect(editButtonIn(here)).toBeNull();
    expect(within(here).queryByRole("button", { name: "Delete" })).toBeNull();
    const link = within(here).getByRole("button", { name: "Open on GitHub to submit or edit" });
    await fireEvent.click(link);
    expect(openOnGitHub).toHaveBeenCalledExactlyOnceWith("python/cpython", {
      kind: "pull_request",
      number,
    });
    expect(screen.queryByRole("form", { name: "Edit draft comment" })).toBeNull();

    cleanup();
    const saved: SavedUnsent = {
      revision: 2,
      state: { kind: "draft", body: "Saved edit", not_sent: false },
    };
    await show(
      nextNumber(),
      ready(rows.length, {
        threads: [draftAt("T1", "PRRC_1")],
        pending_review: true,
        unsent_edits: [{ draft: "PRRC_1", saved }],
      }),
      readOnly,
    );
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    const savedHere = draftBox();
    await fireEvent.click(editButtonIn(savedHere)!);
    await tick();
    expect(within(savedHere).getByRole("form", { name: "Edit draft comment" })).toBeTruthy();
    expect(box().value).toBe("Saved edit");
    expect(box().readOnly).toBe(true);
    expect(screen.getByText("Read-only: your token can't write to python/cpython")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Save" })).toBeNull();
  });
});

describe("editing a submitted comment", () => {
  let nextPr = 900;
  const nextNumber = () => (nextPr += 1);
  const submittedAt = (id: string, posted: string, body = "Old text", author = "octocat", row = 4) => ({
    ...diffThread(id, row),
    comments: [
      reviewComment({
        id: 91,
        author,
        body,
        body_html: `<p>${body}</p>`,
        submission: "submitted",
        posted,
      }),
    ],
  });
  const submittedBox = (body = "Old text") => screen.getByText(body).closest<HTMLElement>(".thread")!;
  const editButtonIn = (box: HTMLElement) =>
    within(box).queryByRole<HTMLButtonElement>("button", { name: "Edit" });
  const box = () => screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Comment" });

  it("opens the composer at the viewer's own submitted comment with its text and saves the edit", async () => {
    const update = vi.mocked(updateSubmittedComment);
    const number = nextNumber();
    const { files } = await shownView(
      ready(rows.length, { threads: [submittedAt("T1", "PRRC_9")] }),
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      number,
    );
    files.viewer = "octocat";
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    const here = submittedBox();
    expect(screen.queryByRole("form", { name: "Edit comment" })).toBeNull();
    await fireEvent.click(editButtonIn(here)!);
    await tick();

    expect(within(here).getByRole("form", { name: "Edit comment" })).toBeTruthy();
    expect(within(here).queryByRole("button", { name: "Edit" })).toBeNull();
    expect(box().value).toBe("Old text");
    expect(document.activeElement).toBe(box());
    expect(screen.getByRole("button", { name: "Save" })).toBeTruthy();

    await fireEvent.input(box(), { target: { value: "New text" } });
    await fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await vi.waitFor(() => expect(update).toHaveBeenCalledTimes(1));
    expect(update).toHaveBeenCalledExactlyOnceWith(
      {
        repository: "python/cpython",
        number,
        comment: "PRRC_9",
        original_body: "Old text",
        body: "New text",
        revision: 2,
      },
      expect.any(Function),
    );
    await vi.waitFor(() => expect(within(here).queryByRole("form", { name: "Edit comment" })).toBeNull());
    expect(editButtonIn(here)).toBeTruthy();
  });

  it("saves a seeded edit untouched with a positive revision", async () => {
    const update = vi.mocked(updateSubmittedComment);
    const number = nextNumber();
    const { files } = await shownView(
      ready(rows.length, { threads: [submittedAt("T1", "PRRC_9")] }),
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      number,
    );
    files.viewer = "octocat";
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    await fireEvent.click(editButtonIn(submittedBox())!);
    await tick();
    expect(box().value).toBe("Old text");
    await fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await vi.waitFor(() => expect(update).toHaveBeenCalledTimes(1));
    expect(update).toHaveBeenCalledExactlyOnceWith(
      {
        repository: "python/cpython",
        number,
        comment: "PRRC_9",
        original_body: "Old text",
        body: "Old text",
        revision: 1,
      },
      expect.any(Function),
    );
  });

  it("shows no Edit on a submitted comment by someone else, or before the viewer read", async () => {
    const number = nextNumber();
    const { files } = await shownView(
      ready(rows.length, {
        threads: [
          submittedAt("T1", "PRRC_9", "Mine", "octocat", 2),
          submittedAt("T2", "PRRC_10", "Theirs", "some-reviewer", 4),
        ],
      }),
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      number,
    );
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
      expect(screen.getByText("Theirs")).toBeTruthy();
    });
    await tick();
    expect(editButtonIn(submittedBox("Mine"))).toBeNull();
    files.viewer = "octocat";
    await tick();
    expect(editButtonIn(submittedBox("Mine"))).toBeTruthy();
    expect(editButtonIn(submittedBox("Theirs"))).toBeNull();
  });

  it("keeps the edit and disables Save when the submitted comment changed elsewhere", async () => {
    const update = vi.mocked(updateSubmittedComment);
    const number = nextNumber();
    const { files } = await shownView(
      ready(rows.length, { threads: [submittedAt("T1", "PRRC_9")] }),
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      number,
    );
    files.viewer = "octocat";
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    const here = submittedBox();
    await fireEvent.click(editButtonIn(here)!);
    await fireEvent.input(box(), { target: { value: "My edit" } });

    core.pullRequestFiles.mockResolvedValue(
      ok(
        ready(rows.length, {
          threads: [submittedAt("T1", "PRRC_9", "Changed on GitHub")],
        }),
      ),
    );
    await files.ask();
    await vi.waitFor(() =>
      expect(
        screen.getByText(
          "This comment has changed on GitHub since you opened it. Your edit is kept; reopen the PR to see the change.",
        ),
      ).toBeTruthy(),
    );
    expect(box().value).toBe("My edit");
    const save = screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
    expect(save.disabled).toBe(true);
    await fireEvent.keyDown(box(), { key: "Enter", ctrlKey: true });
    expect(update).not.toHaveBeenCalled();

    core.pullRequestFiles.mockResolvedValue(ok(ready(rows.length, { threads: [] })));
    await files.ask();
    await vi.waitFor(() =>
      expect(
        screen.getByText("This comment is no longer in the PR. Your edit is kept; reopen the PR to see it."),
      ).toBeTruthy(),
    );
    expect(box().value).toBe("My edit");
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Save" }).disabled).toBe(true);
    expect(update).not.toHaveBeenCalled();
  });

  it("shows no Edit on a Read-only Repository and links submitted comments to GitHub instead", async () => {
    const readOnly = { read_only: ["token" as const], connection: "online" as const };
    const number = nextNumber();
    const { files } = await shownView(
      ready(rows.length, { threads: [submittedAt("T1", "PRRC_9")] }),
      undefined,
      undefined,
      undefined,
      readOnly,
      undefined,
      number,
    );
    files.viewer = "octocat";
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    const here = submittedBox();
    await tick();
    expect(editButtonIn(here)).toBeNull();
    const link = within(here).getByRole("button", { name: "Open on GitHub to edit" });
    await fireEvent.click(link);
    expect(openOnGitHub).toHaveBeenCalledExactlyOnceWith("python/cpython", {
      kind: "pull_request",
      number,
    });
    expect(screen.queryByRole("form", { name: "Edit comment" })).toBeNull();

    cleanup();
    const saved: SavedUnsent = {
      revision: 2,
      state: { kind: "draft", body: "Saved edit", not_sent: false },
    };
    const { files: restored } = await shownView(
      ready(rows.length, {
        threads: [submittedAt("T1", "PRRC_9")],
        unsent_submitted_edits: [{ comment: "PRRC_9", saved }],
      }),
      undefined,
      undefined,
      undefined,
      readOnly,
      undefined,
      nextNumber(),
    );
    restored.viewer = "octocat";
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    const savedHere = submittedBox();
    await tick();
    await fireEvent.click(editButtonIn(savedHere)!);
    await tick();
    expect(within(savedHere).getByRole("form", { name: "Edit comment" })).toBeTruthy();
    expect(box().value).toBe("Saved edit");
    expect(box().readOnly).toBe(true);
    expect(screen.getByText("Read-only: your token can't write to python/cpython")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Save" })).toBeNull();
  });

  it("keeps its orphan composer when every shown thread goes away", async () => {
    const number = nextNumber();
    const { files } = await shownView(
      ready(rows.length, { threads: [submittedAt("T1", "PRRC_9")] }),
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      number,
    );
    files.viewer = "octocat";
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    const here = submittedBox();
    await fireEvent.click(editButtonIn(here)!);
    await fireEvent.input(box(), { target: { value: "My edit" } });

    core.pullRequestFiles.mockResolvedValue(ok(ready(rows.length, { threads: [] })));
    await files.ask();
    await vi.waitFor(() =>
      expect(
        screen.getByText("This comment is no longer in the PR. Your edit is kept; reopen the PR to see it."),
      ).toBeTruthy(),
    );
    expect(screen.getByRole("form", { name: "Edit comment" })).toBeTruthy();
    expect(box().value).toBe("My edit");
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Save" }).disabled).toBe(true);
    await fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await vi.waitFor(() => expect(screen.queryByRole("form", { name: "Edit comment" })).toBeNull());
  });

  it("keeps the edit in its thread when a refresh removes the submitted comment from it", async () => {
    const number = nextNumber();
    const first = reviewComment({ body: "First comment", body_html: "<p>First comment</p>" });
    const submitted = reviewComment({
      id: 92,
      author: "octocat",
      body: "Old text",
      body_html: "<p>Old text</p>",
      submission: "submitted",
      posted: "PRRC_9",
    });
    const { files } = await shownView(
      ready(rows.length, {
        threads: [{ ...diffThread("T1", 4), comments: [first, submitted] }],
      }),
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      number,
    );
    files.viewer = "octocat";
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
    });
    const here = submittedBox("Old text");
    await fireEvent.click(editButtonIn(here)!);
    await fireEvent.input(box(), { target: { value: "My edit" } });
    await vi.waitFor(() => expect(files.editSubmitted?.where).toEqual({ thread: "T1", at: 1 }));

    core.pullRequestFiles.mockResolvedValue(
      ok(
        ready(rows.length, {
          threads: [{ ...diffThread("T1", 4), comments: [first] }],
        }),
      ),
    );
    await files.ask();
    await vi.waitFor(() =>
      expect(
        screen.getByText("This comment is no longer in the PR. Your edit is kept; reopen the PR to see it."),
      ).toBeTruthy(),
    );
    expect(screen.getByRole("form", { name: "Edit comment" })).toBeTruthy();
    expect(screen.getAllByRole<HTMLTextAreaElement>("textbox", { name: "Comment" })[0]!.value).toBe(
      "My edit",
    );
    const saves = screen.getAllByRole<HTMLButtonElement>("button", { name: "Save" });
    expect(saves.every((save) => save.disabled)).toBe(true);
    await fireEvent.click(saves[0]!.closest("form")!.querySelector("button:last-of-type") as HTMLElement);
    await vi.waitFor(() => expect(screen.queryByRole("form", { name: "Edit comment" })).toBeNull());
  });

  it("opens the resolved thread to keep its submitted edit at the comment's place", async () => {
    const number = nextNumber();
    const { files } = await shownView(
      ready(rows.length, {
        threads: [{ ...submittedAt("T1", "PRRC_9"), resolution: "resolved" }],
      }),
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      number,
    );
    files.viewer = "octocat";
    await vi.waitFor(() => {
      expect(lines()[4]).toBe("2+new line");
      // A resolved thread starts folded, so its comment isn't in the DOM yet.
      expect(screen.queryByText("Old text")).toBeNull();
    });
    // Opened from Conversation, with no place of its own (#1348).
    files.openSubmittedEdit("PRRC_9", "Old text");
    await tick();
    expect(screen.getAllByRole("form", { name: "Edit comment" })).toHaveLength(1);
    expect(box().value).toBe("Old text");
    expect(files.folded(0)).toBe(false);
    expect(files.orphanSubmittedEdit).toBeUndefined();
    // The composer sits in the thread, under the comment it edits.
    const threadBox = screen.getByRole("group", { name: "Review thread" });
    expect(threadBox.contains(box())).toBe(true);
  });
});
