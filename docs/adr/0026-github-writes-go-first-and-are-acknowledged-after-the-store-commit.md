# GitHub writes go first and are acknowledged after the Store commit

The GitHub thread owns the queue of requests to GitHub. See
[ADR 0022](0022-the-users-demands-and-the-rules-wants-go-through-one-handle-to-two-queues.md). It sends one
request at a time, so a write waits for the request in flight. It then takes the oldest waiting write before
queued reads, refreshes and sync steps. Writes start at least one second apart. After any wait, the thread
checks the item's Repository against the settings and the token's Read-only mark, and resolves the item's
stored node ID. A write can pass the points floor. Once GitHub refuses requests for its rate limit,
Tsugiki refuses writes until the reset.

A write asks GitHub for what changed, using the same selection and parser as a read where it can. The Store
commits the accepted result, and the GitHub thread announces the change before replying to the window.
For a Conversation comment, the Store appends the returned comment to the Issue's or PR's cached
Conversation under its GitHub identity. The window rereads from the Store through the change event.

A write that is refused or fails before it goes out leaves the text in the composer with the reason. If a
write may have reached GitHub and its outcome is unclear, the composer keeps the text and disables Send.
The GitHub thread checks the outcome ahead of its waiting requests as soon as the connection and rate
limit allow reads. For a Conversation comment, it searches the authenticated user's recent comments on
that item for the same Markdown body since the request went out, using GitHub's clock. A match uses the
same Store transaction as a direct acknowledgement. A completed check with no match lets the user send
again.

The [fixture PR](https://github.com/tsugiki/tsugiki/pull/1173) stays open for developers to record writes.
`just record-conversation-comment` posts a fixture comment there and records the response with logins and
text scrubbed. `just record-thread-resolution` resolves and unresolves one fixture thread, recording both
responses and leaving the thread as it was. `just record-file-viewed` marks and unmarks one fixture file,
recording both responses and leaving the mark as it was. `just record-review-threads` posts fixture review
threads and replies, recording each response under its own scenario folder. Run any by hand when the
response selection changes, then check the resulting fixture before committing it. Before a release,
`just check-write` writes one draft thread on the fixture PR, reads it back in the Pending review and deletes
it, leaving the PR as it was.
