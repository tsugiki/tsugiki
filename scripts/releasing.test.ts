import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { notesFor } from "./release-notes.ts";
import {
  type MilestoneSummary,
  type Tree,
  baseConfigKey,
  baseToRecord,
  branchBase,
  branchDiffBase,
  byVersion,
  currentMilestone,
  currentMilestoneVersion,
  findMilestone,
  isMilestoneBranch,
  isReleaseBranch,
  isoDate,
  mainCi,
  milestoneBase,
  milestoneBaseFor,
  milestoneBranch,
  milestoneBranchExists,
  openMilestones,
  prepareRefusal,
  releaseBranch,
  releaseVersion,
  shipBase,
  shipRefusal,
  tagRefusal,
  withReleasedWip,
  withVersion,
} from "./releasing.ts";
import { attempt, gh, ghGraphqlPages, git, run, stop, tryRun, untracked } from "./run.ts";
import { notices, silenceConsoleError } from "./testing/notices.ts";

vi.mock("./run.ts", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./run.ts")>();
  return {
    ...actual,
    gh: vi.fn(),
    ghGraphqlPages: vi.fn(),
    attempt: vi.fn(),
    git: vi.fn(),
    run: vi.fn(),
    stop: vi.fn(),
    tryRun: vi.fn(),
    untracked: vi.fn(),
  };
});

beforeEach(() => {
  vi.mocked(attempt).mockReset();
  vi.mocked(gh).mockReset();
  vi.mocked(ghGraphqlPages).mockReset();
  vi.mocked(git).mockReset();
  vi.mocked(run).mockReset();
  vi.mocked(stop).mockReset();
  vi.mocked(tryRun).mockReset();
  vi.mocked(untracked).mockReset();
  silenceConsoleError();
});

afterEach(() => {
  vi.restoreAllMocks();
});

const CARGO_TOML = `[workspace]
members = ["crates/core"]

[workspace.package]
edition = "2024"
version = "0.2.3"
rust-version = "1.99"

[workspace.dependencies]
serde = { version = "1.0.0" }
`;

const CHANGELOG = `# Changelog

Release notes for Tsugiki.

## WIP

### Added

- Something new.

## Version 0.2.3 (2026-11-12)

- The last release.
`;

const CURRENT: Tree = { branch: "main", dirty: false, head: "abc", originMain: "abc" };

describe("releaseVersion", () => {
  it.each(["0.2.4", "1.0.0", "10.20.30"])("takes %j", (arg) => {
    expect(releaseVersion(arg)).toBe(arg);
  });

  it.each([undefined, "", "v0.2.4", "0.2", "0.2.4.1", "0.02.4", "0.2.4-rc1", " 0.2.4"])(
    "refuses %j",
    (arg) => {
      expect(releaseVersion(arg)).toBeUndefined();
    },
  );
});

describe("byVersion", () => {
  it("puts the earliest version first, a short one as if padded, and other titles last", () => {
    const titles = ["Backlog", "1.0.0", "0.10.0", "0.4.1", "0.2.0", "0.4", "Someday"];
    expect(titles.sort(byVersion)).toEqual([
      "0.2.0",
      "0.4",
      "0.4.1",
      "0.10.0",
      "1.0.0",
      "Backlog",
      "Someday",
    ]);
  });
});

describe("releaseBranch", () => {
  it("names the branch after the version, as a release branch", () => {
    expect(releaseBranch("0.2.4")).toBe("release/0.2.4");
    expect(isReleaseBranch(releaseBranch("0.2.4"))).toBe(true);
  });

  it("tells another branch from a release branch", () => {
    expect(isReleaseBranch("860-fold-scripts")).toBe(false);
  });
});

describe("milestoneBranch", () => {
  it("names the integration branch after the version", () => {
    expect(milestoneBranch("0.3.13")).toBe("milestone/0.3.13");
    expect(isMilestoneBranch(milestoneBranch("0.3.13"))).toBe(true);
  });

  it("tells another branch from a milestone branch", () => {
    expect(isMilestoneBranch("1339-build-milestone-own")).toBe(false);
    expect(isMilestoneBranch("release/0.3.13")).toBe(false);
    expect(isMilestoneBranch("main")).toBe(false);
  });
});

