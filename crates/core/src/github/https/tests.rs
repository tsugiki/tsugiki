use std::borrow::Cow;

use serde_json::{Value, json};
use time::OffsetDateTime;
use tsugiki_token::testing::refusal;
use tsugiki_token::{
    DiffSide as TokenSide, NodeId as TokenNodeId, ReviewLine as TokenLine,
    ReviewThreadTarget as TokenTarget, SubmitReviewEvent, Write,
};

use super::*;
use crate::error::{Error, ErrorKind};
use crate::github::issue_content::{ADDED_COMMENT, UPDATED_ISSUE_COMMENT};
use crate::github::pull_request_content::{
    ADDED_REVIEW_REPLY, ADDED_REVIEW_THREAD, COMMENTED_REVIEW_PAYLOAD, DELETED_REVIEW, FILE_VIEWED,
    STARTED_REVIEW, THREAD_STATE, UPDATED_REVIEW_COMMENT, commented_review_fragments,
    submitted_pr_fragment,
};
use crate::github::testing::a_comment;
use crate::token::WriteScope;

const DATE: &str = "Tue, 10 Nov 2026 12:00:00 GMT";

fn noon() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_794_312_000).unwrap()
}

fn answer(date: Option<&str>, reset: Option<&str>, etag: Option<&str>) -> Answer {
    Answer {
        status: 200,
        body: "{}".to_owned(),
        date: date.map(str::to_owned),
        ratelimit_reset: reset.map(str::to_owned),
        etag: etag.map(str::to_owned),
        scopes: None,
        token_expiration: None,
    }
}

#[test]
fn a_graphql_body_holds_the_query_and_its_variables() {
    let request = Request {
        operation: "Op",
        query: Cow::Borrowed("query Op($n: Int!) { a(n: $n) }"),
        variables: json!({ "n": 3 }),
    };
    let body: Value = serde_json::from_str(&graphql_body(&request)).unwrap();
    assert_eq!(
        body,
        json!({ "query": "query Op($n: Int!) { a(n: $n) }", "variables": { "n": 3 } })
    );
}

