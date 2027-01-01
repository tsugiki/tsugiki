# Changelog

Release notes for Tsugiki. Keep "WIP" current as changes land, and rename it to
`## Version X.Y.Z (YYYY-MM-DD)` in the PR that sets the version. The release workflow uses that section as the
release's body, and fails without it
([ADR 0012](docs/adr/0012-unsigned-v1-releases-from-a-tag-attested-and-checked.md)).

## WIP

## Version 0.3.13 (2027-01-01)

Post review comments without opening a Pending review, edit comments, titles and descriptions, and place an
unsent review comment again after its lines change.

### Added

- With no Pending review, the Files tab's line, range and reply composers show Comment now beside Start a
  review. It sends the comment at once, and `Ctrl+Shift+Enter` sends it. If a Pending review appears before
  it sends, Tsugiki keeps the text and switches to Add to review.
- Submit the Review tab's form without a Pending review. Approve needs no summary; Comment and Request
  changes need one. If a refresh reveals a Pending review before sending, Tsugiki stops and shows the review
  instead.
- If a push changes the lines an unsent line or range comment targets, sending stops and Tsugiki moves the
  text above its file's threads, or above the diff when the file is gone, with the former lines and short
  commit struck through. Click a line number in the current diff to place the text there, then Send. The
  text survives reopening the tab and restarting Tsugiki.
- Edit your own posted comments: a Conversation comment on an Issue or PR, and a submitted review comment
  in a thread. Edit opens the comment in place with its raw Markdown, and Save changes it on GitHub. Unsent
  edits survive navigation and restarts, and edits made offline are kept as Unsent text. Another author's
  comment shows no Edit, and on a Read-only Repository comments and items offer only Open on GitHub to
  edit.
- Edit the title and description of an Issue or PR you may change. Edit beside either opens both fields,
  with the description's raw Markdown, and Save sends what changed. A new title shows in the Issue list,
  Quick Open and the view, and an empty title blocks Save.

### Fixed

- The status bar's top divider stays straight with the countdown ring, its parts stay centered when a status
  wraps onto two lines, and Offline tints the whole bar.
- An unsent edit or comment saved during a refresh no longer reappears after a later read drops the comment
  it replaced. A delayed save no longer overwrites text Tsugiki moved to a new line, or restores text at the
  line it moved from.

### Database

0.3.13 upgrades the database and keeps a backup as `tsugiki.db.v64.bak` when upgrading from 0.3.12, or
`tsugiki.db.v<N>.bak` for the starting schema of an earlier release. The upgraded file requires 0.3.13 or
later. To go back, close Tsugiki and replace `tsugiki.db` with the backup.

The existing cache stays in place and needs no full resync.

## Version 0.3.12 (2026-12-23)

Write and submit a GitHub review from Tsugiki. The rail's Review tab lists your Pending review's drafts.
Click a draft to open its thread in the Files tab.

### Added

- Start a review or add a draft from either side of the side-by-side diff. Shift-click a second line number
  or drag across line numbers to comment on a range within one hunk.
- Reply under an expanded thread in the Files tab. Tsugiki adds the reply to your Pending review or starts
  one if needed, and restores unsent reply text when you reopen the composer.
- Edit a draft in place from the Files tab. After deleting a draft, choose Undo within ten seconds. Tsugiki
  keeps the text if it can't restore the draft. Deleting the last draft also removes its Pending review.
- In the Review tab, submit the Pending review as Comment, Approve or Request changes. Comment and Request
  changes require a summary or a draft. Discard review asks for confirmation before removing the review
  and its drafts from GitHub.

### Changed

- Submitting a review clears the review request as a reason the PR needs attention. A new review request can
  bring the PR back to Needs attention.

### Fixed

- If GitHub's response to a review submission or draft edit is lost, Tsugiki checks the review or comment
  on GitHub before allowing another attempt. Tsugiki keeps the unsent text when it can't confirm the write.

### Database

0.3.12 upgrades the database and keeps a backup as `tsugiki.db.v58.bak` when upgrading from 0.3.11, or
`tsugiki.db.v<N>.bak` for the starting schema of an earlier release. The upgraded file requires 0.3.12 or
later. To go back, close Tsugiki and replace `tsugiki.db` with the backup.

The existing cache stays in place and needs no full resync.

## Version 0.3.11 (2026-12-20)

Start a Pending review from the unified PR diff, or add a line comment to a review already in progress.

### Added

- Click a line number in the unified diff to open a comment box. Choose Start a review or Add to review,
  or press `Ctrl+Enter` to send. Escape or Cancel keeps the text for the next time that line is opened.
- The performance HUD, recordings and slow-open log distinguish PR opens from Issue opens.
- Tsugiki logs the duration and GitHub request count for each phase of a successful Repository refresh
  that took at least 30 seconds of active time.

### Changed

- Click the countdown ring in the status bar to refresh. Its tooltip shows the last successful sync
  time and the countdown to the next automatic refresh.

### Fixed

- If a newer push moves an unchanged line, Tsugiki finds the line before sending the comment. If the
  line changed, Tsugiki keeps the text for re-placement. If GitHub places a sent comment on a newer push
  and the placement no longer matches, the draft shows a “check its line” warning.
- If a review comment send is interrupted, Tsugiki checks GitHub for the comment before allowing a retry,
  even after a restart. If GitHub has no matching comment, Tsugiki keeps the text and shows “Not sent”.

### Database

0.3.11 upgrades the database and keeps a backup as `tsugiki.db.v56.bak` when upgrading from 0.3.10, or
`tsugiki.db.v<N>.bak` for the starting schema of an earlier release. The upgraded file requires 0.3.11
or later. To go back, close Tsugiki and replace `tsugiki.db` with the backup.

The existing cache stays in place and needs no full resync.

## Version 0.3.10 (2026-12-20)

Mark PR files Viewed on GitHub and resolve review threads from Tsugiki. The PR header shows change counts and
CI progress. Saved Filters refresh their results on upgrade.

### Added

- The Files tab shows how many files GitHub has marked Viewed and starts Viewed files collapsed. Use the
  checkbox in a file header to change its mark, or press `Ctrl+K V` to toggle Viewed on the file at the top
  of the Files tab's viewport. Files changed since they were viewed are labelled in the diff.
- Resolve and unresolve review threads in the Files tab or Conversation when GitHub allows it.
- The PR header shows total additions, deletions and files changed. The diff headers and the rail's Files
  tree show each file's counts.
- The PR header shows CI progress. Click it to see failed, in-progress and finished checks and open their
  details on GitHub. While Offline, the header shows the last known checks for the current PR head.
- Expand Start-up in the performance HUD to see when each Workbench start-up phase began and how long it
  took. The start-up log records the same breakdown.

### Changed

- The diff highlights the caret's line and gutter on whitespace, punctuation and empty lines as well as
  on words. The Keys dialog lists the diff's scroll shortcuts when the code region has focus.
- Go to definition and Definition peek show how to search for the word in the rail when a lookup has no
  result. In Rust, the hint also explains the proc macro limitation.

