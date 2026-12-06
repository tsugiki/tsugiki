# Comments

Part of [what v1 does](../scope.md). Terms in **bold** are defined in [CONTEXT.md](../../CONTEXT.md).

- A Conversation on an Issue or PR has a box for a comment. Send keeps the text visible and locks the box
  while the request runs. Once GitHub accepts it and the Store keeps it, the comment appears in the
  Conversation. A refused write leaves its text with the reason, including the reset time if GitHub's
  rate limit holds. If GitHub's answer was lost, the box keeps its text and prevents another Send while
  Tsugiki checks for the comment. While the check has to wait, the box says “May have been sent · checking
  when the connection is back”. If the check finds no matching comment, the box says “Not sent” and keeps
  the text.
- On an open Issue or PR, Comment and close posts the comment and waits for GitHub to confirm it before
  sending the close. An Issue offers Completed, Not planned and Duplicate. If the close fails after the
  comment posts, the Conversation gives the reason and offers Retry close while the item is open and
  writable. If GitHub's close answer is lost, Tsugiki checks the item's state before offering a retry.
- Comments can cover a single line or a range of lines within one hunk. They go into the user's GitHub
  **Pending review**, which is then submitted as Approve, Request changes, or Comment.
- The user can reply to threads, resolve and unresolve them, post `suggestion` blocks, and leave comments on
  the PR as a whole.
- The user's own **Pending review**, started on github.com, shows its draft comments in place, marked as the
  user's and pending.