/// The recording files under `dir`, including those in a folder for one PR's separate recordings.
fn recordings_in(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .flat_map(|path| {
            if path.is_dir() {
                recordings_in(&path)
            } else {
                vec![path]
            }
        })
        .collect();
    files.sort();
    files
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn each_recorded_request_passes_the_token_crates_check_for_its_operation() {
    let mut checked = 0;
    let thread = TokenNodeId::new("PRRT_1".to_owned());
    let pull_request = TokenNodeId::new("PR_1".to_owned());
    let path = "test-fixture.txt".to_owned();
    let body = "A review comment.".to_owned();
    let commented_fragments = commented_review_fragments();
    let writes = [
        (a_comment(), ADDED_COMMENT),
        (
            Write::ResolveReviewThread {
                thread: thread.clone(),
            },
            THREAD_STATE,
        ),
        (
            Write::UnresolveReviewThread {
                thread: thread.clone(),
            },
            THREAD_STATE,
        ),
        (
            Write::MarkFileAsViewed {
                pull_request: pull_request.clone(),
                path: path.clone(),
            },
            FILE_VIEWED,
        ),
        (
            Write::UnmarkFileAsViewed {
                pull_request: pull_request.clone(),
                path: path.clone(),
            },
            FILE_VIEWED,
        ),
        (
            Write::AddPullRequestReviewThread {
                pull_request: TokenNodeId::new("PR_1".to_owned()),
                target: TokenTarget::Line {
                    path: path.clone(),
                    start: Some(TokenLine {
                        side: TokenSide::Left,
                        line: 1,
                    }),
                    end: TokenLine {
                        side: TokenSide::Right,
                        line: 2,
                    },
                },
                body: body.clone(),
            },
            ADDED_REVIEW_THREAD,
        ),
        (
            Write::AddPullRequestReviewThreadReply {
                review: Some(TokenNodeId::new("PRR_1".to_owned())),
                thread: thread.clone(),
                body: body.clone(),
            },
            ADDED_REVIEW_REPLY,
        ),
        (
            Write::AddPullRequestReviewThreadReply {
                review: None,
                thread: thread.clone(),
                body: body.clone(),
            },
            ADDED_REVIEW_REPLY,
        ),
        (
            Write::CommentNowPullRequestReview {
                pull_request: pull_request.clone(),
                commit_oid: "0123456789abcdef0123456789abcdef01234567".to_owned(),
                path: path.clone(),
                start: Some(TokenLine {
                    side: TokenSide::Left,
                    line: 1,
                }),
                end: TokenLine {
                    side: TokenSide::Right,
                    line: 2,
                },
                body: body.clone(),
            },
            Selection {
                payload: COMMENTED_REVIEW_PAYLOAD,
                fragments: &commented_fragments,
            },
        ),
        (
            Write::StartPendingPullRequestReview {
                pull_request: pull_request.clone(),
                commit_oid: Some("0123456789abcdef0123456789abcdef01234567".to_owned()),
            },
            STARTED_REVIEW,
        ),
        (
            Write::AddAndSubmitPullRequestReview {
                pull_request: pull_request.clone(),
                event: SubmitReviewEvent::Approve,
                body: Some(body.clone()),
            },
            Selection {
                payload: "{ pullRequestReview { id fullDatabaseId state submittedAt pullRequest { \
                          __typename ...SubmittedPr } } }",
                fragments: &submitted_pr_fragment(),
            },
        ),
        (
            Write::SubmitPendingPullRequestReview {
                pull_request: pull_request.clone(),
                review: TokenNodeId::new("PRR_1".to_owned()),
                event: SubmitReviewEvent::Comment,
                body: Some(body.clone()),
            },
            Selection {
                payload: "{ pullRequestReview { id fullDatabaseId state submittedAt pullRequest { \
                          __typename ...SubmittedPr } } }",
                fragments: &submitted_pr_fragment(),
            },
        ),
        (
            Write::DeletePendingPullRequestReview {
                review: TokenNodeId::new("PRR_1".to_owned()),
            },
            DELETED_REVIEW,
        ),
        (
            Write::DeletePullRequestReviewComment {
                comment: TokenNodeId::new("PRRC_1".to_owned()),
            },
            crate::github::pull_request_content::DELETED_COMMENT,
        ),
        (
            Write::UpdatePullRequestReviewComment {
                comment: TokenNodeId::new("PRRC_1".to_owned()),
                body: body.clone(),
            },
            UPDATED_REVIEW_COMMENT,
        ),
        (
            Write::UpdatePullRequest {
                pull_request: TokenNodeId::new("PR_1".to_owned()),
                title: Some("A title".to_owned()),
                body: Some(body.clone()),
            },
            crate::github::issue_content::UPDATED_PULL_REQUEST,
        ),
        (
            Write::UpdateIssueComment {
                comment: TokenNodeId::new("IC_1".to_owned()),
                body: body.clone(),
            },
            UPDATED_ISSUE_COMMENT,
        ),
    ]
    .map(|(write, selection)| {
        (
            format!("{}.json", write.operation()),
            write.query(selection).unwrap(),
        )
    });
    let mut recorded: Vec<String> = Vec::new();
    for path in recordings_in(&crate::testing::recordings()) {
        let recording: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let query = recording["query"].as_str().unwrap();
        // One operation can record two writes, as `addPullRequestReview` starts a Pending review and
        // submits a new one (#1308): a recording matches when any write of its operation asks it.
        let same_operation: Vec<_> = writes
            .iter()
            .filter(|(name, _)| path.file_name().is_some_and(|file| file == name.as_str()))
            .collect();
        if same_operation.is_empty() {
            let request = Request {
                operation: "Recorded",
                query: Cow::Borrowed(query),
                variables: json!({}),
            };
            assert_eq!(refusal(&graphql_body(&request)), None, "{path:?}");
        } else {
            assert!(
                same_operation
                    .iter()
                    .any(|(_, expected)| query == *expected),
                "{path:?} was recorded from a query none of its writes asks now"
            );
            recorded.push(query.to_owned());
        }
        checked += 1;
    }
    assert!(checked > 0);
    // Sharing an operation must not let either write's query drift unseen: the corpus holds a
    // recording of each write listed here.
    for (name, expected) in &writes {
        assert!(
            recorded.iter().any(|query| query == expected),
            "no recording matches the {name} write listed here"
        );
    }
}

#[test]
fn a_reply_reads_githubs_clock_and_its_rate_limit_reset() {
    let reply = reply("Op", Ok(answer(Some(DATE), Some("1794312000"), None))).unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, "{}");
    assert_eq!(reply.reset, Some(1_794_312_000));
    assert_eq!(reply.date, Some(noon()));
}