### Fixed

- Saved Filters revisit recent changes, such as a closure, after GitHub's search has had time to catch up.
- Go to definition and text search use the revisions in the diff on screen, even when a diff read finishes
  late. Language servers started before the PR opened now get its changed files for later lookups.

### Database

0.3.10 upgrades the database and keeps a backup as `tsugiki.db.v51.bak` when upgrading from 0.3.9, or
`tsugiki.db.v<N>.bak` for the starting schema of an earlier release. The upgraded file requires 0.3.10 or
later. To go back, close Tsugiki and replace `tsugiki.db` with the backup.

The cache stays in place. Tsugiki runs a full search once for each saved Filter on refresh, including
Filters switched off the Workbench. Existing results stay visible until the new results arrive.

## Version 0.3.9 (2026-12-16)

The PR diff gains a keyboard caret, and Go to definition adds stops to Detail history. The status bar shows
when the next refresh is due and how far the current sync has got. Conversation drafts survive restarts,
including an interrupted send.

### Added

- Focus the PR diff and use the arrow keys to move the caret through displayed code. The diff highlights the
  picked word and its line, and a running language server highlights other occurrences of the same symbol in
  scope.
- Go to definition puts the caret on the destination word. Back and Forward restore the source and destination
  positions, including jumps between the diff and the read-only file view.
- Open PRs with merge conflicts show a warning in the PR header, list rows and PR trees.
- The status bar shows a ring and countdown until the next automatic refresh and elapsed time during a
  refresh. During a first sync, the tooltip gives elapsed time and estimates time left for phases with
  a stable total and enough completed work.
- The Conversation box shows a byte count near GitHub's comment size limit and blocks Send and Comment and
  close if the text exceeds the limit.
- Needs attention includes new open Issues filed by the signed-in user after the Repository's first sync.
  Turn on "I maintain this repository" in its Settings to see new Issues from other authors too.

### Changed

- Tsugiki saves Conversation drafts as they change and restores them when the item opens again.
- A confirmed Conversation comment or Close advances the item's Last seen to the original submission time
  and clears Marked unseen.
- Read-only Repositories hide empty Conversation boxes and offer Copy and open on GitHub for an existing
  draft. A permissions refusal from GitHub on a fine-grained token can mark the Repository Read-only. While
  Offline, the box still accepts edits and keeps Send and Comment and close disabled.

### Fixed

- After a quit or crash during a send, Tsugiki restores the Unsent text and checks GitHub for the comment
  before allowing another send. For Comment and close, it also restores the pending close and offers
  Retry close if the comment landed but the close failed.

### Database

0.3.9 upgrades the database and keeps a backup as `tsugiki.db.v47.bak` when upgrading from 0.3.8, or
`tsugiki.db.v<N>.bak` for an earlier release's starting schema number. Older versions can't open the upgraded
file. To go back, close Tsugiki and put the backup in place of `tsugiki.db`. The existing cache stays in place
and needs no full resync.

## Version 0.3.8 (2026-12-06)

Post Conversation comments and close Issues and PRs from the Detail pane, including Comment and close. Issue
list rows gain an action menu, Archive and Mute can be undone, and a new Action history view records local
triage actions. Quick open starts with recent items, and Detail history restores Issue scroll positions.

### Added

- Post Conversation comments on Issues and PRs from the Detail pane. Drafts stay put across refreshes and on a
  refused write, with GitHub's reason and any rate-limit reset time. If GitHub's answer is lost, the box locks
  against duplicate sends while Tsugiki checks whether the comment landed.
- Close open Issues as Completed, Not planned or Duplicate (naming the canonical Issue as `owner/repo#N` or
  `#N`), and close open PRs from the Detail pane. Comment and close posts the comment first, waits for GitHub
  to confirm it before closing, and offers Retry close if the close fails. Both follow Read-only and Offline.
- Right-click an Issue list row, or press `Shift+F10` or the menu key on the row under the cursor, to open its
  action menu with Archive, Mute, Mute author and, on Issue rows, Pin (or their opposites when set).
- Undo the last Archive or Mute from the floating action panel's Undo button or with `Ctrl+Z` outside text
  boxes. Undo restores what Archive or Mute changed while keeping newer activity, and refuses with a reason if
  a conflicting local change happened since.
- Action history in the Sidebar, and "View: Action History" in the command palette, lists the current
  Repository's local triage actions newest first across restarts. Undone actions show an Undone mark, and
  clicking an Issue or PR entry opens it in the Detail pane even after Archive or Mute removes it from the
  list.

### Changed

- With nothing typed, quick open lists the current Repository's recent Issues and PRs from Detail history,
  newest first, leaving out the item on show. Clearing a typed search returns to that list.
- Going back or forward in Detail history restores an Issue's last scroll position. Opening an Issue from the
  list starts at the top.

### Database

0.3.8 upgrades the database and keeps a backup named for the schema before the upgrade: `tsugiki.db.v46.bak`
when upgrading from 0.3.7, or `tsugiki.db.v<N>.bak` for an earlier release's starting schema number. Older
versions can't open the upgraded file. To go back, close Tsugiki and put the backup in place of `tsugiki.db`.
The existing cache stays in place and needs no full resync.

## Version 0.3.7 (2026-11-29)

The Inbox searches the local cache as the query changes, then shows GitHub's results. Click an author's
name to search for their open Issues and PRs. Save either search as a Filter. The Issue view shows
timeline events, and F6 and Shift+F6 move focus between panes.

### Added

- Typing in the Inbox narrows the cached results. Press Enter or pause typing to search GitHub.
  Results take GitHub's order, and uncached rows load as they scroll into view. The Inbox shows when GitHub
  couldn't complete the search or capped the results.
- Click an author's name in a row, header, comment or review to open an Inbox search for their open Issues
  and PRs. Save as Filter keeps the current Inbox search in the Sidebar. New Filters start off the
  Workbench. The Repository's Settings page can change each Filter's On the Workbench switch.
- The Issue view shows timeline events alongside comments, including closures, reopens and label changes.
- F6 and Shift+F6 move focus between panes. PgUp, PgDn, Home and End scroll the focused Detail pane.
- A floating panel reports the result of actions on Issues and PRs. Standalone PRs offer Archive, Mute and
  Mute author in the PR view.

### Changed

- Home marks Read-only Repositories. Link tooltips show their destinations, and links to anchors within a
  comment scroll the pane to the target.
- State icons line up with the first line of their titles. Clicking a row's state icon opens the row.
  Only open PRs show the Draft badge.

### Fixed

- Review threads stay in their own column in the side-by-side diff. PR actions work across Sidebar views,
  and rail shortcuts act on the open PR.
- The Save as Filter dialog stays open until the save finishes and shows any refusal in place. A saved
  Filter's failed first search retries, and the status bar shows the failure.
- The performance HUD stays above the status bar when it wraps.

### Database

