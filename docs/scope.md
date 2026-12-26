# Tsugiki scope

Terms in **bold** are defined in [CONTEXT.md](../CONTEXT.md). The reasons behind the architecture are in
[docs/adr](adr/). Open points to check or decide before building are filed as [GitHub
issues](https://github.com/tsugiki/tsugiki/issues): project tasks, not **Issues** in the glossary sense.

## v1

The order in which v1 is built is in [build-order.md](build-order.md). This file names what v1 does, and each
section's file in [devel/](devel/) says how it behaves. Read the files a ticket touches.

- Tsugiki replaces the email inbox for the **Repositories** the user adds: their GitHub work is taken in
  there, and a single Issue or PR is opened in the browser only now and then. Repositories that aren't added
  stay outside Tsugiki.

### Platform and stack ([platform.md](devel/platform.md))

- A Tauri desktop app for Windows and macOS, with diffs drawn and highlighted by Tsugiki itself.
- Performance budgets on CPython.
- Code from Tsugiki's own mirror through the `git` CLI, and everything else from the GitHub API.
- `tsg`, the one executable, which also opens a link or an Issue in the running app.
- Unsigned releases built from a tag, and a notice when a new version is out.

### Token ([token.md](devel/token.md))

- The GitHub token from gh or a personal access token, held only by the Rust core.
- The Account page, which says what the token lets Tsugiki do and guides the user to a narrower one.
- Read-only for a Repository the token can't write to, or that the user chose Read-only for.

### Repositories ([repositories.md](devel/repositories.md))

- Any number of Repositories, worked in one at a time, each with its own Workbench, Filters, Pinned issues
  and **Conventions**.
- The **Home page**, which lists them and onboards a new user.

### Layout ([layout.md](devel/layout.md))

- Three panes like a mail client: the **Sidebar**, the **Issue list** and the **Detail pane**. The panes can
  be resized, and the first two hidden.
- Esc, which closes what is on top, one thing at a time: a dialog, the palette or a Peek, a Definition peek
  or the diff's search, the file view, which goes back to the diff, and last a PR, which goes back to its
  Issue.
- Showing only the Detail pane, and Reset Layout.
- The **Home page** in place of the panes: the Repository picker's first row and "Go to Home" in the command
  palette open it, a Repository's row opens that Repository on its Workbench, and Esc and `Alt+←` go back to
  the Repository the user came from.

### Status bar ([status-bar.md](devel/status-bar.md))

- The status bar, for what is app-wide: who is signed in or being offline, problems, sync status and the
  background work, unsent Pending reviews, the hour's GitHub points, a newer version, a chord's first key,
  and the request to GitHub that is slow to answer.

### Links ([links.md](devel/links.md))

- Where a link opens: an Issue or PR of the current Repository in the Detail pane, with back and forward
  history; one elsewhere on GitHub in a **Peek**; anything else in the browser.

### Settings ([settings.md](devel/settings.md))

- The Settings dialog, with six pages in its left column: General, Account, Repositories with a page for
  each Repository under it, Sync, Keyboard and Advanced.
  - General: Appearance, Diff, Issue list, Alerts, Status bar with a switch for each of its parts, and
    Updates.
  - Account: who is signed in and where the token comes from.
  - Repositories: each one on a line, and Add repository. A Repository's page holds its Conventions, its
    first sync, its Filters, its Muted authors, and its mirror on this machine.
  - Sync: how often the Workbench and the open Issue or PR refresh, the GitHub API sizes, and the points
    used this hour.
  - Keyboard: every action's key, which the user can record anew, clear or reset.
  - Advanced: each language server's program, version, state and log, and the time an unused server waits
    before it stops; the editor command, the settings file, the data folder and the log, and Export and
    Import database.
- Each change in the dialog shows at once. Apply keeps the changes, and Cancel, Esc or ✕ puts them all back;
  with nothing changed the button reads OK. The few actions Cancel can't undo, such as Remove repository,
  confirm and act at once. Each setting says where it is stored, and the rare setting that waits for a
  restart says so.
- Two TOML files, one that travels between machines and one that stays, and a portable mode.
- `[appearance]` in `settings.toml`: `theme`, the **Theme** the window shows or `"system"` to follow the
  system, and `light_theme` and `dark_theme`, the **Theme** of each side that following the system shows.
- A `themes` folder beside `settings.toml`, which holds the user's own **Themes**.
- `[diff]` in `settings.toml`: `files`, whether each PR's Files tab opens on all its files or one at a
  time, and `peek`, whether the Definition peek opens under its line or split below the code.

### Themes ([themes.md](devel/themes.md))

- A **Theme** for each side, light and dark, that colours the whole window and follows Windows when it
  changes sides, unless the settings name one **Theme** to show. VS Code's Light Modern and Dark Modern and
  Gruvbox's Light Hard and Dark Hard are built in.
- A theme picker on `Ctrl+K T` that previews each **Theme** on the window and saves the one picked.
- The user's own **Themes** as TOML files that set a few tokens and take the rest from another **Theme**,
  and Reload themes on `Ctrl+K R`.

### Workbench ([workbench.md](devel/workbench.md))

- The **Workbench**, the **Inbox**, **Filters**, **Pinned issues** and the **Built-in views**, with counts
  in the Sidebar.
- **Needs attention**, **Standalone PRs**, **Dependency updates**, and hiding an item with Archive, Mute and
  Mute author.
- Mark Seen, which moves **Last seen**, and Mark Unseen, which flags an item **Marked unseen**. Opening an
  item marks nothing, so it keeps its place in the list.
- The Issue tree: Origin PRs with their Backports, **Draft PRs** and **Stacked PRs**.

### Review state and activity ([review-state.md](devel/review-state.md))

- Each PR is **Unreviewed**, **Reviewed** or **Stale review**. A **Review** is a review on GitHub or a
  **Local mark**, and one that only replies to existing threads doesn't count.
- Each open PR with the user's Review is checked in the background once the mirror has a head that differs
  from the reviewed commit, so its row, Needs attention and the counts are right without opening it. A Stale
  review's hover lists the files changed since the Review, and names those changed only in whitespace.
- While a check waits, the PR keeps its last verdict. A check that can't run, as when the mirror isn't cloned
  or git is too old, is a Stale review whose hover says why.
- A merged or closed PR keeps the verdict of its final head, and never Needs attention.
- A **Bot backport** shares its Origin PR's review state, and its Stale review is counted once.
- **Last seen** and **New activity**.

### Alerts ([alerts.md](devel/alerts.md))

- An **Alert** for what only the user can unblock.

### In-app review ([review.md](devel/review.md))

- The whole PR as one list, unified or side by side, with hidden lines on demand, any file collapsible to its
  header, Generated files collapsed from the start, and the NEWS entries on top.
- Comments on one line or a range of lines, with the mouse: Shift+click a second line number or drag across
  line numbers. A range stays within one hunk of one file, may mix sides in the unified view, and is named
  in the composer and on the draft card.
- Each file header shows GitHub's Viewed checkbox at its right end, and a click on it, `Ctrl+K V` or "Toggle
  Viewed" in the command palette marks the file Viewed on GitHub or takes the mark off. Ticking collapses
  the file at once and sends the mutation behind it, keeping its place in the list and scrolling it to the
  top when its header sat above the viewport, so the next file comes into view. Unticking opens it, and the
  chevron leaves the mark alone. If GitHub refuses the change, the box unticks, the file opens and the
  status bar names the reason. An unknown outcome reads the mark back, counting it as sent if it changed
  and sending it once more if not. A Viewed file starts collapsed, and a file Changed since viewed starts
  open unless it is Generated, with "Changed since viewed" beside its checkbox. The Files tab's header
  counts Viewed files, Generated ones as well. On an older diff the checkboxes hold back with the
  threads. On a Read-only Repository the checkbox is off with "Read-only · change the token on the Account
  page", and offline it is off with "Offline · mark it once the connection is back" and queues nothing.
  Viewed has no effect on review state, Needs attention, Last seen or New activity.
- One file at a time, as an option beside the whole list.
- A rail on the right of both tabs, with tabs of its own, each opened by its button and key. Its Files tab,
  which the Files button and `Ctrl+K F` open, holds the tree of the PR's files. Its Review tab, on
  `Ctrl+K W`, lists the drafts of the user's Pending review, opens one in the Files tab, and opens by
  itself while the PR has a Pending review. Its Search tab, on `Ctrl+Shift+F`, searches the PR's code and
  opens a match in the diff or the file view.
- On a **Stale review**, a line over both tabs that names the reviewed commit and counts the files changed
  since, with Review changes, which opens Files at the first of them. Their headers say "changed since your
  Review" or "whitespace only", and the files the Review left unchanged start collapsed, with one command to
  open them all. The diff stays the whole PR.
- Threads in place, **Outdated threads**, folded resolved and hidden comments, and each Review as one block
  in the Conversation tab.
- A **Definition peek** under the line of the word the user picked, which pushes the rows after it down
  and names where ty says the word is defined in Python, at the PR's head or at its base for a removed
  line. The user supplies ty, and picks it in Settings › Advanced, which keeps its path in `machine.toml`.
  Split, the peek opens below the diff instead, which stays where it was.

### Comments ([comments.md](devel/comments.md))

- Comments on a line or a range into the user's **Pending review** or sent at once with no Pending review
  open, replies, resolving, `suggestion` blocks, and comments on the whole PR.

### Go to definition ([definitions.md](devel/definitions.md))

- **Go to definition** and **Definition peek**, which open a file outside the diff read-only. A word in the
  peek's code opens its own peek in place, with a breadcrumb back, and a word in that file follows on as in
  the diff.

### Mirror ([mirror.md](devel/mirror.md))

- Each Repository's **Mirror**, which Tsugiki clones and keeps in shape, borrowing objects from the user's
  clone if asked.
- Open in editor on the **Review checkout**.

### Sync ([sync.md](devel/sync.md))

- Tiered polling, a first sync sized to the Repository, and older items on demand.
- One local database for all Repositories, with Export database and Import database.
- **Offline**: the cached data on screen, and what waits on GitHub sent once it answers.

### Keyboard ([keyboard.md](devel/keyboard.md))

- Every action from the keyboard, with default keys, and remapping.
- `[keys]` in `settings.toml`, one line per remapped action: `archive = "a"`, `local_mark = "ctrl+k m"`, or
  `""` for no key. A line Tsugiki can't read shows in the status bar, and its action keeps its default.
- The command palette, quick open of the Repository's Issues and PRs by number or title words and of the
  files in the current PR, and the list of the current view's keys.
- `Ctrl+K` chords, such as `Ctrl+K T` for the theme picker, `Ctrl+K R` to reload themes and `Ctrl+K V` to
  toggle Viewed on the file at the top of the Files tab's viewport.
- `Alt+F12`, which opens the Definition peek on the picked word, in the diff, the file view or the peek, and
  Esc, which closes it.
- A keyboard caret in the PR diff, which the arrow keys move through displayed code lines while the diff's
  code holds focus, with `Ctrl+↑` and `Ctrl+↓` (`Option+↑` and `Option+↓` on macOS) to scroll the diff.
- Tsugiki's keys over the webview's browser shortcuts.

## Not in Tsugiki

- Merging, editing labels, and requesting reviewers. These stay on GitHub.

## Later

- An interdiff showing only what changed since the user's last Review, built on `git range-diff`. It will be
  prototyped before it is built.
- LSP-based navigation (clangd, pyright) as a second implementation of symbol lookup.
- Drafting comments offline, with an outbox that pushes them into the Pending review on reconnect.
- Merging from Tsugiki in **Maintained repositories**, including Dependency updates in one go. Until then
  merging, labels and reviewers stay on GitHub.
- Linux support, which needs the diff renderer's performance checked on WebKitGTK first.
- A token per Repository owner, for fine-grained tokens that write to Repositories of several owners.
- Signed releases: Developer ID signing and notarization on macOS, and code signing on Windows.
- Updating in the app with Tauri's updater, instead of a notice that links to the release.
- A search box in Settings that finds a setting, a key or a Repository across all pages. Variant A of the
  Settings prototype (branch `prototype/app-shell`) has one to start from.

## Ruled out

- Detecting missing Backports. Version labels on Issues don't reliably show which Backports are wanted.
- Importing gh-dash configuration.
- Using GitHub notifications as the baseline for New activity. That baseline is Last seen.
- Using GitHub notifications to decide what is waiting on the user, or covering repositories the user hasn't
  added. Tsugiki works it out from GitHub's data for the added Repositories only.
- A combined Workbench across Repositories. Conventions differ, Issue numbers clash, and CPython's volume
  would bury the rest.