#[test]
fn headers_that_dont_parse_are_left_out() {
    let reply = reply("Op", Ok(answer(Some("yesterday"), Some("soon"), None))).unwrap();
    assert_eq!((reply.reset, reply.date), (None, None));
}

fn issues() -> RestPath {
    RestPath::parse("/repos/octo/hello/issues").unwrap()
}

#[test]
fn a_conditional_reply_keeps_the_tag_and_githubs_clock() {
    let sent = answer(Some(DATE), None, Some("W/\"abc\""));
    let reply = conditional_reply(
        &issues(),
        Ok(Answer {
            status: 304,
            ..sent
        }),
    )
    .unwrap();
    assert_eq!(reply.status, 304);
    assert_eq!(reply.etag.as_deref(), Some("W/\"abc\""));
    assert_eq!(reply.date, Some(noon()));
}

#[test]
fn a_request_that_got_no_answer_says_what_the_user_can_do() {
    let offline = NotSent::Offline("dns failed".to_owned());
    let dates = NotSent::CertificateDates("expired".to_owned());
    assert_eq!(reply("Op", Err(offline)).unwrap_err(), Unreachable::Offline);
    let unconfirmed = NotSent::WriteOutcomeUnknown("connection closed".to_owned());
    assert_eq!(
        reply("Op", Err(unconfirmed)).unwrap_err(),
        Unreachable::WriteOutcomeUnknown
    );
    assert_eq!(
        conditional_reply(&issues(), Err(dates)).unwrap_err(),
        Unreachable::CertificateDates
    );
}

#[test]
fn a_refused_request_fails_as_a_query_github_refused() {
    let refused = reply("Op", Err(NotSent::Refused("holds mutation".to_owned()))).unwrap_err();
    assert_eq!(refused, Unreachable::Refused);
    assert_eq!(Error::from(refused).kind, ErrorKind::QueryRefused);
}

#[test]
fn a_reply_says_what_the_token_s_scopes_let_it_write_and_when_it_expires() {
    let sent = Answer {
        scopes: Some(WriteScope::Public),
        token_expiration: Some("2026-11-10 12:00:00 UTC".to_owned()),
        ..answer(None, None, None)
    };
    let grant = reply("Op", Ok(sent)).unwrap().grant;
    assert_eq!(
        grant,
        Grant {
            scopes: Some(WriteScope::Public),
            expires: Some(noon()),
        }
    );
}

#[test]
fn a_token_expiry_may_name_an_offset_and_one_that_doesnt_parse_is_left_out() {
    assert_eq!(expiration("2026-11-10 13:00:00 +0100"), Some(noon()));
    assert_eq!(expiration("2026-11-10 07:00:00 -0500"), Some(noon()));
    for unread in [
        "soon",
        "2026-11-10 12:00:00",
        "2026-11-10 12:00:00 CET",
        "x y +1",
    ] {
        assert_eq!(expiration(unread), None, "{unread}");
    }
}