0.3.7 upgrades the database and keeps a backup as `tsugiki.db.v44.bak`. Older versions can't open the
upgraded file. To go back, close Tsugiki and put the backup in place of `tsugiki.db`. The existing cache
stays in place and needs no full resync.

## Version 0.3.6 (2026-11-25)

Settings gains a page for each Repository, where the user edits its Filters and chooses whether it is
Read-only, and a new Repository starts Read-only until the user clears that choice. A Home page lists the
Repositories, Issues can be pinned and gathered in a Pinned issues view, the rail shows a PR's changed
files as a tree, and the Inbox hides Muted authors' rows behind Show muted. The status bar keeps who is
signed in beside a problem, so a store failure no longer hides a missing token and its Try again.

### Added

- Settings › Repositories lists the Repositories added, with each one's number of Filters, whether its
  mirror borrows from a clone, and its mirror's size on disk. A row opens the Repository's page, and Add
  repository… opens the add dialog over Settings.
- A Repository's page in Settings opens with `owner/name`, Read-only or Can write, the Repository's open
  Issues and open PRs as GitHub counts them, and its last sync, as in "Can write · 1,204 open Issues ·
  342 open PRs · Synced 2 min ago".
- The page lists the Repository's Filters. The user edits each name and search in place, ↑ and ↓ move one,
  Delete takes one out, and Add filter adds one. Apply writes them to `settings.toml`, keeping each
  Filter's other keys and comments, and the Sidebar follows.
- Add repository has a Read-only box, on by default, so a new Repository takes no writes until the user
  clears it on the Repository's page in Settings.
- ☆ on an Issue's row, Pin in the Issue view, Pin or Unpin in the command palette, and `Ctrl+K P` pin an
  Issue, which stays on the Workbench, makes the sync fetch it and read its tree, and leaves the Inbox. ★
  unpins it.
- Pinned issues in the Sidebar, below the Filters, lists the pins with a count of those that Need
  attention, and "View: Pinned Issues" in the command palette opens the view.
- The Inbox leaves out the rows Muted authors wrote, and a "Show muted" switch over the list brings them
  back greyed, in their places. The switch is kept per Repository and starts off.
- The rail's Files tab shows a PR's changed files as a tree of folders, each file with its +/− counts, its
  review threads and the user's drafts, and a Generated file greyed. The tree marks the file on screen and
  follows it, a filter and the arrow keys find a file, and Enter opens it in the diff. Past 300 files the
  folders start folded.
- A Home page lists every Repository, the open one first, each with its "opened … ago", then Add
  repository…. Enter opens a Repository on its Workbench, and `Alt+←` or Esc leaves for the Repository the
  user came from. The Repository picker starts on Home, and "Go to Home" in the command palette opens it.
- Try again sits beside the no-token problem in the status bar, on every screen and with no Repository
  open, so a user who runs `gh auth login` needn't wait for the minute's read.
- Every "… ago" in the window stays true while it shows, and its tooltip gives the date and time. An
  Issue's tooltip breaks the row's time into the Issue's own update and each PR's, and a PR's row, the PR
  view's header and the Issue view's PR lines give their update time there too.

### Changed

- The status bar says Offline when GitHub can't be reached, and Read-only only when the token can't write
  to the Repository or the user chose it. The Issue and PR views say which, as in "Read-only: your token
  can't write to python/cpython".
- The status bar keeps who is signed in, Read-only, and a problem in separate parts, so a failed store
  write no longer hides the missing token and its Try again, or the login, until the next check. A session
  that stopped shows its problem alone.
- Mark Seen, Archive, Mute and Unpin move the cursor and the Detail pane only once the core answers, so the
  next item opens even when the item was on the list only because it was pinned, when a sync changes the
  list in between, or when two actions touch one item. Mute author on a PR's row moves on when the PR
  alone kept its Issue listed.
- A failed read of the token writes its cause to `tsugiki.log` once, and again only when the cause changes,
  where a Tsugiki left open without `gh` wrote the line every minute.

### Fixed

- A sync Tsugiki gives up on after 10 failed tries now tells the window what its last step saved, so the
  Workbench and the Repository's page in Settings show what the database holds.
- An Apply in Settings now reaches a Repository the window hasn't opened, so its page no longer keeps an
  old Read-only or Can write until it is shown again.

### Database

0.3.6 moves the database forward and leaves a copy of the old one beside it, as `tsugiki.db.v39.bak`. 0.3.5
won't open the new file: to go back, put the copy in its place. Tsugiki doesn't sync the cache again.

## Version 0.3.5 (2026-11-22)

Quick open fetches an Issue or PR that Tsugiki lacks by its number, and the Detail pane opens the next item
after Mark Seen, Archive or Mute. Requests to GitHub run on a thread of their own, so the user's marks no
longer wait on them, and the status bar says which request Tsugiki waits on once GitHub is slow to answer.

### Added

- A number typed in quick open that names nothing Tsugiki holds lists one row, "Fetch #N from GitHub".
  Enter on it shows the item loading in the Detail pane, which then opens it as an Issue view or a PR view,
  whichever GitHub says #N is. A failed fetch says why and offers Open in browser. While GitHub can't be
  reached, or the rate limit holds requests back, the row reads "Open #N in browser" and opens github.com
  at once.
- Once a request to GitHub goes 3 s without an answer, the status bar says what it asks and counts the
  seconds until GitHub answers or the request fails, as in "Waiting for GitHub: refresh of python/cpython,
  4 s". Its tooltip shows the whole text.
- Tsugiki takes the token from `GH_TOKEN` when it is set, and runs `gh auth token` only when it isn't.

### Changed

- Mark Seen, Archive or Mute on the item the Detail pane shows opens the item the cursor moves on to, in
  the Workbench, the Inbox and the other views, from the key, the command palette or the header's button
  alike. With no item after it, the pane shows nothing open. `Alt+←` goes back to the marked item.
- Tsugiki sends its requests to GitHub from a thread of their own, one at a time. A mark, a Mute, a change
  to the settings and a Fetch #N while offline no longer wait for the request under way, which can take up
  to 15 s to fail.
- Once fewer than 500 of the hour's points are left, or once GitHub refused a request for its rate limit,
  each request to GitHub waits for the reset, as the sync did. A read on screen held back fails as an
  offline one does, Add repository's check says when the points come back, and the Mirror worker's size
  check waits for the reset. The status bar says when the points come back, also when no sync waits.
- A Refresh while offline shows Connecting… until GitHub answers. Further clicks while it waits ask
  nothing more, and a click once the status bar says Offline again asks again.
- After a read of the token that found none, because `gh` timed out, is missing or isn't signed in,
  Tsugiki reads it again each minute, and at once on a click of an open Repository's sync status. Once it
  has a token it connects, with no restart. To start without `gh`, set `GH_TOKEN` and restart Tsugiki.
- The Sidebar shows Archived without a count, as it shows the Inbox: an Archived item can't Need attention.

### Fixed

- A merged PR on the Workbench whose Issue Tsugiki never fetched showed as a Standalone PR, and no refresh
  fetched the Issue later. A refresh now fetches each Issue that a stored PR links to and Tsugiki lacks, so
  the first refresh after the upgrade mends a database that has the gap.
