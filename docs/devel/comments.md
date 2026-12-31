# Comments

Part of [what v1 does](../scope.md). Terms in **bold** are defined in [CONTEXT.md](../../CONTEXT.md).

- A Conversation on an Issue or PR has a box for a comment. Tsugiki saves **Unsent text** in the database per
  Repository and place after 500 ms without typing and flushes pending edits on blur and window close, so
  navigation, reload and restart restore what the user typed. Clearing the box clears the saved text for that
  place; delayed saves and reads do not overwrite newer edits or restore cleared text.
- Send and Comment and close flush and submit the exact text and its saved revision. Send keeps the text
  visible and locks the box while the request runs. After local checks pass and before sending to GitHub,
  Tsugiki commits a Sending record for that revision, with the item, subject, sending account, submitted text
  and the time information needed for read-back (and any requested close action, including a Duplicate
  target). If that Store commit fails, Tsugiki reports the error, leaves the text editable and sends nothing.
  Once GitHub accepts the comment and the Store keeps it, the comment appears in the Conversation and the
  matching revision and Sending record clear in the same Store transaction, leaving any newer edit intact. A
  known refusal clears the Sending record and leaves the text with the reason, including the reset time if
  GitHub's rate limit holds. Quitting does not wait on a stalled network request.
- On startup, any remaining Sending record counts as an unknown outcome, the same as a lost reply. Tsugiki
  restores the box locked with “May have been sent · checking when the connection is back” and runs its
  read-back ahead of new GitHub writes once reads can run. If Offline, a rate limit or another transient read
  failure prevents a verdict, the record stays locked across restarts until a check completes. A match saves
  the comment or review write and clears the submitted revision without sending a second comment; a
  completed check with no match clears the record, keeps the original text and says “Not sent”.
- On an open Issue or PR, Comment and close records the requested close action (Completed, Not planned,
  Duplicate with its canonical Issue, or PR close) with the comment send and waits for GitHub to confirm the
  comment before sending the close. A refused or unconfirmed comment leaves the item open. Once the comment
  confirms, on the write or through startup recovery, Tsugiki records the follow-up close in the same Store
  transaction and continues it under the normal write gate. Before the close mutation goes out, Tsugiki
  persists that the close is in flight; if quit or crash interrupts it or GitHub's close answer is lost,
  Tsugiki checks the item's state on GitHub before offering Retry close. If the close fails after the comment
  posts, the Conversation gives the reason and offers Retry close while the item is open and writable; Retry
  close sends only the close. Standalone Close has no Unsent text.
- In a **Read-only** Repository, an empty Conversation composer is hidden. If it holds Unsent text from a
  refusal or an earlier edit, including text restored after restart, it shows the Read-only reason with
  “Copy and open on GitHub” and “Discard” in place of Send and Comment and close. “Copy and open on GitHub”
  copies the full text and opens the item's Conversation on GitHub, clearing the text only after both
  succeed; a failed copy or open leaves the text available. Clearing the text through Copy and open or
  Discard hides the box while Read-only holds. If Comment and close posted the comment before the close was
  refused, the posted comment stays and the Conversation shows the close failure without restoring that
  text.
- While **Offline** in a writable Repository, the composer stays editable and saves Unsent text as usual,
  while Send and Comment and close stay disabled with “Offline · send it once the connection is back”. Going
  back online sends nothing until the user acts. The core still checks Read-only and connection state before
  sending in case state changed after the UI rendered.
- Conversation comments share GitHub's 262,144-byte UTF-8 limit on the body sent to GitHub (later review
  composers and the Submit summary follow the same rule). No counter appears through 252,143 bytes. From
  252,144 through 262,144 bytes, the composer shows the UTF-8 byte count and limit (for example, “254,310 of
  262,144 bytes”) while allowing submission. Above 262,144 bytes, the count switches to an error style with
  readable error text, the full text stays editable and saves as Unsent text, and Send and Comment and close
  stay disabled (including form submission and the core guard); standalone Close remains available under its
  existing rules. Shortening the text back to 262,144 bytes or less removes the size block and applies the
  existing empty-text, sending, Offline and Read-only rules.
