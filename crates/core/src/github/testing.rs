//! The fake GitHub that the core's tests talk to, and the answers they give it. Other crates' tests reach
//! it through the core's `testing` feature.

#![expect(clippy::unwrap_used, reason = "a failed setup step ends the test")]
#![expect(
    clippy::indexing_slicing,
    reason = "setting a field of a JSON object never panics"
)]

use tsugiki_token::testing::{gh_alone, gh_prints};

use super::item::alias;
use super::{
    GitHub, Grant, OffsetDateTime, Reply, RepositoryName, Request, Selection, ToItem, Token,
    TokenFrom, Transport, Unreachable, Value, Write, in_flight, json,
};
use crate::facts::CommitSha;
use crate::facts::pull_request_content::{Viewed, ViewedSnapshot};
use crate::facts::pull_requests::NodeId;
use crate::read_only::WritableRepository;
use crate::token::GhOutput;

/// The points field of an answer's data: one point of 1,000 spent, with plenty left, so nothing pauses, in an
/// hour that hasn't reset.
pub const RATE_LIMIT: &str = r#""rateLimit":{"cost":1,"limit":5000,"used":1000,"remaining":4000,
    "resetAt":"2999-01-01T00:00:00Z"}"#;

/// [`RATE_LIMIT`] as a value, for an answer built with `json!`.
pub fn rate_limit() -> Value {
    points(RATE_LIMIT)
}

/// The value of `rate`, a points field such as [`RATE_LIMIT`].
fn points(rate: &str) -> Value {
    let data: Value = serde_json::from_str(&format!("{{{rate}}}")).unwrap();
    data["rateLimit"].clone()
}

/// A client of GitHub that sends each request through `transport`.
pub fn github(transport: impl Transport + 'static) -> GitHub {
    GitHub::new(Box::new(transport), token())
}

/// Answers every request the same way: the small builder ADR 0009 allows for rare cases.
pub struct Canned(pub Result<Reply, Unreachable>);

impl Transport for Canned {
    fn post(&self, _: &Token, _: &Request<'_>) -> Result<Reply, Unreachable> {
        self.0.clone()
    }

    fn write(
        &self,
        _: &Token,
        _: &WritableRepository,
        _: (&Write, Selection<'_>),
    ) -> Result<Reply, Unreachable> {
        self.0.clone()
    }
}

pub fn answered(status: u16, body: &str) -> Canned {
    Canned(replied(status, body))
}

/// Answers reads and writes from a list, in order, and records each operation and its variables for the test.
pub struct Scripted {
    replies: std::cell::RefCell<std::collections::VecDeque<Result<Reply, Unreachable>>>,
    asked: std::sync::mpsc::Sender<(String, Value)>,
}

impl Scripted {
    pub fn new(
        replies: Vec<Result<Reply, Unreachable>>,
    ) -> (Self, std::sync::mpsc::Receiver<(String, Value)>) {
        let (asked, seen) = std::sync::mpsc::channel();
        let replies = std::cell::RefCell::new(replies.into());
        (Self { replies, asked }, seen)
    }
}

impl Scripted {
    /// Notes that `operation` was asked with `variables`, and gives the next reply.
    fn answer(&self, operation: &str, variables: Value) -> Result<Reply, Unreachable> {
        #[expect(
            clippy::let_underscore_must_use,
            reason = "a test that has dropped the receiver doesn't check what was asked"
        )]
        let _ = (self.asked).send((operation.to_owned(), variables));
        self.replies
            .borrow_mut()
            .pop_front()
            .unwrap_or(Err(Unreachable::Offline))
    }
}

impl Transport for Scripted {
    fn post(&self, _: &Token, request: &Request<'_>) -> Result<Reply, Unreachable> {
        self.answer(request.operation, request.variables.clone())
    }

