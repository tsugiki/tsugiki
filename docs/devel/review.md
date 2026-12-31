# In-app review

Part of [what v1 does](../scope.md). Terms in **bold** are defined in [CONTEXT.md](../../CONTEXT.md).

- The whole PR scrolls as one list, in unified or side-by-side view.
- The Files tab has two modes, all files and one file at a time
  ([#605](https://github.com/tsugiki/tsugiki/issues/605)). All files, the default, is the one list above
  ([ADR 0001](../adr/0001-standalone-tauri-gui-with-in-app-review.md)). One file at a time shows a single
  file under a bar that reads "‹ 12 of 48 ›" and the file's path. `settings.toml` picks the mode every PR
  opens in:

  ```toml
  [diff]
  files = "one"   # "all" or "one"
  ```

  A value other than the two keeps "all", and the status bar names the file and the line. The switch in
  the Files tab's header, `[ All files | One file ]`, fills the segment of the mode on show
  ([#775](https://github.com/tsugiki/tsugiki/issues/775)); a click on the other segment, `Ctrl+K O` and
  "View: One File at a Time" / "View: All Files" in the command palette switch the PR on show until it
  closes. The other segment's tooltip names `Ctrl+K O`, or the key `[keys]` puts in its place. A screen
  reader hears a group named "Files" of two buttons, the one on show pressed. Switching keeps the place:
  the file at the top of the tab becomes the one shown, or the file a move went to while the user hasn't
  scrolled from where it landed, as a short file near the end can't reach the top, and switching back
  scrolls to where it was. `Alt+PageDown` and `Alt+PageUp` go on from the same file.
  Tsugiki never switches by itself, however large the PR.
- One file at a time, the NEWS entries come first, on a page of their own, then each file in the order of
  all files, a Generated file collapsed to its header as there. The threads on files no longer in the diff
  get a last page. `Alt+PageDown` and `Alt+PageUp` go to the next and the previous page, and stop at either
  end; with all files they scroll to the next or the previous file's header. `F7`, `F8` and Find in diff
  cover the whole PR, and show the file of the change, the thread or the match they move to. So does
  anything that opens a file: a thread opened from the Conversation, and a NEWS entry's Show file. After a
  move to a page, `F7` and `F8` go on from there.
- A rail on the right of the PR view sits beside the Conversation and the Files tab
  ([#603](https://github.com/tsugiki/tsugiki/issues/603)). It has tabs
  ([#727](https://github.com/tsugiki/tsugiki/issues/727)): Files, for the tree of the PR's changed files
  ([#604](https://github.com/tsugiki/tsugiki/issues/604)); Review, for the user's Pending review
  ([#413](https://github.com/tsugiki/tsugiki/issues/413)); and Search. Each tab has a button at the right
  of the PR's tab row, a key and a palette command, which open the rail on that tab: the Files button,
  `Ctrl+K F` and "View: Files in the Rail"; the Review button, `Ctrl+K W` and "View: Review in the Rail".
  Search's key and command are below. The button or key of the tab on show closes the rail, and so does ×
  in its corner, though Search's key focuses its box instead. It stays open, at its width and on its tab,
  from one of the PR's tabs to the other and from PR to PR, until the user closes it or Tsugiki quits,
  except that a Pending review opens it by itself and closes it when the review goes, as Review says
  below.
  - A row of tabs at the top of the rail shows once it has two tabs or more. A click on a tab shows it, and
    a click on the tab on show closes the rail, though Enter or Space on it leaves the rail open, as the ARIA
    tabs pattern has them confirm the tab. ← → move between the tabs while the row holds the focus, and Home
    and End go to the first and the last.
    The rail opens on the tab the user picked last, for the session, and on Review the first time a
    Pending review opens it by itself. A tab can put a count in its label, as "Review · 3", on its button
    too, and keeps it while another tab shows.
  - Its left edge drags its width, from 200 to 640 px, while the tab beside it keeps 240; a double-click
    puts back its 280. The pane layout keeps the width in `machine.toml` ([layout.md](layout.md)). Beside
    the rail the Conversation scrolls by itself under the tab row, as the diff does.
  - Esc in the rail gives the focus to the diff, or the file view over it, or the Conversation, and leaves
    the rail open. Closing the rail with the focus in it does the same, and from the Conversation, which the
    whole pane scrolls again, gives the focus to the button of the rail's tab that showed.
  - Files ([#604](https://github.com/tsugiki/tsugiki/issues/604)) shows the PR's changed files as a tree of
    folders, as github.com does, in the order of the Files tab. A folder that holds only one folder joins
    it into one row, as `Lib/test`. Each file's row shows its name, its +/− counts, how many review
    threads others can read and how many drafts of the user's Pending review it holds, and a Generated
    file's row is greyed. The counts are those of the diff on screen, as each file's diff header
    shows them: `+N −M`, or `binary` for a binary file, and `+0 −0` for a text file renamed without content
    changes, with a readable label for each count (#1254). Both places keep the diff on screen's counts
    while a newer head is fetched. The core builds the tree with the PR's file list, and the window only
    draws it.
    The tab reads the PR's diff on either of the PR's tabs.
  - A click or Enter on a file goes to it in the Files tab, from the Conversation too: to its header with
    all the files, opened if it was collapsed, or one file at a time, to that file in place of the one on
    show. The focus stays in the tree. The file on screen in the Files tab is marked in the tree as the
    diff scrolls, or the folded folder it sits in, and the tree scrolls to keep it in view.
  - A box at the top filters the tree to the files whose path holds what the user types, whatever the
    case, with the folders they sit in unfolded. ↓ in the box goes to the tree, where ↑ ↓ move through
    the rows, ← folds a folder or goes to the folder above, → unfolds it or goes into it, and Enter opens a
    file or flips a folder. Past 300 files every folder starts folded, and the tree draws only the rows on
    screen. The folds and the filter stay while the PR's view lasts.
  - Review ([#413](https://github.com/tsugiki/tsugiki/issues/413)) lists the drafts of the user's Pending
    review, each with its place and first words. A click on one shows its thread in the Files tab, and its
    file first one file at a time. While there are drafts, the tab and its button count them, as
    "Review · 3". The rail opens by itself while the PR has a Pending review, Tsugiki's or one begun on
    github.com: on Review the first time, on the tab the user picked last after, and on the tab on show if
    it is already open. It closes when the review goes, as the user submits or discards it, unless the PR
    has Unsent text in a composer of either tab or in the Submit form. An empty Pending review GitHub
    still holds open says "Your Pending review is empty", and a PR with none says "You have no Pending
    review on this PR." A closed or merged PR shows the same note as the composer.
  - The Submit form sits at the foot of the Review tab, not behind a button
    ([#415](https://github.com/tsugiki/tsugiki/issues/415)). It has the summary and the choices Comment,
    Approve and Request changes, starts on Comment, and returns to Comment after each submit. With a
    Pending review, Comment and Request changes need a summary or a draft, while Approve needs
    nothing; until then Submit is off with the reason. With no Pending review
    ([#1308](https://github.com/tsugiki/tsugiki/issues/1308)), Approve needs nothing and Comment and
    Request changes need a summary, and Submitting creates the Review and submits it in one write.
    Submission stays off while Tsugiki knows a Pending review is open but has no ID to name it, and
    while offline with "Offline · send it once the connection is back". If a refresh reveals a
    Pending review before that submission is sent, the submission stops and the refreshed review
    shows, so the user decides what to submit. On the user's own PR, Approve
    and Request changes are disabled with "GitHub doesn't let you approve or request changes on your
    own PR." The summary is Unsent text, one per PR, restored after a reload, and `Ctrl+Enter` or
    `Cmd+Enter` in it submits. On a Read-only Repository the form gives way to "Change the token on
    the Account page". A `NOT_FOUND` answer to submitting a Pending review shows "Your Pending
    review was submitted or discarded on GitHub." and keeps the summary; a refusal shows GitHub's
    words, and an unknown outcome locks the
    summary while Tsugiki checks. Once GitHub accepts a submit, the rail closes with the review gone
    unless the PR has other Unsent text. Discard review sits under the choices and shows only while a
    Pending review is open. It asks first, naming the review the confirmation showed even if a refresh
    replaces it, and stays unavailable through the check. On success the review and its drafts leave
    GitHub and the view, while the PR's Unsent text stays. A review that is still Pending keeps its
    drafts and reads "GitHub still has your Pending review. Discard was not confirmed."; one submitted
    elsewhere reads "Your Pending review was submitted on GitHub." and refreshes the PR.
  - Search ([#686](https://github.com/tsugiki/tsugiki/issues/686)) searches the PR's code at the head of
    the diff the Files tab shows, as the core's text search does ([definitions.md](definitions.md)).
    `Ctrl+Shift+F` and "View: Search in the Rail" open the rail on it with the focus in its query box,
    filled with the text selected on one line, or else the word picked in the diff or the file view.
    Pressed again with Search on show, the key focuses the box, and puts in it only text selected on one
    line outside it, as in VS Code: the query the user typed stays otherwise. The box has three toggles,
    match case, whole word and regex, on `Alt+C`, `Alt+W` and `Alt+R` while it has the focus, and it
    searches 250 ms after the last key. The tab reads the PR's diff on either of the PR's tabs, as each
    query names the diff's base and head, and searches the checkout that the accepted diff moved there. A
    query that finds the checkout at another PR's diff reads the diff again, once, and the diff the window
    accepts moves it back. It searches again once a diff with another base or head shows, as a PR moved to
    another Target branch gets ([#211](https://github.com/tsugiki/tsugiki/issues/211)). A query nobody
    wants any more, as the box empties or the PR closes, stops. A second press with text the box holds
    already runs nothing again, so the folds and the cursor stay.
  - A line under the box says "312 results in 41 files", "Stopped at 5,000 results", "Waiting for the
    checkout…", why the diff the search needs isn't there, or the regex's error. A match opens only in
    the diff it was found in. The results group by file: a row with the path, the count and a fold
    arrow, then a row for each line with its number and text, each match marked. A Generated file's rows
    are greyed and say so, as in the Files tab. The list draws only the rows on screen.
  - A click or Enter on a match in a file the PR changes shows the Files tab at that line, as Go to
    definition lands, opening the lines around it if no hunk shows it. In any other file it opens the file
    view at the line, as Go to definition does, or lands on the line in the file view on show if it shows
    that file. ↑ ↓ move through the rows, ← → fold and unfold a file, and Enter opens. The query, its
    toggles and what it found stay while the PR's view lasts, so closing and reopening the rail keeps
    them.
- Hidden lines around each change can be shown, as on GitHub: 20 more above or below a hunk, the rest of a
  short gap, or the whole file. They are read from the file at the PR’s head in the mirror, so expanding costs
  no API call. New line comments stay on lines of the diff, because GitHub's API accepts them only there; the
  comment-anywhere of github.com's Files changed page has no public API
  ([research](https://github.com/tsugiki/tsugiki/blob/research/expanded-line-comments/research/expanded-line-comments.md)).
  Expanded lines show no + in the gutter, and hovering it says why: reply to a thread there, or comment on the
  PR.
- A commentable line number is a button that opens the new-thread composer under its row
  ([#404](https://github.com/tsugiki/tsugiki/issues/404)). Its button says “Start a review”, or “Add to
  review” with a note that it joins the user's Pending review when one exists, and `Ctrl+Enter` sends.
  Escape or Cancel closes it and keeps the text, and reopening the line restores it. Expanded lines keep
  their plain numbers and open no composer. Side by side, a left number targets `LEFT`, a right one
  `RIGHT`, and a context line's left number counts as `RIGHT` on its new line
  ([#406](https://github.com/tsugiki/tsugiki/issues/406)). Shift+click on a second number or a drag
  across numbers selects a range in one hunk of one file, and the composer and draft card name it
  ([#407](https://github.com/tsugiki/tsugiki/issues/407)). The unified view may mix sides, from a removed
  line on the LEFT to an added or context line on the RIGHT; side by side a range stays on one side, and a
  drag on the LEFT stops before a context line. The composer stays in its target's column there, as a
  thread does, and switching between the views keeps an open composer and its text. When a changed-lines
  refusal strands a draft, its composer moves above its file's threads (above the diff when the file
  is gone), with the former lines and short commit struck through and sending disabled until a click on
  another line number places the text there again; the stranded draft's own line number stays plain
  text, with no comment button on it (#1366). A confirmed placement carries its text to the new
  place over any draft or stranded text an edit or a read left there during the flight, while a
  `checking` place above the landing — an uncertain send awaiting its read-back, not an edit —
  keeps its state
  ([#1384](https://github.com/tsugiki/tsugiki/issues/1384),
  [#1401](https://github.com/tsugiki/tsugiki/issues/1401)) ([comments](comments.md))
- Each file's header has a ▸/▾ chevron that collapses the file to its header or opens it, as on github.com.
  Generated files start collapsed and shown with line counts, and the rest start open. Whether a file is
  generated comes from `.gitattributes` on the PR's **Target branch**. Tsugiki saves nothing of a click and
  sends nothing to GitHub, so a reopened PR starts each file as before. A jump into a collapsed file
  (`F7`, `F8`, Find in diff, **Go to definition**) opens it, and the rows of a collapsed file aren't
  highlighted until it opens.
- Each file header shows GitHub's Viewed checkbox at its right end. A click on it, `Ctrl+K V` or "Toggle
  Viewed" in the command palette marks the file Viewed on GitHub or takes the mark off
  ([#582](https://github.com/tsugiki/tsugiki/issues/582),
  [#583](https://github.com/tsugiki/tsugiki/issues/583)). GitHub gives each file's state with the PR's
  Conversation, up to 100 files a page; further pages are steps of their own, one request each (ADR 0015).
  A snapshot is saved only after its final page, in one transaction, with the head each page names. A head
  that moves between pages discards the partial snapshot and starts over, and a page that fails leaves the
  last complete snapshot in place. A snapshot shows only when its head matches the diff on show; a cache
  with none shows no checkbox, and the Files tab's header shows no count until one arrives. A Viewed file
  starts collapsed, and Changed since viewed starts open unless Generated, with "Changed since viewed" beside
  its checkbox. The Files tab's header says "N of M viewed", Generated files counted with the rest.
  Ticking a file collapses it at once and sends the mutation behind it, keeping the file's place in the
  list; if its header sat above the viewport, the tab scrolls it to the top so the next file comes into
  view. Unticking a file opens it. The chevron opens and collapses without changing the mark. If GitHub
  refuses, the box unticks, the file opens and the status bar names the reason; a refused mark makes the
  Repository Read-only and the checkbox follows Read-only, off with "Read-only · change the token on the
  Account page". Offline the checkbox is off with "Offline · mark it once the connection is back", and
  nothing is queued. An unknown outcome reads the mark back: if it already changed the write counts as
  sent, and if not the mark goes once more. If the PR's head moved before the store saves the mark, the old
  snapshot stays and the status bar says to refresh. On an older diff the checkboxes hold back with the
  threads. A mark doesn't move Last seen or count as New activity, and Viewed has no effect on review state
  or Needs attention. Files matches a mark by the file's path at the PR's head, its new name after a rename,
  as GitHub does.
- A PR whose user's Review is a **Stale review** still opens on the Conversation tab
  ([#155](https://github.com/tsugiki/tsugiki/issues/155)). Both tabs show one line under the tab bar: "Your
  Review at abc1234 is stale: 3 files changed, 1 only in whitespace", with the commit the Review covered,
  and a Review changes button that opens Files at the first changed file
  ([#387](https://github.com/tsugiki/tsugiki/issues/387)). In Files, a changed file's header says "Changed
  since your Review" or "Whitespace only", and each file the Review left unchanged starts collapsed, as a
  Generated file does. `Ctrl+K J` and "View: Unfold Unchanged Files" in the command palette open them all.
  The diff stays the whole PR; the interdiff since the Review is for later.
  - Files marks and collapses files only when the check read the head the diff shows. While a newer head
    waits for its check, the PR keeps the last verdict, of an older head, which could call a file unchanged
    that the newest push changed. Until the check catches up, Files collapses only Generated files, and
    Review changes opens it at the top.
  - A Stale review whose check can't run has no files to name, so the line gives the reason in place of
    the counts ("Your Review at abc1234 may be stale: Tsugiki can't check it until the mirror is cloned"),
    with no Review changes, and Files collapses only Generated files.
  - A **Bot backport** shares its Origin PR's review state, so its line names the Origin PR, "Your Review
    of #123 at abc1234 is stale", and counts the Origin PR's files. That check read the Origin PR's
    commits, not the Backport's, so the line has no Review changes, and the Backport's Files marks
    nothing and collapses only Generated files.
- A PR whose commits the mirror doesn't hold yet says "Fetching the PR's commits…" until they arrive. When
  the PR has moved on since the mirror's copy, the older diff stays readable under "Showing abc1234 · fetching
  the newer def5678", with the threads held back and counted, since their lines belong to the newer commit,
  and the Viewed checkboxes held back with them.
  The newer diff then takes its place at the same file. A fetch that fails says so, keeps the older diff and
  offers Try again.
- Offline, the mirror holds back git, so the Files tab shows what the mirror holds and says what waits for
  the network: "The PR's commits come once GitHub answers.", or "Showing abc1234 · the newer def5678 comes
  once GitHub answers." over the older diff. Before a Repository's mirror is cloned, it says "Cloning
  python/cpython starts once GitHub answers." Back online, the fetch or the clone starts by itself, and the
  diff follows without a click. A PR whose head the mirror holds shows its diff offline as it does online,
  with its highlighting, expanded lines and threads.
- Every **NEWS entry** in the PR is rendered at the top. A PR can have several, or none.
- A thread someone started on github.com on a line outside every hunk is shown in place: the hidden gap around
  it opens by itself to show that line with 3 lines either side, marked as outside the diff, and the thread
  sits under it like any other, placed by its file, line and side. It can be replied to and resolved like any
  thread, and `F8` reaches it in order. If its line no longer exists at the head, it is an **Outdated
  thread**. Go to definition opens a hidden line the same way ([definitions.md](definitions.md)).
- Side by side, a thread on a line stays in that line's column, as wide as the column, its text past the
  column's 48 px gutter, as the code's is. The other column stays empty beside it. A thread on a line of
  context sits on the side GitHub stores it on, and two threads on the same row stack, each in its own column.
  A thread on a whole file, an Outdated thread at its file's top, and a thread in the unified view take the
  whole width. The inline Definition peek follows the same rule: in the column of the side the word was picked
  in, or, when it was picked in the unified view, the column of its line's commit, the base's on the left and
  the head's on the right.
- **Outdated threads** are grouped at the top of their file together with the code they were written against:
  the last 4 lines of the hunk GitHub stored with the thread, ending at the commented line, and the whole hunk
  on "show more". During a re-review, the user's own unresolved Outdated threads are listed first.
- A thread on a whole file sits at the top of that file, above its Outdated threads, marked "on the file".
- A thread is matched to a file by its path, as the file's name or its name before a rename. A thread that
  matches no file in the diff, because a later commit took the file's change back out, goes in "On files no
  longer in the diff" at the end of the Files tab, shown like an Outdated thread.
- A draft card whose thread GitHub placed on a newer push shows a “check its line” mark. Opened, it warns
  that GitHub placed it on a newer push than the diff shows, so its line may have moved, and advises
  deleting and placing it again if it's wrong.
- A resolved thread folds to one line under its code: the first commenter, the number of comments and
  "Resolved". `Enter` or a click opens it. `F8` and `Shift+F8` go through the unresolved threads: in each file
  the threads on the file first, then the Outdated ones, then those in the diff, and last the threads on files
  no longer in the diff.
- A comment hidden on GitHub (as off-topic, outdated, resolved, a duplicate, spam or abuse) folds to one line
  with its reason, as on GitHub, and opens on a click. A thread whose comments are all hidden counts as
  resolved.
- The PR view's times say when what they sit on last moved, as GitHub's own times give it: the line over
  the title gives the PR's `updatedAt`, a comment and a Review the time they were written, and a reply in a
  review thread the time it was posted. Each gives its date and time in a tooltip
  ([#1066](https://github.com/tsugiki/tsugiki/issues/1066)).
- The Conversation tab shows each **Review** as one block: its author, state, commit and text, then each of
  its threads as one line (file and line, the first words, the replies, Resolved or Outdated) that opens the
  thread in the Files tab. A Review with no text and no threads is one line, such as "some-reviewer approved
  at abc1234". A thread itself shows only in the Files tab.