- An accepted Conversation comment or Close, whether confirmed on the write or through read-back, advances
  **Last seen** on that item alone to the original local submission time captured when the action was
  accepted, clears **Marked unseen** in the same Store commit, and publishes one change. A refusal or
  unresolved read-back leaves the mark unchanged, and a later Last seen stays. For Comment and close, each
  confirmed step saves with the original submission time; if the close fails, the accepted comment still
  updates Last seen, and Retry close applies its own submission time once accepted.
- A review thread offers Resolve or Unresolve as GitHub's viewer permissions allow, read with the thread and
  shown in both the Files tab and the Conversation. A thread of the user's own Pending review offers Resolve
  even when GitHub reports `viewerCanResolve` false for it. The action is hidden in a **Read-only** Repository
  and disabled while **Offline**, and the core checks both again before sending. Resolve and Unresolve update
  the thread's resolution and permissions in the Store, announce one change to both views, and advance
  **Last seen** and clear **Marked unseen** on that PR alone at the original submission time. A refused write
  or a read-back GitHub can't read leaves the thread's displayed resolution at its last confirmed value.
- An unknown outcome for a review thread mutation makes Tsugiki read the thread's state back by its node ID
  ahead of other writes. If the thread already has the desired resolution, Tsugiki counts the change as sent
  and saves it. If the thread is still in its original resolution, Tsugiki retries the mutation once; if the
  retry's outcome is also unknown, Tsugiki reads the thread back once more and stops retrying. While that
  read-back waits, further changes to that thread are refused; Offline, a rate limit or a transient
  read failure holds the check until GitHub or the write gate allows it.
- A new review thread or a reply to an existing thread follows the same GitHub write queue, Repository
  checks and body limit as a Conversation comment. A new thread names a single line, a range in one hunk or
  the whole file; a reply names a thread of the selected PR. Tsugiki refuses an invalid target, an empty or
  oversized body, or a thread of another PR before sending. GitHub adds a new thread to an existing Pending
  review, including one started on github.com, or starts a Pending review when none exists. A reply to a
  Pending review names that review in its mutation; one sent with Comment now names none, below. With one
  open, it joins; with none, Tsugiki starts a Pending review and confirms its ID before queuing the reply,
  and the reply adds to it. When GitHub refuses the
  reply, Tsugiki checks the viewer's Pending review: if the named review stopped being Pending between the
  two writes, it forgets the stale ID or keeps the Pending review GitHub names now, and the reply stays
  unsent; a validation refusal keeps the review it named. Clearing or replacing the ID queues a read of the
  PR's review content, so cached drafts no longer look like an open review. If review creation has an
  unknown outcome, Tsugiki records the unresolved start before transport, and the next Try again checks the
  viewer's Pending review before starting another; a refused creation clears that record and joins the
  viewer's Pending review when GitHub has one. If creation succeeds and the reply fails, Tsugiki keeps the
  review and the unsent reply so the user can try again. On acceptance, Tsugiki saves the returned thread or
  comment, its review and the PR head in one Store commit, using GitHub's returned state even when the
  cached Pending review differs. The same commit clears the matching Unsent text revision, preserves newer
  text, advances **Last seen** for that PR and clears **Marked unseen**. Unsent text for a review write is
  keyed by the PR and the full target, including a line range's sides and whether the target is a file; a
  reply's is keyed by the PR and the thread.
- A new thread or reply saves a Sending record after local checks and before transport, with the original PR,
  the target used for the write, the sending account, GitHub-clock start time, original local submission
  time, Markdown body and submitted Unsent revision. The composer key keeps the original text key even when
  #401 remaps the line. If that commit fails, Tsugiki reports the error, leaves the text editable and sends
  nothing. A known refusal clears the record and keeps the text editable. On an unknown outcome, or when a
  Sending record remains at startup, the composer stays locked in Checking and the read-back queues ahead of
  new writes; Offline, a rate limit or an incomplete page keeps it locked across restarts. For a new thread,
  read-back checks the sending user's open Pending review on the same PR for a thread whose first comment
  matches the sending author, a GitHub creation time at or after the send start and the body, and whose path,
  file or line kind, side and line match the target sent to GitHub, including both range endpoints. For a
  reply, it checks the named thread for a comment matching the sending author, send time and body, and the
  Pending review the reply named, whether that review is Pending or submitted; a record saved before the
  review was recorded matches the thread alone. Bodies compare as raw Markdown with line endings normalized
  and trailing spaces removed from each line. An older comment, another author's comment, a wrong anchor or
  a reply in another thread never confirms the send. A match saves through the accepted-write Store path with
  the original submission time, runs the returned-placement check, and clears the record and submitted
  revision; a completed check with no match clears the record and keeps the submitted text editable with
  “Not sent”. Checks send no mutation.