    fn write(
        &self,
        _: &Token,
        _: &WritableRepository,
        (write, _): (&Write, Selection<'_>),
    ) -> Result<Reply, Unreachable> {
        self.answer(write.operation(), write.variables())
    }
}

/// A review thread comment as a write's selections return it. A comment in a pending review is pending,
/// and one in any other review is submitted.
pub fn written_comment(id: &str, review: &str, review_state: &str, body: &str) -> Value {
    let state = if review_state == "PENDING" {
        "PENDING"
    } else {
        "SUBMITTED"
    };
    json!({
        "fullDatabaseId": id,
        "state": state,
        "pullRequestReview": { "id": review, "state": review_state },
        "author": { "login": "octocat" },
        "createdAt": "2026-11-04T10:00:00Z",
        "bodyHTML": format!("<p>{body}</p>"),
        "bodyText": body,
        "isMinimized": false,
        "minimizedReason": null,
        "diffHunk": "@@ -1,2 +1,2 @@\n x = 1\n-y = 2\n+y = 3",
    })
}

/// Stamps a comment a write returned as the one line subject a Comment now answer returns:
/// with the `body` the answer selects and its line's fields.
pub fn stamp_line_comment(mut comment: Value, body: &str, path: &str, line: u32) -> Value {
    comment["body"] = json!(body);
    comment["path"] = json!(path);
    comment["line"] = json!(line);
    comment["originalLine"] = json!(line);
    comment["startLine"] = Value::Null;
    comment["originalStartLine"] = Value::Null;
    comment["subjectType"] = json!("LINE");
    comment
}

/// The parts of the review thread a write's selections return.
pub struct WrittenThread<'a> {
    pub id: &'a str,
    pub review: &'a str,
    pub review_state: &'a str,
    pub head: &'a str,
    pub subject: Value,
}

/// A review thread as a write's selections return it, with `subject`'s fields merged in.
///
/// # Panics
///
/// Panics if `subject` isn't a JSON object.
pub fn written_thread(thread: WrittenThread<'_>) -> Value {
    let WrittenThread {
        id,
        review,
        review_state,
        head,
        subject,
    } = thread;
    let mut thread = json!({
        "id": id,
        "isResolved": false,
        "viewerCanResolve": false,
        "viewerCanUnresolve": false,
        "isOutdated": false,
        "pullRequest": { "headRefOid": head },
        "comments": {
            "totalCount": 1,
            "nodes": [written_comment("91", review, review_state, "A note")],
        },
    });
    for (key, value) in subject.as_object().unwrap() {
        thread[key] = value.clone();
    }
    thread
}

/// `python/cpython`, writable, with the Issue whose ID is `I_1`, which [`a_comment`] goes to. Only the core's
/// own tests get one, so no other crate holds a `WritableRepository` that no settings or store vouched for.
#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "for a test of what a write does once it may go, whatever the settings and the store say"
)]
pub(crate) fn writable() -> WritableRepository {
    let subject = Some(NodeId::new("I_1".to_owned()));
    WritableRepository::new(crate::testing::cpython(), subject, []).unwrap()
}

/// A comment that says "Thanks", which is [`a_comment`] once it reaches the Issue [`writable`] holds.
pub fn thanks() -> ToItem {
    ToItem::AddComment {
        body: "Thanks".to_owned(),
    }
}

/// A comment that says "Thanks" on the Issue whose ID is `I_1`.
pub fn a_comment() -> Write {
    Write::AddComment {
        subject: NodeId::new("I_1".to_owned()),
        body: "Thanks".to_owned(),
    }
}

/// A write's selection that asks for the ID of the comment it made.
pub const COMMENT_ID: Selection<'static> = Selection {
    payload: "{ commentEdge { node { id } } }",
    fragments: "",
};

/// GitHub's reply with `status` and `body`, and no time or reset.
///
/// # Errors
///
/// Returns `Ok`.
pub fn replied(status: u16, body: &str) -> Result<Reply, Unreachable> {
    Ok(Reply {
        status,
        reset: None,
        date: None,
        body: body.to_owned(),
        grant: Grant::default(),
    })
}

/// GitHub's successful reply with `body`.
///
/// # Errors
///
/// Returns `Ok`.
pub fn reply_ok(body: &str) -> Result<Reply, Unreachable> {
    replied(200, body)
}

/// GitHub's answer whose data holds the fields of `data`, a JSON object, and `rate`, a points field such as
/// [`RATE_LIMIT`].
///
/// # Errors
///
/// Returns `Ok`.
pub fn answer(data: Value, rate: &str) -> Result<Reply, Unreachable> {
    reply_ok(&with_points(data, rate).to_string())
}

/// GitHub's answer to one page of a PR's review threads as review read-back asks for it, with `previous`
/// as the cursor for earlier pages when there is one.
///
/// # Errors
///
/// Returns `Ok`.
pub fn read_back_threads_page(
    nodes: &[Value],
    previous: Option<&str>,
) -> Result<Reply, Unreachable> {
    answer(
        json!({
            "node": {
                "__typename": "PullRequest",
                "reviewThreads": {
                    "nodes": nodes,
                    "pageInfo": {
                        "hasPreviousPage": previous.is_some(),
                        "startCursor": previous,
                    },
                },
            },
        }),
        RATE_LIMIT,
    )
}