- A `gh auth token` that didn't answer within 30 s got the status bar's advice to install `gh` and sign
  in. The status bar now says `gh` didn't answer in time, and names a waiting keychain or credential
  manager prompt as a common cause.

## Version 0.3.4 (2026-11-21)

Archive takes an item off the Workbench until something new there Needs attention, and Mute takes it off
for good, unless someone asks the user by name. Mark Seen now clears a Review request, a Stale review and
failed CI too.

### Added

- `E`, Archive in the command palette and the Issue view's Archive button archive an Issue, a Standalone
  PR or a Standalone Backport. Archive marks the item's whole tree seen, and the item leaves the
  Workbench, the Filters, the Inbox, the Built-in views and their counts. It comes back once something new
  in its tree Needs attention, and new activity that doesn't Need attention leaves it archived. A PR whose
  Review request stood at the archive stays in Review requests, marked Archived, until the request ends.
  Mark Unseen unarchives an item too.
- The Archived view, last under "Built-in views" in the Sidebar, lists the Archived items, the last
  archived first, each with Unarchive after its age. `E` on a row unarchives the item, and `Shift+Q`
  unarchives it and marks it unseen. "View: Archived" in the command palette opens the view.
- Tsugiki archives an Issue or a Standalone PR when a sync sees it close or merge, if the item was on the
  Workbench, in a switched-on Filter or in Review requests while it was open. A PR that opens on an
  Archived Issue brings the Issue back to the Inbox, closed or not, until the user archives or mutes it,
  or it reopens or closes. A Backport brings nothing back.
- `M`, Mute in the command palette and the Issue view's Mute button mute an item. A Muted item leaves
  every list and count an Archived one leaves, the Archived view included, and stays out whatever happens
  in it. A Review request or an assignment to the user that starts after the mute puts it on the
  Workbench, marked Muted, until the request or the assignment ends. `M` on a Muted item unmutes it.
  Tsugiki fetches no heads and reads ahead no Conversations for a Muted item's PRs.
- Mute Author in the command palette, and the Issue view's "Mute <author>" button, mute the author of the
  item under the cursor in the current Repository. Their Issues, Standalone PRs and Standalone Backports
  count as Muted until Unmute Author. The user's own items never do. The Inbox still lists a Muted
  author's items.
- A Filter's view lists everything its search finds. An Archived item keeps its place, marked Archived,
  and the Muted items go at the end behind "Show N muted", folded. A Filter's count in the Sidebar leaves
  out its Archived and Muted items.

### Changed

- Mark Seen also clears a Review request, a Stale review and failed CI on an Own PR from Needs attention,
  until a new request, a push that makes the Review stale again, or a CI run that fails after the mark.
  The Review requests and Stale reviews views still list those PRs. A Review request alone no longer keeps
  a PR on the Workbench once it is marked seen.
- The Issue view and the PR view read only the PRs they show, and open in about 2 ms where they took 30 ms
  on a Repository of 3,600 PRs.
- The Issue or PR on screen reads again from GitHub a minute after its last read. One that comes back on
  screen after its minute has passed, as when the window shows again, reads at once.

### Fixed

- A quit or a crash while Tsugiki saved `settings.toml` or `machine.toml` could leave the file empty, and
  the next start lost the Filters, keys, panes and mirror sources it held. Tsugiki writes a new file
  beside it and renames it over the old one, so one of the two is always whole.
- The Files tab of a merged PR whose head Tsugiki didn't know showed Fetching for good. It reads the
  PR's Conversation to find the head, and says why if that read fails.
- A Filter switched on during a Repository's first sync, or in `settings.toml` by hand for a Repository
  not opened since launch, has its PRs' Conversations read ahead. Before, each waited until the user
  opened its PR.
- A read of the PR list that lags behind the PR view no longer puts back the older head of a PR.

### Database

0.3.4 moves the database forward and leaves a copy of the old one beside it, as `tsugiki.db.v28.bak`. 0.3.3
won't open the new file: to go back, put the copy in its place. Tsugiki doesn't sync the cache again.

## Version 0.3.3 (2026-11-17)

The Inbox takes the place of All issues, with each open Issue's PRs under it. Each Filter chooses whether
its items go on the Workbench, and the status bar shows the GraphQL points left this hour.

### Added

- The Inbox, under the Workbench in the Sidebar, lists every open Issue with its PRs under it, folded as on
  the Workbench, and each Standalone PR on a row of its own, the latest update first. An Issue's tree
  holds its merged and closed PRs too. The list opens on the last two days and reads older items as it
  scrolls to its end. "View: Inbox" in the command palette opens it, and All issues is gone.
- A Filter's view has an "On the Workbench" checkbox beside its name, which saves at once as
  `on_workbench = true` under the Filter in `settings.toml`. Only the items of a Filter switched on go on
  the Workbench, and Tsugiki fetches heads and reads Conversations ahead for those alone. A Filter switched
  off still lists what its search finds in its own view, and the Sidebar counts those items.
- The status bar shows the GraphQL points left this hour and when they reset: "1,240 points left · resets
  14:32". Its tooltip says how many of the points used this hour Tsugiki spent, and how many went to other
  tools that use the same token.

### Changed

- Filters written before 0.3.3 start switched off, so their items leave the Workbench. To put a Filter's
  items back, tick "On the Workbench" in its view. A new Repository gets "Mine" switched on and "Involved"
  switched off, and no longer gets "Open Issues" and "Open PRs", since the Inbox lists every open item.
- The Workbench and the other views show one list. By attention puts what Needs attention first, then
  every other item by last update. The folded quiet section and "Show Quiet Items" are gone: Mark Seen
  leaves an Issue in the list, below what still waits, and moves the cursor to the row after it.
- The Issue view counts the Origin PRs by state in a row above the tree, `Open 1 · Draft 1 · Merged 2 ·
  Closed 0 · Bold: Needs attention 1`, in place of the heading's count and the legend under the tree. A
  draft counts as Draft. Before, the heading counted it as open.
- The Files tab's header switches between All files and One file with two segments, and the segment of
  the mode on show takes the selected fill. Before, one toggle read "One file at a time" in either mode.
- The window's title names the build, as in "python/cpython · Tsugiki 0.3.3 (6143447)", in place of a line
  on the main screen.
- The list pane starts with the view's name and its order. The Sidebar's top names the Repository, and the
  Repository picker's last row opens Add repository.

### Fixed

- The Issue list scrolls the Detail pane's row back on screen when a change moves it off, as any update
  does under By last update. Before, another item took its place under the pointer, and a click opened
  that item.
- Conventions or Filters edited by hand in `settings.toml` reach the Repository's lists and syncs when
  Settings opens. Before, the edit showed only once the Repository opened again.

### Database

0.3.3 moves the database forward and leaves a copy of the old one beside it, as `tsugiki.db.v26.bak`. 0.3.2
won't open the new file: to go back, put the copy in its place. Tsugiki doesn't sync the cache again. On its
first start it works out the links of each stored PR once.

