<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import { AboutState, openDevtools } from "$lib/state/about.svelte";
  import { type Home, HomeState } from "$lib/state/home.svelte";
  import {
    type Action,
    chordFirst,
    isChord,
    isChordStart,
    keyTable,
    type Row,
    startsChordOf,
  } from "$lib/state/keymap.svelte";
  import { hud } from "$lib/state/hud.svelte";
  import {
    type ChangedFiles,
    filesFound,
    type QuickOpenItem,
    QuickOpenState,
  } from "$lib/state/quick-open.svelte";
  import { RecentCommands } from "$lib/state/recent-commands.svelte";
  import { RepositoryStateView } from "$lib/state/repository-state.svelte";
  import { type SettingsAt, settingsAsk } from "$lib/state/settings-ask.svelte";
  import { SettingsState } from "$lib/state/settings.svelte";
  import { isOffline, StatusState } from "$lib/state/status.svelte";
  import { applyTheme, ThemeState } from "$lib/state/theme.svelte";
  import { tellCoreWhenShown } from "$lib/state/window-shown";
  import AddRepository from "$lib/ui/AddRepository.svelte";
  import { type ChordRun, ChordWait } from "$lib/ui/chord.svelte";
  import KeyList, { type KeysHere } from "$lib/ui/KeyList.svelte";
  import {
    type Bindings,
    currentOs,
    isTextBox,
    keyGuard,
    keyTarget,
    type KeyTarget,
    typesInTextBox,
  } from "$lib/ui/keys";
  import { mirrorNote } from "$lib/ui/mirror-note";
  import { headline } from "$lib/ui/workbench-row";
  import MirrorQuestionDialog from "$lib/ui/MirrorQuestionDialog.svelte";
  import Onboarding from "$lib/ui/Onboarding.svelte";
  import { issueIcon, prIcon } from "$lib/ui/octicons";
  import Palette, {
    type PaletteAction,
    type PaletteCommand,
    type PaletteName,
    type PaletteWords,
    type QuickOpenRows,
  } from "$lib/ui/Palette.svelte";
  import PerformanceHud from "$lib/ui/PerformanceHud.svelte";
  import HomePage from "$lib/ui/HomePage.svelte";
  import RepositoryHome from "$lib/ui/RepositoryHome.svelte";
  import SaveFilterDialog from "$lib/ui/SaveFilterDialog.svelte";
  import Settings from "$lib/ui/Settings.svelte";
  import StatusBar from "$lib/ui/StatusBar.svelte";
  import ThemePicker from "$lib/ui/ThemePicker.svelte";
  import "$lib/ui/window.css";

  const PICKER_WORDS: PaletteWords = {
    dialog: "Repository picker",
    input: "Repository",
    placeholder: "Type a Repository's name",
    list: "Repositories",
    none: "No Repository matches",
  };

  const theme = new ThemeState(matchMedia("(prefers-color-scheme: dark)"));
  void theme.load();
  // The theme picker's preview too, with no fade.
  $effect(() => {
    if (theme.shown) applyTheme(document.documentElement, theme.shown);
  });
  const about = new AboutState();
  void about.load();
  const status = new StatusState();
  void status.load();
  const settings = new SettingsState();
  void settings.load();
  const home = new HomeState();
  void home.load();
  const recentCommands = new RecentCommands();
  void recentCommands.load();
  // WKWebView has no PerformanceObserver for keys and long frames, and the miss log asks before it listens.
  hud.watchBrowser(globalThis.PerformanceObserver);
  // Here, not in an effect, so the core hears the window loaded before any view opens an item.
  onDestroy(tellCoreWhenShown());

  let addOpen = $state(false);
  /** The height the status bar draws at, which the action panel sits above (#1072). A bar the settings hide
   * still draws a line when it says why GitHub is quiet, or offers to fetch git. */
  let statusBarHeight = $state(0);
  /** What the palette's text box holds as it opens, while the palette is open: `>` for its commands, or
   * nothing for quick open. */
  let paletteText = $state<string>();
  /** Where the focus was as the palette last opened: the palette lists the actions that can run there, and
   * runs them as their keys would (#555). It holds no element, so it stays after the palette closes, and the
   * palette's rows can read it until they go. */
  let paletteAt = $state.raw<KeyTarget>(keyTarget(null));
  /** Quick open's search, a new one each time the palette opens on a Repository's screen. */
  let quickOpen = $state<QuickOpenState>();
  let pickerOpen = $state(false);
  let themePickerOpen = $state(false);
  let settingsOpen = $state(false);
  /** Which keys the `?` list shows, while it's open. */
  let keysHere = $state<KeysHere>();
  /** The Repository whose mirror's question the dialog asks, while it's open. */
  let questionFor = $state<string>();
  /** The Inbox search the Save as Filter dialog holds, while it's open (#471). */
  let saveFilterDraft = $state<{ name: string; query: string }>();
  /** Whether a dialog, the palette or a picker is open. Each closes on Esc, so one on top of another would
   * lose what the user typed below, and none opens over another: a control behind one, which a press or Tab
   * can still reach, does nothing. A command run from the palette runs once it has closed. */
  const dialogOpen = $derived(
    addOpen ||
      paletteText !== undefined ||
      pickerOpen ||
      themePickerOpen ||
      settingsOpen ||
      keysHere !== undefined ||
      questionFor !== undefined ||
      saveFilterDraft !== undefined,
  );
  const openAdd = () => {
    if (!dialogOpen) addOpen = true;
  };
  /** Whether a Repository is open, whose screen or the Home page over it shows. */
  const hasOpen = () => home.current?.screen === "repository";
  /** Whether a Repository's screen shows. */
  const onRepository = () => hasOpen() && !home.page;
  /** Whether the Home page shows, over the open Repository (#564). */
  const onHome = () => hasOpen() && home.page;
  /** Opens the Repository picker, which a Repository's screen and the Home page have: the button is the
   * screen's, and the key's `when` is `hasOpen`. */
  const openPicker = () => {
    if (!dialogOpen) pickerOpen = true;
  };
  /** Leaves the Home page for the Repository the user came from. */
  const leaveHome = () => {
    home.leave();
  };
  /** Opens the palette with `text` in its box, unless a dialog is open. On a Repository's screen it has
   * quick open too, which searches that Repository (#557): `Ctrl+P` opens it with nothing typed, and
   * `Ctrl+Shift+P` with the `>` that lists the commands. With a PR on show, quick open finds its files too
   * (#558). Elsewhere it lists only the commands, with no `>`. */
  const openPalette = (text: "" | ">") => {
    if (dialogOpen) return;
    quickOpen =
      openName === undefined || !onRepository()
        ? undefined
        : new QuickOpenState(openName, repositoryHome?.changedFiles());
    paletteAt = keyTargetOf(document.activeElement);
    paletteText = quickOpen === undefined ? "" : text;
  };
  /** The language server's row in Settings › Advanced or the Repository's page the dialog opens at, if it
   * opened at one. */
  let settingsAt = $state<SettingsAt>();
  /** Opens the Settings dialog on its General page, from `Ctrl+,`, ⚙ or the palette. */
  const openSettings = () => {
    if (!dialogOpen) {
      settingsAt = undefined;
      settingsOpen = true;
    }
  };
  // The Definition peek's link asks for a server's row in Settings › Advanced (#683), and the link in a
  // Read-only Repository's line for its page (#915). With another dialog open the ask goes, as a press
  // behind a dialog does nothing.
  $effect(() => {
    if (settingsAsk.asked === undefined) return;
    const asked = settingsAsk.take();
    if (!untrack(() => dialogOpen)) {
      settingsAt = asked;
      settingsOpen = true;
    }
  });
  /** Opens the theme picker, from `Ctrl+K T` or the palette. Neither reaches it with a dialog open: the key's
   * binding asks for none, and the palette has closed by then. It reads the themes folder again, so a file
   * saved since shows up as the list fills in. */
  const openThemePicker = () => {
    themePickerOpen = true;
    void theme.load();
  };
  /** Reads the themes folder again, from `Ctrl+K R` or the palette: a theme file edited since takes effect,
   * and the status bar names what is wrong with each (#519). */
  const reloadThemes = () => {
    void theme.load();
  };
  /** Whether the list's keys and the chords work: a dialog, the palette or a picker on top keeps them. */
  const keysActive = $derived(!dialogOpen);
  const os = currentOs();
  const chord = new ChordWait(os);
  /** One of the page's actions: what it runs for a press `at`, and `when` it can run at all, if not always,
   * which the keys, the `?` list and the palette ask. A dialog on top stops most of them too, as each says.
   * `palette` names its row in the command palette, false for none, or else the key table's title does. */
  interface PageAction {
    when?: () => boolean;
    run: (at: KeyTarget) => void;
    palette?: false | (() => PaletteName);
  }
  /** The actions the page runs, on a key of one press or a chord, as `[keys]` may give either (#549), or from
   * the palette (#555). */
  const PAGE_ACTIONS = new Map<Action, PageAction>([
    // The palette's own two keys open the box it is, so it doesn't list them.
    [
      "command_palette",
      {
        run: () => {
          openPalette(">");
        },
        palette: false,
      },
    ],
    // Quick open searches one Repository, so the Home page has none (#371).
    [
      "quick_open",
      {
        when: onRepository,
        run: () => {
          openPalette("");
        },
        palette: false,
      },
    ],
    ["switch_repository", { when: hasOpen, run: openPicker }],
    [
      "go_home",
      {
        when: onRepository,
        run: () => {
          home.goHome();
        },
      },
    ],
    // On a Repository's screen the screen runs Go Back through its own history.
    ["go_back", { when: onHome, run: leaveHome }],
    ["open_settings", { run: openSettings }],
    [
      "toggle_hud",
      {
        run: () => {
          hud.toggle();
        },
        palette: () => ({
          title: hud.visible ? "Hide performance HUD" : "Show performance HUD",
          id: "toggle_hud",
        }),
      },
    ],
    // The webview opens DevTools on the key itself, which the guard leaves alone (ADR 0013), so this runs
    // from the palette only. The core says which build it is, so a development UI over a release core lists
    // nothing that fails.
    [
      "open_devtools",
      {
        when: () => about.about?.build === "development",
        run: () => void openDevtools(),
      },
    ],
    [
      "pick_theme",
      {
        run: () => {
          if (!dialogOpen) openThemePicker();
        },
      },
    ],
    ["reload_themes", { run: reloadThemes }],
    // The list shows the keys that work where the press went, so it asks before it takes the focus.
    [
      "show_keys",
      {
        run: (at) => {
          if (!dialogOpen) keysHere = keysAt(at);
        },
      },
    ],
  ]);
  /**
   * Who runs `action` here, for its key, its chord, the `?` list and the palette alike: the page, while the
   * action is the page's and its `when` lets it, or else the Repository's screen on show, which runs the
   * actions that aren't the page's and those of the page's it has too, as Go Back runs through the screen's
   * history. Undefined where nobody does, as on the Home page, which has no screen under it.
   */
  function runnerOf(action: Action): "page" | Screen | undefined {
    const page = PAGE_ACTIONS.get(action);
    if (page !== undefined && page.when?.() !== false) return "page";
    return page === undefined || repositoryHome?.owns(action) ? (repositoryHome ?? undefined) : undefined;
  }
  /** Where a press on `target` went: the Repository's screen says, and elsewhere no pane has it. */
  const keyTargetOf = (target: EventTarget | null) => keyTarget(target, repositoryHome?.paneOf);
  const pageBindings: Bindings = Object.fromEntries(
    [...PAGE_ACTIONS].map(([action, { run }]) => [
      action,
      (e: KeyboardEvent) => {
        if (runnerOf(action) === "page") run(keyTargetOf(e.target));
      },
    ]),
  );
  const guard = keyGuard(pageBindings, os);
  const pageActions = [...PAGE_ACTIONS.keys()];
  /**
   * Which keys work for a press `at`, for the `?` list, worked out now, as the press would run them. The
   * screen says which of its actions would run, and the page which of its own. Off a Repository's screen
   * only the page's own work. A press reaches its action as `chordStartAt` and the guard let it: a chord only
   * where it starts, and a key of one press only where no chord's wait takes it and no text box keeps it.
   */
  function keysAt(at: KeyTarget): KeysHere {
    const runs = (action: Action) => {
      const runner = runnerOf(action);
      return runner === "page" || (runner !== undefined && runner.keysHere(at).works(action));
    };
    const reaches = (key: string, action: Action) => {
      if (!isChord(key)) {
        const kept = at.textBox && typesInTextBox(key);
        return !kept && (!isChordStart(key) || chordStartAt(key, at.textBox) === null);
      }
      const run = chordStartAt(chordFirst(key), at.textBox);
      return run === runAll || (run === runPage && PAGE_ACTIONS.has(action));
    };
    const works = (row: Row) => row.key !== null && reaches(row.key, row.action) && runs(row.action);
    return {
      views: repositoryHome?.keysHere(at).views ?? [],
      actions: new Set(keyTable().flatMap((row) => (works(row) ? [row.action] : []))),
    };
  }
  const runPage: ChordRun = (action, e) => {
    pageBindings[action]?.(e);
  };
  /** Runs `action` by whoever runs it here, as `runnerOf` says: Go Back is the Home page's, and the screen's
   * on a Repository's screen. */
  const runAll: ChordRun = (action, e) => {
    const runner = runnerOf(action);
    if (runner === "page") runPage(action, e);
    else runner?.runChord(action, e);
  };
  /**
   * What a chord that `first` starts runs, on a press in a text box if `textBox` says so, or null where none
   * starts. No chord starts under a dialog or the palette, which keep their keys, nor on a press that types
   * in a text box. A chord of the page's own works on every screen and in a text box, as a key of one press
   * does. The screen's chords work where the list's keys do, on a Repository's screen outside a text box,
   * and run what the screen runs on the action's key.
   */
  const chordStartAt = (first: string, textBox: boolean): ChordRun | null => {
    if (!keysActive || (textBox && typesInTextBox(first))) return null;
    if (onRepository() && !textBox) return runAll;
    return startsChordOf(first, pageActions) ? runPage : null;
  };
  /** Reads each key before anything else, so the key that ends a chord's wait goes nowhere else. */
  const readKey = (e: KeyboardEvent) => {
    if (e.target instanceof Element && e.target.closest('[role="menu"]')) return;
    if (!chord.read(e, (first) => chordStartAt(first, isTextBox(e.target)))) guard(e);
  };
  const endChord = () => {
    chord.end();
  };
  /** The name of the open Repository, if one is. */
  const openName = $derived(home.current?.screen === "repository" ? home.current.repository.name : undefined);
  /** The names of the Repositories other than the open one, most recently opened first. */
  const others = $derived(home.rows.slice(1).map((row) => row.name));
  /** Switches to `name`. The core read the files again to switch, so a problem the user has since fixed
   * can go. */
  const switchTo = (name: string) => {
    void home.open(name).then(() => settings.load());
  };
  /** Opens the screen of the Repository named `name`, from the Home page, the picker, the palette, or Add
   * repository when it finds Tsugiki has `name` already: a switch, unless it's the open one, which the Home
   * page leaves for. */
  const openNamed = (name: string) => {
    if (name === openName) leaveHome();
    else switchTo(name);
  };
  /** Opens what Add repository has added, from the Home page or from Settings › Repositories. */
  const added = (next: Home) => {
    home.added(next);
    // The core read the files again to add this, so a problem the user has since fixed can go. Settings
    // holds this load back while it's open, and loads again as it closes.
    void settings.load();
  };
  /** A row that opens each of `names`, titled `prefix` and its name, with the note `noteOf` gives it. They
   * come most recently opened first, as the core lists them, so the palette's history leaves them out. */
  const switchRows = (
    names: readonly string[],
    prefix: string,
    noteOf: (name: string) => string | null = () => null,
  ): PaletteCommand[] =>
    names.map((name) => ({
      title: `${prefix}${name}`,
      note: noteOf(name),
      history: false,
      run: () => {
        openNamed(name);
      },
    }));
  /** Why `name`'s diffs aren't there yet, while its mirror isn't ready. */
  const mirrorNoteOf = (name: string) =>
    mirrorNote(name, status.mirrorStates.find((mirror) => mirror.repository === name)?.state);
  /** The row that opens Add repository, in the picker and in the Home page's palette. */
  // Like the Repository rows beside it, it stays out of the palette's recent commands.
  const addRow: PaletteCommand = { title: "Add repository…", history: false, run: openAdd };
  /** The picker's rows: Home, the open Repository, named `open`, the others, then Add repository…. The row
   * of what shows is marked open, and opening it again leaves it on show. */
  const pickerRows = (open: string): PaletteCommand[] => [
    {
      title: "Home",
      current: onHome(),
      run: () => {
        home.goHome();
      },
    },
    { title: open, current: onRepository(), note: mirrorNoteOf(open), run: leaveHome },
    ...switchRows(others, "", mirrorNoteOf),
    addRow,
  ];
  /** The row the picker opens on, which Ctrl+R and Enter run: on a Repository's screen the one opened before
   * it, the first of the others, and on the Home page the open Repository, the one the user came from. */
  const pickerStart = () => (onRepository() && others.length > 0 ? 2 : 1);
  /** The palette's rows that open a Repository: on the Home page each of them, then Add repository…, and on
   * a Repository's screen each other one. */
  const openRows = () => {
    if (!onHome()) return switchRows(others, "Repository: ");
    const all = home.rows.map((row) => row.name);
    return [...switchRows(all, "Repository: "), addRow];
  };
  /** The open Repository's state (#398), shared by its screen, its Home row and the status bar. */
  let repositoryState = $state<RepositoryStateView>();
  $effect(() => {
    if (openName === undefined) return;
    const view = new RepositoryStateView(openName);
    repositoryState = view;
    void view.load();
    return () => {
      view.stop();
    };
  });
  /** The open Repository's last sync. After a switch the core tells of the new one's a moment later, and
   * until then the status bar shows no last sync. */
  const lastSync = $derived(
    openName === undefined || status.lastSync?.repository === openName ? status.lastSync : null,
  );
  /** The open Repository's scheduled automatic Workbench refresh, hidden on Home and during a switch
   * (#1214). */
  const refreshSchedule = $derived(
    onRepository() && status.refreshSchedule?.repository === openName ? status.refreshSchedule : null,
  );
  /** Names the open Repository, so the user can tell which one this is with the Sidebar hidden, in the
   * taskbar and in Alt+Tab, or else the Home page, and then the build. The Repository comes first, as they
   * cut a long title short. `startup.rs` copies it to the window. */
  const title = $derived.by(() => {
    if (openName === undefined) return about.title;
    return `${home.page ? "Home" : openName} · ${about.title}`;
  });
  // A run that opens on Onboarding has no Workbench to time until the user adds a Repository.
  $effect(() => {
    if (home.current?.screen === "onboarding" || home.error) hud.skipStartup();
  });
  /** The open Repository's screen, which adds its own commands to the palette. */
  type Screen = ReturnType<typeof RepositoryHome>;
  /** The Repository's screen on show: undefined before it first mounts, and null once it unmounts, as
   * `bind:this` leaves it, while the Home page shows. */
  let repositoryHome = $state<Screen | null>();
  /** Quick open's row for `item`: its number and title, with what it is and its state beside them. It keeps
   * out of the palette's history, which holds commands. */
  const itemRow = (
    item: Pick<QuickOpenItem, "kind" | "number">,
    title: string,
    note: string,
  ): PaletteCommand => ({
    title,
    key: `item ${String(item.number)}`,
    note,
    history: false,
    run: () => {
      repositoryHome?.openFound(item.kind, item.number);
    },
  });
  const foundRow = (item: QuickOpenItem) =>
    itemRow(
      item,
      headline(item),
      item.kind === "issue" ? (issueIcon(item.state)?.label ?? "Issue") : prIcon(item).label,
    );
  /** Quick open's row for `number`, which names nothing the database holds: Enter on it fetches the Issue or
   * PR from GitHub into the Detail pane (#981). */
  const fetchRow = (number: number): PaletteCommand => ({
    title: `Fetch #${String(number)} from GitHub`,
    key: `fetch ${String(number)}`,
    history: false,
    run: () => {
      repositoryHome?.fetchUnstored(number);
    },
  });
  /** The row for `number` in place of the fetch while GitHub can't be reached or the rate limit's gate holds,
   * when a fetch would wait for nothing: Enter on it opens the number on GitHub in the browser. */
  const browserRow = (number: number): PaletteCommand => ({
    title: `Open #${String(number)} in browser`,
    key: `browser ${String(number)}`,
    history: false,
    run: () => {
      repositoryHome?.openNumberOnGitHub(number);
    },
  });
  /** Quick open's row for the file at `path` in the PR on show, which opens it in the Files tab (#558). */
  const fileRow = (files: ChangedFiles, path: string): PaletteCommand => ({
    title: path,
    key: `file ${path}`,
    note: "File",
    history: false,
    run: () => {
      files.open(path);
    },
  });
  /** Quick open's rows for the files of the PR on show that `typed` finds, and whether its diff that holds
   * them is still on its way. */
  const fileRows = (files: ChangedFiles | undefined, typed: string) => {
    if (files === undefined) return { rows: [], pending: false };
    const paths = filesFound(files, typed);
    return { rows: (paths ?? []).map((path) => fileRow(files, path)), pending: paths === undefined };
  };
  /** Quick open's latest answer, as the palette's rows: the Issue or PR the text names by its number, or the
   * row that fetches it when the database holds no item of that number, or opens it in the browser while
   * offline or below the rate limit's floor, the files of the PR on show that the text finds, then the
   * other Issues and PRs (#558). Files need no search of the core's, so they show when it fails too. The
   * row for the number heads the rows whatever files come, so an Enter waits for no diff to open it. */
  const foundRows = $derived.by((): QuickOpenRows | undefined => {
    const search = quickOpen;
    const answer = search?.answer;
    const screen = repositoryHome;
    if (!screen || search === undefined || answer === undefined) return undefined;
    if ("recent" in answer) {
      const recent = screen.recentItems();
      return {
        typed: answer.typed,
        rows: recent.map(({ stop, title }) => itemRow(stop, title, stop.kind === "issue" ? "Issue" : "PR")),
      };
    }
    const files = fileRows(search.files, answer.typed);
    if ("problem" in answer) return { typed: answer.typed, ...files, problem: answer.problem };
    const { named, others, unstored } = answer.found;
    const unstoredRow = isOffline(status.status) || status.pointsBack !== null ? browserRow : fetchRow;
    const numbered = named ? [foundRow(named)] : unstored ? [unstoredRow(unstored)] : [];
    return {
      typed: answer.typed,
      rows: [...numbered, ...files.rows, ...others.map(foundRow)],
      pending: numbered.length === 0 && files.pending,
    };
  });
  /** The palette's row for `row`'s action, if it is the page's and can run, named as its `palette` says,
   * which runs what its key runs `at` the focus as the palette opened (#555). */
  const pageRow = ({ action, title }: Row, at: KeyTarget): PaletteAction | undefined => {
    const page = PAGE_ACTIONS.get(action);
    if (page === undefined || page.palette === false || runnerOf(action) !== "page") return undefined;
    return {
      ...(page.palette?.() ?? { title }),
      action,
      run: () => {
        page.run(at);
      },
    };
  };
  /** The palette's commands for the focus `at`: those the user ran, most recently run first, then the others
   * in their usual order: each action that can run there, the page's or the screen's, in the key table's
   * order, then the screen's commands that run no action, then the rows that open a Repository. */
  const paletteCommands = (at: KeyTarget): PaletteCommand[] =>
    recentCommands.order<PaletteCommand>([
      ...keyTable().flatMap((row) => pageRow(row, at) ?? repositoryHome?.paletteRow(row, at) ?? []),
      ...(repositoryHome?.paletteCommands() ?? []),
      ...openRows(),
    ]);