describe("currentMilestoneVersion", () => {
  const milestone = (title: string, open: boolean, openIssues: number) => ({ title, open, openIssues });

  it("takes the earliest open milestone with open tickets, out of order", () => {
    expect(
      currentMilestoneVersion([
        milestone("0.3.14", true, 3),
        milestone("0.3.13", true, 8),
        milestone("0.3.12", false, 4),
      ]),
    ).toBe("0.3.13");
  });

  it("skips an open milestone with no open tickets", () => {
    expect(currentMilestoneVersion([milestone("0.3.13", true, 0), milestone("0.3.14", true, 2)])).toBe(
      "0.3.14",
    );
  });

  it("gives nothing when no open milestone has open tickets", () => {
    expect(currentMilestoneVersion([milestone("0.3.13", false, 8)])).toBeUndefined();
    expect(currentMilestoneVersion([])).toBeUndefined();
  });

  it("gives nothing for a title that isn't a version", () => {
    expect(currentMilestoneVersion([milestone("Someday", true, 2)])).toBeUndefined();
  });
});

describe("milestoneBase", () => {
  it("targets the milestone branch that exists, unless asked for main", () => {
    expect(milestoneBase("0.3.13", true, false)).toBe("milestone/0.3.13");
    expect(milestoneBase("0.3.13", true, true)).toBe("main");
  });

  it("targets main when no milestone branch exists, or no version is current", () => {
    expect(milestoneBase("0.3.13", false, false)).toBe("main");
    expect(milestoneBase(undefined, true, false)).toBe("main");
    expect(milestoneBase(undefined, false, false)).toBe("main");
  });

  it("targets main from a release branch, ahead of the milestone branch", () => {
    expect(milestoneBase("0.3.13", true, false, "release/0.3.13")).toBe("main");
  });

  it("targets main from a milestone branch: its PR is the checkpoint that merges it there", () => {
    expect(milestoneBase("0.3.13", true, false, "milestone/0.3.13")).toBe("main");
    expect(milestoneBase("0.3.13", true, false, "release/0.3.13")).toBe("main");
  });
});

