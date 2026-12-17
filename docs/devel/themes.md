# Themes

Part of [what v1 does](../scope.md). Terms in **bold** are defined in [CONTEXT.md](../../CONTEXT.md).
Decided in [#374](https://github.com/tsugiki/tsugiki/issues/374), with the prototype on `prototype/themes`.

- Every colour in the window comes from the **Theme** in force. By default the window follows Windows to the
  light or the dark side, and when Windows changes sides while Tsugiki runs, the window jumps to the other
  Theme with no fade. The root's `color-scheme` takes the Theme's kind, so scroll bars and form controls
  follow too.
- `settings.toml` names the Theme the window shows, or follows the system, and picks one Theme for each side
  ([#517](https://github.com/tsugiki/tsugiki/issues/517), [ADR
  0021](../adr/0021-appearance-theme-names-a-theme-or-follows-the-system.md)):

  ```toml
  [appearance]
  theme = "Gruvbox Light Hard"   # or "system", the default
  light_theme = "VS Code Light Modern"
  dark_theme = "Gruvbox Dark Hard"
  ```

  `"system"` shows `light_theme` or `dark_theme`, whichever side Windows is on. A Theme's name shows that
  Theme whatever Windows says, and turns the title bar and the native controls to its `kind` through Tauri's
  `set_theme`. `light_theme` and `dark_theme` say only what `"system"` shows. One key holds the choice, where
  VS Code spreads it over `workbench.colorTheme` and `window.autoDetectColorScheme`, so the file can't follow
  the system and name a Theme as well. `"light"` and `"dark"`, from files written before
  ([#755](https://github.com/tsugiki/tsugiki/issues/755)), show the Theme in `light_theme` or `dark_theme`,
  and a pick in the theme picker or in Settings' Theme row writes its own choice in their place
  ([settings.md](settings.md)). Any other save keeps the mode, since
  the side's name may be one no Theme has, and writing it would turn the window to the system's side. A key
  left out takes its default:
  `"system"`, VS Code Light Modern and VS Code Dark Modern. A value that isn't text keeps that key's default,
  and the status bar names the file and the line. A name no Theme has stays in the settings, as its file may
  be mended: until
  then a `theme` follows the system, and a side shows its default, and the status bar says so, with the file
  and the line for `theme`. Tsugiki reads `settings.toml` at start and as the Settings dialog opens, and the
  window takes the Theme when it asks for its themes: at start, when the picker opens, and on Reload themes.
  Of asks that cross, the page keeps the answer to the one it asked last. It asks `turn_window` to turn the
  window to the side of that answer's Theme, one turn at a time and none to the side asked last, and shows
  the Theme once the window has answered. So the title bar and the page show the same answer, and a failed
  ask leaves both as they were. `set_theme` keeps the page's `prefers-color-scheme` on the side kept too, so
  when the window follows the system again, `turn_window` says which side the window is on. The page takes
  it unless its media query has heard the system change sides since it asked: an event that reports the
  side kept may be the webview catching up, and doesn't count.
- `Ctrl+K T`, or Pick a Theme in the command palette, opens the theme picker in the palette, as VS Code's
  `Ctrl+K Ctrl+T` does ([#518](https://github.com/tsugiki/tsugiki/issues/518),
  [#756](https://github.com/tsugiki/tsugiki/issues/756)). It lists "Follow system" first, then every light
  Theme under a Light heading and every dark Theme under a Dark heading. Under each heading the built-in
  Themes come first, then the user's own in name order. The row in force is marked "chosen", and the list
  opens on it: "Follow system" while `theme = "system"`, or else the Theme in force. Each row the list moves
  to shows on the whole window, with no fade. "Follow system" shows the Theme chosen for the side the page
  last heard Windows on: while a Theme keeps the window on its side, the page hears that side, so the preview
  may show the other side's Theme until Enter turns the window back to the system. Enter saves
  `theme = "<name>"`, or `theme = "system"` on "Follow system", at once, as Tsugiki saves the panes' layout,
  without Settings' Apply. Following the system is the default, so its save takes the key out of the file
  unless the user wrote a comment on it. Neither touches `light_theme` or `dark_theme`, which only Settings
  and a hand edit change. Esc or a click outside puts the Theme in force back. A save that fails puts the
  old choice back, and the status bar says why. After both headings comes each file that can't be used,
  greyed, with its file and why. Enter on it does nothing. Then comes "Reload themes", which reads the
  `themes` folder again and keeps the list open. `ui/src/lib/state/theme-picker.svelte.ts` decides what each
  row does.
- The window opens hidden, takes the `bg` of the Theme for the side Windows is on, and only then shows, so
  a dark Theme doesn't flash white while the page loads
  ([#516](https://github.com/tsugiki/tsugiki/issues/516)). The page's own background starts on the same
  colour until the Theme arrives, and the window takes the other side's `bg` when Windows changes sides.
  `app/src/first_frame.rs` does it. Four gaps remain:
  - Tauri reads high contrast as the light side, so a dark contrast theme still opens white.
  - On macOS Tauri can't colour the webview, so WKWebView paints white until the page loads.
  - The window opens before the core reads the settings, so it opens on the side Windows is on. A built-in
    Theme of the other side, or a mode from a file written before, turns its title bar before the page
    loads, and a Theme from the `themes` folder turns it once the page has taken its themes.
  - The window's own background is the `bg` of VS Code's Theme for its side, whichever Theme the settings
    pick. The page covers it, and it shows only at the edge of a resize.
- Four Themes are built in. VS Code Light Modern and Gruvbox Light Hard are for the light side, and VS Code
  Dark Modern and Gruvbox Dark Hard for the dark side. In VS Code's two, the Sidebar and the status bar sit a
  step off the content, with a border. The Gruvbox Themes take their colours from the palette in
  [morhetz/gruvbox](https://github.com/morhetz/gruvbox): the hard background, `bg0_h`, with the faded
  colours on the light side and the bright ones on the dark side.
- A Theme is a TOML file: `name`, `kind` (`"light"` or `"dark"`), and `[colors]` and `[syntax]` tables of
  tokens. Colours are `#rgb`, `#rrggbb` or `#rrggbbaa`. An unknown key or a bad value skips its line and the
  rest still loads; a file that isn't TOML, or has no `name` or `kind`, can't be used. The built-in Themes
  are in `crates/core/themes/`, compiled in.
- The user's own Themes are `.toml` files in a `themes` folder beside the settings file in use, so a
  `settings_path` synced from elsewhere brings its Themes along
  ([#519](https://github.com/tsugiki/tsugiki/issues/519)). Each joins its `kind`'s list, and `theme`, and
  `light_theme` or `dark_theme`, can name it:

  ```toml
  name = "Solarized Dark"
  kind = "dark"
  extends = "VS Code Dark Modern"   # optional

  [colors]
  bg = "#002b36"
  fg = "#839496"

  [syntax]
  keyword = "#859900"
  ```

  A file sets only the tokens it changes. The rest come from the Theme `extends` names, a built-in one or
  another file, or else from its `kind`'s default: VS Code Light Modern or VS Code Dark Modern. A file of
  five colours then works, and a token added later gets a value in old files. An `extends` that loops, names
  no Theme, names a Theme of the other side, or names a file that can't be used fails the whole file. A
  file can't take a built-in Theme's name, nor `system`, `light` or `dark`, which `theme` reads otherwise.
  When two files share a name, the first in file-name order keeps it, and the later one fails.
- Tsugiki reads the folder when it starts, when the picker opens, and on Reload themes: `Ctrl+K R`, the
  palette command or the picker's row. It has no watcher. A skipped line, or a file that isn't a Theme,
  shows in the status bar with its file and line, and a skipped line names its key too. So does a folder
  Tsugiki can't list; one that isn't there holds no Theme. A file that can't
  be used shows greyed in the picker. `ThemeLibrary::read` in `core/src/theme.rs` reads the folder.
- The core parses the file and sends the window each token as a CSS variable on the root: `fg_muted` is
  `--fg-muted`, and a syntax token takes `hl-` in front, so `keyword` is `--hl-keyword`. Components read only
  these variables, apart from borders and tints mixed from `currentColor`.

## Type and controls

`ui/src/lib/ui/window.css` holds these rules for every screen, from the prototype on `prototype/app-shell`
([#598](https://github.com/tsugiki/tsugiki/issues/598)). Its colours come from the tokens below.

- **Type.** The UI font is `system-ui, -apple-system, "Segoe UI", sans-serif` at 14 px. Code, SHAs and
  branches take `ui-monospace, "Cascadia Mono", "SF Mono", Consolas, monospace`: a `<code>` or `<pre>`
  does, and so does anything with the `mono` class. The diff and the code of the file view and the
  Definition peek take 12 px from the `code-lines` class, so a file shows at one size wherever it is drawn.
  A thread or a peek under one of their lines takes it too, and a peek split below them doesn't. The line Go
  to definition lands on takes the `landed` class in all three. The code line under the diff caret or
  holding a double-click selection takes the `picked-line` class in the diff, and the line holding the
  picked word takes it in the file view and Definition peek (an 8% tint of `accent` layered over the row's
  or side's background, #1239, #1257), the picked word takes the `picked` class (a 25% tint of `accent`), and
  other occurrences of the same symbol take the `occurrence` class (a quieter 14% tint of `accent`, the same
  for reads and writes in light and dark themes, #839). Text in the UI font inside code, such as a review
  thread in the diff, takes the `sans` class. Descriptions, comments and other long text take the `reading`
  class, a line height of 1.5. A key in `<kbd>` keeps the UI font. No component names a font family of its
  own, and a test fails on one that does.
- **Buttons.** A 1 px `border`, 4 px corners, `2px 8px` padding, `bg_chrome` behind, a tint of the text
  colour under the pointer, and half opacity when disabled. A button that reads as a link takes the `link`
  class: plain text, underlined under the pointer and with the focus.
- **Inputs.** Text inputs, text areas and selects take the same border and corners on `bg`, and an
  `accent` border with the focus.
- **Chips.** One pill for a review's or a thread's state (stale, outdated, resolved, approved, changes
  requested) and for a label: the `chip` class, with a 1 px border, round ends and 11 px text. A chip
  that sets a state's colour on its text takes it on its border too.
- **Scrim and layers.** The command palette and each dialog sit on the `scrim` class: `backdrop` over the
  whole window, on the `--layer-overlay` z-index, above everything in the panes. The performance HUD takes
  `--layer-hud`, above the scrim. Anything else stacks under 10, and a test fails on a z-index that
  doesn't.
- **Muted text.** Ages, counts and hints take `fg_muted`, and don't fade with opacity.
- **Small headings.** A section's heading, in the Sidebar or the rail, takes the `small-heading` class:
  11 px, `fg_muted`, upper case and 0.04 em apart.
- **Highlighted code.** Each highlight the core sends in a span takes its `hl-` class, which paints it with
  its `[syntax]` token wherever code shows: in the diff, a thread's code, the Definition peek and the file
  view ([highlighting.md](../highlighting.md)).

The rules sit in `:where()`, which weighs nothing, so a component's own rule for a control wins over them.

## Tokens

A core test fails when this table and the built-in Themes disagree.

| Token | What it colours | Light Modern | Gruvbox Light Hard | Dark Modern | Gruvbox Dark Hard |
|---|---|---|---|---|---|
| `bg` | The content's background: the Issue list and the Detail pane | `#ffffff` | `#f9f5d7` | `#1f1f1f` | `#1d2021` |
| `fg` | Text | `#3b3b3b` | `#3c3836` | `#cccccc` | `#ebdbb2` |
| `fg_muted` | Quieter text: notes, the HUD's headings | `#767676` | `#7c6f64` | `#9d9d9d` | `#a89984` |
| `border` | Borders between panes, around dialogs and inside them | `#e5e5e5` | `#ebdbb2` | `#2b2b2b` | `#3c3836` |
| `bg_chrome` | The Sidebar's and the status bar's background, a comment's header, code in a description and Backports in the Issue view's tree | `#f8f8f8` | `#fbf1c7` | `#181818` | `#282828` |
| `fg_chrome` | The Sidebar's and the status bar's text | `#3b3b3b` | `#3c3836` | `#cccccc` | `#ebdbb2` |
| `bg_overlay` | Dialogs, the palette and the performance HUD | `#f8f8f8` | `#fbf1c7` | `#222222` | `#282828` |
| `backdrop` | The scrim behind a dialog or the palette | `#00000026` | `#00000026` | `#00000073` | `#00000073` |
| `shadow` | The shadow under a dialog, the palette or the HUD | `#00000029` | `#00000029` | `#00000099` | `#00000099` |
| `selected` | The palette's selected row and the Sidebar's open view | `#e8e8e8` | `#ebdbb2` | `#04395e` | `#504945` |
| `selection_active` | The Issue list's row under the cursor while the list holds the focus | `#e8e8e8` | `#ebdbb2` | `#04395e` | `#504945` |
| `selection_inactive` | That row while the focus is elsewhere | `#e4e6f1` | `#f2e5bc` | `#37373d` | `#3c3836` |
| `focus_border` | The line along the top of the pane that holds the focus | `#005fb8` | `#076678` | `#0078d4` | `#458588` |
| `accent` | The bar and the title of an item that Needs attention, focus borders, PR numbers, links and a Review request in the Detail pane, the open tab's line, and as a tint, hunk headers, the diff's Show more rows, the picked word's line, the picked word and its other symbol occurrences | `#005fb8` | `#076678` | `#4daafc` | `#83a598` |
| `add` | Added lines, as a tint | `#48a14d` | `#79740e` | `#2ea043` | `#b8bb26` |
| `del` | Removed lines, as a tint | `#e51400` | `#9d0006` | `#f85149` | `#fb4934` |
| `find` | The search's matches in the diff, as a tint | `#f8c94a` | `#d79921` | `#9e6a03` | `#d79921` |
| `find_current` | The match the search is on, and as a tint, the line Go to definition lands on | `#a8ac94` | `#d5c4a1` | `#515c6a` | `#665c54` |
| `find_current_fg` | The text of the match the search is on | `#3b3b3b` | `#282828` | `#cccccc` | `#fbf1c7` |
| `attention` | The mark on a draft from the user's Pending review | `#bf8803` | `#b57614` | `#cca700` | `#fabd2f` |
| `danger` | Errors, missed budgets in the HUD, failed CI and a Review that requests changes | `#e51400` | `#9d0006` | `#f14c4c` | `#fb4934` |
| `warn_bg` | The status bar's Offline background | `#c72e0f` | `#af3a03` | `#c72e0f` | `#af3a03` |
| `warn_fg` | The status bar's Offline text | `#ffffff` | `#fbf1c7` | `#ffffff` | `#fbf1c7` |
| `state_open` | The icon of an open Issue or PR, CI that passed and an approving Review | `#1a7f37` | `#79740e` | `#3fb950` | `#b8bb26` |
| `state_done` | The icon of a merged PR or an Issue closed as done | `#8250df` | `#8f3f71` | `#ab7df8` | `#d3869b` |
| `state_closed` | The icon of a PR closed unmerged | `#d1242f` | `#9d0006` | `#f85149` | `#fb4934` |
| `state_muted` | The icon of a Draft PR or an Issue closed as not planned | `#767676` | `#928374` | `#9d9d9d` | `#928374` |
| `keyword` | Keywords and operators in code, from `[syntax]` | `#0000ff` | `#9d0006` | `#569cd6` | `#fb4934` |
| `string` | Strings in code, and links in Markdown | `#a31515` | `#79740e` | `#ce9178` | `#b8bb26` |
| `comment` | Comments in code | `#008000` | `#928374` | `#6a9955` | `#928374` |
| `constant` | Numbers, constants and escapes in code, and Markdown's headings | `#098658` | `#8f3f71` | `#b5cea8` | `#d3869b` |
| `entity` | Functions, attributes and types in code | `#795e26` | `#b57614` | `#dcdcaa` | `#fabd2f` |
| `tag` | Tags in HTML and XML | `#267f99` | `#427b58` | `#4ec9b0` | `#8ec07c` |