/// GitHub's answer whose data holds the fields of `data` and [`RATE_LIMIT`], and that says the thing at
/// `path` in it doesn't exist, as GitHub says of a number that names nothing.
///
/// # Errors
///
/// Returns `Ok`.
pub fn not_found(data: Value, path: Value) -> Result<Reply, Unreachable> {
    erring(data, ("NOT_FOUND", "gone"), path)
}

/// GitHub's answer whose data holds the fields of `data` and [`RATE_LIMIT`], with an error of `kind` and
/// `message` for the thing at `path` in it.
///
/// # Errors
///
/// Returns `Ok`.
pub fn erring(
    data: Value,
    (kind, message): (&str, &str),
    path: Value,
) -> Result<Reply, Unreachable> {
    let mut body = with_points(data, RATE_LIMIT);
    body["errors"] = json!([{ "type": kind, "message": message, "path": path }]);
    reply_ok(&body.to_string())
}

fn with_points(mut data: Value, rate: &str) -> Value {
    data["rateLimit"] = points(rate);
    json!({ "data": data })
}

/// The `pageInfo` of a page whose next page starts at the cursor `next`, or of the last page.
pub fn page_info(next: Option<&str>) -> Value {
    json!({ "hasNextPage": next.is_some(), "endCursor": next })
}

/// A page of the search for the user's work, which found the PRs `ids`.
///
/// # Errors
///
/// Returns `Ok`.
pub fn search_page(ids: &[&str], next: Option<&str>, rate: &str) -> Result<Reply, Unreachable> {
    let nodes: Vec<Value> = ids.iter().map(|id| json!({ "id": id })).collect();
    answer(
        json!({ "search": { "pageInfo": page_info(next), "nodes": nodes } }),
        rate,
    )
}

/// A page of a Filter's search, which found `nodes` of `total` items.
///
/// # Errors
///
/// Returns `Ok`.
pub fn filter_page(
    total: usize,
    nodes: &[Value],
    next: Option<&str>,
    rate: &str,
) -> Result<Reply, Unreachable> {
    let search = json!({ "issueCount": total, "pageInfo": page_info(next), "nodes": nodes });
    answer(json!({ "search": search }), rate)
}

/// GitHub's answer to a fetch of `nodes` by their ids.
///
/// # Errors
///
/// Returns `Ok`.
pub fn fetched_nodes(nodes: &[Value], rate: &str) -> Result<Reply, Unreachable> {
    answer(json!({ "nodes": nodes }), rate)
}

/// PR `number` of `python/cpython` as a fetch answers with it, with `changes` on top.
pub fn pr_node(number: u32, changes: &Value) -> Value {
    let node = json!({
        "number": number,
        "title": format!("gh-1: Fix it {number}"),
        "state": "OPEN",
        "isDraft": false,
        "updatedAt": "2026-11-04T10:00:00Z",
        "baseRefName": "main",
        "body": "",
        "repository": {
            "nameWithOwner": "python/cpython",
            "defaultBranchRef": { "name": "main" },
        },
        "closingIssuesReferences": { "nodes": [] },
        "author": { "login": "octocat" },
        "assignees": { "nodes": [] },
        "labels": { "nodes": [] },
        "reviewRequests": { "nodes": [] },
        "latestReviews": { "nodes": [] },
        "lastCommit": { "nodes": [] },
        "mergeCommit": null,
        "baseRefOid": "0123456789abcdef0123456789abcdef01234567",
        "headRefOid": "89abcdef0123456789abcdef0123456789abcdef",
        "commits": { "totalCount": 0, "nodes": [] },
        "timelineItems": { "nodes": [] },
    });
    changed(node, changes)
}

/// Open issue `number`, with no labels, assignees or events, as a fetch of issues answers with it.
pub fn issue_node(number: u32) -> Value {
    json!({
        "__typename": "Issue",
        "number": number,
        "title": format!("Issue {number}"),
        "createdAt": "2026-11-04T09:00:00Z",
        "updatedAt": "2026-11-04T10:00:00Z",
        "state": "OPEN",
        "stateReason": null,
        "assignees": { "nodes": [] },
        "labels": { "nodes": [] },
        "timelineItems": { "nodes": [] },
        "author": { "login": "some-author" },
    })
}