describe("milestoneBaseFor", () => {
  const fetch = (): MilestoneSummary[] => [{ title: "0.3.13", open: true, openIssues: 8 }];
  const exists = (version: string): boolean => version === "0.3.13";

  it("targets the milestone branch that exists", () => {
    expect(milestoneBaseFor(fetch, exists, "1339-x", false)).toEqual({
      base: "milestone/0.3.13",
      record: true,
    });
  });

  it("targets main when the branch doesn't exist, or when asked for it", () => {
    expect(milestoneBaseFor(fetch, () => false, "1339-x", false)).toEqual({ base: "main", record: true });
    expect(milestoneBaseFor(fetch, exists, "1339-x", true)).toEqual({ base: "main", record: true });
  });

  it("never asks GitHub from a milestone or release branch, and targets main from either", () => {
    const neverFetch = (): MilestoneSummary[] => {
      throw new Error("asked GitHub");
    };
    const neverExists = (): boolean => {
      throw new Error("asked git");
    };
    expect(milestoneBaseFor(neverFetch, neverExists, "release/0.3.13", false)).toEqual({
      base: "main",
      record: true,
    });
    expect(milestoneBaseFor(neverFetch, neverExists, "milestone/0.3.13", false)).toEqual({
      base: "main",
      record: true,
    });
  });

  it("targets main when the lookup fails, as it did before the milestone branch existed, without recording it", () => {
    const deadFetch = (): MilestoneSummary[] => {
      throw new Error("gh is signed out");
    };
    const deadExists = (): boolean => {
      throw new Error("no network");
    };
    expect(milestoneBaseFor(deadFetch, exists, "1339-x", false)).toEqual({ base: "main", record: false });
    expect(notices()).toEqual([
      "Couldn't decide the milestone base (gh is signed out), so this targets main.",
    ]);
    expect(milestoneBaseFor(fetch, deadExists, "1339-x", false)).toEqual({ base: "main", record: false });
    expect(notices()).toEqual([
      "Couldn't decide the milestone base (gh is signed out), so this targets main.",
      "Couldn't decide the milestone base (no network), so this targets main.",
    ]);
  });

  it("says nothing on stderr when the lookup succeeds, or asks for main without asking GitHub", () => {
    expect(milestoneBaseFor(fetch, exists, "1339-x", false)).toEqual({
      base: "milestone/0.3.13",
      record: true,
    });
    expect(milestoneBaseFor(fetch, () => false, "1339-x", false)).toEqual({ base: "main", record: true });
    expect(milestoneBaseFor(fetch, exists, "1339-x", true)).toEqual({ base: "main", record: true });
    expect(notices()).toEqual([]);
  });

  it("caps a long multiline gh failure to one readable line on stderr", () => {
    const longFetch = (): MilestoneSummary[] => {
      throw new Error(
        `Command failed: gh api graphql --paginate --slurp -F owner={owner} -F name={repo} -f query=query($owner:String!,$name:String!,$endCursor:String){repository(owner:$owner,name:$name){milestones(first:100,states:OPEN,after:$endCursor){nodes{number,title}}}} HTTP 403 API rate limit exceeded\nsecond line with the request id`,
      );
    };
    expect(milestoneBaseFor(longFetch, exists, "1339-x", false)).toEqual({ base: "main", record: false });
    expect(notices()).toEqual([
      "Couldn't decide the milestone base (Command failed: gh api graphql --paginate --slurp -F owner={owner} -F name={repo} -f query=query($owner:String!,$name:String!,$endCursor:String){repository(own…), so this targets main.",
    ]);
    expect(notices()[0]).not.toContain("\n");
    expect(notices()[0]).not.toContain("second line");
  });

  it("reads the reason past a leading blank line, and drops a CRLF ending", () => {
    const blankThen = (): MilestoneSummary[] => {
      throw new Error("\r\ngh is signed out\r\nsecond line");
    };
    expect(milestoneBaseFor(blankThen, exists, "1339-x", false)).toEqual({ base: "main", record: false });
    expect(notices()).toEqual([
      "Couldn't decide the milestone base (gh is signed out), so this targets main.",
    ]);
    expect(notices()[0]).not.toContain("\r");
  });

  it("says unknown error for an empty or whitespace-only cause, never empty parentheses", () => {
    for (const message of ["", "   ", "\n\r\n  \n"]) {
      vi.mocked(console.error).mockClear();
      expect(
        milestoneBaseFor(
          () => {
            throw new Error(message);
          },
          exists,
          "1339-x",
          false,
        ),
      ).toEqual({ base: "main", record: false });
      expect(notices()).toEqual([
        "Couldn't decide the milestone base (unknown error), so this targets main.",
      ]);
    }
  });

  it("caps by grapheme clusters, so a cluster straddling the cap is kept whole or dropped whole", () => {
    const flag = "🇺🇸";
    const straddling = (): MilestoneSummary[] => {
      throw new Error(`${"x".repeat(158)}${flag}${"y".repeat(10)}`);
    };
    expect(milestoneBaseFor(straddling, exists, "1339-x", false)).toEqual({ base: "main", record: false });
    expect(notices()).toEqual([
      `Couldn't decide the milestone base (${"x".repeat(158)}${flag}…), so this targets main.`,
    ]);
    expect(notices()[0]).toContain(flag);
    expect(notices()[0]).not.toMatch(
      /[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/,
    );
    expect(notices()[0]).not.toContain("\uFFFD");
  });

  it("trims an indented reason past a leading blank line", () => {
    const indented = (): MilestoneSummary[] => {
      throw new Error("\n   gh is signed out   \nsecond line");
    };
    expect(milestoneBaseFor(indented, exists, "1339-x", false)).toEqual({ base: "main", record: false });
    expect(notices()).toEqual([
      "Couldn't decide the milestone base (gh is signed out), so this targets main.",
    ]);
  });

  it("still targets main when printing the notice throws", () => {
    vi.mocked(console.error).mockImplementation(() => {
      throw new Error("stderr is closed");
    });
    const deadFetch = (): MilestoneSummary[] => {
      throw new Error("gh is signed out");
    };
    expect(milestoneBaseFor(deadFetch, exists, "1339-x", false)).toEqual({ base: "main", record: false });
  });
});

describe("branchBase", () => {
  const fetch = (): MilestoneSummary[] => [{ title: "0.3.13", open: true, openIssues: 8 }];
  const exists = (version: string): boolean => version === "0.3.13";
  const neverFetch = (): MilestoneSummary[] => {
    throw new Error("asked GitHub");
  };

  it("names the config key a branch's base is recorded under", () => {
    expect(baseConfigKey("1342-hotfix")).toBe("branch.1342-hotfix.tsugiki-base");
  });

  it("takes the recorded base ahead of any milestone branch that exists, without asking GitHub", () => {
    expect(branchBase("main", neverFetch, exists, "1342-hotfix", false)).toEqual({
      base: "main",
      record: true,
    });
    expect(branchBase("milestone/0.3.13", neverFetch, exists, "1339-x", false)).toEqual({
      base: "milestone/0.3.13",
      record: true,
    });
  });

  it("falls back to the milestone decision when nothing is recorded", () => {
    expect(branchBase(undefined, fetch, exists, "1339-x", false)).toEqual({
      base: "milestone/0.3.13",
      record: true,
    });
    expect(branchBase("", fetch, exists, "1339-x", false)).toEqual({
      base: "milestone/0.3.13",
      record: true,
    });
    expect(branchBase(undefined, fetch, () => false, "1339-x", false)).toEqual({
      base: "main",
      record: true,
    });
  });

  it("targets main when asked for it, ahead of the recorded base", () => {
    expect(branchBase("milestone/0.3.13", neverFetch, exists, "1339-x", true)).toEqual({
      base: "main",
      record: true,
    });
  });

  it("targets main and says so on stderr when nothing is recorded and the lookup fails, without recording it", () => {
    expect(branchBase(undefined, neverFetch, exists, "1339-x", false)).toEqual({
      base: "main",
      record: false,
    });
    expect(notices()).toEqual(["Couldn't decide the milestone base (asked GitHub), so this targets main."]);
    expect(branchBase("", neverFetch, exists, "1339-x", false)).toEqual({ base: "main", record: false });
    expect(notices()).toEqual([
      "Couldn't decide the milestone base (asked GitHub), so this targets main.",
      "Couldn't decide the milestone base (asked GitHub), so this targets main.",
    ]);
  });
});

describe("baseToRecord", () => {
  it("records a decided base the branch doesn't hold yet", () => {
    expect(baseToRecord({ base: "milestone/0.3.13", record: true }, undefined)).toBe("milestone/0.3.13");
    expect(baseToRecord({ base: "main", record: true }, undefined)).toBe("main");
  });

  it("records nothing for a failed lookup's fallback to main", () => {
    expect(baseToRecord({ base: "main", record: false }, undefined)).toBeUndefined();
  });

  it("records nothing when the branch already holds this base", () => {
    expect(baseToRecord({ base: "main", record: true }, "main")).toBeUndefined();
  });

  it("treats a blank recorded base as holding nothing", () => {
    expect(baseToRecord({ base: "main", record: true }, "")).toBe("main");
  });

  it("settles a branch a failed lookup left unrecorded once the lookup works again", () => {
    const deadFetch = (): MilestoneSummary[] => {
      throw new Error("gh is signed out");
    };
    const fetch = (): MilestoneSummary[] => [{ title: "0.3.13", open: true, openIssues: 8 }];
    const exists = (version: string): boolean => version === "0.3.13";
    const fallback = branchBase(undefined, deadFetch, exists, "1339-x", false);
    expect(baseToRecord(fallback, undefined)).toBeUndefined();
    const settled = branchBase(undefined, fetch, exists, "1339-x", false);
    expect(baseToRecord(settled, undefined)).toBe("milestone/0.3.13");
  });
});

describe("shipBase", () => {
  const PR_URL = "https://github.com/tsugiki/tsugiki/pull/1";
  const fetch = (): MilestoneSummary[] => [{ title: "0.3.13", open: true, openIssues: 8 }];
  const exists = (version: string): boolean => version === "0.3.13";
  const neverFetch = (): MilestoneSummary[] => {
    throw new Error("asked GitHub");
  };

  it("takes an open PR's base and records nothing, asking for neither the recorded base nor GitHub", () => {
    const recorded = vi.fn((): string | undefined => {
      throw new Error("asked git config");
    });
    expect(
      shipBase(
        { found: true, base: "milestone/0.3.13", url: PR_URL, lookupFailed: false },
        recorded,
        neverFetch,
        exists,
        "1339-x",
        undefined,
      ),
    ).toEqual({
      base: "milestone/0.3.13",
      toRecord: undefined,
    });
    expect(recorded).not.toHaveBeenCalled();
  });

  it("decides and records when the branch has no open PR and holds no base yet", () => {
    expect(
      shipBase({ found: false, lookupFailed: false }, () => undefined, fetch, exists, "1339-x", undefined),
    ).toEqual({
      base: "milestone/0.3.13",
      toRecord: "milestone/0.3.13",
    });
  });

  it("ships to the recorded base and records nothing more", () => {
    expect(
      shipBase(
        { found: false, lookupFailed: false },
        () => "milestone/0.3.13",
        neverFetch,
        exists,
        "1339-x",
        undefined,
      ),
    ).toEqual({
      base: "milestone/0.3.13",
      toRecord: undefined,
    });
  });

  it("proceeds without the flag when the open-PR lookup failed, shipping to the branch's recorded base", () => {
    // #1414 scopes the stop to --main/--release: without a flag nothing is retargeted, so a failed
    // lookup reads as no open PR and the run falls through to branchBase as before.
    const recorded = vi.fn((): string | undefined => "milestone/0.3.13");
    expect(
      shipBase({ found: false, lookupFailed: true }, recorded, neverFetch, exists, "1339-x", undefined),
    ).toEqual({
      base: "milestone/0.3.13",
      toRecord: undefined,
    });
    expect(recorded).toHaveBeenCalled();
  });

  it.each([
    ["--main", "1339-x"],
    ["--release", "release/0.3.13"],
  ] as const)(
    "refuses %s when the open-PR lookup failed, asking for neither the record nor GitHub",
    (flag, branch) => {
      const recorded = vi.fn((): string | undefined => {
        throw new Error("asked git config");
      });
      const refused = shipBase(
        { found: false, lookupFailed: true },
        recorded,
        neverFetch,
        exists,
        branch,
        flag,
      );
      expect(refused.refusal).toContain(flag);
      expect(refused.refusal).toContain(branch);
      expect(refused.refusal).toContain("couldn't read");
      expect(refused.base).toBeUndefined();
      expect(recorded).not.toHaveBeenCalled();
    },
  );

  it("ships to a failed milestone lookup's fallback to main this run, and records nothing for the next", () => {
    expect(
      shipBase(
        { found: false, lookupFailed: false },
        () => undefined,
        neverFetch,
        exists,
        "1339-x",
        undefined,
      ),
    ).toEqual({
      base: "main",
      toRecord: undefined,
    });
    expect(notices()).toEqual(["Couldn't decide the milestone base (asked GitHub), so this targets main."]);
  });

  it("records a deliberate main, ahead of a recorded milestone base", () => {
    expect(
      shipBase(
        { found: false, lookupFailed: false },
        () => "milestone/0.3.13",
        neverFetch,
        exists,
        "1339-x",
        "--main",
      ),
    ).toEqual({
      base: "main",
      toRecord: "main",
    });
  });

  it("ships to main on --main with no open PR, recording it", () => {
    expect(
      shipBase(
        { found: false, lookupFailed: false },
        () => undefined,
        neverFetch,
        exists,
        "1339-x",
        "--main",
      ),
    ).toEqual({
      base: "main",
      toRecord: "main",
    });
  });

  it("ships to main on --release with no open PR, ahead of a recorded milestone base", () => {
    expect(
      shipBase(
        { found: false, lookupFailed: false },
        () => "milestone/0.3.13",
        neverFetch,
        exists,
        "release/0.3.13",
        "--release",
      ),
    ).toEqual({
      base: "main",
      toRecord: "main",
    });
  });

  it("ships to main on the milestone branch with no open PR, recording nothing it already holds", () => {
    // No PR takes the open-PR path, so branch is read here: a milestone branch ships its checkpoint
    // to main even with a stale recorded base, and records nothing the branch already holds.
    expect(
      shipBase(
        { found: false, lookupFailed: false },
        () => "main",
        neverFetch,
        exists,
        "milestone/0.3.13",
        undefined,
      ),
    ).toEqual({
      base: "main",
      toRecord: undefined,
    });
  });

  it("refuses --main on an open PR to the milestone branch, asking for neither the record nor GitHub", () => {
    const recorded = vi.fn((): string | undefined => {
      throw new Error("asked git config");
    });
    const refused = shipBase(
      { found: true, base: "milestone/0.3.13", url: PR_URL, lookupFailed: false },
      recorded,
      neverFetch,
      exists,
      "1339-x",
      "--main",
    );
    expect(refused.refusal).toContain("milestone/0.3.13");
    expect(refused.refusal).toContain("--main");
    expect(refused.refusal).toContain("1339-x");
    expect(refused.refusal).toContain("can't retarget");
    expect(refused.refusal).toContain("ship without the flag");
    expect(refused.base).toBeUndefined();
    expect(recorded).not.toHaveBeenCalled();
  });

  it("refuses --release on an open PR to the milestone branch, naming the flag and offering no drop-it remedy", () => {
    const recorded = vi.fn((): string | undefined => {
      throw new Error("asked git config");
    });
    const refused = shipBase(
      { found: true, base: "milestone/0.3.13", url: PR_URL, lookupFailed: false },
      recorded,
      neverFetch,
      exists,
      "release/0.3.13",
      "--release",
    );
    expect(refused.refusal).toContain("--release");
    expect(refused.refusal).toContain("milestone/0.3.13");
    expect(refused.refusal).toContain("release/0.3.13");
    expect(refused.refusal).toContain("can't retarget");
    expect(refused.refusal).not.toContain("ship without the flag");
    expect(refused.base).toBeUndefined();
    expect(recorded).not.toHaveBeenCalled();
  });

  it.each([
    ["--main", "1339-x"],
    ["--release", "release/0.3.13"],
  ] as const)(
    "ships on %s to an open PR that already targets main, asking for neither the record nor GitHub",
    (flag, branch) => {
      const recorded = vi.fn((): string | undefined => {
        throw new Error("asked git config");
      });
      expect(
        shipBase(
          { found: true, base: "main", url: PR_URL, lookupFailed: false },
          recorded,
          neverFetch,
          exists,
          branch,
          flag,
        ),
      ).toEqual({
        base: "main",
        toRecord: undefined,
      });
      expect(recorded).not.toHaveBeenCalled();
    },
  );
});

describe("branchDiffBase", () => {
  const fetch = (): MilestoneSummary[] => [{ title: "0.3.13", open: true, openIssues: 8 }];
  const exists = (version: string): boolean => version === "0.3.13";

  it("diffs main, a milestone branch, a release branch and a detached HEAD from main, asking nothing", () => {
    const neverFetch = (): MilestoneSummary[] => {
      throw new Error("asked GitHub");
    };
    const neverExists = (): boolean => {
      throw new Error("asked git");
    };
    for (const branch of ["", "main", "milestone/0.3.13", "release/0.3.13"]) {
      expect(branchDiffBase(branch, neverFetch, neverExists), branch).toBe("main");
    }
    expect(attempt).not.toHaveBeenCalled();
  });

  it("takes the recorded base ahead of any milestone branch", () => {
    vi.mocked(attempt).mockReturnValue("main");
    expect(branchDiffBase("1342-hotfix", fetch, exists)).toBe("main");
    expect(attempt).toHaveBeenCalledExactlyOnceWith("git", "config", "--get", baseConfigKey("1342-hotfix"));
  });

  it("falls back to the milestone branch when it exists, else main", () => {
    expect(branchDiffBase("1339-x", fetch, exists)).toBe("milestone/0.3.13");
    expect(branchDiffBase("1339-x", fetch, () => false)).toBe("main");
  });

  it("gives undefined when the milestone lookup fails, and says so on stderr", () => {
    const deadFetch = (): MilestoneSummary[] => {
      throw new Error("gh is signed out");
    };
    const deadExists = (): boolean => {
      throw new Error("no network");
    };
    expect(branchDiffBase("1339-x", deadFetch, exists)).toBeUndefined();
    expect(notices()).toEqual([
      "Couldn't decide the milestone base (gh is signed out), so this has no diff base.",
    ]);
    expect(branchDiffBase("1339-x", fetch, deadExists)).toBeUndefined();
    expect(notices()).toEqual([
      "Couldn't decide the milestone base (gh is signed out), so this has no diff base.",
      "Couldn't decide the milestone base (no network), so this has no diff base.",
    ]);
  });

  it("says nothing on stderr when the lookup succeeds, or the recorded base answers", () => {
    expect(branchDiffBase("1339-x", fetch, exists)).toBe("milestone/0.3.13");
    vi.mocked(attempt).mockReturnValue("main");
    expect(branchDiffBase("1342-hotfix", fetch, exists)).toBe("main");
    expect(notices()).toEqual([]);
  });
});

describe("currentMilestone", () => {
  const milestone = (title: string, open: boolean, openIssues: number) => ({ title, open, openIssues });

  it("picks the earliest open milestone with open tickets", () => {
    expect(
      currentMilestone([
        milestone("0.4.0", true, 3),
        milestone("0.3.7", true, 15),
        milestone("0.3.8", true, 0),
        milestone("0.3.6", false, 4),
      ])?.title,
    ).toBe("0.3.7");
  });

  it("finds none when every open milestone is empty", () => {
    expect(currentMilestone([milestone("0.3.8", true, 0), milestone("0.3.7", false, 2)])).toBeUndefined();
  });
});

describe("withVersion", () => {
  it("sets the workspace's version and nothing else", () => {
    expect(withVersion(CARGO_TOML, "0.2.4")).toBe(
      CARGO_TOML.replace('version = "0.2.3"', 'version = "0.2.4"'),
    );
  });

  it("finds the version in a [workspace.package] that ends the file", () => {
    expect(withVersion('[workspace.package]\nversion = "0.2.3"\n', "0.2.4")).toBe(
      '[workspace.package]\nversion = "0.2.4"\n',
    );
  });

  it("fails without a workspace version", () => {
    expect(() => withVersion('[package]\nversion = "0.1.0"\n', "0.2.4")).toThrow("no version");
  });
});

describe("withReleasedWip", () => {
  it("names WIP's notes after the version and starts an empty WIP above them", () => {
    expect(withReleasedWip(CHANGELOG, "0.2.4", "2026-11-20")).toBe(
      CHANGELOG.replace("## WIP\n", "## WIP\n\n## Version 0.2.4 (2026-11-20)\n"),
    );
  });

  it("writes a heading that the release check reads back", () => {
    expect(notesFor(withReleasedWip(CHANGELOG, "0.2.4", "2026-11-20"), "0.2.4")).toContain("### Added");
  });

  it("fails without a WIP section", () => {
    expect(() => withReleasedWip("# Changelog\n", "0.2.4", "2026-11-20")).toThrow('no section "## WIP"');
  });

  it("fails with two WIP sections", () => {
    expect(() => withReleasedWip(`${CHANGELOG}\n## WIP\n`, "0.2.4", "2026-11-20")).toThrow("2 sections");
  });

  it("fails when the version has a section already", () => {
    expect(() => withReleasedWip(CHANGELOG, "0.2.3", "2026-11-20")).toThrow("already");
  });

  it("fails when the version has a section with a date the release check can't read", () => {
    const changelog = `${CHANGELOG}\n## Version 0.2.4 (unreleased)\n`;
    expect(() => withReleasedWip(changelog, "0.2.4", "2026-11-20")).toThrow("already");
  });
});

describe("isoDate", () => {
  it("gives the local date with padded parts", () => {
    expect(isoDate(new Date(2026, 0, 5, 23, 59))).toBe("2026-01-05");
  });
});

describe("prepareRefusal", () => {
  it("lets a later version start from a clean, current main", () => {
    expect(prepareRefusal(CURRENT, "0.2.4", "0.2.3")).toBeUndefined();
    expect(prepareRefusal(CURRENT, "0.10.0", "0.9.9")).toBeUndefined();
    expect(prepareRefusal(CURRENT, "0.2.1", "0.2")).toBeUndefined();
  });

  it.each([
    [CURRENT, undefined, "Usage"],
    [{ ...CURRENT, branch: "" }, "0.2.4", "detached HEAD"],
    [{ ...CURRENT, branch: "list-look" }, "0.2.4", "main"],
    [{ ...CURRENT, dirty: true }, "0.2.4", "Commit"],
    [{ ...CURRENT, originMain: "def" }, "0.2.4", "origin/main"],
    [CURRENT, "0.2.3", "later than 0.2.3"],
    [CURRENT, "0.1.9", "later than 0.2.3"],
  ])("refuses %j with %j", (tree, version, words) => {
    expect(prepareRefusal(tree, version, "0.2.3")).toContain(words);
  });
});

describe("shipRefusal", () => {
  it("lets release/X.Y.Z push when Cargo.toml says X.Y.Z and CHANGELOG.md has its notes", () => {
    const changelog = withReleasedWip(CHANGELOG, "0.2.4", "2026-11-20");
    expect(shipRefusal("release/0.2.4", withVersion(CARGO_TOML, "0.2.4"), changelog)).toBeUndefined();
  });

  it("refuses a branch named for another version", () => {
    expect(shipRefusal("release/0.2.4", CARGO_TOML, CHANGELOG)).toContain("release/0.2.3");
  });

  it("refuses when the release notes fail the check", () => {
    const emptyWip = CHANGELOG.replace("### Added\n\n- Something new.\n\n", "");
    const changelog = withReleasedWip(emptyWip, "0.2.4", "2026-11-20");
    expect(shipRefusal("release/0.2.4", withVersion(CARGO_TOML, "0.2.4"), changelog)).toContain(
      "release-check",
    );
  });
});

describe("tagRefusal", () => {
  const nowhere = { here: false, onGitHub: false };

  it("lets a new tag go on a clean, current main", () => {
    expect(tagRefusal(CURRENT, "v0.2.4", nowhere, "passed")).toBeUndefined();
  });

  it.each([
    [{ ...CURRENT, branch: "release/0.2.4" }, nowhere, "main"],
    [{ ...CURRENT, dirty: true }, nowhere, "Commit"],
    [{ ...CURRENT, head: "def" }, nowhere, "origin/main"],
    [CURRENT, { here: true, onGitHub: false }, "this clone"],
    [CURRENT, { here: false, onGitHub: true }, "GitHub"],
  ])("refuses %j with %j", (tree, existing, words) => {
    expect(tagRefusal(tree, "v0.2.4", existing, "passed")).toContain(words);
  });

  it.each([
    ["running", "still running"],
    ["failed", "failed"],
    ["missing", "hasn't run"],
  ] as const)("refuses a main whose CI is %s", (ci, words) => {
    expect(tagRefusal(CURRENT, "v0.2.4", nowhere, ci)).toContain(words);
  });
});

describe("mainCi", () => {
  it.each([
    ['[{"status":"completed","conclusion":"success"}]', "passed"],
    [
      '[{"status":"completed","conclusion":"failure"},{"status":"completed","conclusion":"success"}]',
      "failed",
    ],
    ['[{"status":"completed","conclusion":"cancelled"}]', "failed"],
    ['[{"status":"in_progress","conclusion":""}]', "running"],
    ["[]", "missing"],
    ["{}", "missing"],
    ["not json", "missing"],
  ] as const)("reads %s as %s", (listed, expected) => {
    expect(mainCi(listed)).toBe(expected);
  });
});

describe("openMilestones", () => {
  it("asks GraphQL for open milestones and their open-issue counts, paging through every page", () => {
    vi.mocked(ghGraphqlPages).mockReturnValue([
      {
        data: {
          repository: {
            milestones: {
              nodes: [
                { number: 9, title: "0.3.13", issues: { totalCount: 8 } },
                { number: 4, title: "security", issues: { totalCount: 0 } },
              ],
            },
          },
        },
      },
      {
        data: {
          repository: {
            milestones: {
              // Past the first 100: a single-page read would miss this one.
              nodes: [{ number: 12, title: "0.3.14", issues: { totalCount: 3 } }],
            },
          },
        },
      },
    ]);
    expect(openMilestones()).toEqual([
      { number: 9, title: "0.3.13", open: true, openIssues: 8 },
      { number: 4, title: "security", open: true, openIssues: 0 },
      { number: 12, title: "0.3.14", open: true, openIssues: 3 },
    ]);
    const query = vi.mocked(ghGraphqlPages).mock.calls[0]?.[0];
    // Issues only, as `just next` reads them: REST's open_issues would count open PRs too.
    expect(query).toContain("issues(states: OPEN) { totalCount }");
    expect(query).toContain("milestones(first: 100, states: OPEN, after: $endCursor)");
    expect(query).toContain("pageInfo { hasNextPage endCursor }");
    // `gh --paginate` fills only a variable named `$endCursor`: under any other name it asks for the
    // first page again, forever, so the declaration must keep that exact name.
    expect(query).toContain("$endCursor: String");
  });

  it("returns no milestones when GitHub's page holds none", () => {
    vi.mocked(ghGraphqlPages).mockReturnValue([{ data: { repository: { milestones: { nodes: [] } } } }]);
    expect(openMilestones()).toEqual([]);
  });
});

describe("findMilestone", () => {
  const milestones = [
    { number: 1, title: "2" },
    { number: 2, title: "0.3.13" },
  ];

  it("finds a milestone by its title", () => {
    expect(findMilestone(milestones, "0.3.13")).toEqual({ number: 2, title: "0.3.13" });
  });

  it("finds a milestone by its number when no title matches", () => {
    expect(findMilestone(milestones, "2")).toEqual({ number: 1, title: "2" });
    expect(findMilestone(milestones, "1")).toEqual({ number: 1, title: "2" });
  });

  it("returns undefined for a title or number no milestone has", () => {
    expect(findMilestone(milestones, "0.3.14")).toBeUndefined();
    expect(findMilestone(milestones, "9")).toBeUndefined();
  });
});

describe("milestoneBranchExists", () => {
  it("is true when the branch ref is on GitHub, and false when it is not", () => {
    vi.mocked(git).mockReturnValue("abc123\trefs/heads/milestone/0.3.13");
    expect(milestoneBranchExists("0.3.13")).toBe(true);
    expect(git).toHaveBeenCalledExactlyOnceWith("ls-remote", "origin", "refs/heads/milestone/0.3.13");
    vi.mocked(git).mockReturnValue("");
    expect(milestoneBranchExists("0.3.13")).toBe(false);
  });

  it("throws when git can't ask, so a caller doesn't read a missing branch", () => {
    vi.mocked(git).mockImplementation(() => {
      throw new Error("no network");
    });
    expect(() => milestoneBranchExists("0.3.13")).toThrow("no network");
  });
});