## Version 0.3.2 (2026-11-16)

Each key belongs to a named action, which `[keys]` in `settings.toml` can remap, and Settings › Keyboard,
`?` and the command palette list the keys. `Ctrl+P` opens quick open, the PR view gains a rail with a
Search tab, and the theme picker and Settings pick any Theme.

### Added

- To give an action another key, or none, add a line to `[keys]` in `settings.toml`: `archive = "f7"`,
  `local_mark = ""`. A key is one press or a chord of two, such as `"Ctrl+K M"`, with Ctrl, Alt and Shift
  in any order and any case, and `Cmd` and `Option` read as Ctrl and Alt. A line Tsugiki can't read, or
  one that would take a key Tsugiki needs, shows in the status bar with its line, and its action keeps its
  default key.
- Settings › Keyboard lists every action with its key and where the key works: Anywhere, Issue list, Diff
  or Composer. A remapped key carries a "remapped" mark with its default in the tooltip, and an action
  whose key another line took names the action that has it now. The box above the table filters the rows
  by title, by name in `[keys]` or by key.
- `?` lists the keys that work where the focus is, with their remaps.
- The command palette lists each action that can run where the focus was, with its key on the right of
  the row. The commands run last come first, newest at the top, and `machine.toml` keeps the last 50.
- `Ctrl+P` opens quick open, which finds the Repository's Issues and PRs by number (`123`, `#123`,
  `gh-123`) or by words of the title, and Enter opens the pick. With a PR on show it lists the files the PR
  changes first, by words of the path, and Enter opens the file in the Files tab. `>` in the box, or
  `Ctrl+Shift+P`, lists the commands.
- The PR view has a rail on its right, beside the Conversation and the Files tab. Its Search tab, on
  `Ctrl+Shift+F`, searches the PR's code at the diff on show, with Match Case (`Alt+C`), Match Whole Word
  (`Alt+W`) and Use Regular Expression (`Alt+R`). The results come grouped by file, and Enter or a click
  opens a match in the diff or the file view. A drag of the rail's left edge sets its width, from 200 to
  640 px, which `machine.toml` keeps. Its Files tab, on `Ctrl+K F`, stays empty until the tree of changed
  files comes in a later version.
- `[appearance] theme` names a Theme, or says `"system"`, the default, to follow the system.
  `light_theme` and `dark_theme` say what following the system shows. A `"light"` or `"dark"` from an
  older file still works.
- The theme picker on `Ctrl+K T` lists Follow system, then every light and every dark Theme, and saves the
  pick as `theme`.
- Settings › General opens on an Appearance group that picks the Theme, and the Theme of each side. A
  change shows at once, title bar included, and Cancel puts it back.
- The Sidebar shrinks to a 48 px strip of icons, from « in its header, View: Sidebar as Icons in the
  command palette, or a drag of its edge below 120 px. Each Built-in view and Filter keeps its count as a
  badge, and a click on its icon brings back the full Sidebar on that view. `Ctrl+B` hides the strip and
  brings it back.
- Descriptions and comments show their images: screenshots, badges and GitHub's custom emoji. Tsugiki
  loads them only from GitHub's own hosts, `camo.githubusercontent.com` among them, which fetches each
  third-party image for GitHub.

### Fixed

- Go to definition in C works from a file the PR doesn't change, such as a header the file view opened.
  Before, clangd answered "trying to get AST for non-added document".
- In a CPython checkout whose version ty doesn't know yet, such as 3.16 on main, Go to definition lands in
  the checkout's `Lib`. Before, ty dropped its settings and the lookup landed in the Python on `PATH`.
- The file view and the Definition peek draw code at the diff's size, and mark the line they land on in
  the diff's colour. Before, they drew it at 14 px, against the diff's 12 px.
- The command palette and the dialogs cover the panes. Before, the history bar and the panes' sticky bars
  painted over them and could take their clicks.
- Enter on a Repository in the picker that the Sidebar's button opened leaves the picker closed. Before,
  the picker opened again over the new Repository.

## Version 0.3.1 (2026-11-15)

Go to definition and the Definition peek come to the Files tab, for Python, C and Rust, through a language
server: install ty, clangd or rust-analyzer, and pick its program in Settings. Settings opens as a dialog.

### Added

- A click on a word in the Files tab picks it, with the caret on it and the word highlighted, and a
  double-click selects it.
- `F12` or `Ctrl+click` (`Cmd+click` on macOS) goes to the definition of a word. A hit on a line the diff
  shows scrolls there and marks the line. A hit on a line no hunk shows opens the lines around it first,
  as around a thread. A file the PR doesn't change opens read-only over the Files tab, at the hit's commit,
  and `Alt+←` or Esc goes back to the diff. Several hits open the Definition peek with the list.
- `Alt+F12` opens the Definition peek under the line, with the hit's file highlighted and its line marked.
  The hits sit on the right: a click, `↑` or `↓` shows another, and Enter, `F12` or Open goes there. Its
  bottom edge drags its height, which Tsugiki keeps. A word picked inside the peek can be followed with
  `Alt+F12`, and the header keeps a breadcrumb back.
- `[diff] peek = "split"` in `settings.toml` opens the peek below the diff, which then doesn't move, with
  the hits on its left.
- The read-only file view takes the same clicks and keys. `F12` there follows a word as in the diff, and a
  second file view is one more step in the `Alt+←` history. `Alt+F12` opens the peek under its line.
- While a lookup waits, the bar over the diff or the peek says for what, "Starting ty…" or "Asking ty for
  the definition of X…", with the seconds past one. `F12`, `Alt+F12` or Esc cancels it.
- To go to definitions, unpack ty, clangd or rust-analyzer, and pick its program on Settings › Advanced.
  Tsugiki downloads none. Apply runs it with `--version` and shows the version, or what's wrong: "This isn't
  clangd", a program that doesn't start, or a version we didn't test, which is still used. Each server's
  row shows whether it's ready, running or stopped, the last problem with the exit code and the end of its
  output, and opens its log. The peek's "Set up ty to go to definitions in Python" links to the row.
- A server reads a second checkout of each Repository's mirror, in `repos\<owner>__<name>\lookup\`, kept at
  the merge base of the PR on screen, so a lookup works offline at any commit the mirror holds.
- Pick the rust-analyzer inside a toolchain, which `rustup which rust-analyzer` prints. Tsugiki starts it
  so that it runs no build script, proc macro or `cargo check`, and downloads nothing.
- In CPython, ty gets the `Lib` folder and the Python version, and clangd gets a compile database.
- While clangd indexes, the peek warns "clangd is indexing (120 of 452 files): this may be a declaration",
  and asks again once clangd has built its index. When clangd can't answer, the row and the peek say why: its
  built-in headers are missing, it can't find system headers, or it isn't indexing.
- A server that no lookup has reached for 30 minutes stops, and the next lookup starts it again. Settings ›
  Advanced sets the time. Quitting Tsugiki stops every server.
