# Comments

Part of [what v1 does](../scope.md). Terms in **bold** are defined in [CONTEXT.md](../../CONTEXT.md).

- A Conversation on an Issue or PR has a box for a comment. Tsugiki saves **Unsent text** in the database per
  Repository and place after 500 ms without typing and flushes pending edits on blur and window close, so
  navigation, reload and restart restore what the user typed. Clearing the box clears the saved text for that
  place; delayed saves and reads do not overwrite newer edits or restore cleared text.
- Send and Comment and close flush and submit the exact text and its saved revision. Send keeps the text
  visible and locks the box while the request runs. Once GitHub accepts it and the Store keeps it, the
  comment appears in the Conversation and the matching revision clears in the same Store transaction, leaving
  any newer edit intact. A refused write leaves its text with the reason, including the reset time if
  GitHub's rate limit holds. If GitHub's answer was lost, Tsugiki saves the pending check, keeps the text
  and prevents another Send while it checks for the comment, across restarts as well. While the check has to
  wait, the box says “May have been sent · checking when the connection is back” and stays locked until reads
  resume. If the check finds the comment, the matching revision clears without sending a second comment; if
  it finds no matching comment, the box says “Not sent” and keeps the text.
- On an open Issue or PR, Comment and close posts the comment and waits for GitHub to confirm it before
  sending the close. An Issue offers Completed, Not planned and Duplicate. If the close fails after the
  comment posts, the Conversation gives the reason and offers Retry close while the item is open and
  writable. If GitHub's close answer is lost, Tsugiki checks the item's state before offering a retry.
- An accepted Conversation comment or Close, whether confirmed on the write or through read-back, advances
  **Last seen** on that item alone to the original local submission time captured when the action was
  accepted, clears **Marked unseen** in the same Store commit, and publishes one change. A refusal or
  unresolved read-back leaves the mark unchanged, and a later Last seen stays. For Comment and close, each
  confirmed step saves with the original submission time; if the close fails, the accepted comment still
  updates Last seen, and Retry close applies its own submission time once accepted.
- Comments can cover a single line or a range of lines within one hunk. They go into the user's GitHub
  **Pending review**, which is then submitted as Approve, Request changes, or Comment.
- The user can reply to threads, resolve and unresolve them, post `suggestion` blocks, and leave comments on
  the PR as a whole.
- The user's own **Pending review**, started on github.com, shows its draft comments in place, marked as the
  user's and pending.