/// A PR's Conversation as `FetchPullRequestContent` answers with it, a body and nothing else, with `changes`
/// on top.
///
/// # Panics
///
/// Panics if `changes` isn't a JSON object.
pub fn pr_content(changes: &Value) -> Value {
    let pull_request = json!({
        "id": "PR_1",
        "bodyHTML": "<p>Fixes the crash</p>",
        "createdAt": "2026-11-01T09:00:00Z",
        "comments": { "totalCount": 0, "nodes": [] },
        "reviews": { "totalCount": 0, "nodes": [] },
        "reviewThreads": { "nodes": [] },
        "updatedAt": "2026-11-04T10:00:00Z",
        "headRefOid": "0123abc",
    });
    changed(pull_request, changes)
}

/// A Viewed snapshot at `head` with `files`, each a path and its state (#582).
///
/// # Panics
///
/// Panics if `head` isn't a commit SHA of 7 to 40 hex digits.
pub fn viewed_snapshot(head: &str, files: &[(&str, Viewed)]) -> ViewedSnapshot {
    ViewedSnapshot {
        head: CommitSha::parse(head).unwrap(),
        files: files
            .iter()
            .map(|(path, state)| ((*path).to_owned(), *state))
            .collect(),
    }
}

/// GitHub's answer to a read of PR `number`'s files at `head`, with `nodes` and the cursor `next` of the
/// page after it (#582).
///
/// # Errors
///
/// Returns `Ok`.
pub fn files_page(
    head: &str,
    nodes: Value,
    next: Option<&str>,
    rate: &str,
) -> Result<Reply, Unreachable> {
    answer(
        json!({ "repository": { "pullRequest": {
            "headRefOid": head,
            "files": { "pageInfo": page_info(next), "nodes": nodes },
        } } }),
        rate,
    )
}

/// GitHub's answer to `FetchPullRequestContent` for a PR at `head` whose first files page holds `files`,
/// each a path and its `viewerViewedState`, and whose next files page has the cursor `next` (#582).
///
/// # Errors
///
/// Returns `Ok`.
pub fn viewed_conversation(
    head: &str,
    files: &[(&str, &str)],
    next: Option<&str>,
) -> Result<Reply, Unreachable> {
    let nodes: Vec<Value> = files
        .iter()
        .map(|(path, state)| json!({ "path": path, "viewerViewedState": state }))
        .collect();
    pull_request_answer(
        pr_content(&json!({
            "headRefOid": head,
            "files": { "pageInfo": page_info(next), "nodes": nodes },
        })),
        RATE_LIMIT,
    )
}

/// GitHub's answer to a files read when the PR is missing.
///
/// # Errors
///
/// Returns `Ok`.
pub fn pull_request_missing() -> Result<Reply, Unreachable> {
    not_found(
        json!({ "repository": { "pullRequest": Value::Null } }),
        json!(["repository", "pullRequest"]),
    )
}

/// GitHub's answer to a question about one PR, such as `FetchPullRequestContent`, with the PR
/// `pull_request`.
///
/// # Errors
///
/// Returns `Ok`.
pub fn pull_request_answer(pull_request: Value, rate: &str) -> Result<Reply, Unreachable> {
    answer(
        json!({ "repository": { "pullRequest": pull_request } }),
        rate,
    )
}

/// GitHub's answer to `FetchItem`, which found `item` under the number asked, Issue or PR, in the Repository
/// that GitHub now names `asked`.
///
/// # Errors
///
/// Returns `Ok`.
pub fn item_answer(asked: &RepositoryName, item: Value) -> Result<Reply, Unreachable> {
    answer(item_data(asked, item), RATE_LIMIT)
}

/// GitHub's answer to `FetchItems`, which found `items` under each number and names the Repository `asked`
/// (#466). A `Value::Null` names a number GitHub has nothing under.
///
/// # Errors
///
/// Returns `Ok`.
pub fn items_answer(asked: &RepositoryName, items: &[(u32, Value)]) -> Result<Reply, Unreachable> {
    answer(items_data(asked, items), RATE_LIMIT)
}

/// GitHub's answer to `FetchItems` that refuses number `number` alone (#466), and finds nothing under the
/// others.
///
/// # Errors
///
/// Returns `Ok`.
pub fn items_refused(asked: &RepositoryName, number: u32) -> Result<Reply, Unreachable> {
    erring(
        items_data(asked, &[(number, Value::Null)]),
        (
            "FORBIDDEN",
            "Resource not accessible by personal access token",
        ),
        json!(["repository", alias(number)]),
    )
}