- Settings opens as a dialog, from `Ctrl+,`, ⚙ beside the Repository's name or Open Settings in the
  command palette. General holds Show the status bar and Check for new versions, and Account says who is
  signed in and where the token comes from. A change shows at once, Apply keeps it, and Cancel or Esc puts
  it back. Each setting says where Tsugiki stores it, and the dialog reads the files again as it opens, so
  a hand edit shows.

## Version 0.3.0 (2026-11-13)

Tsugiki tells you when a PR you reviewed changed after your Review, and the PR view starts your second look
at the files that changed. Offline, the Issue view and the Files tab say what they wait for.

### Added

- A PR whose diff changed since your Review shows "Stale review" on its row, in the Issue view and in the
  PR view, before you open it. Its hover lists the files changed since the Review and names the ones that
  changed only in whitespace. A merge from the Target branch, a rebase that leaves each file's diff as it
  was, or a change only to Generated files keeps the PR Reviewed. An open PR with a Stale review Needs
  attention.
- Tsugiki compares the diffs in the Repository's mirror, with git 2.39 or newer. While a check runs, a PR
  keeps its last review state. When one can't run, because the mirror is still cloning or broken, git is
  missing or older than 2.39, or GitHub won't send the reviewed commit, the PR shows Stale review with the
  reason in the hover.
- A merged or closed PR keeps the review state it ended with, "Stale review" included, and never Needs
  attention for it.
- A Bot backport shows its Origin PR's review state, and a stale Origin PR counts once in Needs attention
  however many Bot backports it has. A Bot backport that someone else pushed to gets a review state of its
  own. A Review request on a Bot backport still Needs attention.
- The Stale reviews view, under Review requests in the Sidebar, lists the open PRs whose Review is stale and
  counts them. "View: Stale Reviews" in the command palette opens it.
- The PR view of a stale PR says "Your Review at abc1234 is stale: 3 files changed, 1 only in whitespace"
  over both tabs, and its Review changes button opens Files at the first changed file. There, a changed
  file's header says "Changed since your Review" or "Whitespace only", and the files unchanged since your
  Review fold to their headers. `Ctrl+K J`, or "View: Unfold Unchanged Files" in the palette, unfolds them
  all.

### Changed

- Rows show Tsugiki's review state, Unreviewed, Reviewed or Stale review, in place of GitHub's. A Review
  that only replies to existing threads doesn't count as your Review.
- Refresh while offline asks GitHub at once, and the status bar drops Offline as soon as GitHub answers.
  Before, Offline stayed for up to a minute.
- Offline, the Issue view says why it shows nothing: "What this Issue says comes once GitHub answers." The
  Files tab says "The PR's commits come once GitHub answers.", and the status bar and the Repository picker
  say a mirror's clone starts once GitHub answers.

### Fixed

- In the built app, the window scrolled as one page and hid the status bar below its foot, since 0.2.3. The
  Issue list and the Detail pane scroll by themselves again.

### Database

0.3.0 moves the database forward and leaves a copy of the old one beside it, as `tsugiki.db.v23.bak`. 0.2.4
won't open the new file: to go back, put the copy in its place. Tsugiki doesn't sync the cache again.

## Version 0.2.4 (2026-11-13)

You pick your Themes, and can write your own. An item stays in the Issue list until you mark it seen, and
the Files tab can show one file at a time.

### Added

- Gruvbox Light Hard and Gruvbox Dark Hard join the built-in Themes. `[appearance]` in `settings.toml`
  picks the mode, `theme = "system"`, `"light"` or `"dark"`, and one Theme for each side with
  `light_theme` and `dark_theme`. Light and Dark keep their side whatever Windows says, title bar included.
- `Ctrl+K T`, or "Pick a Theme" in the command palette, lists the Themes of the side in use. Each one the
  list moves to shows on the whole window, Enter saves it to `settings.toml`, and Esc puts the old one
  back. The last row lists the other side's Themes.
- Your own Themes are TOML files in a `themes` folder beside `settings.toml`. A file sets only the colours
  it changes and takes the rest from the Theme it `extends`, or from VS Code's Theme for its side.
  `Ctrl+K R`, "Reload Themes" in the palette, or opening the picker reads the folder again. The picker
  shows a file that can't be used greyed, with why, and the status bar names the file, the line and the
  key of each line Tsugiki skipped. `docs/devel/themes.md` describes the format.
- The Files tab can show one file at a time, with a bar over it that reads "‹ 12 of 48 ›". `Ctrl+K O`, the
  switch in the tab's header, or "View: One File at a Time" in the palette switches the PR on show, and
  `[diff] files = "one"` in `settings.toml` makes it the default. `Alt+PageDown` and `Alt+PageUp` go to
  the next and the previous file either way.
- Every file in the Files tab collapses to its header with a click on its chevron, as Generated files did.
  A jump into a collapsed file, with `F7`, `F8` or Find in diff, opens it.
- The Issue view shows the Issue's labels. An item cached before this version shows its labels once a sync
  reads it again.
- Mark Unseen, on `Shift+Q`, in the palette, or the button under the item's title, flags an item so it
  Needs attention again and its preview says "Marked unseen".

### Changed

- Opening an item, opening it on GitHub or handing a PR to a review tool no longer marks it seen, so it
  keeps its place in the Issue list. Mark Seen does that: `Q`, the palette, or the button under the item's
  title. On an Issue it marks every PR in its tree too, and the cursor moves to the next item that still
  Needs attention. A Review request, a Stale review or failed CI keeps an item in Needs attention.

## Version 0.2.3 (2026-11-12)

Tsugiki takes the look of its prototype and follows Windows to light or dark. The Issue list and the Issue
view fold what can wait, and a line shows which pane your keys go to.

### Added

- The window takes its colours from a Theme, VS Code Light Modern or Dark Modern, whichever matches the
  side Windows is on, and switches when Windows does. It opens in that Theme's background, with no white
  flash before the page loads.
- A line along the top of the Issue list or the Detail pane shows which one holds the keyboard focus. The
  row under the cursor takes the active selection colour while the list holds it. With the focus in the
  Detail pane, as after a click on one of its buttons, `↑` and `↓` scroll it.
- Back and forward arrows over the Detail pane walk its history, as `Alt+←` and `Alt+→` do, and their
  tooltips name where they go. A right-click on one lists up to 12 items that way. The mouse's back and
  forward buttons, and "Go Back" and "Go Forward" in the command palette, do the same.
- A header over the Issue list names the view on show. A switch at its end sorts the list "By attention" or
  "By last update", and so do "Sort by Attention" and "Sort by Last Update" in the palette. `machine.toml`
  keeps the choice as `order` under `[panes]`.
- The Issue view says when the Issue was opened, how many comments it has and who it's assigned to.
- An "Origin PRs" heading over the Issue view's PRs counts them, as "2 open of 5 PRs". Each PR names its
  target branch and its author, a PR that Needs attention shows in bold, and a legend under the tree says
  what the icons and the bold mean.

