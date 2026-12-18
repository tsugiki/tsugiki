// The keys in force: the core's key table (#548), with the keys `[keys]` in settings.toml gives in place of
// the defaults (#549). Screens bind actions, and find a key's action here. The core reads `[keys]`, and the
// settings hand its remaps over each time they are read. A row's default is the platform's: on macOS an
// action whose key differs there takes the core's `mac_key` (#1258).
import { KEYMAP, SHIFTED } from "$lib/data/keymap";
import { currentOs, type Os } from "./os";

type Default = (typeof KEYMAP)[number];

/** An action the user can bind a key to, named as `[keys]` in settings.toml names it. */
export type Action = Default["action"];

/** A line of `[keys]` that gives an action another key than its default, or none: the default it replaced,
 * which the Keyboard page shows beside the mark. */
export interface Remap {
  readonly default: string | null;
}

/** A key an action would have, its default or the one `[keys]` gives it, which another action's line of
 * `[keys]` took: the key, and the title of the action that has it now, which the Keyboard page names. */
export interface Lost {
  readonly key: string;
  readonly to: string;
}

/** A row of the table: an action, its title and where its key works, with its key in force, null for none,
 * and what `[keys]` did to it: whether a line of its own remapped it, and whether another's took its key. A
 * key is named as `keyName` and `chordName` name them: "ctrl+shift+p", "ctrl+k m". */
export type Row = Omit<Default, "key" | "mac_key"> & {
  readonly key: string | null;
  readonly remapped: Remap | null;
  readonly lost: Lost | null;
};

/** A row whose action has a key in force. */
export type KeyedRow = Row & { readonly key: string };

/** Where an action's key works, as the core's table says: anywhere, or in the Issue list, the diff or the
 * composer. */
export type Context = Default["context"];

/** The keys `[keys]` gives the actions it names in place of their defaults, as the core read them: a key, or
 * `""` for none. */
export type Remaps = Partial<Record<Action, string>>;

/** Where each context's keys work, as the Keyboard page and the `?` list name it. */
export const CONTEXT_NAMES: Readonly<Record<Context, string>> = {
  anywhere: "Anywhere",
  issue_list: "Issue list",
  diff: "Diff",
  composer: "Composer",
};

/**
 * The keys the window's guard leaves alone, whichever action has them. The bare ← and → that fold the Issue
 * list by default: the guard would take them from every text box, diff and pane edge, and the list acts on
 * them only while it has the focus. And Ctrl+Shift+I, on which WebView2 opens DevTools in a development build
 * (ADR 0013), which the core lets no remap use.
 */
const LEFT_ALONE: ReadonlySet<string> = new Set(["arrowleft", "arrowright", "ctrl+shift+i"]);

/**
 * The actions whose keys the window's guard leaves alone, whichever key a remap gives them. The diff's code
 * region scrolls on Ctrl+↑ and Ctrl+↓ (Option+↑ and Option+↓ on macOS) only while it has the focus (#1240):
 * the guard would otherwise claim the keys in text boxes and on other screens, while the diff's own handler
 * stops the browser when it scrolls.
 */
const LEFT_ALONE_ACTIONS: ReadonlySet<Action> = new Set(["scroll_diff_up", "scroll_diff_down"]);

/** Whether `key`, named as `keyName` or `chordName` names it, is a chord: "ctrl+k z". */
export function isChord(key: string): boolean {
  return key.includes(" ");
}

/** The first press of `chord`, named as `keyName` names it: "ctrl+k" for "ctrl+k z". */
export function chordFirst(chord: string): string {
  return chord.slice(0, chord.indexOf(" "));
}

/** The default key of `row` on `os`: the core's macOS key where it gives one, else the key both platforms
 * share. */
function defaultOn(row: Default, os: Os): string | null {
  return os === "mac" ? (row.mac_key ?? row.key) : row.key;
}