- A click on a commentable line number in the Files tab's diff opens one new-thread composer below
  that row, in the diff's layout, so the row takes its space and scrolls with the file. An added or context
  line targets the RIGHT side at the new line, a removed line the LEFT side at the old line, and the target
  carries the diff head on screen. Expanded hidden lines open no composer. Side by side, a left number
  targets LEFT, a right one RIGHT, and a context line's left number counts as RIGHT; the composer opens in
  its target's column, as a thread does, and switching between the views keeps an open composer and its
  text. Shift+click on a second line number, or a drag from one number to another, selects a range within
  one hunk of one file. It compares with the last commentable line clicked in that hunk, and a click or
  drag in another hunk or file starts a new single-line anchor. A drag stops at the last eligible line in
  its starting hunk and file. In the unified view a range may mix sides, from a removed line on the LEFT
  through an added or context line on the RIGHT. Side by side it stays on one side: a drag on the LEFT
  stops before a context line, and a Shift+click on that context line starts a new single-line RIGHT
  anchor. The composer names the range above its text box, and the draft card shows the range after
  sending. The composer sends on its button or `Ctrl+Enter` and shows “Start a review” when the PR has no
  **Pending review**, or “Add to review” with “joins your Pending review” when one exists, including a
  Pending review begun on github.com, read from the cached review. When the cached read says none is open,
  the composer also shows “Comment now” beside the first button, sent at once as its own submitted Review
  (next bullet); `Ctrl+Shift+Enter` sends it. Escape or Cancel closes the composer
  and keeps the text. The text saves as Unsent text scoped to the PR and the line target, so opening the
  line again restores it after navigation or reload. It shares the body limit and Send stays disabled while
  empty or over it. Once GitHub accepts it and the Files data refreshes, the pending comment shows in place
  as the thread card, in its side's column side by side.
- While a new thread sends, the composer locks its text and buttons with “Sending…”. A known refusal gives
  its reason and offers “Try again” with the text kept. A changed-line refusal strands the text instead
  (next): the Unsent text keeps its old anchor above its file's threads, sending disabled, until the user
  places it again. An unknown outcome follows the Sending and read-back rules above; the composer
  shows the Checking state until the verdict, and uses the command's result whichever arrives first. A draft
  GitHub placed on a newer push keeps its card marked “check its line” and shows the warning to delete and
  place it again if it's wrong.
- Unsent text stranded by the changed-lines refusal above stays at its former target, flagged in the
  saved state as waiting for placement; the flag survives reopening the Files tab and restarting
  Tsugiki. Its composer moves above that file's threads and shows the former lines and the short former
  commit struck through, then “These lines changed in the newer push. Click a line number to place it
  again.” Sending stays disabled. Cancel hides the composer for this tab; the text stays saved. The
  composer shows above the diff when the former file is gone from it, so the user can still recover the
  text. The stranded draft's own line number shows as plain text, not a comment button (#1366): a click
  there places nothing and opens no second composer, as on github.com a line with no action stays plain.
  A click on another commentable line of the current diff places the text on that single line, at the
  current head and by the usual side rules, unified and side by side. Tsugiki saves the active edit
  first, then one Store transaction checks that the source still holds that revision waiting for
  placement and that the destination holds no Unsent text and no pending write, writes the text at the
  destination, and leaves a newer cleared revision at the source, so a late save from before the move
  can't recreate the old draft. Only then does the composer open at the new place, with Send available
  under the usual rules and still needing its own press. A collision, a stale source or a failed move
  leaves both places intact; Tsugiki says why at the stranded composer, and the user picks another
  line. An uncheckable line, another refusal, and a GitHub-accepted thread marked “check its line” keep
  the behaviour above and do not strand the text.
- A new-thread composer in a **Read-only** Repository opens only on a line with saved Unsent text; it shows
  the Read-only reason with “Copy and open on GitHub” and “Discard” in place of Send, and offers no composer
  on other lines. While **Offline** in a writable Repository it stays editable and saves text, with Send
  disabled. On a closed or merged PR it shows the PR's note and still sends when the Repository is writable.