### Changed

- The Issue list folds each Issue's PRs, as a mail client folds a conversation. `→` or a click on `›`
  unfolds them and `←` folds them; on a PR's row, `←` moves the cursor to its Issue. Opening a PR some
  other way, such as with `Alt+←`, unfolds its Issue.
- The Issue list folds its quiet items behind "Show 4 quiet items", and "Show Quiet Items" in the palette
  unfolds them too. `↑` and `↓` skip a folded section.
- The Issue view folds the Origin PRs that merged, with no Backport left open, into one line: "Show 12
  merged PRs". A PR that Needs attention or matches one of your Filters stays out of the fold.
- The Issue list, the Sidebar, the Issue view and the PR view take the prototype's look. The UI and code
  each get one font, buttons and inputs share one style, each item in the Issue list takes three lines, and
  the PR tree, the description and each comment sit in boxes. A Review's state shows as a green or red chip.
  A click anywhere on a row of the Issue list or the PR tree opens it.

### Fixed

- The Sidebar, the Issue list and the Detail pane each scroll by themselves, with the scrollbar at their own
  right edge. Before, the window scrolled the Issue list, so the wheel over the Sidebar, or past the end of
  the Detail pane, scrolled the list.

## Version 0.2.2 (2026-11-10)

The status bar tells you when a newer Tsugiki is out, and one small crate holds the only code that can read
your GitHub token.

### Added

- Tsugiki asks GitHub Releases for its latest release at start-up and every 6 hours. If that release is
  newer than yours, the status bar says "Tsugiki 0.3.0 is out", and a click opens the release page in your
  browser. The request carries no token. A failed check leaves the status bar alone and writes a line to
  `tsugiki.log`.
- `check = false` under `[releases]` in `settings.toml` turns the check off from the next start, and Tsugiki
  then sends Releases nothing.

### Changed

- A crate of its own holds the GitHub CLI's token and is the only code that can read it. The token goes out
  in requests to `api.github.com` and nowhere else.

## Version 0.2.1 (2026-11-10)

You can hide the Sidebar and the Issue list, show the Detail pane alone, and put the layout back.
`Ctrl+R` opens a picker that switches between your Repositories, and the window title names the open one.

### Added

- `Ctrl+B` hides the Sidebar and `Ctrl+Alt+B` hides the Issue list, and the same key brings the pane back at
  its width. With the list hidden, the Detail pane takes its room and the focus, and `↑` and `↓` scroll it.
  A list that comes back puts the cursor and the focus on the row of what the Detail pane shows.
- `Ctrl+K Z` hides both panes, and pressing it again brings back the ones it hid. `Ctrl+K` starts a chord:
  the status bar shows it until you press the second key, and `Esc` or a click ends the wait.
- The command palette offers each of these, as "Hide Sidebar", "Hide Issue List" and "Show Only the Detail
  Pane", and "Reset Layout" gives both panes their default widths and shows them. `machine.toml` keeps which
  panes show, beside their widths.
- `Ctrl+R`, or a click on the Repository's name at the top of the Sidebar, opens the Repository picker. It
  lists your Repositories in the order you last opened them, and picks the one you had open before,
  so `Ctrl+R` and `Enter` go back to it. A row says why that Repository's diffs aren't there yet, such as
  "cloning, 40%" or "the mirror waits for your answer". The palette also lists "Repository: owner/name" for
  each one but the open one.
- A switch opens the Repository as a launch does, and its Mirror clones ahead of the others waiting. The next
  launch opens the Repository you opened last.
- Add repository on a Repository Tsugiki already has offers "Switch to it" in place of Add, and saves
  nothing.
- The window title names the open Repository, as "python/cpython · Tsugiki", so the taskbar and `Alt+Tab`
  show it.
- The About line shows the commit a build came from beside its version, as "0.2.1 (3a6dc89)", and so do
  the first line of `tsugiki.log` and the performance HUD's recordings.

### Changed

- `machine.toml` keeps the Repositories you opened as `recent`, newest first, in place of
  `last_repository`. 0.2.1 reopens the Repository a 0.2.0 file names, and turns `last_repository` into
  `recent` the next time it writes the file.

### Fixed

- The Files tab of a Repository whose Mirror waits for your answer asks where the Mirror gets its objects,
  and its button starts the clone. Before, it said it was cloning, and the question waited in the status bar.
- `Esc` on a PR with no Issue under it, such as a Standalone PR, leaves the PR on show. It used to empty the
  Detail pane.
- Going back from a PR to its Issue, with `Esc`, the gh-N link, `Alt+←` or `Alt+→`, moves the focus to the
  Issue's row. Before, the focus stayed on the PR's row, and `Enter` opened the PR again.
- A click outside the palette, Add repository or the mirror question closes it and gives the focus back to
  where it was. Before, the browser then moved the focus to the page itself.
- A drag of a pane's edge right after launch, before Tsugiki had read `machine.toml`, no longer saves the
  default widths over yours.
- On macOS, a git helper that started as Tsugiki stopped git could go on running after it.

## Version 0.2.0 (2026-11-09)

A PR opens in the Detail pane, with its Conversation and a highlighted diff.
Each Repository gets a Mirror, a bare git clone that Tsugiki reads the diff from, so you need git 2.30+.
Issues and PRs show GitHub's Octicons for their state.

### Added

- A PR opens in the Detail pane, on a Conversation tab with its description and recent comments, and a Files
  tab with its diff. The arrows stop on each PR and Backport in an Issue's tree.
  `Enter` or a click opens one, as does a PR in the Issue view, and `Esc` or the `gh-N` link goes back to the
  Issue, scrolled where you left it. `Ctrl+PageDown` and `Ctrl+PageUp` switch tabs, and so do `Enter` and a
  click on the open PR's line.
- Each Repository gets a **Mirror**, a bare git clone in its folder, which the Files tab reads diffs from.
  Adding a Repository starts its clone beside its first sync, and Repositories added before get theirs at the
  next launch, the open one first. The status bar shows "Cloning python/cpython 42%" beside the sync time.
  Quitting stops a clone, and the next launch starts it again. Tsugiki needs git 2.30 or newer on the `PATH`
  for this.
- Add repository asks where the Mirror gets its objects: downloaded from GitHub, or borrowed from a clone you
  already have. Each choice shows how long it should take and the disk the Mirror takes.
  Tsugiki only reads the clone, and the Mirror doesn't need it afterwards. For a Repository added before,
  the status bar asks once on each machine. `machine.toml` keeps the answer.
- Without git 2.30 or newer, or without room on the disk, Tsugiki makes no Mirror, and the status bar says
  why, with Check again. A clone that fails tries again a minute later, and waits twice as long after each
  failure in a row, up to about an hour.
- Tsugiki looks after each Mirror while no fetch waits. Each day it drops the branches of PRs your work no
  longer reaches and runs `git maintenance`, and each week it runs `git gc`. Tsugiki never runs
  `git maintenance start`, so your global git config stays as it was. When git says a Mirror is broken,
  Tsugiki clones it again.
