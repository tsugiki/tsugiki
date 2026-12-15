import { describe, expect, it, vi } from "vitest";
import { defaultSettings, NO_SERVERS, ok, openOn } from "$lib/testing/fixtures";
import type { Home } from "./home.svelte";
import { SettingsDialog } from "./settings-dialog.svelte";
import { LIGHT_SIDE } from "$lib/testing/state";
import { SettingsState } from "./settings.svelte";
import { ThemeState } from "./theme.svelte";

const core = vi.hoisted(() => ({
  rereadSettings: vi.fn(),
  applySettings: vi.fn(),
  onThisMachine: vi.fn(),
  settings: vi.fn(),
}));
vi.mock("$lib/data/bindings", () => ({ commands: core }));

/** What the window opens on once Add repository has added some-maintainer/gcmon. */
const addedGcmon: Home = openOn({ name: "some-maintainer/gcmon", conventions: "github", filters: [] }, [
  "python/cpython",
]);

describe("SettingsDialog", () => {
  it("changes nothing before the core has said what the settings are", async () => {
    core.onThisMachine.mockResolvedValue(ok([]));
    // The add below makes Apply and Cancel load the settings as they close: a load the core never answers.
    core.settings.mockReturnValue(new Promise(() => {}));
    const settings = new SettingsState();
    const theme = new ThemeState(LIGHT_SIDE);
    const dialog = new SettingsDialog(settings, theme);
    const edit = vi.fn();
    dialog.change(edit);
    dialog.changeAppearance(edit);
    dialog.added(addedGcmon);
    expect(edit).not.toHaveBeenCalled();
    expect(dialog.held("theme")).toBeUndefined();
    expect(dialog.held("dark")).toBeUndefined();
    expect(dialog.changed).toBe(false);
    expect(dialog.repositories).toEqual([]);
    expect(await dialog.apply()).toBe(true);
    expect(dialog.cancel()).toBe(true);
    expect(settings.settings).toBeUndefined();
    expect(core.settings).toHaveBeenCalledTimes(2);
  });

  it("lists a Repository Add repository added once, Cancel keeps it, and the settings load as it closes", async () => {
    core.onThisMachine.mockResolvedValue(ok([]));
    const cpython = { name: "python/cpython", conventions: "cpython" as const, filters: [] };
    const files = { settings: defaultSettings({ repositories: [cpython] }), language_servers: NO_SERVERS };
    core.rereadSettings.mockResolvedValue(ok({ ...files, problems: [] }));
    core.settings.mockReturnValue(new Promise(() => {}));
    const settings = new SettingsState();
    const dialog = new SettingsDialog(settings, new ThemeState(LIGHT_SIDE));
    await dialog.open();

    dialog.added(addedGcmon);
    dialog.added(addedGcmon);
    dialog.added({ screen: "onboarding", token: "gh" });

    expect(dialog.repositories).toEqual(["python/cpython", "some-maintainer/gcmon"]);
    expect(dialog.filters.page("some-maintainer/gcmon")?.rows).toEqual([]);
    expect(dialog.changed).toBe(false);
    await vi.waitFor(() => {
      expect(core.onThisMachine).toHaveBeenCalledTimes(3);
    });
    expect(core.settings).not.toHaveBeenCalled();
    dialog.cancel();
    expect(settings.settings?.repositories.map((repository) => repository.name)).toEqual([
      "python/cpython",
      "some-maintainer/gcmon",
    ]);
    expect(core.settings).toHaveBeenCalledOnce();
  });

  it("switches Read-only on a listed Repository's page alone, one Add repository added included", async () => {
    core.onThisMachine.mockResolvedValue(ok([]));
    const cpython = { name: "python/cpython", conventions: "cpython" as const, filters: [] };
    const files = { settings: defaultSettings({ repositories: [cpython] }), language_servers: NO_SERVERS };
    core.rereadSettings.mockResolvedValue(ok({ ...files, problems: [] }));
    const dialog = new SettingsDialog(new SettingsState(), new ThemeState(LIGHT_SIDE));
    await dialog.open();
    dialog.added({ ...addedGcmon, repository: { ...addedGcmon.repository, read_only: true } });

    dialog.chooseReadOnly("python/gone", true);
    const unlisted = dialog.changed;
    dialog.chooseReadOnly("some-maintainer/gcmon", false);

    expect(unlisted).toBe(false);
    expect(dialog.readOnly("python/gone")).toBeUndefined();
    expect(dialog.readOnly("python/cpython")).toBe(false);
    expect(dialog.changes).toEqual({
      read_only: [{ repository: "some-maintainer/gcmon", read_only: false }],
    });
  });

  it("defaults Maintained off, saves it on Apply, discards on Cancel, and shows the saved value on reopen", async () => {
    core.onThisMachine.mockResolvedValue(ok([]));
    const cpython = { name: "python/cpython", conventions: "cpython" as const, filters: [] };
    const initial = { settings: defaultSettings({ repositories: [cpython] }), language_servers: NO_SERVERS };
    const saved = {
      settings: defaultSettings({ repositories: [{ ...cpython, maintained: true }] }),
      language_servers: NO_SERVERS,
    };
    core.rereadSettings.mockResolvedValueOnce(ok({ ...initial, problems: [] }));
    core.applySettings.mockResolvedValueOnce(ok({ ...saved, problems: [] }));
    const settings = new SettingsState();
    const theme = new ThemeState(LIGHT_SIDE);
    const dialog = new SettingsDialog(settings, theme);
    await dialog.open();
    dialog.added(addedGcmon);

    expect(dialog.maintained("python/gone")).toBeUndefined();
    expect(dialog.maintained("python/cpython")).toBe(false);
    expect(dialog.maintained("some-maintainer/gcmon")).toBe(false);

    dialog.chooseMaintained("python/gone", true);
    expect(dialog.changed).toBe(false);
    dialog.chooseMaintained("python/cpython", true);
    expect(dialog.changed).toBe(true);
    expect(dialog.changes).toEqual({
      maintained: [{ repository: "python/cpython", maintained: true }],
    });
    expect(dialog.cancel()).toBe(true);
    expect(settings.settings?.repositories[0]?.maintained).toBeUndefined();

    core.rereadSettings.mockResolvedValueOnce(ok({ ...initial, problems: [] }));
    const second = new SettingsDialog(settings, theme);
    await second.open();
    second.chooseMaintained("python/cpython", true);
    expect(await second.apply()).toBe(true);
    expect(core.applySettings).toHaveBeenCalledWith({
      maintained: [{ repository: "python/cpython", maintained: true }],
    });

    core.rereadSettings.mockResolvedValueOnce(ok({ ...saved, problems: [] }));
    const reopened = new SettingsDialog(settings, theme);
    await reopened.open();
    expect(reopened.maintained("python/cpython")).toBe(true);
  });

  it("takes what the newest ask measured, though an older answer comes after it", async () => {
    const older = Promise.withResolvers<unknown>();
    const measured = (mb: number) => [
      { repository: "python/cpython", source: null, mirror: { kind: "measured", mb } },
    ];
    core.onThisMachine.mockReturnValueOnce(older.promise).mockResolvedValueOnce(ok(measured(2)));
    const dialog = new SettingsDialog(new SettingsState(), new ThemeState(LIGHT_SIDE));

    const first = dialog.measure();
    await dialog.measure();
    older.resolve(ok(measured(1)));
    await first;

    expect(dialog.onThisMachine("python/cpython")?.mirror).toEqual({ kind: "measured", mb: 2 });
  });

  it("saves the Filters a Repository's page changed, and won't save one with a blank name or search", async () => {
    const cpython = {
      name: "python/cpython",
      conventions: "cpython" as const,
      filters: [{ name: "Bugs", query: "label:bug", on_workbench: true }],
    };
    const files = { settings: defaultSettings({ repositories: [cpython] }), language_servers: NO_SERVERS };
    core.rereadSettings.mockResolvedValue(ok({ ...files, problems: [] }));
    core.applySettings.mockResolvedValue(ok({ ...files, problems: [] }));
    const dialog = new SettingsDialog(new SettingsState(), new ThemeState(LIGHT_SIDE));
    await dialog.open();
    const page = dialog.filters.page("python/cpython");

    page?.add();
    expect(dialog.unsaveable).toBe("Give each Filter of python/cpython a name and a search.");
    expect(await dialog.apply()).toBe(false);
    expect(core.applySettings).not.toHaveBeenCalled();
    page?.rows.forEach((row) => {
      row.name ||= "Mine";
      row.query ||= "author:@me";
    });

    expect(dialog.unsaveable).toBeUndefined();
    expect(await dialog.apply()).toBe(true);
    expect(core.applySettings).toHaveBeenCalledWith({
      filters: [
        {
          repository: "python/cpython",
          read: cpython.filters,
          filters: [
            { name: "Bugs", query: "label:bug", was: "label:bug" },
            { name: "Mine", query: "author:@me", was: null },
          ],
        },
      ],
    });
  });
});