</script>

<svelte:window onkeydowncapture={readKey} onpointerdowncapture={endChord} onblur={endChord} />
<!-- A template string: Svelte compiles a bare `{title}` with a `?? ""` branch that no test can reach. -->
<svelte:head><title>{`${title}`}</title></svelte:head>

<main>
  {#if home.current?.screen === "onboarding"}
    <Onboarding token={home.current.token} onadd={openAdd} onsettings={openSettings} />
  {:else if home.current?.screen === "repository"}
    {#if home.switchProblem}
      <p role="alert">{home.switchProblem}</p>
    {/if}
    {#if home.page}
      <HomePage
        rows={home.rows}
        openState={() => repositoryState?.state}
        {keysActive}
        onopen={openNamed}
        onback={leaveHome}
        onadd={openAdd}
        onsettings={openSettings}
      />
    {:else}
      <RepositoryHome
        bind:this={repositoryHome}
        name={home.current.repository.name}
        onpick={openPicker}
        onsettings={openSettings}
        onsavefilter={(draft) => {
          saveFilterDraft = draft;
        }}
        {keysActive}
        diffFiles={settings.diffFiles}
        diffPeek={settings.diffPeek}
        repositoryState={repositoryState?.state}
        {statusBarHeight}
      />
    {/if}
  {:else if home.error}
    <!-- One expression: Svelte compiles `{a} {b}` with `?? ""` branches that no test can reach. -->
    <p>{`Tsugiki can't say what to open: ${home.error}`}</p>
  {/if}
</main>
<StatusBar
  status={status.status}
  error={status.error}
  visible={settings.statusBarVisible}
  problems={[
    ...(about.problem === undefined ? [] : [about.problem]),
    ...settings.problems,
    ...theme.problems,
    ...(theme.problem === undefined ? [] : [theme.problem]),
    ...(theme.turnProblem === undefined ? [] : [theme.turnProblem]),
    ...(recentCommands.problem === undefined ? [] : [recentCommands.problem]),
  ]}
  {lastSync}
  syncActivity={status.syncActivity}
  {refreshSchedule}
  hourPoints={status.hourPoints}
  pointsBack={status.pointsBack}
  inFlight={status.inFlight}
  cloning={status.cloning}
  mirrorStates={status.mirrorStates}
  mirrorProblem={status.mirrorProblem}
  mirrorQuestion={status.mirrorQuestion}
  newVersion={status.newVersion}
  readOnly={onRepository() && (repositoryState?.state?.read_only.length ?? 0) > 0}
  chord={chord.first}
  onrefresh={() => void status.refresh()}
  oncheckagain={() => void status.checkMirrorsAgain()}
  onquestion={(repository) => {
    if (!dialogOpen) questionFor = repository;
  }}
  onheight={(height) => {
    statusBarHeight = height;
  }}
/>
{#if questionFor !== undefined}
  <MirrorQuestionDialog
    repository={questionFor}
    onclose={() => {
      questionFor = undefined;
    }}
  />
{/if}
{#if addOpen}
  <AddRepository
    onclose={() => {
      addOpen = false;
    }}
    onadded={(next) => {
      addOpen = false;
      added(next);
    }}
    onswitch={(name) => {
      addOpen = false;
      openNamed(name);
    }}
  />
{/if}
{#if saveFilterDraft !== undefined}
  <SaveFilterDialog
    name={saveFilterDraft.name}
    query={saveFilterDraft.query}
    onsave={async (name, query) => {
      // Only the Repository's screen, which is what saved this search, opens this dialog.
      return repositoryHome!.saveFilter(name, query);
    }}
    onclose={() => {
      saveFilterDraft = undefined;
    }}
  />
{/if}
{#if paletteText !== undefined}
  <Palette
    commands={paletteCommands(paletteAt)}
    text={paletteText}
    find={quickOpen?.find}
    found={foundRows}
    files={quickOpen?.files !== undefined}
    onrun={(command) => void recentCommands.ran(command)}
    onclose={() => {
      paletteText = undefined;
      quickOpen?.stop();
      quickOpen = undefined;
    }}
  />
{/if}
{#if pickerOpen && openName !== undefined}
  <Palette
    commands={pickerRows(openName)}
    words={PICKER_WORDS}
    start={pickerStart()}
    onclose={() => {
      pickerOpen = false;
    }}
  />
{/if}
{#if themePickerOpen}
  <ThemePicker
    {theme}
    onclose={() => {
      themePickerOpen = false;
    }}
    onsaved={() => void settings.load()}
  />
{/if}
{#if settingsOpen}
  <Settings
    {settings}
    {theme}
    onreread={() => {
      void theme.load();
      void recentCommands.load();
    }}
    status={status.status}
    about={about.about}
    repository={openName}
    at={settingsAt}
    onadded={added}
    onswitch={openNamed}
    onclose={() => {
      settingsOpen = false;
    }}
  />
{/if}
{#if keysHere !== undefined}
  <KeyList
    here={keysHere}
    onclose={() => {
      keysHere = undefined;
    }}
  />
{/if}
{#if hud.visible}
  <PerformanceHud {hud} {statusBarHeight} refreshing={status.syncActivity !== null} />
{/if}

<style>
  /* The room above the status bar (window.css). A screen taller than the window, such as the first-run one,
     scrolls inside it. */
  main {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-height: 0;
    padding: 8px;
    overflow: auto;
  }
</style>
