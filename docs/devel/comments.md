# Comments

Part of [what v1 does](../scope.md). Terms in **bold** are defined in [CONTEXT.md](../../CONTEXT.md).

- A Conversation on an Issue or PR has a box for a comment. Send keeps the text visible and locks the box
  while the request runs. Once GitHub accepts it and the Store keeps it, the comment appears in the
  Conversation. A refused write leaves its text with the reason, including the reset time if GitHub's
  rate limit holds. If GitHub's answer was lost, the box keeps its text and prevents another Send.
- Comments can cover a single line or a range of lines within one hunk. They go into the user's GitHub
  **Pending review**, which is then submitted as Approve, Request changes, or Comment.
- The user can reply to threads, resolve and unresolve them, post `suggestion` blocks, and leave comments on
  the PR as a whole.
- The user's own **Pending review**, started on github.com, shows its draft comments in place, marked as the
  user's and pending.
