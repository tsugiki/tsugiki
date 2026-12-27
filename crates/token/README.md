# tsugiki-token

This crate is the part of Tsugiki that handles your GitHub token. It is small so that you can check what
Tsugiki does with the token without reading the rest of the app. The decision behind it is
[ADR 0019](../../docs/adr/0019-the-token-and-the-only-code-that-sends-it-have-a-crate-of-their-own.md).

Rust only lets code inside a crate see what the crate keeps private. The token's text is private to this
crate, so the rest of Tsugiki can pass the token around but can't read it, print it or save it. The compiler
enforces this, and the build fails if other code tries.

## Where the token comes from

Tsugiki runs `gh auth token --hostname github.com`, the [GitHub CLI](https://cli.github.com/)'s own command,
each time it starts. If the `GH_TOKEN` environment variable holds a token, Tsugiki takes that instead and
runs no `gh`: `gh auth token` would print the same. If `gh` isn't installed, fails, or prints nothing,
Tsugiki has no token and asks you to run `gh auth login`. If `gh` doesn't answer in time, Tsugiki stops it
and says so. Until a run finds a token, Tsugiki runs the same command again each minute and when you ask it
to refresh. The code is `Token::find` in
[`src/lib.rs`](src/lib.rs). Only one function in the rest of Tsugiki may call it, and the lint settings in
[`clippy.toml`](../../clippy.toml) fail the build on any other caller. That function hands the log a copy of
the token to hide, wherever it came from.

A personal access token kept in the system keychain will come here too, when Tsugiki supports one.

## Where the token goes

The token goes to one place: the `Authorization` header of a request to `https://api.github.com`. The code is
`Https` in [`src/live.rs`](src/live.rs), the only HTTP client in Tsugiki. It:

- uses HTTPS only, sends GraphQL to one fixed address, and checks a REST address's host before it sends;
- follows no redirects, so GitHub's answer can't send the request, and the token, somewhere else;
- takes a REST path only as a `RestPath`, which refuses `@`, `?`, `#` and `\`, the characters that could make
  a path name another host. A query is encoded on its own, so it can't either.

## What Tsugiki may change on GitHub

With gh's token, the default, Tsugiki could change each repository you can push to. This crate decides what
it sends, so you can learn what Tsugiki may change without reading the rest of the app. The decision behind
it is [ADR 0025](../../docs/adr/0025-tsugiki-token-lets-through-reads-and-the-writes-it-lists.md).

- **GraphQL: reads only.** `Https::post_graphql` in [`src/live.rs`](src/live.rs) sends a body only after
  `checked_read` in [`src/lib.rs`](src/lib.rs) has parsed it into its `query` and `variables`. A body with
  another key, or with one of these twice, is refused, and so is a query that holds the word `mutation`
  anywhere. GraphQL changes data only through an operation that starts with that word, and has no other way
  to spell it. GitHub gets the crate's own copy of what it checked, never the text it was handed.
- **REST: GET only.** `Https` has no other REST method.
- **`gh`: one command.** Tsugiki runs `gh auth token --hostname github.com`, and nothing else:
  `gh_auth_token` in [`src/live.rs`](src/live.rs) takes no arguments and holds that command.
- **Writes: only those listed below.** `Https::post_write` in [`src/live.rs`](src/live.rs) takes a `Write`,
  an enum in [`src/lib.rs`](src/lib.rs) with one variant per write, and the crate holds each one's GraphQL
  text. The rest of Tsugiki adds only what it wants back from GitHub's answer, such as the comment it made.
  `checked_selection` refuses that part if it holds `mutation`, `"` or `#`, or if its braces would close the
  write's field early, which is how a second write could sit beside the first. With no `"` or `#`, no brace
  can hide in a string or a comment, so counting them is enough. A new write adds a variant and a row here,
  so it changes this crate.

A refused request reaches no network and fails on its own, and Tsugiki's log says why.

These are the writes Tsugiki may send:

| `Write` | GitHub mutation | What it changes |
|---|---|---|
| `AddComment` | [`addComment`](https://docs.github.com/en/graphql/reference/mutations#addcomment) | Adds a comment, as you, to an Issue or to a PR's Conversation. |
| `CloseIssue` | [`closeIssue`](https://docs.github.com/en/graphql/reference/issues#closeissue) | Closes an Issue as completed, not planned or a duplicate of another Issue. |
| `ClosePullRequest` | [`closePullRequest`](https://docs.github.com/en/graphql/reference/pulls#closepullrequest) | Closes a PR without merging it. |
| `ResolveReviewThread` | [`resolveReviewThread`](https://docs.github.com/en/graphql/reference/mutations#resolvereviewthread) | Marks a PR's review thread resolved. |
| `UnresolveReviewThread` | [`unresolveReviewThread`](https://docs.github.com/en/graphql/reference/mutations#unresolvereviewthread) | Marks a PR's review thread unresolved. |
| `MarkFileAsViewed` | [`markFileAsViewed`](https://docs.github.com/en/graphql/reference/mutations#markfileasviewed) | Marks a file of a PR as Viewed. |
| `UnmarkFileAsViewed` | [`unmarkFileAsViewed`](https://docs.github.com/en/graphql/reference/mutations#unmarkfileasviewed) | Takes the Viewed mark off a file of a PR. |
| `StartPendingPullRequestReview` | [`addPullRequestReview`](https://docs.github.com/en/graphql/reference/mutations#addpullrequestreview) | Starts an empty Pending review on a PR, the review a reply joins. |
| `AddAndSubmitPullRequestReview` | [`addPullRequestReview`](https://docs.github.com/en/graphql/reference/mutations#addpullrequestreview) | Adds a Review to a PR and submits it as Approve, Request changes or Comment at once, with an optional summary, when the user has no Pending review. |
| `AddPullRequestReviewThread` | [`addPullRequestReviewThread`](https://docs.github.com/en/graphql/reference/mutations#addpullrequestreviewthread) | Adds a review thread on a line, a range or a whole file to the user's Pending review, or starts one. |
| `CommentNowPullRequestReview` | [`addPullRequestReview`](https://docs.github.com/en/graphql/reference/mutations#addpullrequestreview) | Adds a Review to a PR, submitted as Comment at once with one line or range thread, when the user has no Pending review. The comment goes in the thread; a whole-file thread can't be made this way. |
| `AddPullRequestReviewThreadReply` | [`addPullRequestReviewThreadReply`](https://docs.github.com/en/graphql/reference/mutations#addpullrequestreviewthreadreply) | Replies to an existing review thread in the named Pending review, or straight out with no review named when none is open. |
| `SubmitPendingPullRequestReview` | [`submitPullRequestReview`](https://docs.github.com/en/graphql/reference/mutations#submitpullrequestreview) | Submits the named Pending review as Approve, Request changes or Comment, with an optional summary. |
| `DeletePendingPullRequestReview` | [`deletePullRequestReview`](https://docs.github.com/en/graphql/reference/mutations#deletepullrequestreview) | Deletes a Pending review with its drafts. |
| `DeletePullRequestReviewComment` | [`deletePullRequestReviewComment`](https://docs.github.com/en/graphql/reference/mutations#deletepullrequestreviewcomment) | Deletes a review comment, such as a draft in the user's Pending review. Deleting the last draft removes the Pending review. |
| `UpdatePullRequestReviewComment` | [`updatePullRequestReviewComment`](https://docs.github.com/en/graphql/reference/mutations#updatepullrequestreviewcomment) | Changes the text of a review comment, such as a draft in the user's Pending review or a submitted comment in a thread. |
| `UpdateIssueComment` | [`updateIssueComment`](https://docs.github.com/en/graphql/reference/mutations#updateissuecomment) | Changes the text of a comment on an Issue or in a PR's Conversation. |
| `UpdateIssue` | [`updateIssue`](https://docs.github.com/en/graphql/reference/mutations#updateissue) | Changes an Issue's title, its body or both. |
| `UpdatePullRequest` | [`updatePullRequest`](https://docs.github.com/en/graphql/reference/mutations#updatepullrequest) | Changes a PR's title, its body or both. |

## What Tsugiki asks without a token

Tsugiki sends GitHub one request with no token: `GET /repos/tsugiki/tsugiki/releases/latest`, which asks for
its latest release, at start-up and every 6 hours, so the status bar can say when a new version is out. The
code is `Https::get_public` in [`src/live.rs`](src/live.rs). It follows the rules above and sends no
`Authorization` header. It takes no token, so it has no way to send one, and a test checks the header isn't
there. `check = false` under `[releases]` in `settings.toml` turns the check off, and Tsugiki then never
sends this request.

## Where the token never goes

- **The disk.** Tsugiki writes the token to no file: not the settings, not the database, not the log.
- **The window.** The window is a web page that shows HTML that other people wrote, such as PR descriptions.
  The token can't be turned into the messages the window receives, so a page that went wrong has no token to
  leak.
- **The log.** Each line of Tsugiki's log passes through `Token::hide_in`, which replaces the token with
  `[token]`, and through `hide_token_shapes`, which also replaces anything that looks like a GitHub token
  (`ghp_…`, `gho_…`, `github_pat_…` and the rest). The tool that records GitHub's answers for the tests does
  the same.

## What this crate doesn't cover

- **The window's isolation.** That the window can't reach the network or run programs comes from Tauri's
  settings and the page's content security policy
  ([ADR 0005](../../docs/adr/0005-token-stays-in-the-rust-core.md)), not from this crate.
- **git.** Tsugiki fetches code with git, which never gets the token: it fetches without signing in. That
  code is in the core.
- **GitHub's answers.** What the rest of Tsugiki does with the data GitHub sends back is the core's business.
  This crate hands the answer over as text.

## How to check it

- The crate's dependencies are listed in [`Cargo.toml`](Cargo.toml): `ureq` (the HTTP client), `rustls`
  (to tell an expired certificate from other failures), `url`, and `serde` and `serde_json` (to parse a
  GraphQL body before it goes out, and to write a write's input). `just lint` fails if one is added, so a
  new one needs a reviewed change to that list.
- `cargo tree -i ureq` shows which crates use the HTTP client. `tsugiki-token` is the one on its first level,
  and the others reach it through `tsugiki-token`.
- The token's text is the `String` inside `pub struct Token(String)` in [`src/lib.rs`](src/lib.rs). Search
  this crate for `.0` on a `Token`: the header and the hiding are the only places that read it.
