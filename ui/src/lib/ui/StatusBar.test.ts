import { fireEvent, render, screen } from "@testing-library/svelte";
import { afterEach, describe, expect, it, vi } from "vitest";
import { openLink } from "$lib/state/browser";
import { HOUR_POINTS, OCTOCAT_ONLINE, statusOf } from "$lib/testing/fixtures";
import { measureHeight } from "$lib/testing/helpers";
import { RING_CIRCUMFERENCE } from "./refresh-countdown";
import { stampOf } from "./time";
import StatusBar from "./StatusBar.svelte";

vi.mock("$lib/state/browser", () => ({ openLink: vi.fn() }));

const bar = () => screen.getByRole("status");
const barRow = () => bar().parentElement;

describe("StatusBar's last sync", () => {
  const online = OCTOCAT_ONLINE;
  const repository = "python/cpython";

  afterEach(() => {
    vi.useRealTimers();
  });

  it("shows nothing before the core has a Repository open", () => {
    render(StatusBar, { status: online });
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("offers Refresh after a sync, outside the live region, without a relative age", () => {
    vi.useFakeTimers({ now: new Date("2026-11-05T12:02:00Z") });
    const lastSync = { repository, at: "2026-11-05T12:00:00Z" };
    render(StatusBar, { status: online, lastSync });
    const button = screen.getByRole("button");
    expect(button.textContent).toBe("Refresh");
    expect(button.textContent).not.toMatch(/Synced|just now|min ago/);
    expect(bar().textContent).not.toContain("Refresh");
    expect(button.parentElement).toBe(bar().parentElement);
  });

  it("gives the last sync's date and time in a tooltip", () => {
    vi.useFakeTimers({ now: new Date("2026-11-05T12:02:00Z") });
    const lastSync = { repository, at: "2026-11-05T12:00:00Z" };
    render(StatusBar, { status: online, lastSync });

    expect(screen.getByRole("button").getAttribute("title")).toBe(`Last synced ${stampOf(lastSync.at)}`);
  });

  it("stops its clock when it goes", () => {
    vi.useFakeTimers();
    const startedAt = performance.now();
    const { unmount } = render(StatusBar, {
      status: online,
      lastSync: { repository, at: "2026-11-05T12:00:00Z" },
      refreshSchedule: {
        repository,
        state: { kind: "scheduled", startedAt, dueAt: startedAt + 180_000 },
      },
    });
    unmount();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("refreshes at a click", async () => {
    const onrefresh = vi.fn();
    render(StatusBar, { status: online, lastSync: { repository, at: null }, onrefresh });
    await fireEvent.click(screen.getByRole("button", { name: "Not synced yet" }));
    expect(onrefresh).toHaveBeenCalledOnce();
  });

  it("has nothing to do at a click unless the page says", async () => {
    render(StatusBar, { status: online, lastSync: { repository, at: null } });
    await fireEvent.click(screen.getByRole("button"));
    expect(screen.getByRole("button")).toBeTruthy();
  });

  it("stays out of the way when the settings hide the bar", () => {
    render(StatusBar, { status: online, lastSync: { repository, at: null }, visible: false });
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("stays beside Offline, tinted like the bar", () => {
    render(StatusBar, { status: statusOf({ state: "offline" }), lastSync: { repository, at: null } });
    expect(screen.getByRole("button").parentElement?.classList.contains("offline")).toBe(true);
  });
});

describe("StatusBar", () => {
  it("shows who is signed in", () => {
    render(StatusBar, { status: OCTOCAT_ONLINE });
    expect(bar().textContent).toContain("octocat");
    expect(barRow()?.classList.contains("offline")).toBe(false);
  });

  it("says offline and tints the bar", () => {
    render(StatusBar, { status: statusOf({ state: "offline" }) });
    expect(bar().textContent?.trim()).toBe("Offline");
    expect(barRow()?.classList.contains("offline")).toBe(true);
  });

  it("says the open Repository is Read-only after who is signed in", () => {
    render(StatusBar, { status: OCTOCAT_ONLINE, readOnly: true });
    expect(bar().textContent?.trim()).toBe("octocat · Read-only");
    expect(barRow()?.classList.contains("offline")).toBe(false);
  });

  it("says Read-only apart from Offline", () => {
    render(StatusBar, { status: statusOf({ state: "offline_as", last_login: "octocat" }), readOnly: true });
    expect(bar().textContent?.trim()).toBe("octocat · Offline · Read-only");
  });

  it("says Read-only after the account and before a problem, but not on an unread status or a hidden bar", () => {
    const problem = { kind: "internal", message: "Tsugiki can't write to its database." } as const;
    const { unmount } = render(StatusBar, { status: { ...OCTOCAT_ONLINE, problem }, readOnly: true });
    expect(bar().textContent?.trim()).toBe("octocat · Read-only · Tsugiki can't write to its database.");
    unmount();
    const unread = render(StatusBar, { status: undefined, error: "no core", readOnly: true });
    expect(bar().textContent?.trim()).toBe("Tsugiki can't read its status: no core");
    unread.unmount();
    render(StatusBar, { status: OCTOCAT_ONLINE, readOnly: true, visible: false });
    expect(bar().textContent?.trim()).toBe("");
  });

  // GitHub answered, so nothing is still connecting, though the answer didn't say who is signed in.
  it("shows who it was last time, or nobody, when GitHub's answer didn't say who is signed in", () => {
    const problem = { kind: "internal", message: "GitHub's answer can't be read." } as const;
    const { unmount } = render(StatusBar, {
      status: statusOf({ state: "unconfirmed_as", last_login: "octocat" }, problem),
    });
    expect(bar().textContent?.trim()).toBe("octocat · GitHub's answer can't be read.");
    unmount();
    render(StatusBar, { status: statusOf({ state: "unconfirmed" }, problem) });
    expect(bar().textContent?.trim()).toBe("GitHub's answer can't be read.");
  });

  // Nothing will connect, so the problem says why alone, as it did before the account had a part (#1070).
  it("shows only the problem once Tsugiki stops asking GitHub, and no Try again", () => {
    const problem = { kind: "internal", message: "Tsugiki stopped checking GitHub." } as const;
    render(StatusBar, { status: statusOf({ state: "stopped" }, problem), readOnly: true });
    expect(bar().textContent?.trim()).toBe("Tsugiki stopped checking GitHub.");
    expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
    expect(barRow()?.classList.contains("offline")).toBe(false);
  });

  it("shows who it was last time while it connects", () => {
    render(StatusBar, { status: statusOf({ state: "connecting_as", last_login: "octocat" }) });
    expect(bar().textContent?.trim()).toBe("octocat · Connecting…");
    expect(barRow()?.classList.contains("offline")).toBe(false);
  });

  it("shows who it was last time while offline, and tints the bar", () => {
    render(StatusBar, { status: statusOf({ state: "offline_as", last_login: "octocat" }) });
    expect(bar().textContent?.trim()).toBe("octocat · Offline");
    expect(barRow()?.classList.contains("offline")).toBe(true);
  });

  it("shows a refused token in the core's words, in place of who is signed in", () => {
    render(StatusBar, { status: statusOf({ state: "refused", message: "Run `gh auth login`." }) });
    expect(bar().textContent?.trim()).toBe("Run `gh auth login`.");
  });

  it("shows a problem after who is signed in, in the core's words", () => {
    const problem = { kind: "internal", message: "Tsugiki can't write to its database." } as const;
    render(StatusBar, { status: { ...OCTOCAT_ONLINE, problem } });
    expect(bar().textContent?.trim()).toBe("octocat · Tsugiki can't write to its database.");
  });

  it("leaves out a problem it can't know is current when it can't read the status", () => {
    const problem = { kind: "internal", message: "Tsugiki can't write to its database." } as const;
    render(StatusBar, { status: { ...OCTOCAT_ONLINE, problem }, error: "Error: no IPC" });
    expect(bar().textContent?.trim()).toBe("Tsugiki can't read its status: Error: no IPC");
  });

  it("waits while the core is connecting", () => {
    render(StatusBar, { status: statusOf({ state: "connecting" }) });
    expect(bar().textContent).toContain("Connecting…");
  });

  it("waits until the core has answered", () => {
    render(StatusBar, { status: undefined });
    expect(bar().textContent).toContain("Connecting…");
  });

  it("says when it can't read the status", () => {
    render(StatusBar, { status: undefined, error: "Error: no IPC" });
    expect(bar().textContent).toContain("Tsugiki can't read its status: Error: no IPC");
  });

  describe("when the settings hide it", () => {
    const online = OCTOCAT_ONLINE;

    // It stays in the page, empty: screen readers only announce changes in a live region that already exists.
    const expectEmpty = () => {
      expect(bar().textContent?.trim()).toBe("");
      expect(bar().classList.contains("empty")).toBe(true);
    };

    it("is empty while all is well", () => {
      render(StatusBar, { status: online, visible: false });
      expectEmpty();
    });

    it("stays empty while connecting", () => {
      render(StatusBar, { status: statusOf({ state: "connecting" }), visible: false });
      expectEmpty();
    });

    it("isn't empty when it has something to say", () => {
      render(StatusBar, { status: statusOf({ state: "offline" }), visible: false });
      expect(bar().classList.contains("empty")).toBe(false);
    });

    it("comes back to say Tsugiki is offline", () => {
      render(StatusBar, { status: statusOf({ state: "offline" }), visible: false });
      expect(bar().textContent?.trim()).toBe("Offline");
    });

    it("comes back to say who it was last time while offline", () => {
      render(StatusBar, { status: statusOf({ state: "offline_as", last_login: "octocat" }), visible: false });
      expect(bar().textContent?.trim()).toBe("octocat · Offline");
    });

    // A Refresh while offline would otherwise empty the bar until GitHub answers or the ask fails.
    it("stays while it asks GitHub again after being offline", () => {
      render(StatusBar, { status: statusOf({ state: "reconnecting" }), visible: false });
      expect(bar().textContent?.trim()).toBe("Connecting…");
    });

    it("stays with who it was last time while it asks again after being offline", () => {
      render(StatusBar, {
        status: statusOf({ state: "reconnecting_as", last_login: "octocat" }),
        visible: false,
      });
      expect(bar().textContent?.trim()).toBe("octocat · Connecting…");
      expect(barRow()?.classList.contains("offline")).toBe(false);
    });

    it("comes back for a problem alone, as who is signed in tells nothing new", () => {
      const problem = { kind: "internal", message: "Tsugiki can't write to its database." } as const;
      render(StatusBar, { status: { ...OCTOCAT_ONLINE, problem }, readOnly: true, visible: false });
      expect(bar().textContent?.trim()).toBe("Tsugiki can't write to its database.");
    });

    it.each([
      ["a refused token", statusOf({ state: "refused", message: "Run `gh auth login`." })],
      ["no token", statusOf({ state: "no_token", message: "Run `gh auth login`." })],
    ])("comes back for %s, which stops Tsugiki reading", (_, status) => {
      render(StatusBar, { status, visible: false });
      expect(bar().textContent?.trim()).toBe("Run `gh auth login`.");
    });

    it("comes back for a token's problem alone, with no Read-only after it", () => {
      const status = statusOf({ state: "no_token", message: "Run `gh auth login`." });
      render(StatusBar, { status, readOnly: true, visible: false });
      expect(bar().textContent?.trim()).toBe("Run `gh auth login`.");
    });

    it("comes back when it can't read the status", () => {
      render(StatusBar, { status: undefined, error: "Error: no IPC", visible: false });
      expect(bar().textContent).toContain("Tsugiki can't read its status");
    });

    it("comes back with only what is wrong with the settings files", () => {
      render(StatusBar, { status: online, visible: false, problems: ["settings.toml, line 3: bad"] });
      expect(bar().textContent?.trim()).toBe("settings.toml, line 3: bad");
    });
  });

  describe("what is wrong with the settings files", () => {
    it("shows beside the status", () => {
      const status = OCTOCAT_ONLINE;
      render(StatusBar, { status, problems: ["settings.toml, line 3: bad"] });
      expect(bar().textContent?.trim()).toBe("octocat · settings.toml, line 3: bad");
    });

    it("lists each file's problem", () => {
      const status = statusOf({ state: "offline" });
      render(StatusBar, { status, problems: ["machine.toml, line 1: bad", "settings.toml, line 3: bad"] });
      expect(bar().textContent?.trim()).toBe(
        "Offline · machine.toml, line 1: bad · settings.toml, line 3: bad",
      );
    });
  });
});

describe("StatusBar's line for a mirror that waits for an answer", () => {
  const online = OCTOCAT_ONLINE;
  const line = () => screen.getByRole("button", { name: "python/cpython's mirror waits for your answer" });

  it("says so in the live region, even when the settings hide the bar, and offers no answers", async () => {
    render(StatusBar, { status: online, mirrorQuestion: "python/cpython", visible: false });
    expect(bar().textContent?.trim()).toBe("python/cpython's mirror waits for your answer");
    expect(bar().contains(line())).toBe(true);
    expect(screen.getAllByRole("button")).toEqual([line()]);
    // With nobody to ask the question, a click does nothing.
    await fireEvent.click(line());
    expect(line()).toBeTruthy();
  });

  it("follows the status and the problems", () => {
    render(StatusBar, {
      status: online,
      problems: ["settings.toml is broken"],
      mirrorQuestion: "python/cpython",
    });
    expect(bar().textContent?.replaceAll(/\s+/g, " ").trim()).toBe(
      "octocat · settings.toml is broken · python/cpython's mirror waits for your answer",
    );
  });

  it("asks the question at a click", async () => {
    const onquestion = vi.fn();
    render(StatusBar, { status: online, mirrorQuestion: "python/cpython", onquestion });
    await fireEvent.click(line());
    expect(onquestion).toHaveBeenCalledWith("python/cpython");
  });

  it("says nothing while no mirror waits", () => {
    render(StatusBar, { status: online });
    expect(bar().textContent).not.toContain("waits");
  });
});

describe("StatusBar's Try again after a read that found no token", () => {
  const noToken = statusOf({ state: "no_token", message: "Install `gh` or run `gh auth login`." });
  const internal = { kind: "internal", message: "Tsugiki can't write to its database." } as const;
  const tryAgain = () => screen.queryByRole("button", { name: "Try again" });

  it("sits after the status, outside the live region, and sends a Refresh at a click", async () => {
    const onrefresh = vi.fn();
    render(StatusBar, { status: noToken, onrefresh });
    expect(bar().textContent?.trim()).toBe("Install `gh` or run `gh auth login`.");
    const button = screen.getByRole("button", { name: "Try again" });
    expect(bar().nextElementSibling).toBe(button);
    await fireEvent.click(button);
    expect(onrefresh).toHaveBeenCalledOnce();
  });

  it("shows with no Repository open, and when the settings hide the bar, as the account does", () => {
    render(StatusBar, { status: noToken, lastSync: null, visible: false });
    expect(screen.getAllByRole("button")).toEqual([tryAgain()]);
  });

  // A failed store write while Tsugiki waits for a token hid the account, and Try again with it (#1062).
  it("stays when a problem shows after the account", () => {
    render(StatusBar, { status: { ...noToken, problem: internal }, readOnly: true });
    expect(bar().textContent?.trim()).toBe(
      "Install `gh` or run `gh auth login`. · Read-only · Tsugiki can't write to its database.",
    );
    expect(bar().nextElementSibling).toBe(screen.getByRole("button", { name: "Try again" }));
  });

  it("shows beside no other account or problem, a refused token included", () => {
    const refused = statusOf({ state: "refused", message: "GitHub refused the token." });
    const { unmount } = render(StatusBar, { status: refused });
    expect(tryAgain()).toBeNull();
    unmount();
    render(StatusBar, { status: { ...OCTOCAT_ONLINE, problem: internal } });
    expect(tryAgain()).toBeNull();
  });

  it("goes while the read is out, as the core then says Connecting…", () => {
    render(StatusBar, { status: statusOf({ state: "connecting" }) });
    expect(tryAgain()).toBeNull();
  });

  it("goes with the problem when the status can't be read", () => {
    render(StatusBar, { status: noToken, error: "Error: no IPC" });
    expect(tryAgain()).toBeNull();
  });
});

describe("StatusBar's word on the mirror", () => {
  const online = OCTOCAT_ONLINE;
  const short = {
    kind: "disk_short",
    repository: "python/cpython",
    folder: "D:\\Tsugiki",
    needed_mb: 6144,
    free_mb: 1024,
  } as const;

  afterEach(() => {
    vi.resetAllMocks();
  });

  it("says nothing and offers nothing while a mirror can be made", () => {
    render(StatusBar, { status: online });
    expect(bar().textContent?.trim()).toBe("octocat");
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("says what's short in the live region, and offers Check again outside it", async () => {
    const oncheckagain = vi.fn();
    render(StatusBar, { status: online, mirrorProblem: short, oncheckagain });
    expect(bar().textContent).toContain("No room to clone python/cpython: it needs 6.0 GB");
    expect(screen.queryByRole("button", { name: "Get git" })).toBeNull();
    await fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    expect(oncheckagain).toHaveBeenCalledOnce();
  });

  it("has nothing to do at Check again unless the page says", async () => {
    render(StatusBar, { status: online, mirrorProblem: short });
    await fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    expect(screen.getByRole("button", { name: "Check again" })).toBeTruthy();
  });

  it("comes back when the settings hide it, since nothing else says", () => {
    render(StatusBar, { status: online, mirrorProblem: short, visible: false });
    expect(bar().textContent?.trim()).toMatch(/^No room to clone/);
    expect(screen.getByRole("button", { name: "Check again" })).toBeTruthy();
  });

  it.each([{ kind: "no_git" }, { kind: "old_git", version: "git version 2.25.1" }] as const)(
    "opens git's downloads in the browser for %o",
    async (mirrorProblem) => {
      vi.mocked(openLink).mockResolvedValue(undefined);
      render(StatusBar, { status: online, mirrorProblem });
      await fireEvent.click(screen.getByRole("button", { name: "Get git" }));
      expect(openLink).toHaveBeenCalledWith("https://git-scm.com/downloads");
      expect(bar().textContent).toContain("git 2.30 or newer");
    },
  );

  it("says when the browser didn't open", async () => {
    vi.mocked(openLink).mockResolvedValue("Error: no browser");
    render(StatusBar, { status: online, mirrorProblem: { kind: "no_git" } });
    await fireEvent.click(screen.getByRole("button", { name: "Get git" }));
    expect(bar().textContent).toContain("can't find git · Error: no browser");
  });

  it("drops the browser's problem once git is found", async () => {
    vi.mocked(openLink).mockResolvedValue("Error: no browser");
    const { rerender } = render(StatusBar, { status: online, mirrorProblem: { kind: "no_git" } });
    await fireEvent.click(screen.getByRole("button", { name: "Get git" }));
    await rerender({ mirrorProblem: null });
    expect(bar().textContent?.trim()).toBe("octocat");
  });
});

describe("StatusBar's new version", () => {
  const online = OCTOCAT_ONLINE;
  const newVersion = {
    version: "0.3.0",
    page: "https://github.com/tsugiki/tsugiki/releases/tag/v0.3.0",
  };
  const release = () => screen.getByRole("button", { name: "Tsugiki 0.3.0 is out" });

  it("says nothing until a check finds one", () => {
    render(StatusBar, { status: online });
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("opens the release page in the browser at a click", async () => {
    vi.mocked(openLink).mockResolvedValue(undefined);
    render(StatusBar, { status: online, newVersion });
    await fireEvent.click(release());
    expect(openLink).toHaveBeenCalledWith(newVersion.page);
    expect(bar().textContent?.trim()).toBe("octocat");
  });

  it("says when the browser didn't open", async () => {
    vi.mocked(openLink).mockResolvedValue("Error: no browser");
    render(StatusBar, { status: online, newVersion });
    await fireEvent.click(release());
    expect(bar().textContent).toContain("octocat · Error: no browser");
  });

  it("drops the browser's problem when the bar hides the button", async () => {
    vi.mocked(openLink).mockResolvedValue("Error: no browser");
    const { rerender } = render(StatusBar, { status: online, newVersion });
    await fireEvent.click(release());
    await rerender({ visible: false });
    expect(bar().textContent?.trim()).toBe("");
  });

  it("hides with the bar", () => {
    render(StatusBar, { status: online, newVersion, visible: false });
    expect(screen.queryByRole("button")).toBeNull();
  });
});

describe("StatusBar's sync under way", () => {
  const online = OCTOCAT_ONLINE;
  const repository = "python/cpython";
  const lastSync = { repository, at: null };
  type Load = { issues_read: number; issues_total: number | null; prs_fetched: number; prs_known: number };
  const activity = (
    part: "your_work" | "window" | "trees" | "older_open" | "refresh",
    pages = 12,
    load: Load | null = null,
  ) => ({
    open: { repository, part, pages, load, elapsed: null, estimate: null },
    paused_until: null,
    elsewhere: [] as string[],
  });

  it.each([
    ["your_work", "Syncing your work · 12 pages"],
    ["window", "Syncing recent items · 12 pages"],
    ["trees", "Syncing Issue trees · 12 pages"],
    ["older_open", "Syncing older open items · 12 pages"],
  ] as const)("says the part %s and the pages, outside the live region", (part, words) => {
    render(StatusBar, { status: online, lastSync, syncActivity: activity(part) });
    expect(screen.getByRole("button").textContent).toBe(words);
    expect(bar().textContent).not.toContain("Syncing");
  });

  it("counts no pages for the tree of an Issue the user opened", () => {
    render(StatusBar, { status: online, lastSync, syncActivity: activity("trees", 0) });
    expect(screen.getByRole("button").textContent).toBe("Syncing Issue trees");
  });

  it("says how far the queue has got, and that more PRs may come", () => {
    const load = { issues_read: 450, issues_total: 1446, prs_fetched: 900, prs_known: 2100 };
    render(StatusBar, { status: online, lastSync, syncActivity: activity("window", 12, load) });
    expect(screen.getByRole("button").textContent).toBe(
      "Syncing recent items · Issues 450 of 1446 · PRs 900 of 2100 so far",
    );
  });

  it("leaves out the total of Issues until GitHub has said it", () => {
    const load = { issues_read: 0, issues_total: null, prs_fetched: 12, prs_known: 40 };
    render(StatusBar, { status: online, lastSync, syncActivity: activity("trees", 12, load) });
    expect(screen.getByRole("button").textContent).toBe(
      "Syncing Issue trees · Issues 0 · PRs 12 of 40 so far",
    );
  });

  it("counts one page as one", () => {
    render(StatusBar, { status: online, lastSync, syncActivity: activity("window", 1) });
    expect(screen.getByRole("button").textContent).toBe("Syncing recent items · 1 page");
  });

  it("keeps the open Repository's sync time while another Repository syncs, and names it", () => {
    const other = { open: null, paused_until: null, elsewhere: ["python/peps"] };
    render(StatusBar, { status: online, lastSync, syncActivity: other });
    expect(screen.getByRole("button").textContent).toBe("Not synced yet · python/peps syncing");
    expect(bar().textContent).not.toContain("python/peps");
  });

  it("names the other Repository syncing beside the open one's sync", () => {
    const both = { ...activity("window"), elsewhere: ["python/peps"] };
    render(StatusBar, { status: online, lastSync, syncActivity: both });
    expect(screen.getByRole("button").textContent).toBe(
      "Syncing recent items · 12 pages · python/peps syncing",
    );
  });

  it("says nothing of a refresh", () => {
    render(StatusBar, { status: online, lastSync, syncActivity: activity("refresh") });
    expect(screen.getByRole("button").textContent).toBe("Not synced yet");
  });

  it("says in the live region when a sync waits for GitHub's points, even a refresh", () => {
    const pausedUntil = "2026-11-05T14:30:00Z";
    const time = new Date(pausedUntil).toLocaleTimeString([], {
      hour: "2-digit",
      minute: "2-digit",
    });
    render(StatusBar, {
      status: online,
      lastSync,
      syncActivity: { ...activity("refresh"), paused_until: pausedUntil },
    });
    expect(bar().textContent).toContain(`Sync paused until ${time}: GitHub's rate limit is low`);
  });

  it("says when GitHub's points come back with no sync to pause, and the sync's words over it", async () => {
    const back = "2026-11-05T14:30:00Z";
    const time = new Date(back).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    const { rerender } = render(StatusBar, { status: online, lastSync, pointsBack: { at: back } });
    expect(bar().textContent).toContain(`GitHub's rate limit is low. Tsugiki can ask it again at ${time}`);

    await rerender({ syncActivity: { ...activity("refresh"), paused_until: back } });
    expect(bar().textContent).toContain(`Sync paused until ${time}`);
    expect(bar().textContent).not.toContain("Tsugiki can ask it again");
  });

  it("shows the wait beside the file's problems, and when the bar is hidden", () => {
    render(StatusBar, {
      status: online,
      visible: false,
      problems: ["settings.toml has an error"],
      syncActivity: { ...activity("window"), paused_until: "2026-11-05T14:30:00Z" },
    });
    expect(bar().textContent).toContain("settings.toml has an error · Sync paused until");
  });

  it("shows the foreground sync's progress instead of the Refresh fallback after a sync", () => {
    render(StatusBar, {
      status: online,
      lastSync: { repository, at: "2026-11-05T12:00:00Z" },
      syncActivity: activity("window"),
    });
    expect(screen.getByRole("button").textContent).toBe("Syncing recent items · 12 pages");
  });

  it("shows a mirror's clone beside the fallback Refresh, outside the live region", () => {
    const cloning = { repository, progress: { stage: "receiving", percent: 42 } } as const;
    const lastSynced = { repository, at: "2026-11-05T12:00:00Z" };
    render(StatusBar, { status: online, lastSync: lastSynced, cloning });
    expect(screen.getByRole("button").textContent).toBe("Refresh · Cloning python/cpython 42%");
    expect(bar().textContent).not.toContain("Cloning");
  });

  it("says a clone waits for the network while none is under way", () => {
    const offline = statusOf({ state: "offline" });
    const mirrorStates = [
      { repository: "python/peps", state: { state: "ready" } },
      { repository, state: { state: "offline" } },
    ] as const;
    render(StatusBar, { status: offline, lastSync, mirrorStates: [...mirrorStates] });
    expect(screen.getByRole("button").textContent).toBe(
      "Not synced yet · Cloning python/cpython starts once GitHub answers",
    );
  });

  it("puts a clone before the other Repositories syncing", () => {
    const cloning = { repository: "python/peps", progress: { stage: "starting" } } as const;
    const other = { open: null, paused_until: null, elsewhere: ["python/peps"] };
    render(StatusBar, { status: online, lastSync, syncActivity: other, cloning });
    expect(screen.getByRole("button").textContent).toBe(
      "Not synced yet · Cloning python/peps · python/peps syncing",
    );
  });
});

describe("StatusBar's chord", () => {
  const online = OCTOCAT_ONLINE;

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("shows the first key on the right while Tsugiki waits for the second", () => {
    vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
    render(StatusBar, { status: online, chord: "ctrl+k" });
    const chord = screen.getByText("Ctrl+K");
    expect(bar().contains(chord)).toBe(false);
    expect(chord.parentElement).toBe(bar().parentElement);
  });

  it("names Cmd on macOS", () => {
    vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
    render(StatusBar, { status: online, chord: "ctrl+k" });
    expect(screen.getByText("Cmd+K")).toBeTruthy();
  });

  it("goes with the bar", () => {
    vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
    render(StatusBar, { status: online, chord: "ctrl+k", visible: false });
    expect(screen.queryByText("Ctrl+K")).toBeNull();
  });
});

describe("StatusBar's points", () => {
  const online = OCTOCAT_ONLINE;
  const hourPoints = HOUR_POINTS;
  const time = (at: string) => new Date(at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  const words = `1,240 points left · resets ${time(hourPoints.resets_at)}`;
  const tip =
    "This hour: 3,760 of 5,000 points used. Tsugiki spent 3,610 of them; other tools using your token spent the rest.";
  const shown = () => screen.getByText(words);
  const read = () => screen.getByText(`${words} · ${tip}`);
  const part = (): HTMLElement => {
    const parent = shown().parentElement;
    if (parent === null) throw new Error("the points' words sit in no part");
    return parent;
  };

  it("shows nothing before GitHub's first answer says", () => {
    render(StatusBar, { status: online });
    expect(screen.queryByText(/points left/)).toBeNull();
  });

  it("shows the points left and the reset on the right, outside the live region", () => {
    render(StatusBar, { status: online, hourPoints });
    expect(shown()).toBeTruthy();
    expect(bar().contains(part())).toBe(false);
    expect(part().parentElement).toBe(bar().parentElement);
  });

  it("says in its tooltip what Tsugiki spent and what other tools did", () => {
    render(StatusBar, { status: online, hourPoints });
    expect(shown().title).toBe(tip);
  });

  it("gives a screen reader the words and the tooltip once, from a copy of their own", () => {
    render(StatusBar, { status: online, hourPoints });
    expect(read().parentElement).toBe(part());
    expect(shown().getAttribute("aria-hidden")).toBe("true");
    expect(part().title).toBe("");
    expect([...part().querySelectorAll("[title]")]).toEqual([shown()]);
  });

  it("goes when the core says the hour has reset", async () => {
    const { rerender } = render(StatusBar, { status: online, hourPoints });
    await rerender({ status: online, hourPoints: null });
    expect(screen.queryByText(/points left/)).toBeNull();
  });

  it("updates with each answer", async () => {
    const { rerender } = render(StatusBar, { status: online, hourPoints });
    await rerender({
      status: online,
      hourPoints: { ...hourPoints, used: 3770, remaining: 1230, spent: 3620 },
    });
    expect(screen.getByText(/^1,230 points left · resets [^·]*$/)).toBeTruthy();
  });

  it("goes with the bar", () => {
    render(StatusBar, { status: online, hourPoints, visible: false });
    expect(screen.queryByText(/points left/)).toBeNull();
  });
});

describe("StatusBar's request in flight", () => {
  const online = OCTOCAT_ONLINE;
  const went = "2026-11-22T10:00:00Z";
  const refresh = { asked: { kind: "refresh", repository: "some-maintainer/gcmon" }, since: went } as const;
  const waiting = () => screen.queryByTitle(/^Waiting for GitHub/);

  afterEach(() => {
    vi.useRealTimers();
  });

  it("stays hidden while GitHub answers within 3 s", async () => {
    vi.useFakeTimers({ now: new Date(went) });
    const { rerender } = render(StatusBar, { status: online, inFlight: refresh });
    await vi.advanceTimersByTimeAsync(2999);
    expect(waiting()).toBeNull();
    await rerender({ status: online, inFlight: null });
    await vi.advanceTimersByTimeAsync(5000);
    expect(waiting()).toBeNull();
  });

  it("shows what Tsugiki asked once GitHub takes 3 s, outside the live region", async () => {
    vi.useFakeTimers({ now: new Date(went) });
    render(StatusBar, { status: online, inFlight: refresh });
    await vi.advanceTimersByTimeAsync(3000);
    expect(waiting()?.textContent).toBe("Waiting for GitHub: refresh of some-maintainer/gcmon, 3 s");
    expect(bar().textContent).not.toContain("Waiting");
  });

  it("counts up each second from when the request went", async () => {
    vi.useFakeTimers({ now: new Date("2026-11-22T10:00:04.500Z") });
    render(StatusBar, { status: online, inFlight: refresh });
    expect(waiting()?.textContent).toMatch(/, 4 s$/);
    await vi.advanceTimersByTimeAsync(499);
    expect(waiting()?.textContent).toMatch(/, 4 s$/);
    await vi.advanceTimersByTimeAsync(1);
    expect(waiting()?.textContent).toMatch(/, 5 s$/);
    await vi.advanceTimersByTimeAsync(1000);
    expect(waiting()?.textContent).toMatch(/, 6 s$/);
  });

  it("names each kind of request", async () => {
    vi.useFakeTimers({ now: new Date("2026-11-22T10:00:04Z") });
    const repository = "python/cpython";
    const asked = [
      [{ kind: "status" }, "status check"],
      [{ kind: "refresh", repository }, "refresh of python/cpython"],
      [{ kind: "sync", repository }, "sync of python/cpython"],
      [{ kind: "read", repository, number: 7 }, "read of python/cpython#7"],
      [{ kind: "comment", repository, number: 7 }, "comment on python/cpython#7"],
      [{ kind: "close", repository, number: 7 }, "close of python/cpython#7"],
      [{ kind: "thread", repository, number: 7 }, "thread change on python/cpython#7"],
      [{ kind: "submit", repository, number: 7 }, "Submit of python/cpython#7"],
      [{ kind: "discard", repository, number: 7 }, "Discard of python/cpython#7"],
      [{ kind: "viewed", repository, number: 7 }, "Viewed change on python/cpython#7"],
      [{ kind: "fetch", repository, number: 8 }, "fetch of python/cpython#8"],
      [{ kind: "search", repository }, "search of python/cpython"],
      [{ kind: "check", repository }, "check of python/cpython"],
      [{ kind: "size", repository }, "size of python/cpython"],
      [{ kind: "visibility", repository }, "visibility of python/cpython"],
    ] as const;
    const { rerender } = render(StatusBar, { status: online });
    for (const [kind, words] of asked) {
      await rerender({ status: online, inFlight: { asked: kind, since: went } });
      expect(waiting()?.textContent).toBe(`Waiting for GitHub: ${words}, 4 s`);
    }
  });

  it("says when Tsugiki waits for gh to give the token", () => {
    vi.useFakeTimers({ now: new Date("2026-11-22T10:00:04Z") });
    render(StatusBar, {
      status: statusOf({ state: "connecting" }),
      inFlight: { asked: { kind: "token" }, since: went },
    });
    expect(screen.queryByTitle(/^Waiting for gh/)?.textContent).toBe("Waiting for gh to give the token, 4 s");
  });

  it("shows its whole text in its tooltip", () => {
    vi.useFakeTimers({ now: new Date("2026-11-22T10:00:04Z") });
    render(StatusBar, { status: online, inFlight: refresh });
    expect(waiting()?.title).toBe("Waiting for GitHub: refresh of some-maintainer/gcmon, 4 s");
  });

  it("goes once the request answers or fails", async () => {
    vi.useFakeTimers({ now: new Date("2026-11-22T10:00:04Z") });
    const { rerender } = render(StatusBar, { status: online, inFlight: refresh });
    await rerender({ status: statusOf({ state: "offline" }), inFlight: null });
    expect(waiting()).toBeNull();
    expect(bar().textContent).toContain("Offline");
  });

  it("starts its count again for the next request", async () => {
    vi.useFakeTimers({ now: new Date("2026-11-22T10:00:04Z") });
    const { rerender } = render(StatusBar, { status: online, inFlight: refresh });
    const next = { asked: { kind: "status" }, since: "2026-11-22T10:00:04Z" } as const;
    await rerender({ status: online, inFlight: next });
    expect(waiting()).toBeNull();
    await vi.advanceTimersByTimeAsync(3000);
    expect(waiting()?.textContent).toBe("Waiting for GitHub: status check, 3 s");
  });

  it("goes with the bar", () => {
    vi.useFakeTimers({ now: new Date("2026-11-22T10:00:04Z") });
    render(StatusBar, { status: online, inFlight: refresh, visible: false });
    expect(waiting()).toBeNull();
  });

  it("keeps the seconds apart from the subject, which alone can end in an ellipsis", () => {
    vi.useFakeTimers({ now: new Date("2026-11-22T10:00:04Z") });
    render(StatusBar, { status: online, inFlight: refresh });
    const [asking, waited] = [...(waiting()?.children ?? [])];
    expect(asking?.textContent).toBe("Waiting for GitHub: refresh of some-maintainer/gcmon");
    expect(waited?.textContent).toBe(", 4 s");
  });

  it("sets no timer on a hidden bar, and ticks first at the request's third second", async () => {
    vi.useFakeTimers({ now: new Date(went) });
    const { rerender } = render(StatusBar, { status: online, visible: false });
    const idle = vi.getTimerCount();
    await rerender({ status: online, visible: false, inFlight: refresh });
    expect(vi.getTimerCount()).toBe(idle);
    await rerender({ status: online, visible: true, inFlight: refresh });
    expect(vi.getTimerCount()).toBe(idle + 1);
    await vi.advanceTimersToNextTimerAsync();
    expect(Date.now() - Date.parse(went)).toBe(3000);
    expect(waiting()?.textContent).toBe("Waiting for GitHub: refresh of some-maintainer/gcmon, 3 s");
  });
});

describe("its drawn height", () => {
  it("tells the window the height it draws at, so the action panel sits above it (#1072)", () => {
    measureHeight(24);
    const onheight = vi.fn();
    render(StatusBar, { status: OCTOCAT_ONLINE, onheight });

    expect(onheight).toHaveBeenLastCalledWith(24);
  });
});

describe("StatusBar's automatic refresh countdown", () => {
  const online = OCTOCAT_ONLINE;
  const repository = "python/cpython";
  const syncedAt = "2026-11-05T12:00:00Z";
  const lastSync = { repository, at: syncedAt };
  const scheduled = (elapsedMs = 0, intervalMs = 180_000) => {
    const startedAt = performance.now() - elapsedMs;
    return {
      repository,
      state: { kind: "scheduled", startedAt, dueAt: startedAt + intervalMs },
    } as const;
  };
  const ring = () => document.querySelector<SVGSVGElement>(".refresh-ring");
  const ringFill = () => document.querySelector<SVGCircleElement>(".ring-fill");

  afterEach(() => {
    vi.useRealTimers();
  });

  it("uses the ring as the Refresh control from start through midpoint to queued, running, and the next window", async () => {
    vi.useFakeTimers({ now: new Date("2026-11-05T12:00:00Z") });
    const onrefresh = vi.fn();
    const { rerender } = render(StatusBar, {
      status: online,
      lastSync,
      refreshSchedule: scheduled(),
      onrefresh,
    });
    const button = () => screen.getByRole("button");

    // Beginning (0% full, 3 min remaining).
    const beginning = `Last synced ${stampOf(syncedAt)} · Next automatic refresh in about 3 min`;
    expect(ring()?.getAttribute("aria-hidden")).toBe("true");
    expect(Number(ringFill()?.getAttribute("stroke-dashoffset"))).toBeCloseTo(RING_CIRCUMFERENCE);
    expect(button().getAttribute("title")).toBe(beginning);
    expect(screen.getByRole("button", { name: "Refresh", description: beginning })).toBe(button());
    expect(button().textContent).toBe("");
    expect(button().textContent).not.toMatch(/Synced|just now|min ago/);
    expect(document.querySelector(".for-screen-readers")).toBeNull();
    await fireEvent.click(button());
    expect(onrefresh).toHaveBeenCalledOnce();

    // Halfway (50% full, 1.5 min -> about 2 min remaining).
    await vi.advanceTimersByTimeAsync(90_000);
    expect(Number(ringFill()?.getAttribute("stroke-dashoffset"))).toBeCloseTo(RING_CIRCUMFERENCE * 0.5);
    const halfway = `Last synced ${stampOf(syncedAt)} · Next automatic refresh in about 2 min`;
    expect(button().getAttribute("title")).toBe(halfway);
    expect(screen.getByRole("button", { name: "Refresh", description: halfway })).toBe(button());
    expect(button().textContent).not.toMatch(/Synced|just now|min ago/);

    // One minute left -> exact tooltip wording and accessible name.
    await vi.advanceTimersByTimeAsync(30_000);
    const oneMinute = `Last synced ${stampOf(syncedAt)} · Next automatic refresh in about 1 min`;
    expect(button().getAttribute("title")).toBe(oneMinute);
    expect(screen.getByRole("button", { name: "Refresh", description: oneMinute })).toBe(button());

    // End of interval -> switches to Refresh queued instead of sticking at zero.
    await vi.advanceTimersByTimeAsync(60_000);
    expect(ring()).toBeNull();
    expect(button().textContent).toBe("Refresh queued");
    expect(button().getAttribute("title")).toBe(`Last synced ${stampOf(syncedAt)} · Refresh queued`);
    expect(screen.getByRole("button", { name: "Refresh queued" })).toBe(button());

    // Active refresh shows its status and elapsed time in place of the ring.
    const startedAt = performance.now();
    await rerender({
      status: online,
      lastSync,
      refreshSchedule: {
        repository,
        state: { kind: "running", elapsed: { priorMs: 0, sinceAt: startedAt } },
      },
    });
    expect(ring()).toBeNull();
    expect(button().textContent).toBe("Refreshing · 0 s elapsed");
    expect(button().getAttribute("title")).toBe(
      `Last synced ${stampOf(syncedAt)} · Refreshing · 0 s elapsed`,
    );

    await vi.advanceTimersByTimeAsync(8_000);
    expect(button().textContent).toBe("Refreshing · 8 s elapsed");
    expect(button().getAttribute("title")).toBe(
      `Last synced ${stampOf(syncedAt)} · Refreshing · 8 s elapsed`,
    );

    // After finishing, clears the active timer and draws from the scheduler's next window starting empty.
    await rerender({
      status: online,
      lastSync: { repository, at: "2026-11-05T12:03:08Z" },
      refreshSchedule: scheduled(),
    });
    expect(button().textContent).toBe("");
    expect(Number(ringFill()?.getAttribute("stroke-dashoffset"))).toBeCloseTo(RING_CIRCUMFERENCE);
    const next = `Last synced ${stampOf("2026-11-05T12:03:08Z")} · Next automatic refresh in about 3 min`;
    expect(button().getAttribute("title")).toBe(next);
    expect(screen.getByRole("button", { name: "Refresh", description: next })).toBe(button());
  });

  it("keeps counting on monotonic time across wall-clock jumps such as macOS sleep", async () => {
    vi.useFakeTimers({ now: new Date("2026-11-05T12:00:00Z") });
    render(StatusBar, {
      status: online,
      lastSync,
      refreshSchedule: scheduled(),
    });
    await vi.advanceTimersByTimeAsync(30_000);

    // Wall clock jumps 10 minutes ahead while monotonic time paused during sleep.
    vi.setSystemTime(new Date("2026-11-05T12:10:30Z"));
    window.dispatchEvent(new Event("focus"));
    await vi.advanceTimersByTimeAsync(0);

    expect(ring()).not.toBeNull();
    expect(screen.getByRole("button").textContent).not.toContain("Refresh queued");
    expect(screen.getByRole("button").getAttribute("title")).toBe(
      `Last synced ${stampOf(syncedAt)} · Next automatic refresh in about 3 min`,
    );
  });

  it("shows Refresh queued when the scheduler says the refresh is queued", () => {
    vi.useFakeTimers({ now: new Date("2026-11-05T12:02:00Z") });
    render(StatusBar, {
      status: online,
      lastSync,
      refreshSchedule: { repository, state: { kind: "queued" } },
    });
    expect(ring()).toBeNull();
    expect(screen.getByRole("button").textContent).toBe("Refresh queued");
  });

  it("keeps scheduled or queued refresh and foreground progress visible during an Issue tree fetch", async () => {
    vi.useFakeTimers({ now: new Date("2026-11-05T12:02:00Z") });
    const treeActivity = {
      open: { repository, part: "trees" as const, pages: 0, load: null, elapsed: null, estimate: null },
      paused_until: null,
      elsewhere: [],
    };
    const { rerender } = render(StatusBar, {
      status: online,
      lastSync,
      syncActivity: treeActivity,
      refreshSchedule: scheduled(120_000, 180_000),
    });
    expect(ring()).not.toBeNull();
    const counting = screen.getByRole("button", {
      name: "Refresh",
      description: `Last synced ${stampOf(syncedAt)} · Next automatic refresh in about 1 min`,
    });
    expect(counting.textContent).toBe("Syncing Issue trees");
    expect(counting.nextElementSibling?.className).toBe("for-screen-readers");
    expect(counting.nextElementSibling?.textContent).toBe("Syncing Issue trees");

    await rerender({
      status: online,
      lastSync,
      syncActivity: treeActivity,
      refreshSchedule: { repository, state: { kind: "queued" } },
    });
    expect(ring()).toBeNull();
    const button = screen.getByRole("button", {
      name: "Refresh queued · Syncing Issue trees",
    });
    expect(button.textContent).toBe("Refresh queued · Syncing Issue trees");
    expect(button.getAttribute("title")).toBe(`Last synced ${stampOf(syncedAt)} · Refresh queued`);
  });

  it("keeps background sync and clone notices beside the Refresh fallback", () => {
    const cloning = { repository, progress: { stage: "receiving", percent: 42 } } as const;
    const elsewhere = { open: null, paused_until: null, elsewhere: ["python/peps"] };
    render(StatusBar, { status: online, lastSync, cloning, syncActivity: elsewhere });
    expect(screen.getByRole("button").textContent).toBe(
      "Refresh · Cloning python/cpython 42% · python/peps syncing",
    );
  });

  it("keeps background notices in a screen reader copy while the ring counts down", () => {
    vi.useFakeTimers({ now: new Date("2026-11-05T12:02:00Z") });
    const cloning = { repository, progress: { stage: "receiving", percent: 42 } } as const;
    const elsewhere = { open: null, paused_until: null, elsewhere: ["python/peps"] };
    render(StatusBar, {
      status: online,
      lastSync,
      cloning,
      syncActivity: elsewhere,
      refreshSchedule: scheduled(120_000, 180_000),
    });
    expect(screen.getByRole("button", { name: "Refresh" }).textContent).toBe(
      "Cloning python/cpython 42% · python/peps syncing",
    );
    expect(document.querySelector(".for-screen-readers")?.textContent).toBe(
      "Cloning python/cpython 42% · python/peps syncing",
    );
  });

  it("stays a native button focused for Refresh and exposes the countdown as its description", async () => {
    vi.useFakeTimers({ now: new Date("2026-11-05T12:02:00Z") });
    const onrefresh = vi.fn();
    render(StatusBar, {
      status: online,
      lastSync,
      refreshSchedule: scheduled(120_000, 180_000),
      onrefresh,
    });
    const button = screen.getByRole("button", {
      name: "Refresh",
      description: `Last synced ${stampOf(syncedAt)} · Next automatic refresh in about 1 min`,
    });
    expect(button.tagName).toBe("BUTTON");
    button.focus();
    expect(document.activeElement).toBe(button);
    await fireEvent.click(button);
    expect(onrefresh).toHaveBeenCalledOnce();
  });

  it("offers Not synced yet with no ring while Offline or rate-limited", async () => {
    vi.useFakeTimers({ now: new Date("2026-11-05T12:00:00Z") });
    const unsynced = { repository, at: null };
    const schedule = scheduled();
    const { rerender } = render(StatusBar, {
      status: statusOf({ state: "offline" }),
      lastSync: unsynced,
      refreshSchedule: schedule,
    });
    expect(ring()).toBeNull();
    expect(screen.getByRole("button", { name: "Not synced yet" })).toBeTruthy();

    await rerender({
      status: online,
      lastSync: unsynced,
      pointsBack: { at: "2026-11-05T14:30:00Z" },
      refreshSchedule: schedule,
    });
    expect(ring()).toBeNull();
    expect(bar().textContent).toContain("rate limit is low");
    expect(screen.getByRole("button", { name: "Not synced yet" })).toBeTruthy();
  });

  it("hides the ring while Offline, rate-limited, waiting for a token, or unscheduled", async () => {
    vi.useFakeTimers({ now: new Date("2026-11-05T12:01:00Z") });
    const { rerender } = render(StatusBar, {
      status: statusOf({ state: "offline" }),
      lastSync,
      refreshSchedule: scheduled(60_000, 180_000),
    });
    expect(ring()).toBeNull();
    expect(bar().textContent).toContain("Offline");
    expect(screen.getByRole("button").textContent).toBe("Refresh");

    // Rate-limited via pointsBack.
    await rerender({
      status: online,
      lastSync,
      pointsBack: { at: "2026-11-05T14:30:00Z" },
      refreshSchedule: scheduled(60_000, 180_000),
    });
    expect(ring()).toBeNull();
    expect(bar().textContent).toContain("rate limit is low");
    expect(screen.getByRole("button").textContent).toBe("Refresh");

    // Rate-limited via paused sync activity.
    await rerender({
      status: online,
      lastSync,
      pointsBack: null,
      syncActivity: { open: null, paused_until: "2026-11-05T14:30:00Z", elsewhere: [] },
      refreshSchedule: scheduled(60_000, 180_000),
    });
    expect(ring()).toBeNull();
    expect(bar().textContent).toContain("Sync paused until");
    expect(screen.getByRole("button").textContent).toBe("Refresh");

    // Waiting for a token.
    await rerender({
      status: statusOf({ state: "no_token", message: "Install `gh`." }),
      lastSync,
      syncActivity: null,
      refreshSchedule: scheduled(60_000, 180_000),
    });
    expect(ring()).toBeNull();
    expect(screen.getByRole("button", { name: "Refresh" })).toBeTruthy();

    // No scheduled refresh or mismatched Repository.
    await rerender({
      status: online,
      lastSync,
      syncActivity: null,
      refreshSchedule: {
        repository: "python/peps",
        state: { kind: "scheduled", startedAt: performance.now(), dueAt: performance.now() + 180_000 },
      },
    });
    expect(ring()).toBeNull();
    expect(screen.getByRole("button").textContent).toBe("Refresh");

    // Before the first sync finishes, even while a first sync part runs.
    await rerender({
      status: online,
      lastSync: { repository, at: null },
      syncActivity: {
        open: { repository, part: "trees", pages: 12, load: null, elapsed: null, estimate: null },
        paused_until: null,
        elsewhere: [],
      },
      refreshSchedule: scheduled(60_000, 180_000),
    });
    expect(ring()).toBeNull();
    expect(screen.getByRole("button").textContent).toBe("Syncing Issue trees · 12 pages");
    expect(screen.getByRole("button").getAttribute("title")).toBeNull();
  });

  it("clears a running refresh timer on failure or pause and resumes with prior elapsed time", async () => {
    vi.useFakeTimers({ now: new Date("2026-11-05T12:02:00Z") });
    const t0 = performance.now();
    const { rerender } = render(StatusBar, {
      status: online,
      lastSync,
      refreshSchedule: { repository, state: { kind: "queued" } },
    });
    // Queued refresh has no elapsed timer.
    expect(screen.getByRole("button").textContent).toBe("Refresh queued");

    // Active refresh ticks from start alongside background notices and the slow-request indicator.
    await rerender({
      status: online,
      lastSync,
      refreshSchedule: {
        repository,
        state: { kind: "running", elapsed: { priorMs: 0, sinceAt: t0 } },
      },
      syncActivity: { open: null, paused_until: null, elsewhere: ["python/peps"] },
      inFlight: {
        asked: { kind: "refresh", repository },
        since: "2026-11-05T12:02:00Z",
      },
    });
    await vi.advanceTimersByTimeAsync(5_000);
    expect(screen.getByRole("button").textContent).toBe("Refreshing · 5 s elapsed · python/peps syncing");
    expect(screen.getByText("Waiting for GitHub: refresh of python/cpython")).toBeTruthy();
    expect(screen.getByText(", 5 s")).toBeTruthy();

    // Going Offline clears the active refresh timer and keeps the Offline status.
    await rerender({
      status: statusOf({ state: "offline" }),
      lastSync,
      refreshSchedule: null,
      syncActivity: { open: null, paused_until: null, elsewhere: ["python/peps"] },
      inFlight: null,
    });
    expect(screen.getByRole("button").textContent).toBe("Refresh · python/peps syncing");
    expect(bar().textContent).toContain("Offline");

    // Resuming the same sync picks up from the 5 s accumulated before the pause.
    const resumedAt = performance.now();
    await rerender({
      status: online,
      lastSync,
      refreshSchedule: {
        repository,
        state: { kind: "running", elapsed: { priorMs: 5_000, sinceAt: resumedAt } },
      },
      syncActivity: null,
      inFlight: null,
    });
    await vi.advanceTimersByTimeAsync(3_000);
    expect(screen.getByRole("button").textContent).toBe("Refreshing · 8 s elapsed");
  });

  it("shows first-sync elapsed time and phase estimate in the tooltip, hiding both while paused", async () => {
    vi.useFakeTimers({ now: new Date("2026-11-05T12:00:00Z") });
    const t0 = performance.now();
    const load = { issues_read: 150, issues_total: 500, prs_fetched: 20, prs_known: 40 };
    const { rerender } = render(StatusBar, {
      status: online,
      lastSync: { repository, at: null },
      syncActivity: {
        open: {
          repository,
          part: "window",
          pages: 3,
          load,
          elapsed: { priorMs: 0, sinceAt: t0 },
          estimate: null,
        },
        paused_until: null,
        elsewhere: ["python/peps"],
      },
    });
    const button = () => screen.getByRole("button");

    // Bar keeps phase, counts, and background Repository notice; tooltip shows ticking elapsed time.
    await vi.advanceTimersByTimeAsync(12_000);
    expect(button().textContent).toBe(
      "Syncing recent items · Issues 150 of 500 · PRs 20 of 40 so far · python/peps syncing",
    );
    expect(button().getAttribute("title")).toBe("12 s elapsed");

    // Once enough samples arrive, the tooltip names the Recent Issues scope and coarse remaining time.
    await rerender({
      status: online,
      lastSync: { repository, at: null },
      syncActivity: {
        open: {
          repository,
          part: "window",
          pages: 4,
          load,
          elapsed: { priorMs: 0, sinceAt: t0 },
          estimate: { scope: "recent_issues", remaining_ms: 70_000 },
        },
        paused_until: null,
        elsewhere: ["python/peps"],
      },
    });
    expect(button().textContent).toBe(
      "Syncing recent items · Issues 150 of 500 · PRs 20 of 40 so far · python/peps syncing",
    );
    expect(button().getAttribute("title")).toBe("12 s elapsed · Recent Issues · about 1 min left");

    // Rate-limit pause suppresses the estimate and elapsed tooltip while keeping the paused message.
    await rerender({
      status: online,
      lastSync: { repository, at: null },
      syncActivity: {
        open: {
          repository,
          part: "window",
          pages: 4,
          load,
          elapsed: { priorMs: 0, sinceAt: t0 },
          estimate: { scope: "recent_issues", remaining_ms: 70_000 },
        },
        paused_until: "2026-11-05T14:30:00Z",
        elsewhere: [],
      },
    });
    expect(bar().textContent).toContain("Sync paused until");
    expect(button().getAttribute("title")).toBeNull();

    // Offline also suppresses the estimate and elapsed tooltip.
    await rerender({
      status: statusOf({ state: "offline" }),
      lastSync: { repository, at: null },
      syncActivity: {
        open: {
          repository,
          part: "window",
          pages: 4,
          load,
          elapsed: { priorMs: 0, sinceAt: t0 },
          estimate: { scope: "recent_issues", remaining_ms: 70_000 },
        },
        paused_until: null,
        elsewhere: [],
      },
    });
    expect(bar().textContent).toContain("Offline");
    expect(button().getAttribute("title")).toBeNull();
  });
});

describe("StatusBar's divider (#1309)", () => {
  const online = OCTOCAT_ONLINE;
  const repository = "python/cpython";
  const container = () => bar().parentElement;

  afterEach(() => {
    vi.useRealTimers();
  });

  it("draws on the bar over a ring-only Refresh, a progress text and the fallback label", async () => {
    vi.useFakeTimers({ now: new Date("2026-11-05T12:00:00Z") });
    const startedAt = performance.now();
    const lastSync = { repository, at: "2026-11-05T12:00:00Z" };
    const { rerender } = render(StatusBar, {
      status: online,
      lastSync,
      refreshSchedule: {
        repository,
        state: { kind: "scheduled", startedAt, dueAt: startedAt + 180_000 },
      },
    });
    expect(document.querySelector(".refresh-ring")).not.toBeNull();
    expect(container()?.classList.contains("empty")).toBe(false);

    await rerender({
      status: online,
      lastSync,
      refreshSchedule: {
        repository,
        state: { kind: "running", elapsed: { priorMs: 0, sinceAt: startedAt } },
      },
    });
    expect(screen.getByRole("button").textContent).toBe("Refreshing · 0 s elapsed");
    expect(container()?.classList.contains("empty")).toBe(false);

    await rerender({ status: online, lastSync, refreshSchedule: null });
    expect(screen.getByRole("button", { name: "Refresh" }).textContent).toBe("Refresh");
    expect(container()?.classList.contains("empty")).toBe(false);
  });

  it("takes no room and draws no divider when the hidden bar has nothing to say", () => {
    render(StatusBar, { status: online, visible: false });
    expect(container()?.classList.contains("empty")).toBe(true);
  });
});