- Reply under an expanded thread in the Files tab opens the same composer inline under its last comment
  (#409). The composer saves Unsent text keyed by the PR and the thread, restores it after closing the
  composer or reloading, and sends with its button or `Ctrl+Enter`. Its button says “Start a review”, or
  “Add to review” with “joins your Pending review” when one exists, and Escape or Cancel closes it and keeps
  the text. Once GitHub accepts the reply and the Files data refreshes, the reply shows in the thread as
  the user's pending draft. A **Read-only** Repository's threads show no Reply unless saved Unsent reply
  text opens the composer with “Copy and open on GitHub” and “Discard”. Offline, refusal, Checking and
  closed-PR notes follow the new-thread composer's rules. A refused reply or a started review whose reply
  failed keeps the text editable for “Try again”; a started review stays saved so the next try replies in
  it.
- Comment now (#419) sends a line, range or reply at once as its own submitted **Comment** Review, for a user
  who wants one note out without opening a Pending review. It shows beside “Start a review” only, never
  beside “Add to review”, and only when the cached read says no Pending review is open; an unread Files view
  shows none, as the Submit form's unread Pending review shows none. A whole-file comment has no Comment now:
  GitHub's new-review threads carry line locations only, so it keeps the Pending review flow. Both buttons
  share the composer's validation, Unsent revision and send lock. **Offline** disables Comment now with the
  same reason as Send; a **Read-only** Repository keeps the copy-or-discard composer, with no Comment now.
  Before transport, Tsugiki checks the stored content for the viewer's Pending review: one that appeared
  since the cached read stops the write, keeps the text, and refreshes the composer to “Add to review”; a
  failed lookup keeps the text and sends no mutation. A line or range goes in one `addPullRequestReview`
  with **Comment** as the event, the mapped head as `commitOID`, and the thread in `threads`, its body in the
  thread and no summary body. On confirmation Tsugiki saves the submitted Review and its thread, advances
  **Last seen**, applies the saved facts' review-request and Stale review rules and queues one read of the
  PR, as a direct Submit does. A reply names its thread and body and no review; GitHub posts it at once. If
  a Pending review opens between the check and the write, GitHub may add the reply to it instead: Tsugiki
  saves that result and says the reply went into the Pending review, leaving the review for the user to
  submit. An unknown outcome persists a Sending record before transport and reads back as a lost send does:
  for a line or range, the viewer's newest submitted Review, matched by author, body and mapped anchor
  against the newest Review on record before sending, so an older matching comment never confirms it; for a
  reply, the thread's comments, with no review named. A match in a Pending review saves and says so, as
  above. An ambiguous result keeps the text.
- Edit on a draft card in the Files tab opens the inline composer at the draft's place, filled with the
  draft's raw Markdown, and captures that original text as the edit began. Save sends
  `updatePullRequestReviewComment` named by the draft's exact GitHub node ID within the viewer's Pending
  review, and `Ctrl+Enter` sends too. Unsent text for the edit is keyed by the Repository and the draft's
  node ID, restores after closing the composer, navigation or reload, and keeps newer local edits. The
  answer saves through the accepted review-write path: the comment's raw Markdown, words and thread opening
  come from GitHub, the PR head and Pending review stay as they were, **Last seen** advances to the
  original submission time, and the matching Unsent revision and Sending record clear in the same commit
  while a newer revision stays. Before transport, Tsugiki refuses an edit whose cached PR content is
  missing, whose kept Pending review changed, whose draft is missing or no longer Pending, or whose draft
  body differs from the original after the same line-ending and trailing-space normalization; the refusal
  keeps the text editable and sends nothing. A refresh that changes the draft's body or drops it from
  Pending before Save keeps the open edit with the reason and disables Save, and a refresh that removes the
  draft's thread keeps the open composer below the diff with that reason.
- An edit with an unknown outcome, or a stored Sending record at startup, reads the exact draft comment
  back by node ID instead of sending again, and counts the edit as sent when the complete answer finds the
  draft still Pending in the same review with the submitted raw Markdown after normalization. The match
  saves through the accepted path above and clears only the submitted Unsent revision. A draft that is
  missing, no longer Pending, in another review, or has different text refreshes the PR, marks the Unsent
  text not sent with the outcome, and sends no automatic retry. An edit conflicts with Submit and Discard
  on the PR and with another edit of the same draft while its check waits. On a **Read-only** Repository,
  drafts show no Edit and offer “Open on GitHub to submit or edit”; saved Unsent edit text can reopen the
  composer with the Read-only reason, “Copy and open on GitHub”, and “Discard”.
- Edit on the user's own posted comment opens the composer at the comment's place, filled with its raw
  Markdown, and captures that text as the edit began: a Conversation comment on an Issue or a PR, and a
  submitted review comment in a thread. In a mounted PR or Issue pane, while a still-shown
  Conversation comment's edit is open no action row stands under it, and while a still-shown
  submitted review comment's edit is open no action row stands under its thread row; a refresh
  that drops the comment keeps its composer above the Conversation instead. A thread holding
  the open
  submitted edit does not fold, nor does its file collapse under it. Opening the edit shows its
  thread — turning to its file and opening it when they are not on show, the open standing after
  the edit closes — and closing the
  edit before the diff comes calls that off. While another page shows one file at a time, the tab
  renders the edit itself above the diff. Save sends
  `updateIssueComment` for a Conversation comment and
  `updatePullRequestReviewComment` for a submitted review comment, each named by the comment's GitHub node
  ID, and `Ctrl+Enter` sends too. Another author's comment shows no Edit. Unsent text for the edit is keyed
  by the Repository and the comment's node ID, restores after closing the composer, navigation or reload,
  and keeps newer local edits. The answer saves through the accepted path: the comment GitHub returned
  replaces the kept copy, the thread's opening words follow it for a review comment, **Last seen** on that
  item alone advances to the original submission time and clears **Marked unseen**, and the matching Unsent
  revision and Sending record clear in the same commit while a newer revision stays. Before transport,
  Tsugiki refuses an edit whose cached item content is missing, whose comment is gone or, for a review
  comment, no longer submitted, or whose body differs from the text captured when the edit began after the
  same line-ending and trailing-space normalization; the refusal keeps the text editable and sends nothing.
  A refresh that changes the body before Save keeps the open edit with the reason and disables Save.
- An edit with an unknown outcome, or a stored Sending record at startup, reads the exact comment back by
  node ID instead of sending again, and counts the edit as sent when the complete answer finds the comment
  still submitted with the submitted raw Markdown after normalization. The match saves through the accepted
  path above and clears only the submitted Unsent revision. A comment with different text, or one GitHub no
  longer returns, keeps the submitted text editable with “Not sent”, refreshes the item, and sends no
  automatic retry. An edit conflicts with Submit and Discard on the PR and with another edit of the same
  comment while its check waits. On a **Read-only** Repository, submitted comments show no Edit and offer
  “Open on GitHub to edit”; saved Unsent edit text can reopen the composer with the Read-only reason, “Copy
  and open on GitHub”, and “Discard”. While **Offline**, the composer stays editable and saves Unsent text as
  usual, and Save stays disabled with “Offline · send it once the connection is back”. The edit shares the
  Conversation comment's body limit above, and shortening back below it removes the size block.
- Edit beside an item's title opens one composer holding both the title and the raw Markdown description,
  filled with what the item last read; Edit beside the description opens the same composer the other way
  round, with the sibling field still editable in the same form. Save sends `updateIssue` for an Issue and
  `updatePullRequest` for a PR, each part only when it changed, named by the item's GitHub node ID. Edit
  shows only when GitHub's `viewerCanUpdate` for the item says the user may change it, which the last read
  keeps; another author's item the user may not edit shows none. Unsent text is kept at two places, the
  title's and the description's, each keyed by the Repository and the item, and restores after closing the
  composer, navigation or reload; clearing a field to empty clears its saved text, except an empty title,
  which keeps Save disabled with “Write a title before saving.”, as with an empty comment. The answer
  saves through the accepted path: the title and description GitHub returned replace the kept copies, an
  Issue's or PR's facts take the new title with GitHub's `updatedAt` keeping a stale sync from bringing the
  old one back, a PR's links are recomputed from the new title and description, **Last seen** on that item
  alone advances to the original submission time, and both submitted Unsent revisions and the Sending
  record clear in the same commit while newer local edits stay. The Issue list, Quick Open and the view
  then read the new title from that save, not the next Sync. Before transport, Tsugiki refuses an edit
  whose cached item content is missing, whose kept title or description is gone, or whose title or
  description differs from the text captured when the edit began, the body after the same line-ending and
  trailing-space normalization; the refusal keeps both texts editable and sends nothing. A refresh that
  changes the title or description before Save keeps the open edit with the reason and disables Save.
- An item edit with an unknown outcome, or a stored Sending record at startup, reads the exact item back
  by node ID instead of sending again, and counts the edit as sent when GitHub's title matches and its
  description matches the submitted one after normalization. The match saves through the accepted path
  above and clears only the submitted revisions. A completed read with different text, or an item GitHub no
  longer returns, keeps both submitted texts editable with “Not sent”, refreshes the item, and sends no
  automatic retry. An edit conflicts with another edit of the same item while its check waits. On a
  **Read-only** Repository there is no Edit, only “Open on GitHub to edit”; saved Unsent edit text can
  reopen the composer with the Read-only reason, “Copy and open on GitHub”, and “Discard”. While
  **Offline**, the composer stays editable and saves Unsent text as usual, and Save stays disabled with
  “Offline · send it once the connection is back”. The description edit shares the Conversation comment's
  body limit above, and shortening back below it removes the size block; the title has no byte counter of
  its own, and a GitHub refusal leaves the text editable with the reason.
- Delete removes a draft without asking. Tsugiki checks the original comment and review IDs before
  showing “Deleted · Undo”. Deleting the last draft also removes its Pending review. If the connection
  drops, Tsugiki resumes the check when it can read GitHub again. A submitted comment stays visible.
- Undo is available for ten seconds from confirmation, including while the pointer is over it. It saves
  the text at the original place, then sends a new draft. A reply starts a Pending review if needed.
  A line or range goes through the placement check. If the check or the write fails, the text stays
  available. Read-only Repositories show drafts without Delete.
- When a new thread is sent, Tsugiki compares the head its diff showed with the PR's latest stored head.
  If the head moved, it maps each selected line through the Mirror, using the diff's base for LEFT
  coordinates and its head for RIGHT coordinates, including every line inside a range, and requires each
  mapped line to remain commentable on the newer diff. Unchanged lines keep their sides and order, and the
  thread goes out at their new line numbers. A changed, removed or ambiguous selection, or one outside the
  new diff, is refused with “These lines changed in the newer push”; if the Mirror cannot check the
  selection, Tsugiki reports that the line could not be checked. The changed-lines refusal marks the
  Unsent text as waiting for placement at its old anchor (the bullet before the sending bullet above) and
  sends nothing; the uncheckable one keeps its place and sends nothing. Tsugiki checks the stored head
  again just before sending in case it moved while mapping. Whole-file threads have no line to map, and
  replies keep targeting their existing thread.
- After GitHub accepts a new line thread, Tsugiki compares the returned PR head with the head the send
  used. When the head moved, the confirmed draft stays saved where GitHub placed it, with no second
  mutation. Tsugiki fetches the returned head through the Mirror and checks that GitHub's placement still
  covers the selected code, marking the draft “check its line” when it does not. While the returned head
  can't be fetched, the check stays pending. The Files tab shows the verdict on the draft card.
- A null thread or comment in an accepted HTTP or GraphQL answer counts as a refusal. A refused review
  thread or reply write leaves the Unsent text and Last seen unchanged. If transport cannot confirm the
  outcome, Tsugiki reports an unknown outcome and keeps the text locked as Checking while read-back and
  startup recovery confirm or rule out the write.
- Comments can cover a single line or a range of lines within one hunk. They go into the user's GitHub
  **Pending review**, which is then submitted as Approve, Request changes, or Comment.
- A Submit names the **Pending review** Tsugiki showed, by the node ID the last read of the PR's
  Conversation kept, and sends it as Approve, Request changes or Comment with the summary the user
  typed, or no body for a bare Approve. The command carries that displayed ID, and the write refuses
  before transport when the store's kept ID no longer matches it, as a refresh that replaced the
  review would otherwise publish a review the user never saw. Drafts added on github.com meanwhile
  go out with it, since GitHub submits the whole review. The mutation also selects the PR's review
  requests, latest reviews and review decision with the PR fragment, so the answer saves the PR's
  facts through the shared save path at once: the cached pending threads now stand as submitted under
  one Review — created even for a bare Submit, so the reviewed commit stands — pending replies on
  existing threads are marked submitted where they stand, the summary's Unsent revision and Sending
  record clear, Last seen advances to the original submission time, and
  the Workbench rules derive **Needs attention** from the saved facts, so the PR leaves it with the
  same `Change`. Only a Submit ends a **Review request** (#865 keeps the views' rule, while Mark Seen,
  Archive and Mute take it out of Needs attention earlier); the three choices count the same, and a
  re-request after the Submit is a Review request again. A Submit also queues one read of the PR ahead
  of the sync, for outdated drafts and the Review's summary body. On `NOT_FOUND` (the review was
  submitted or discarded on github.com) Tsugiki reads the PR again, says “Your Pending review was
  submitted or discarded on GitHub”, and keeps the summary as Unsent text.
- With no Pending review, a direct Submit sends no review ID: one `addPullRequestReview` with the PR, the
  chosen event and the optional summary creates the Review and submits it at once
  ([#1308](https://github.com/tsugiki/tsugiki/issues/1308)). Approve may send no summary; Comment and
  Request changes send a nonblank one, or Tsugiki refuses before transport. The store checks the
  PR's kept Pending review ID before sending: one a refresh revealed stops the write, sends
  nothing, and leaves the refreshed review on show for the user to submit instead. The answer saves
  as a Pending Submit's does. The Review stands in the Conversation, the summary revision clears,
  Last seen advances, the review requests and Stale review rules apply, and one read of the PR is
  queued, except that no drafts go out with it, as there were none.
- A Submit follows the Sending and read-back rules above, keyed by the Submit summary's place. After
  local checks and before transport, it commits its Sending record with the named review and event,
  under the summary's revision, or revision 0 for a bare Submit with no summary text, so a quit or
  crash still resumes the check; revision 0 never replaces a stored draft. On an
  unknown outcome or at startup, the summary stays locked in Checking and the check queues ahead of
  new writes, behind the same conflicts as a draft on the same PR: a thread or reply write on that PR
  is refused while a Submit reads back, and a Submit is refused while one does. The check reads the
  exact review back by its node ID, with the PR's current review requests and latest reviews as
  GitHub names them beside it: a submitted review in the requested state confirms the write, and
  Tsugiki then reads the PR and saves through the submitted path with the original submission time,
  its facts carrying those requests and latest reviews, so a request made since the lost response
  survives; a complete read that shows it still Pending, gone, or in a different state gives no
  confirmation, clears the record, and keeps the summary editable with “Not sent”. An answer that
  doesn't confirm the Submit — wrong state, wrong PR, or no PR payload — is unconfirmed the same
  way, and reads the review back: GitHub may already have published it. Each case sends one mutation.
  A direct Submit's record also keeps the ID of the sending account's latest submitted Review on the
  PR, taken before sending as the baseline. Its read-back looks for a Review after that baseline with
  the same account, in the event's state, and with the sent summary as its body; a match confirms
  and saves as above, and an older match confirms nothing. A completed read with no match clears
  the record and keeps the summary editable with “Not sent”, and a read that gives no verdict keeps
  it locked in Checking, with no second mutation either way.
- Discard names the **Pending review** the confirmation showed, by node ID, and refuses before transport
  when the store's kept ID no longer matches it. The mutation sends `deletePullRequestReview`; a
  confirmed answer clears that review's drafts and kept ID and advances Last seen in one save, leaving
  a replacement Pending review's drafts open and the PR's Unsent text untouched. An answer that
  confirms nothing, or `NOT_FOUND`, reads the exact review back instead of sending again: absence on a
  complete read counts as discarded; still Pending keeps it visible and says “GitHub still has your
  Pending review. Discard was not confirmed.”; a submitted state says “Your Pending review was submitted
  on GitHub.” and refreshes the PR. A Discard conflicts with Submit, thread and reply writes on the PR,
  as a Submit does, and sends one mutation.
- The user can reply to threads, resolve and unresolve them, post `suggestion` blocks, and leave comments on
  the PR as a whole.
- The user's own **Pending review**, started on github.com, shows its draft comments in place, marked as the
  user's and pending.