/** One platform's rows and the lookups they give. */
interface Mapped {
  readonly rows: readonly Row[];
  readonly actionOn: ReadonlyMap<string, Action>;
  readonly keyOf: ReadonlyMap<Action, string>;
  readonly starts: ReadonlySet<string>;
  readonly owned: ReadonlySet<string>;
}

class Keymap {
  #remaps = $state.raw<Remaps>({});
  #mapped: { readonly remaps: Remaps; readonly os: Os; readonly mapped: Mapped } | undefined;

  /** The rows on `os`, in the order the Keyboard page lists them. A remapped action keeps its key over an
   * action that has it by default, which is left with no key, and of two remapped actions on one key the
   * later in the table keeps it, until #550 settles that as `[keys]` orders them. So no two rows share a
   * key. */
  #build(os: Os, remaps: Remaps): Mapped {
    // The action each line of `[keys]` puts on another key than its default, the later in the table where two
    // share one. A line that gives an action its own default changes nothing, so it takes no key. Built anew
    // for each build, so it needn't be reactive itself.
    // eslint-disable-next-line svelte/prefer-svelte-reactivity
    const takers = new Map<string, Default>();
    for (const row of KEYMAP) {
      const given = remaps[row.action];
      if (given && given !== defaultOn(row, os)) takers.set(given, row);
    }
    const rows = KEYMAP.map((row): Row => {
      const original = defaultOn(row, os);
      const given = remaps[row.action];
      const key = given === undefined ? original : given || null;
      const remapped = key === original ? null : { default: original };
      const taker = key === null ? undefined : takers.get(key);
      const { action, title, context } = row;
      if (key === null || taker === undefined || taker === row) {
        return { action, title, context, key, remapped, lost: null };
      }
      return { action, title, context, key: null, remapped, lost: { key, to: taker.title } };
    });
    const starts = new Set(
      rows.flatMap((row) => (row.key !== null && isChord(row.key) ? [chordFirst(row.key)] : [])),
    );
    return {
      rows,
      actionOn: new Map<string, Action>(
        rows.flatMap((row) => (row.key === null ? [] : [[row.key, row.action]])),
      ),
      keyOf: new Map<Action, string>(
        rows.flatMap((row) => (row.key === null ? [] : [[row.action, row.key]])),
      ),
      starts,
      owned: new Set([
        ...rows.flatMap((row) =>
          row.key === null ||
          isChord(row.key) ||
          LEFT_ALONE.has(row.key) ||
          LEFT_ALONE_ACTIONS.has(row.action)
            ? []
            : [row.key],
        ),
        ...starts,
      ]),
    };
  }

  /** The rows and lookups for `os` with the remaps in force. Read in a `$derived`, it tracks the remaps. */
  #at(os: Os): Mapped {
    const remaps = this.#remaps;
    if (this.#mapped?.remaps === remaps && this.#mapped.os === os) return this.#mapped.mapped;
    const mapped = this.#build(os, remaps);
    this.#mapped = { remaps, os, mapped };
    return mapped;
  }

  /** Puts `remaps` in force in place of those before. */
  remap(remaps: Remaps) {
    this.#remaps = remaps;
  }

  rows(os: Os): readonly Row[] {
    return this.#at(os).rows;
  }

  actionOn(name: string | null, os: Os): Action | undefined {
    return name === null ? undefined : this.#at(os).actionOn.get(name);
  }

  keyOf(action: Action, os: Os): string | null {
    return this.#at(os).keyOf.get(action) ?? null;
  }

  isChordStart(name: string, os: Os): boolean {
    return this.#at(os).starts.has(name);
  }

  owns(name: string, os: Os): boolean {
    return this.#at(os).owned.has(name);
  }
}

const keymap = new Keymap();

/** The rows of the table, with the keys in force on `os`, in the order the Keyboard page lists them. */
export function keyTable(os: Os = currentOs()): readonly Row[] {
  return keymap.rows(os);
}

