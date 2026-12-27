import { describe, expect, it } from "vitest";

import {
  addRefusal,
  fetchMilestoneBase,
  keepReason,
  pullRefusal,
  ticketBranch,
  ticketNumber,
  ticketTitle,
  titleSlug,
  worktreeBase,
  worktreeFolder,
  worktreeTicket,
  worktrees,
} from "./worktrees.ts";

describe("ticketNumber", () => {
  it("reads a ticket's number", () => {
    expect(ticketNumber("738")).toBe(738);
  });

  it.each([undefined, "", "0", "07", "-3", "7a", "#7", "1.5"])("refuses %j", (arg) => {
    expect(ticketNumber(arg)).toBeUndefined();
  });
});

describe("titleSlug", () => {
  it.each([
    ["Make a ready worktree with one recipe", "make-ready-worktree"],
    ["Say why clangd can't answer", "say-why-clangd"],
    ["Set each language server on Settings › Advanced", "set-language-server"],
    ["The split Definition peek and the `[diff] peek` setting", "split-definition-peek"],
    ["Remove a test's temporary folder when the test passes", "remove-test-temporary"],
    ["Go to a C definition with clangd", "go-c-definition"],
    ["Bump to Node 26", "bump-node-26"],
    ["Ändern über Café", "andern-uber-cafe"],
  ])("takes %j to %j", (title, slug) => {
    expect(titleSlug(title)).toBe(slug);
  });

  it("gives nothing for a title of filler alone", () => {
    expect(titleSlug("The one and the other")).toBe("other");
    expect(titleSlug("And the")).toBe("");
  });
});

describe("ticketTitle", () => {
  it("reads a ticket's title", () => {
    expect(ticketTitle(738, JSON.stringify({ title: "Make a worktree", pull_request: null }))).toBe(
      "Make a worktree",
    );
    expect(ticketTitle(738, JSON.stringify({ title: "Make a worktree" }))).toBe("Make a worktree");
  });

  it("refuses a PR", () => {
    const pr = JSON.stringify({ title: "Release 0.3.1", pull_request: { url: "https://example.com" } });
    expect(() => ticketTitle(737, pr)).toThrow("#737 is a PR, not a ticket.");
  });

  it("refuses an answer with no title", () => {
    expect(() => ticketTitle(738, "{}")).toThrow("GitHub gave #738 no title.");
  });
});

describe("ticketBranch", () => {
  const title = () => "Make a ready worktree with one recipe";

  it("takes the slug from the title", () => {
    expect(ticketBranch(738, "", title)).toBe("738-make-ready-worktree");
  });

  it("takes the slug it's given, and doesn't read the title", () => {
    const unread = () => {
      throw new Error("read the title");
    };
    expect(ticketBranch(738, "worktree-recipe", unread)).toBe("738-worktree-recipe");
  });

  it("refuses a slug our branches wouldn't take", () => {
    expect(() => ticketBranch(738, "Worktree_recipe", title)).toThrow(`"Worktree_recipe" isn't a slug`);
    expect(() => ticketBranch(738, "worktree--recipe", title)).toThrow("isn't a slug");
  });

  it("asks for a slug when the title gives none", () => {
    expect(() => ticketBranch(738, "", () => "“…”")).toThrow("`just worktree 738 some-words`");
  });
});

describe("worktreeFolder", () => {
  it("puts the worktree under .temp", () => {
    expect(worktreeFolder(738)).toBe(".temp/wt-738");
  });
});

describe("worktrees", () => {
  const LIST = [
    "worktree X:/Work/gh-rev",
    "HEAD 1a2b3c",
    "branch refs/heads/main",
    "",
    "worktree X:/Work/gh-rev/.temp/wt-471",
    "HEAD 4d5e6f",
    "branch refs/heads/471-save-filter",
    "",
    "worktree X:/Work/gh-rev/.temp/proto",
    "HEAD 7a8b9c",
    "detached",
    "",
  ].join("\n");

  it("reads each worktree and its branch", () => {
    expect(worktrees(LIST)).toEqual([
      { path: "X:/Work/gh-rev", branch: "main" },
      { path: "X:/Work/gh-rev/.temp/wt-471", branch: "471-save-filter" },
      { path: "X:/Work/gh-rev/.temp/proto", branch: undefined },
    ]);
  });

  it("reads nothing from an empty listing, or a branch before any worktree", () => {
    expect(worktrees("")).toEqual([]);
    expect(worktrees("branch refs/heads/main")).toEqual([]);
  });
});

