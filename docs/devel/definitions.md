# Go to definition

Part of [what v1 does](../scope.md). Terms in **bold** are defined in [CONTEXT.md](../../CONTEXT.md).

- A click on a word in the Files tab's diff puts the caret on it, and a double-click selects it. The picked
  word is highlighted, and the code line and line-number gutter under the caret take a quieter accent tint
  layered over the added, removed or context background (#1257); the tint stays on the caret's line on
  whitespace, punctuation and empty lines, moves with the caret, and includes expanded context rows. A word
  selected by double-click keeps its line tinted (#1239). Side by side, only the half holding the caret or
  selection takes the tint, including on unchanged context. The line tint stays distinct from Go to
  definition's destination marker, which may fade while the tinted line stays highlighted. When a language
  server for the file's language is running on the PR's **Lookup checkout** and advertises
  `documentHighlightProvider`, Tsugiki asks it for `textDocument/documentHighlight` and marks the same
  symbol's other occurrences in that file (#839). Two variables with the same name in different scopes stay
  distinct. A word is a run of letters, digits and underscores. Any line of code from the **Mirror** takes a
  pick: added, removed, unchanged or expanded, in either view. A removed line asks at the base, and an added,
  unchanged or expanded line asks at the head; unified diffs map unchanged rows to whichever revision was
  asked, while side-by-side diffs paint base ranges on the left half and head ranges on the right. A range in
  a collapsed gap appears once its row expands, leaving gaps collapsed. A pick while the server is stopped,
  starting, unsupported or unavailable highlights the picked word alone, as do an empty or failed reply and
  peek code outside the Repository. Picking another word or clearing the pick drops the old occurrences,
  cancels any in-flight highlight request and ignores late replies. Highlight requests run apart from `F12`
  and `Alt+F12`: a click never cancels a pending definition lookup and leaves only the picked word
  highlighted when it would switch open documents to the other revision while a definition lookup waits on
  that server; an explicit definition lookup cancels a pending highlight request before switching revisions. A
  thread's snippet on the Conversation tab takes no pick. A click on no word drops the pick, and a drag still
  selects text to copy.
- While the diff's code region holds focus, plain arrow keys move an editor-style caret through displayed code
  lines (including expanded context) and reveal it when it moves off screen (#1240). Movement continues from
  the existing caret even after scrolling it out of view; with no caret it starts from the current pick if
  visible, and with neither the first arrow places the caret at the start of the first visible code line (on
  the right side of a two-sided row in split view). Side by side, `↑` and `↓` stay on the current side and
  skip rows with no code on that side. Landing on an identifier updates the word pick for `F12` and `Alt+F12`
  while keeping the row's base or head identity; landing on punctuation, whitespace or an empty line keeps the
  caret visible and clears the word pick. The code line and line-number gutter under the caret take the line
  tint, which moves with the caret and stays after the word pick clears (#1257). Clicking a word still places
  the caret for the next keypress.

- **Go to definition** (`F12`) and **Definition peek** (`Alt+F12`) ask a language server where the picked
  word is defined: ty for Python, clangd for C and rust-analyzer for Rust
  ([ADR 0020](../adr/0020-go-to-definition-asks-a-language-server-which-reads-a-lookup-checkout.md)). The
  server reads the **Lookup checkout**, which holds the PR's base and its added files, and sees each file
  the PR changes as an open document. clangd sees each other file a lookup asks in as one too (see "Go to
  definition in C"). A removed line asks at the base, and every other line at the PR's head.
  A lookup never runs the PR's code. A definition in a file the PR changes is shown in the diff; elsewhere,
  Go to definition opens that file read-only at the same commit in the Detail pane. A successful jump records
  its source and destination in the Detail pane's history, so `Alt+←` and `Alt+→` step back and forward
  through definitions.
- The peek shows the server's answer, or "No definition of X" followed by how to search for the name as text:
  the Search in the Rail action's key, or the command palette's View: Search in the Rail while it has none.
  While clangd builds its index, a definition in another file lands on its declaration in a header: the peek
  shows it with a progress line, and the core asks again once the index is done if the peek is still open.
- The user supplies each server, picks its binary in Settings, and Tsugiki keeps the path in `machine.toml`.
  Tsugiki checks a server when its path is set, names the versions we tested, and warns about another
  version but still uses it. A server's problem shows in its row in Settings with its log, and in the peek in
  place of "No definition of X". Without a server for the file's language, the peek says how to set one up.
- ty and clangd start when a PR that touches their language opens, and rust-analyzer on the first lookup in
  Rust. A server a lookup started before its PR opened gets the PR's changed files when the PR opens: ty
  and clangd replace it then, unless a lookup still runs on it, and rust-analyzer replaces it on its next
  lookup. Each stops after 30 minutes idle, which `machine.toml` can change (see "When a server stops").
- Text search is a separate action, on ripgrep's crates, over the Lookup checkout and the PR's files, with
  match case, whole word and Rust's regex syntax. It waits while the checkout moves.

## The Definition peek in Python

- `Alt+F12` on the picked word opens the Definition peek under its line, and the rows after it move down.
  The core asks ty where the word is defined, through `tsugiki-lsp`, off the window's thread. Esc or ✕
  closes the peek and gives the focus back to the diff.
- ty's binary is the one picked in Settings › Advanced (see "Setting up a server"), which `machine.toml`
  keeps as `[language_servers.ty] path`. A relative path, which a hand edit can write, starts at
  `machine.toml`'s folder. We test with ty 0.0.103, which `just test-servers`
  fetches. The tests read its path from `TSUGIKI_TY`, which `just cargo-test` and `just rust-coverage` set.
  The tests of what the core does as it starts or stops a server run a fake server program instead, which
  those recipes build and name in `TSUGIKI_FAKE_SERVER`.
- Each Repository gets its own ty. It starts when a PR that changes a `.py` or `.pyi` file opens, once the
  Lookup checkout is at that PR, and never when Tsugiki starts. A lookup that comes first starts it too. A
  PR at other commits gets a new ty, as the checkout has moved, and Tsugiki stops each ty when it quits.
  Each ty runs with the checkout as its working folder.
- In a Repository with CPython's layout, recognised by `Include/patchlevel.h`, ty gets `environment.root =
  ["Lib"]` and the Python version that file defines, through `workspace/configuration`. Elsewhere ty gets
  no settings, and reads the Repository's own.
- ty drops its whole configuration over a version it doesn't know: ty 0.0.103 knows up to 3.15, and
  CPython's main branch says 3.16. Without `Lib`, a standard library name lands on typeshed's stub, and
  from there in the Python on PATH. ty says so with an error in `window/showMessage` that names
  `ty.configuration` and, in serde's words, "unknown variant `3.16`", and Tsugiki looks for those two
  parts. The rest of the error lists the versions ty knows, so the version alone wouldn't do. It then answers
  `workspace/configuration` with `Lib` alone, and has ty ask again by taking its workspace folder away and
  giving it back, as ty 0.0.103 ignores `workspace/didChangeConfiguration`. Tsugiki does that only when
  ty's answer to `initialize` sets `workspace.workspaceFolders.changeNotifications` to `true`, as 0.0.103
  does; any other value, or none, means ty gets `Lib` alone only if it asks again by itself. A refusal that
  comes before that answer waits for it, and the folder goes and comes back right after `initialized`. Once
  `shutdown` has gone out, a refusal still switches the settings and nothing more is sent. All this
  happens once each time ty starts, and a new start meets the refusal again. A lookup in the moment
  between the refusal and ty's second ask still gets the answer without `Lib`.
- The PR's changed Python files open on ty with their text at the head, read from the **Mirror**, and stay
  open while ty runs. A lookup from a removed line first gives them their text at the base through
  `didChange`, and the next lookup from another line puts the head's back. A file the PR adds keeps its
  head text, and one it deletes isn't open, so ty reads the base's from the checkout. A removed line of a
  renamed file asks at its old path, which the checkout holds at the base, and its new path keeps its head
  text either way.
- The Files tab reads its PR again on each change, and the diff it accepts on screen starts ty again at
  other commits. The window numbers each accepted diff across its Files views, and the core ignores one
  older than a diff it has already accepted, so a late read moves neither the Lookup checkout nor the
  servers. A ty that failed to start, or a checkout that failed to move, waits for the next lookup to try
  again.
- The peek opens as soon as the user asks and says what the lookup waits for: "Starting ty…" while ty
  starts, then "Asking ty for the definition of X…", with the seconds once they pass one. The core says
  which on a channel the `definitions` command takes. A lookup has no time limit: clangd's first answer on
  CPython takes about 4 s, and ty may read for longer on its first lookup in a big Repository.
- A new `F12` or `Alt+F12` while a lookup runs cancels it with `$/cancelRequest`, and the window drops
  its answer. Esc while the peek waits cancels the lookup and closes the peek, and so does a newer diff.
  The window gives each lookup a ticket, and a cancel names it: a cancel the core takes before its lookup
  still cancels it, and a late one for a lookup that has answered can't cancel the next. A newer lookup or
  a cancel that comes while ty starts means the core asks ty nothing for the older one. ty goes on reading the
  Repository either way. The servers' thread sends ty each request and goes on, and a thread of the
  lookup's own waits for ty's answer and hands it back, so a cancel never waits behind a lookup.
- Each hit names its commit: a file the PR changes, asked from a line at the head, is at the PR's head, and
  so is a file the PR adds or renames, whichever line asked. Any other file of the Repository is at the
  base. A hit outside the Repository, such as a stub of the
  standard library that ty keeps, names its path on disk. The peek's header shows the symbol, the path and
  line of the hit it shows, "at abc1234 · the PR's head" or "the PR's base", "3 of N" for the third hit,
  Open and ✕. A hit outside the Repository shows its whole path on disk in place of the commit, and no
  Open, as it has nowhere to go.
- Under the header the peek shows the hit's file, with line numbers in the gutter, scrolled so the hit's
  line sits 3 rows from the top, and marked. A file of the Repository comes from the **Mirror** at the hit's
  commit, so a hit in a file the PR changes, found at the head, shows the head's text. A file outside it
  comes from disk, and only one a server named in a hit can be read. The code is highlighted as the diff
  is, at the diff's size, and the hit's line takes the colour the diff marks a landing in, so a file the PR
  changes looks as it does in the diff (see "Highlighting a hit's file"). The peek takes 18 rows while it
  looks up or shows code, and 2 when it only has words to say. Its code scrolls inside it, so the diff's
  rows after it stay where they are.
- The user drags the peek's bottom edge, a whole row at a time, between 5 rows and 60, or moves it with ↑
  and ↓ while it has the focus (#458). A double-click on it puts the 18 rows back, as on the pane edges.
  The height is saved with the pane sizes in `machine.toml` ([layout.md](layout.md)), so the next peek
  opens at it, and "Reset Layout" puts it back too. A peek with only words to say keeps its 2 rows and has
  no edge. A peek that opens below the rows on screen scrolls the diff as little as it takes to show it
  whole, but never so far that the line it opened under leaves the top. Only its opening scrolls the diff.
- With `[diff] peek = "split"` in `settings.toml` ([settings.md](settings.md)), the peek opens below the
  diff instead of under its line, and the diff stays where it was: its rows keep their places and give the
  peek their room. The diff scrolls only when the peek would cover the line it opened under, and then as
  little as it takes to keep that line in view. The split peek lists its hits in a column on the left of
  its code. It takes 42% of the diff and the peek's room to start, and the user drags its top edge, a pixel
  at a time, or moves it with ↑ and ↓ while it has the focus, from 160 px up to all but 160 px of that room
  (#459). The edge is a strip of its own between the diff and the peek, clear of the diff's scrollbar. A
  double-click on the edge puts the 42% back. Its height is saved with the pane sizes beside the inline
  peek's rows, and "Reset Layout" puts it back too. A split peek with only words to say keeps its 2 rows and
  has no edge, as inline. The file view follows the setting too. A change to the setting applies to the
  next peek: one on show stays where it opened, and a word followed inside it keeps it there. No key or
  palette command changes the setting yet.
- The peek lists its hits on the right of the code, even a single one, each with its path, its line number
  and the line's text. It shows the first hit until the user picks another with a click, or with ↑ and ↓
  while the peek has the focus: the code shows the hit picked, and the header names it and counts it. The
  list scrolls to keep that hit in sight, and ↑ and ↓ stop at either end. While the peek has the focus they
  move through the hits and never scroll the diff, and Esc still closes the peek. Each pick reads the hit's
  file from the core again, and so does picking the hit on show after its file couldn't be read. With
  several hits the peek keeps its 18 rows when a hit's file can't be read, and says why beside the list. A
  single hit whose file can't be read leaves the peek its 2 rows, with the hit's path beside the words. The
  words show inside the code's pane, so a focus there stays in the peek.
- A click on a word in the peek's code puts the caret on it, and a double-click selects it, as in the diff
  (#447). `Alt+F12` on it, while the peek has the focus, replaces the peek's lookup with that word's, at the
  commit of the hit the code shows: the side and commit its header names. The peek stays under its line,
  and its header gets a breadcrumb of the symbols followed, such as `PyObject_Call › _PyObject_MakeTpCall`.
  The peek holds the focus while the lookup runs, and the list takes it once the answer comes, unless the
  user moved it out of the peek. A click in the peek leaves the diff's pick, so with no word picked in the
  peek, `Alt+F12` looks up the word picked in the diff.
- A click on an earlier crumb brings that peek back as the user left it, with the hit it showed, its scroll
  and its picked word, and drops the crumbs after it. A lookup that still runs is cancelled. The core
  watches a server's index for the newest lookup alone, so a peek a crumb brings back drops the line that
  said its server indexed. Esc closes the peek, crumbs and all, and gives the focus back to the diff.
- The servers read only the Repository's files, so `Alt+F12` on a word in a file outside it says "Tsugiki
  can't go to definitions from a file outside the Repository yet." over the diff for 4 seconds, and the peek
  stays as it is.
- The window asks the core for the file 200 lines at a time near the rows that show, so a big file such as
  CPython's `Objects/unicodeobject.c` opens without waiting for all of it. The core reads them on the
  command's thread, never waiting for a lookup, and offline at any commit the Mirror holds. It keeps the
  last file it read, so the next chunk starts no git. A line ends at a lone `\r` too, as LSP counts lines.
  A chunk that fails once lines show leaves them, and the next scroll asks again.
- Highlighting a hit's file: the window asks the core for each chunk's spans beside its lines, as the
  Files tab asks for a chunk's rows and spans, and the two share one read of the file. A file the PR
  changes, at the PR's head or its merge base, takes its tree from the diff's Highlighter, so it looks as
  it does in the diff and isn't parsed twice. The Highlighter parses any other file whole, read from the
  Mirror at the hit's commit, or from disk outside the Repository, with the languages and colours the diff
  has, and reads each chunk's spans from that tree. It keeps the 4 files used last, in at most 50 MB beside
  the diff's trees, so the next chunk and a hit picked again parse nothing. A file on disk keeps the tree of
  the text its lines show, and one that changed is parsed again once its lines are read again. The lines
  wait up to 50 ms for their spans, then show plain until the parse is done, and the spans paint them when
  they come. So a file as big
  as `Objects/unicodeobject.c` doesn't hold up its lines. Its 15,489 lines at `69ac138c06` took the core,
  in an optimized build, 47 to 69 ms to read a chunk's lines, 110 to 135 ms more to parse the file for its
  first spans, and under a millisecond for each chunk's spans after that. A file Tsugiki doesn't
  highlight, or whose spans fail, shows plain.
- LSP counts a line's columns in UTF-16 code units, and so does the webview, so the picked word's column
  goes to ty as it is, and a hit's column comes back the same way.
- With no hit the peek says "No definition of X" and how to search for the name as text, and with no ty set
  up "Set up ty to go to definitions in Python". A lookup in a file of another language says Tsugiki can't
  go to definitions in it yet. A ty that can't start, or stops while it answers, says why in the peek, in the
  words of its row in Settings, and the next lookup starts a new one. The line that says to set ty up, or
  what went wrong with it, ends with Open Settings › Advanced, which opens the dialog at ty's row.
- ty reads the checkout and the Mirror, so a lookup works offline at any commit the Mirror holds.

## Go to definition in Python

- `F12` on the picked word, or `Ctrl+click` on a word (`Cmd+click` on macOS), runs the lookup `Alt+F12`
  runs, at the same commit. While it looks, the line over the diff says "Searching for the definition of
  X…", a peek on another word closes, and Esc stops it.
- With several hits it opens the Definition peek with their list, as VS Code does, and goes nowhere until
  the user picks one. The list takes the focus, so ↑ and ↓ pick a hit. In the peek, Enter or `F12` goes to
  the hit it shows, as a single hit would, and closes the peek, and so does Open in its header. Open waits,
  dimmed, while the core finds the hit's row, and takes no second press until then. A landing in the diff
  gives the diff the focus.
- The hits are counted once the window has applied what the core said of clangd's index before the
  answer. If the index is built while the core finds a single hit's row and names other places, the peek
  opens on those instead of going to the old hit.
- A single hit on a line a hunk shows: the diff scrolls there, opening the file if it is collapsed, picks the
  word at the hit's UTF-16 column on that side with the caret in place as a click would (so the next `F12`
  asks from it without a click), and marks the line for a moment (#1238). A hit at the head lands on the
  line's new side, and one at the base on its old side, which side by side marks and picks only that half. If
  no word sits at that column, or the row doesn't show that side, the line marker shows alone. While the
  row's chunk is still loading, the pending pick stays tied to that landing and applies once the chunk
  arrives; navigating away, a newer landing, or an intervening click or clear drops it. The core finds the
  row in the diff on show, from the hit's path and line at its side, the old path for a renamed file at the
  base.
- A single hit on a line of a changed file that no hunk shows: the diff opens the lines around it as it
  does for a thread on such a line, 3 either side with buttons above and below for the rest of the gap,
  then scrolls there and marks the line as above. The core finds the line's number at the head, which a
  hit at the base maps to through the gap or the end of the file that hides it. The lines come from
  the **Mirror** at the PR's head, as expanding a gap does, so this works offline at any commit the Mirror
  holds. A hit at the head picks the word at its column on the expanded row; a hit at the base picks a word
  there only when the hit's line text matches the head text the row displays, and otherwise marks the line
  alone (#1238). The line over the diff says it searches until they come, and Esc stops it then too. If they
  don't come, as the read failed or the file ends before the line, it opens the peek on the hit instead, and
  Open there says "No line of the diff shows path:line." for 4 seconds.
- With no hit, the line over the diff says "No definition of X at abc1234." and how to search for the name as
  text: the Search in the Rail action's key, or the command palette's View: Search in the Rail while it has
  none. It stays for 4 seconds, and for 8 in a `.rs` file.
- A single hit in a file the PR doesn't change opens the file view: that
  file, read-only, over the Files tab, at the hit's commit. So does a file the PR only renames, or whose
  mode alone changes, as the diff shows none of its lines. The window tells these files from the diff's
  list of files, by the new path at the head and the old path at the base, and asks the core for no row in
  them. The header says "← Back to PR #N's diff", the path, "at abc1234 · the PR's base of PR #N" (or head),
  and Read-only. The hit's line sits 3 rows from the top; the view marks it and picks the word at the hit's
  UTF-16 column once its chunk arrives (#1238), so the next `F12` asks from it without a click. Navigating
  away, a newer landing, or an intervening click or clear drops a pending pick before its chunk arrives.
  Opening a Text search match in the diff or a file view still scrolls to and marks its line without picking
  a word there.
- The file view shows the peek's code: the window asks the core for 200 lines at a time near the rows that
  show, read from the **Mirror** at the hit's commit, so `Objects/unicodeobject.c` opens without waiting for
  all of it, and it works offline at any commit the Mirror holds. Its lines are highlighted, sized and
  marked as the peek's are, with one column of line numbers, as a whole file has one side.
- The file view takes the focus, so the keys scroll it, and a file it can't read says why inside it, where
  the focus stays. The diff stays drawn under it, inert, and its
  keys wait: Back returns to the Files tab scrolled where it was, with the focus in the diff, and so does
  Esc. The Issue list's cursor stays on the PR's row.
- Each file view and each successful Go to definition jump is a stop in the Detail pane's history (#456,
  #1236), which belongs to its PR, so the cursor stays on the PR's row. A jump saves the diff or file view,
  the file and line, the caret position and the scroll position for both its source and its destination,
  counting a cross-view jump as a single step. `Alt+←` and `Alt+→` (and the history arrows, mouse buttons
  and palette commands) restore those stops without adding entries or running another lookup, put focus back
  in the code so the user can follow another definition from there, and try again to read a file view that
  couldn't be read before. A failed or cancelled lookup leaves history alone, and a new jump after going back
  clears the forward stops. Back and Esc from a file view are a step of their own, as Esc from a PR to its
  Issue is, returning to the diff scrolled where it was with focus in the diff, so `Alt+←` goes back to the
  file view they closed. A click on the PR's row while a file view shows is a step too: it switches tabs, as
  it does from the diff, and the file view stays behind in the history.
- The user follows symbols in the file view as in the diff (#457). A click puts the caret on a word and a
  double-click selects it; the picked word and its code line are highlighted (apart from the view's landing
  marker, #1239), and a running server highlights its other occurrences in the file at the view's commit and
  side (#839), as in the diff and the Definition peek. `F12` and `Ctrl+click` (`Cmd+click` on macOS) look it
  up at the view's commit and side, and the line over the diff shows in the view's header.
  The core looks up at the commits of the diff on show, so a view at a commit the PR has moved on from
  says so there for 4 seconds instead, as its lines would name other text.
  - A single hit in the same file scrolls the view there, marks that line in place of the one marked before,
    and records the source and destination in the history so `Alt+←` and `Alt+→` restore each location's
    caret and scroll within the same file view. Each landing scrolls, even to the line marked, and the caret
    moves to the word the hit names once its chunk has come, so the next `F12` asks from it.
  - A single hit in another file the PR doesn't change opens a new file view, one more place in the
    history, so `Alt+←` comes back to the view it was found from.
  - A single hit in a file the PR changes closes the file view and lands on its line in the diff as `F12`
    there does, opening the lines around it if no hunk shows it, and records the jump as a single history
    step.
  - Several hits open the peek with their list under the picked line of the file view. Open, Enter and
    `F12` there go to the hit the peek shows, as a single hit goes.
- `Alt+F12` in the file view opens the Definition peek under the picked word's line, and the lines after it
  move down. It sizes, scrolls into sight and follows a word picked in its code as the diff's peek does, and
  with no word picked there, `Alt+F12` looks up the file view's. A peek above the top line that opens,
  changes its rows or closes leaves that line where it is. Esc closes the peek and gives the focus
  back to the file view's code, and the next Esc goes back to the diff. One peek shows at a time, on what is
  on top: opening a file view closes the diff's peek, and Back, `Alt+←`, `Alt+→` and Go to definition into
  another view close the view's.
- The lookups read the Lookup checkout and the **Mirror**, so the file view follows symbols offline at any
  commit the Mirror holds.
- A hit outside the Repository opens the peek on it, and so does an answer with no hit to go to, which says
  why. On a hit outside the Repository the peek offers no Open, and Enter and `F12` leave it as it is. A hit
  in the Repository whose line the core can't find in the diff opens the peek too, and there Open, Enter and
  `F12` leave the peek and say "No line of the diff shows path:line." over the diff for 4 seconds.
- A development build gives `F12` to Go to definition too, and opens DevTools on `Ctrl+Shift+I` or from the
  palette.

## Go to definition in Rust

- Go to definition and the Definition peek work in `.rs` files as they do in Python, through rust-analyzer.
  The PR's changed Rust files open on it and switch views as Python's do on ty.
- rust-analyzer's binary is the one picked in Settings › Advanced, which `machine.toml` keeps as
  `[language_servers.rust-analyzer] path`. It has to be the one inside a Rust toolchain, which
  `rustup which rust-analyzer` prints: rust-analyzer then reads the standard library from that toolchain's
  `rust-src`, and runs its cargo and rustc. One outside a toolchain, such as rustup's proxy in
  `~/.cargo/bin`, doesn't start and the peek says why, as the checkout's files could then pick the programs
  it runs.
- We test with rust-analyzer 1.99.1 (58cf8f9c 2026-10-13), the rustup component of the Rust 1.99.1 that
  `rust-toolchain.toml` pins, which installs it with `rust-src`. The tests read its path from
  `TSUGIKI_RUST_ANALYZER`, which `just cargo-test` and `just rust-coverage` set from `rustup which`.
- rust-analyzer starts on the first lookup in a `.rs` file, never when a PR opens. It finds nothing in a file
  until it has loaded the workspace, so the core waits until rust-analyzer says it is quiescent, for at most
  30 s, while the peek says "Starting rust-analyzer…". On Tsugiki's own repository that first lookup takes
  about 9 s, and each lookup after it a few milliseconds. The servers' thread waits too, so a cancel or a
  lookup in Python waits behind that start, as it does behind ty's.
- A PR at other commits stops its Repository's rust-analyzer and cancels a lookup that waits on it, as the
  checkout moves. The next lookup in Rust starts a new one.
- A lookup never runs the Repository's code. rust-analyzer runs no build script, builds no proc macro, and
  runs no `cargo check` or diagnostics. Cargo works offline, so it downloads nothing, and resolves the
  dependencies its cache holds. A dependency it lacks leaves lookups in the workspace and the standard
  library working.
- A name inside a proc macro's input, such as one in `collect_commands![...]`, finds nothing: rust-analyzer
  links a name in a macro call only through the expansion, and a lookup builds no proc macro. With no hit in
  a `.rs` file, the line over the diff and the peek also say "rust-analyzer doesn't expand proc macros.",
  and the line stays 8 seconds so the user can read both sentences.
- What rust-analyzer starts runs with the toolchain rust-analyzer is in: `RUSTUP_TOOLCHAIN`, `CARGO` and
  `RUSTC` name it, whatever toolchain the checkout's `rust-toolchain.toml` names, and `RUSTUP_AUTO_INSTALL=0`
  stops rustup installing one. An empty `RUSTC_WRAPPER` beats a wrapper the checkout's `.cargo/config.toml`
  names.
- rust-analyzer 1.99.1 reads a `rust-analyzer.toml` at the checkout's root. It refuses `procMacro.enable`
  there, and a `cargo.buildScripts.enable = true` there builds nothing, which a test checks. It also reads
  the user's own `rust-analyzer.toml` in their config folder.

## Go to definition in C

- Go to definition and the Definition peek work in `.c` and `.h` files as they do in Python, through clangd.
  The PR's changed C files open on it and switch views as Python's do on ty.
- clangd answers only in a document it was sent, where ty and rust-analyzer read a file from disk (#750). So
  a lookup in a file the PR doesn't change, such as a header Go to definition opened in the file view, first
  opens that file with its text in the Lookup checkout. Its text is the same at the base and the head, so a
  lookup from the other side leaves it be. Each such file opens once, and the last 16 asked about stay open:
  a 17th closes the one asked about longest ago. A file the checkout can't give stays closed, and the next
  lookup in it tries again. ty and rust-analyzer get none of this, and go on reading those files from disk.
- clangd's binary is the one picked in Settings › Advanced, which `machine.toml` keeps as
  `[language_servers.clangd] path`. clangd reads its built-in headers from `lib/clang` beside its `bin`
  folder, so it stays in the folder its release unpacks to. We test with clangd 23.1.0, which
  `just test-servers` fetches whole. The tests read its path from `TSUGIKI_CLANGD`, which `just cargo-test`
  and `just rust-coverage` set.
- Each Repository gets its own clangd, which starts as ty does: when a PR that changes a `.c` or `.h` file
  opens, or on a lookup that comes first. A PR at other commits gets a new one. It runs with
  `--background-index --background-index-priority=low -j=4`.
- In a Repository with CPython's layout, recognised by `Include/patchlevel.h`, Tsugiki writes clangd a
  `compile_commands.json` into `repos\<owner>__<name>\servers\clangd\`, beside the Lookup checkout, and
  starts clangd with `--compile-commands-dir` set to it. It has one entry for each C file under `Objects/`,
  `Python/`, `Parser/`, `Modules/` and `PC/` in the checkout, which holds the PR's added files too, and
  leaves out the vendored `libmpdec`, `expat` and `_hacl`, `Objects/mimalloc`, which builds only as part of
  `Objects/obmalloc.c`, and `Python/bytecodes.c`, the source of the generated interpreter cases. Each entry
  gets the flags CPython's Windows build gives `pythoncore`: `-xc -std=c11
  --target=x86_64-pc-windows-msvc`, `Include`, `Include/internal`, `Include/internal/mimalloc` and `PC` as
  include folders, and `WIN32 _WIN32 _WIN64 _M_X64 Py_BUILD_CORE Py_BUILD_CORE_BUILTIN Py_ENABLE_SHARED`.
  Each start writes it again, so each move does too. clangd keeps its index in `.cache\clangd\index\` in the
  same folder, outside the checkout.
- Elsewhere clangd uses its own defaults, and finds a `compile_commands.json` the Repository holds. Without
  one it indexes nothing, so it finds definitions only in the file and the headers it includes.
- Nothing is configured or built: clangd reads the flags Tsugiki wrote, and runs no compiler to ask for its
  include folders unless `--query-driver` allows it, which Tsugiki never passes.
- Only the flags for Windows are known. macOS and Linux need the `pyconfig.h` that `configure` generates, so
  they wait for the macOS checks before 1.0.
- Until clangd's index holds the file that defines a function, a lookup lands on its declaration in a
  header. clangd 23.1.0 indexed the 453 files of CPython's core at `ce4ac8c045` in 80 s, after which
  `PyErr_Format` in `Objects/typeobject.c` landed in `Python/errors.c`.
- clangd reports its index through `$/progress` on its `backgroundIndexProgress` token, each report counting
  the files as `120/452`. A thread of each clangd's own reads them into a `latest::channel`, and wakes the
  servers' thread when that is news: a new state, the first count, or a new count once a second has passed.
  So CPython's 452 reports wake it about once a second, and the peek redraws as often. A count it held back
  goes out once the second has passed, though clangd says nothing more.
- An answer that comes while clangd indexes shows a line under the peek's header: "clangd is indexing (120
  of 452 files): this may be a declaration", or without the counts before the first report. The core says
  how far clangd has got on a channel of the lookup's own. Once the index is built, the core asks clangd
  again and sends the places it names on that channel, and the peek shows them in place of the old hit,
  without the line. A hit at the same line keeps its code and scroll. A lookup asked while clangd indexed,
  whose answer comes once the index is built, is asked again at once.
- clangd reports an index only once it has read its compile database, as the first file opens, so its first
  answer may come before. The core then watches without a line, and the line shows if clangd starts to
  index. Without a compile database clangd never reports one, and the watch comes to nothing.
- The window keeps what the core says of the index until a peek shows the answer, as it may hear it before
  the answer, or while Go to definition finds the hit's row. Closing the peek cancels the lookup, and so
  does Go to definition when it shows no peek, as it lands on a row, opens the file view or finds nothing.
  A newer lookup ends it too. The core then stops watching and asks clangd nothing more. A clangd whose
  index a lookup watches isn't idle. If clangd stops first, crashed, for a removed Repository or a PR at
  other commits, the core says so and the line goes, leaving the answer. The same goes for a lookup asked
  again that clangd fails, and clangd keeps the index it built. A peek opened once the index is built shows
  no line.
- The window may cancel a lookup before the core takes it, as the two travel apart. The core keeps the
  last 16 cancels that matched no lookup, as each closed peek sends one, and a lookup one of them names
  answers that it was cancelled and leaves the lookup running and the watch be.

## When clangd can't answer

clangd fails in ways that look like wrong answers, so Tsugiki names three of them (#684). Each is a
`ServerProblem` that clangd's row in Settings › Advanced shows as its state. In the peek it takes the place of
"No definition of X", with the link to the row; a lookup that finds something shows what it found. Once the
index is built, nothing found again leaves the problem in place. When two come, the row keeps the one that
explains more, in this order.

- **Built-in headers missing.** clangd looks for its own headers, such as `stddef.h` and `stdint.h`, in
  `..\lib\clang\<N>\include\` beside its binary, past links, and a bare name is found through `PATH`.
  Tsugiki reads `lib\clang` and looks for a `stddef.h` in a version folder of it: on Apply of clangd's path,
  once `--version` has named clangd, on each start, and when clangd can't find a header of the system's (see
  the next item). Without one: "clangd's built-in headers are missing. Unpack the whole archive, not just
  clangd.exe", which names `clangd` off Windows. The problem belongs to the program, so a start keeps it, and
  the row keeps the version `--version` printed. With MSVC's headers, clangd finds the UCRT's `stddef.h` and
  may never report one missing.
- **System headers missing.** The thread that reads clangd's events hands its diagnostics on the open files,
  the PR's and those lookups opened, to a thread of their own, which reads the disk and git. A header clangd
  can't find stops its parse of the file, so it reports the first only: `'stdlib.h' file not found` on the
  include, or, for a header a
  file the open one includes includes, `In included file: 'stdlib.h' file not found`, with a note after a
  blank line that names that file as `<path>:<line>:<column>:`. A header of the system's is `stddef.h`, or
  one written in angle brackets, in the open file or in the file the note names, that no file of the PR's
  head is at or ends in. One `git ls-tree` per clangd lists those files, once a header is missing; while git
  fails, a header in angle brackets says nothing, and the next one asks git again. A header in quotes, as a
  generated one is, and one of the Repository's, as `<mpdecimal.h>` is for
  `Modules/_decimal/libmpdec/mpdecimal.h`, say nothing. With the built-in headers there, a header of the
  system's says "clangd can't find system headers: stdlib.h", and on Windows adds ". Install the MSVC build
  tools or the Windows SDK".
- **The index never starts.** No `$/progress` on clangd's index token within 60 s of the first file opened:
  "clangd isn't indexing. Definitions in other files will land on header declarations". A report that comes
  later clears it. A clangd without a compile database never indexes, so outside CPython's layout this shows
  a minute after the first C file opens, unless the Repository holds a `compile_commands.json`. A clangd
  started with no file open, as for a PR that only deletes C files, waits from the first file a lookup opens
  on it.

Built-in headers missing from the program's folder belong to the program and show for every Repository,
until a start finds them or the path changes. A problem a running clangd reports, missing built-in headers
included, belongs to that Repository's clangd: a start clears it, and clangd reports the missing header
again once a file opens. An idle stop replaces it with Stopped (idle). A problem that comes from a clangd
stopped since is dropped. The tests play each problem with a fake clangd: a folder without `lib\clang`, a
fake that reports `'stdlib.h' file not found`, and one that doesn't report its index within a limit the test
sets to 300 ms.

## Setting up a server

- Settings › Advanced has a row for each server ([settings.md](settings.md)). On Apply, a server whose path
  changed stops, so the next lookup starts the new program, and a thread of its own runs the program once
  with `--version`, for at most 10 s. A first line that doesn't name the server, as a word of its own,
  says "This isn't clangd: <first line>". A program that doesn't start says "clangd didn't start: <OS
  error>". The version is the first word of that line that starts with a digit, and one we didn't test
  says "Tested with 23.1.0; you have 22.1.0" and is still used. For clangd, the check then looks for its
  built-in headers (see "When clangd can't answer"). A check that comes back after the path changed again
  is dropped, and so is one that comes back after a server started from the new path: the server's own
  answer outranks it.
- The servers' thread reads the paths as Tsugiki starts, and again when the Settings dialog opens or
  applies. Until then it starts servers from the paths it read last, so a hand edit to `machine.toml`
  takes effect at the next of those, as other settings do.
- A start runs no `--version` check: the version comes from the server's answer to `initialize`, and a
  start that fails says why on the row and in the peek. A clangd start looks for its built-in headers again.
- A row shows the server as it stands for the Repository that last opened a PR with a file the server
  reads, or last looked a name up: the window's open Repository, once it has done either. Its state is Not
  set up, Ready (set up, and not running for that Repository), Running, Stopped (idle) after the idle time
  stopped it, or its last problem there, until it starts again. A failed `--version` check shows for every
  Repository until a server starts from that program. A server that exits on its own says "clangd stopped
  (exit code N)", with the end of its error output under it. The next lookup starts it again. One that
  exits while it answers a lookup answers with that problem.
- The rows are the core's. The servers' thread writes them, the window asks for them as the page opens,
  and an event brings each change. `ServerProblem` in `core/src/definitions/health.rs` names each problem,
  and both the row and the peek's answer carry it, so a new kind needs its words in
  `ui/src/lib/state/server-words.ts`.
- Each server copies its error output, as it comes, to `servers\<name>\<name>.log` beside the Repository's
  Lookup checkout, under `repos\<owner>__<name>\`. Each start keeps the last log as `<name>.old.log`. A log
  that can't be written leaves the server running without one. Open log on a row opens the log of the open
  Repository's server in the system's program for it.

## When a server stops

- A server that no lookup has reached for 30 minutes stops: Tsugiki sends `shutdown`, then `exit` once the
  server agrees. Settings › Advanced changes the time, which `machine.toml` keeps as `[language_servers]
  idle_minutes`, and it applies at the next idle check, which Apply brings on. A value that isn't a whole
  number above 0 counts as unset. A lookup that runs keeps its server, and its answer counts
  as a use. A lookup that watches clangd's index keeps clangd too. The next lookup starts the server again:
  clangd's index stays on disk, so it doesn't index from scratch. Opening the same PR again starts nothing.
- Quitting Tsugiki stops every server the same way, and waits for them within the second it gives all its
  threads to stop. A server that hasn't agreed 5 s after `shutdown`, or hasn't exited 5 s after `exit`, is
  killed.
- On Windows each server runs in a job object that kills the server and the processes it started when
  Tsugiki's process ends, so a crash leaves no server behind. `crates/lsp/tests/crash.rs` kills a parent
  process that stands in for Tsugiki. Off Windows a crash only closes the server's input, which waits for
  the macOS checks before 1.0.
- Removing a Repository stops its servers, cancels a lookup that waits on one, and waits until the servers'
  own processes have ended: the core's `Definitions::remove`, which #543 calls. A process a server started,
  such as rust-analyzer's `cargo`, may still be ending then, so a delete of the folder retries. Switching
  to another Repository leaves them to the idle time.

## Text search

- The core searches the open PR's code at its head, on ripgrep's `grep-regex` and `grep-searcher`. It reads
  the files the PR doesn't change and the ones it adds from the **Lookup checkout**, and the head's text of
  each file it changes from the **Mirror**. The files it deletes aren't searched. Links and submodules hold
  no text, so they aren't either. It needs nothing but the Mirror and the checkout, so it works offline at
  any commit the Mirror holds.
- A query is a literal that matches whatever the case, inside a longer word too, as in VS Code. Match case,
  whole word and regex each change that, and a regex reads as Rust's regex crate reads it. A line ends at a
  line feed, and `$` matches before a `\r\n` too. A regex that doesn't parse returns the regex crate's
  error and nothing runs, and the query running goes on.
- A file that holds a NUL byte is binary and skipped, as git and ripgrep skip one. A Generated file is
  searched, and its results say it is one: the `.gitattributes` in the Lookup checkout mark it
  `linguist-generated`. Those are the base's and any the PR adds, where the Files tab reads the Target
  branch's, as an index of the base to read them from would take longer than the search. git is asked about
  each batch of files that hold a match, so the first results don't wait on the whole tree.
- Each result is a file's path with each line that holds a match: its number, its text and where each match
  is in UTF-16 code units, as the webview counts. A line longer than 250 characters shows 250 of them,
  starting 50 before its first match unless the line ends sooner, and says which ends it cut. A match that
  doesn't fit isn't shown and doesn't count.
- The results reach the window in batches as files finish, in order of paths: each batch holds the files
  that finished while git said which of the last batch's are generated. A
  search stops at 5,000 matches and says so. The files that make up those 5,000 are the ones read first,
  which can differ from one run to the next. A new query cancels the one running: it starts no more git,
  reads no more files, and what it found doesn't reach the window. Nothing holds the checkout still during a
  search, as it moves only when another PR opens, and the window then asks a new query.
- A query that arrives while the Lookup checkout moves waits for the move, and after 100 ms it says that it
  waits. With no Lookup checkout, as when its last move failed, it says there is nothing to search.
- It runs off the window's thread, on up to 4 threads: 3 read files from disk and one reads the PR's files
  from the Mirror. On CPython's main branch a whole-tree search takes about 0.2 s once the files are in the
  disk's cache.