/// The data of an answer to `FetchItems` in `asked` with `items`, each under `i<number>`.
fn items_data(asked: &RepositoryName, items: &[(u32, Value)]) -> Value {
    let mut repository = json!({ "nameWithOwner": asked.to_string() });
    for (number, item) in items {
        repository[alias(*number).as_str()] = item.clone();
    }
    json!({ "repository": repository })
}

/// The data of an answer to `FetchItem` in `asked` with `item`.
fn item_data(asked: &RepositoryName, item: Value) -> Value {
    json!({ "repository": { "nameWithOwner": asked.to_string(), "issueOrPullRequest": item } })
}

/// Issue `number` as `FetchItem` answers with it, which `repository` holds now.
pub fn issue_item(number: u32, repository: &RepositoryName) -> Value {
    let mut issue = issue_node(number);
    issue["repository"] = json!({ "nameWithOwner": repository.to_string() });
    issue
}

/// PR `number` of `python/cpython` as `FetchItem` answers with it.
pub fn pr_item(number: u32) -> Value {
    let mut pull_request = pr_node(number, &json!({}));
    pull_request["__typename"] = json!("PullRequest");
    pull_request
}

/// GitHub's answer to `FetchItem` for a number that names nothing.
///
/// # Errors
///
/// Returns `Ok`.
pub fn item_missing() -> Result<Reply, Unreachable> {
    not_found(
        item_data(&crate::testing::cpython(), Value::Null),
        json!(["repository", "issueOrPullRequest"]),
    )
}

/// GitHub's answer to `FetchItem` when it refuses the item alone, as for a token that may see the
/// Repository and not the item.
///
/// # Errors
///
/// Returns `Ok`.
pub fn item_refused() -> Result<Reply, Unreachable> {
    erring(
        item_data(&crate::testing::cpython(), Value::Null),
        (
            "FORBIDDEN",
            "Resource not accessible by personal access token",
        ),
        json!(["repository", "issueOrPullRequest"]),
    )
}

/// `node` with each field of `changes` set on it.
fn changed(mut node: Value, changes: &Value) -> Value {
    for (name, value) in changes.as_object().unwrap() {
        node[name] = value.clone();
    }
    node
}

/// `reply`, which GitHub dated `date`.
///
/// # Errors
///
/// Returns `Err` when `reply` is `Err`, with its error unchanged.
pub fn dated(
    reply: Result<Reply, Unreachable>,
    date: OffsetDateTime,
) -> Result<Reply, Unreachable> {
    reply.map(|reply| Reply {
        date: Some(date),
        ..reply
    })
}

/// GitHub's answer that `login` is signed in.
///
/// # Errors
///
/// Returns `Ok`.
pub fn signed_in_as(login: &str) -> Result<Reply, Unreachable> {
    reply_ok(&format!(r#"{{"data":{{"viewer":{{"login":"{login}"}}}}}}"#))
}

/// gh, signed in.
fn signed_in_gh() -> std::io::Result<GhOutput> {
    gh_prints("gho_example")
}

/// gh, signed in with a fine-grained token.
fn fine_grained_gh() -> std::io::Result<GhOutput> {
    gh_prints("github_pat_example")
}

/// A machine with no `GH_TOKEN` and gh signed in.
pub const SIGNED_IN: TokenFrom = gh_alone(signed_in_gh);

/// A machine with no `GH_TOKEN` and a fine-grained token.
pub const FINE_GRAINED: TokenFrom = gh_alone(fine_grained_gh);

/// A signed-in token read from the canned [`SIGNED_IN`] fixture.
///
/// # Panics
///
/// Panics if the canned token can't be read.
pub fn token() -> Token {
    crate::token::read_token(SIGNED_IN).unwrap()
}

/// A fine-grained token read from the canned [`FINE_GRAINED`] fixture.
///
/// # Panics
///
/// Panics if the canned token can't be read.
pub fn fine_grained_token() -> Token {
    crate::token::read_token(FINE_GRAINED).unwrap()
}

/// Hears of the requests in flight, and passes on what each asks as it goes, and nothing as it ends.
pub fn in_flight_heard() -> (
    in_flight::AnnounceInFlight,
    std::sync::mpsc::Receiver<Option<in_flight::Asking>>,
) {
    let (heard, seen) = std::sync::mpsc::channel();
    let announce = Box::new(move |now: Option<&in_flight::InFlight>| {
        #[expect(
            clippy::let_underscore_must_use,
            reason = "a test that has dropped the receiver doesn't check what was heard"
        )]
        let _ = heard.send(now.map(|now| now.asked.clone()));
    });
    (announce, seen)
}