describe("worktreeTicket", () => {
  it("reads the ticket whose worktree folder it is", () => {
    expect(worktreeTicket("X:/Work/gh-rev/.temp/wt-471")).toBe(471);
    expect(worktreeTicket("X:\\Work\\gh-rev\\.temp\\wt-471")).toBe(471);
  });

  it("gives nothing for another folder", () => {
    expect(worktreeTicket("X:/Work/gh-rev/.temp/proto")).toBeUndefined();
    expect(worktreeTicket("X:/Work/gh-rev/.temp/wt-zero")).toBeUndefined();
    expect(worktreeTicket("X:/Work/gh-rev")).toBeUndefined();
  });
});

describe("keepReason", () => {
  const LIST = [
    "worktree X:/Work/gh-rev",
    "HEAD 1a2b3c",
    "branch refs/heads/main",
    "",
    "worktree X:/Work/gh-rev/.temp/wt-471",
    "HEAD 4d5e6f",
    "branch refs/heads/471-save-filter",
    "",
  ].join("\n");

  it("lets git delete a branch no worktree has", () => {
    expect(keepReason(LIST, "472-other")).toBeUndefined();
  });

  it("names the recipe that deletes a ticket's worktree and its branch", () => {
    expect(keepReason(LIST, "471-save-filter")).toContain("`just worktree-remove 471` deletes both.");
  });

  it("leaves another worktree for the user to remove", () => {
    const foreign = ["worktree X:/Work/elsewhere", "HEAD 1a2b3c", "branch refs/heads/472-other", ""].join(
      "\n",
    );
    expect(keepReason(foreign, "472-other")).toContain("It stays until you remove that worktree.");
  });
});

describe("addRefusal", () => {
  it("lets a fresh worktree through", () => {
    expect(addRefusal(undefined, ".temp/wt-738", false)).toBeUndefined();
    expect(addRefusal("", ".temp/wt-738", false)).toBeUndefined();
  });

  it("refuses while CARGO_TARGET_DIR is set", () => {
    expect(addRefusal("X:/shared", ".temp/wt-738", false)).toContain("CARGO_TARGET_DIR is set to X:/shared");
  });

  it("refuses a folder that's there already", () => {
    expect(addRefusal(undefined, ".temp/wt-738", true)).toContain(".temp/wt-738 is there already");
  });
});

describe("worktreeBase", () => {
  it("branches from the milestone branch when the release being built has one, else from main", () => {
    expect(worktreeBase("0.3.13", true, false)).toBe("milestone/0.3.13");
    expect(worktreeBase("0.3.13", false, false)).toBe("main");
    expect(worktreeBase(undefined, true, false)).toBe("main");
  });

  it("branches from main when asked for it", () => {
    expect(worktreeBase("0.3.13", true, true)).toBe("main");
  });
});

describe("fetchMilestoneBase", () => {
  it("fetches the milestone branch alone when there is one, and main otherwise", () => {
    expect(fetchMilestoneBase("milestone/0.3.13")).toBe("milestone/0.3.13");
    expect(fetchMilestoneBase("main")).toBe("main");
  });
});

describe("pullRefusal", () => {
  it("lets a clean main pull", () => {
    expect(pullRefusal("main", "")).toBeUndefined();
  });

  it("refuses a main checkout on another branch", () => {
    expect(pullRefusal("842-trees", "")).toContain("on 842-trees");
    expect(pullRefusal("", "")).toContain("on no branch");
  });

  it("refuses a main checkout with uncommitted changes", () => {
    expect(pullRefusal("main", " M AGENTS.md\n")).toContain("changes git hasn't committed");
  });
});