/** The rows of the actions whose key works in `context` on `os`, in the table's order: of two remapped
 * actions on one key, only the one that keeps it. The `?` list shows them. */
export function keysIn(context: Context, os: Os = currentOs()): readonly KeyedRow[] {
  return keyTable(os).filter((row): row is KeyedRow => row.context === context && row.key !== null);
}

/** Puts the keys `[keys]` gives in force, in place of those it gave before. */
export function remapKeys(remaps: Remaps): void {
  keymap.remap(remaps);
}

/** The action on `name`, a key or chord as `keyName` or `chordName` names it, if any. It asks no context: the
 * default table puts each key on one action, which a core test checks, and a remap keeps its key over a
 * default. #550 settles the clashes a remap can still make, such as a key that starts another's chord. */
export function actionOn(name: string | null, os: Os = currentOs()): Action | undefined {
  return keymap.actionOn(name, os);
}

/** The key of `action` on `os`, or null while it has none. */
export function keyOf(action: Action, os: Os = currentOs()): string | null {
  return keymap.keyOf(action, os);
}

const MAC_NAMES: Readonly<Record<string, string>> = { ctrl: "Cmd", alt: "Option" };
const KEY_NAMES: Readonly<Record<string, string>> = {
  arrowleft: "←",
  arrowright: "→",
  arrowup: "↑",
  arrowdown: "↓",
  pagedown: "PageDown",
  pageup: "PageUp",
};

/** A binding as the user reads it: "ctrl+alt+b" is "Ctrl+Alt+B", or "Cmd+Option+B" on macOS,
 * "alt+arrowleft" is "Alt+←", and "alt+pagedown" is "Alt+PageDown". */
export function keyLabel(name: string, os: Os): string {
  return name
    .split("+")
    .map(
      (part) =>
        (os === "mac" ? MAC_NAMES[part] : undefined) ??
        KEY_NAMES[part] ??
        part.charAt(0).toUpperCase() + part.slice(1),
    )
    .join("+");
}

/** A chord as the user reads it: "ctrl+k o" is "Ctrl+K O", or "Cmd+K O" on macOS. */
function chordLabel(chord: string, os: Os): string {
  const [first, second] = chord.split(" ") as [string, string];
  return `${keyLabel(first, os)} ${keyLabel(second, os)}`;
}

/** The key of `action` as the user reads it, such as "Ctrl+K O" for All Files or One File at a Time, or null
 * while the user has left it with no key. */
export function actionLabel(action: Action, os: Os): string | null {
  const key = keyOf(action, os);
  return key === null ? null : bindingLabel(key, os);
}

/** A key of one press or a chord as the user reads it: "ctrl+k o" is "Ctrl+K O", and "f7" is "F7". */
export function bindingLabel(key: string, os: Os): string {
  return isChord(key) ? chordLabel(key, os) : keyLabel(key, os);
}

/** Whether `name`, a press as `keyName` names it, starts a chord on `os`. */
export function isChordStart(name: string, os: Os = currentOs()): boolean {
  return keymap.isChordStart(name, os);
}

/** What Shift makes `key` type on a US keyboard, by the core's table: "?" for "/". The window names a key it
 * placed by where it is with Shift by this, as the core suggests in a problem with `[keys]`. */
export function shiftedOnUsKeyboard(key: string): string | undefined {
  return SHIFTED[key];
}

/** Whether `first`, a press as `keyName` names it, starts the chord of one of `actions` on `os`. */
export function startsChordOf(first: string, actions: Iterable<Action>, os: Os = currentOs()): boolean {
  return [...actions].some((action) => {
    const key = keyOf(action, os);
    return key !== null && isChord(key) && chordFirst(key) === first;
  });
}

/** Whether the window's guard owns `name`, a press as `keyName` names it, on `os`, and stops the browser for
 * it. */
export function ownsKey(name: string, os: Os = currentOs()): boolean {
  return keymap.owns(name, os);
}