- Each sync fetches into the mirror the branch of each PR your work reaches: your Review requests, your own
  PRs and those you reviewed, your Filters' PRs and the PRs in your Issues' trees. One `git fetch` takes all
  the PRs whose branch moved, and a PR GitHub has dropped fails nothing. While Tsugiki is offline the mirror
  waits.
- A PR's Conversation shows its Reviews among the comments, oldest first. Each Review is a block with its
  author, state, commit and body, and a line for each thread it started: the file and line, the first words,
  the replies, and whether it's Resolved or Outdated. A Review that says nothing beyond its state, such as a
  bare approval, takes one line. A comment hidden on GitHub folds to its reason, and a click opens it. If
  GitHub can't send the Conversation, the PR view says why.
- A refresh reads the Conversation of each changed PR your work reaches, so its Reviews are there when you
  open it. Each PR costs about one point of GitHub's hourly 5,000.
- The Files tab shows a PR's diff, read from its Mirror, so it asks GitHub for nothing. A PR moved to
  another Target branch shows its diff against the new one. A merged PR shows the diff GitHub shows,
  whether it merged with a merge commit, a squash or a fast-forward. The tab reads the diff the first time
  it shows, so stepping through PRs on their Conversations runs no `git diff`. Opening a PR still starts
  fetching a head the Mirror lacks.
- The diff highlights C, Python, Rust, TypeScript, JavaScript, Svelte, JSON, CSS, HTML, Markdown, reST, TOML,
  YAML and Makefiles, and code inside other code, such as a Markdown fence or an HTML `<script>`. Tsugiki
  parses a PR's files ahead, so a jump to another file finds it highlighted.
- Generated files start collapsed to their headers, and a click opens one. The Files tab renders the NEWS
  entries a PR adds above the diff, with Sphinx's roles as CPython's docs show them.
- Buttons on a hunk's row show 20 more lines above or below it, the rest of a short gap, or the whole file.
- `Ctrl+Alt+U` switches between the unified and side-by-side views, and the view holds for every PR in the
  Repository.
- Review threads sit under their lines in the diff. A resolved thread folds to one line, and `F8` and
  `Shift+F8` move through the open ones. An Outdated thread sits at the top of its file with the last lines
  of the hunk it was written against, and a thread on a line the diff leaves out opens the gap to it.
  Threads on files the diff no longer holds come last. Your Pending review's comments show in their
  threads, marked as yours, and a thread's line in the Conversation opens it in Files.
- A PR whose head has moved past the Mirror's copy shows the older diff, says it's fetching the newer one,
  and swaps it in at the same file. If that fetch fails, the tab says why, keeps the older diff and offers
  "Try again". So it does when GitHub's copy of the PR's branch still isn't at that head 10 s later, rather
  than saying it's fetching until the next sync.
- `F7` and `Shift+F7` move between the diff's changes. `Ctrl+F` finds text in the diff, the rows not drawn
  yet included. `Alt+←` and `Alt+→` go back and forward through the Issues and PRs you opened.
- The edges between the panes drag, and a focused edge moves with the arrow keys. A double-click puts the
  default width back. The widths stay on this machine, in `machine.toml`.
- Each Issue and PR shows GitHub's Octicon for its state, in GitHub's colors.

### Database

0.2.0 moves the database forward and leaves a copy of the old one beside it, as `tsugiki.db.v12.bak`. 0.1
won't open the new file: to go back, put the copy in its place. Tsugiki doesn't sync the cache again, though
the first sync fetches the state of the Issues 0.1 stored. A PR that 0.1 stored as merged by a fast-forward
shows an empty Files tab, since Tsugiki doesn't fetch a merged PR again.

## Version 0.1.1 (2026-11-07)

Repositories sync in turns, so a first sync of a large Repository no longer holds back the one you have open.
The window logs each performance budget it misses to `tsugiki.log`.

### Added

- Tsugiki writes a line to `tsugiki.log` each time the window misses a performance budget, such as a slow
  view query, a slow key or a long frame, and the start-up time of each launch that opens on a Workbench.
  Daily use then shows where Tsugiki is slow, without a recording from the performance HUD. A burst writes at
  most 10 lines of a kind a minute.

### Fixed

- Repositories take turns to sync, so a big first sync no longer holds back the others. The open Repository
  gets every other step. Before, a refresh waited behind a first sync of CPython, and a new PR took 12
  minutes to show. While another Repository syncs, the status bar names it beside the sync time.

## Version 0.1.0 (2026-11-06)

The first version for daily work. It lists the Issues that wait on you in `python/cpython` and your own
Repositories, and you answer them on GitHub.

### Added

- Add a Repository by its name or its link. Tsugiki uses the GitHub CLI's token, so sign in with
  `gh auth login` first.
- A first sync loads what waits on you before anything else, so the Workbench is right in about a minute.
  Then it loads everything open in a small Repository, or the last 30 days of a large one like CPython. The
  status bar shows its progress, and a sync you quit resumes where it stopped. After that, Tsugiki refreshes
  on its own, and when you click the status bar.
- The Sidebar: the Workbench, Review requests, the starter Filters, and Filters you write in `settings.toml`,
  each with its count.
- The Workbench lists Issues by Needs attention, says why each one waits on you, and shows its Origin PRs with
  their Backports beneath them.
- The Issue view: the title, description and comments, and each PR with its state, CI and Reviews.
- Last seen and New activity: an Issue you've read stops looking unread until something new happens on it.
- `↑`/`↓` and `Enter` move through the list and open an Issue, and `Ctrl+Shift+G` opens it on GitHub. On
  macOS, `Cmd` replaces `Ctrl` in Tsugiki's keys.
- The window shows whether Tsugiki can reach GitHub, and who is signed in.
- `tsg` runs one Tsugiki and passes `tsugiki://` links and other arguments to it.
- Print, Reload and the other browser shortcuts stay off, so Tsugiki gets those keys.
- A portable `.zip` for Windows and a `.dmg` for Apple silicon Macs. An installer comes later, with Alerts.
- A performance HUD, on `Ctrl+Shift+H` or from the command palette. It shows the window's speed against
  its budgets, names what came before a long frame, and times opening an Issue, from the database and from
  GitHub. Hide it to write the recording's numbers to `tsugiki.log`.

### First install

Tsugiki isn't code-signed yet, so Windows and macOS warn you the first time you open it. To make sure a
download is the file Tsugiki's workflow built, follow
[Checking a download](https://github.com/tsugiki/tsugiki#checking-a-download) before you open it.

- **Windows:** unzip `Tsugiki_0.1.0_x64-portable.zip` anywhere and run `tsg.exe`. When Windows says "Windows
  protected your PC", click More info, then Run anyway. Tsugiki keeps its data in the `data` folder next to
  `tsg.exe`.
- **macOS:** open the `.dmg` and drag Tsugiki to Applications. macOS blocks it the first time, so open
  System Settings › Privacy & Security and click Open Anyway beside Tsugiki.
