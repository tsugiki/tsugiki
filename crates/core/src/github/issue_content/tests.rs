use serde_json::{Value, json};
use std::sync::mpsc::Receiver;

use super::*;
use crate::facts::labels::Label;
use crate::github::testing::{RATE_LIMIT, Scripted, answer, github};
use crate::login::Login;
use crate::testing::{cpython, moment};

/// A `GitHub` that gives one `issue`, and what it was asked.
fn answering(issue: &Value) -> (GitHub, Receiver<(String, Value)>) {
    let data = json!({ "repository": { "issue": issue } });
    let (script, asked) = Scripted::new(vec![answer(data, RATE_LIMIT)]);
    (github(script), asked)
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn an_issue_reads_as_its_rendering_with_the_comments_oldest_first() {
    let (github, asked) = answering(&json!({
        "id": "I_7",
        "bodyHTML": "<p>It crashes</p>",
        "createdAt": "2026-11-01T09:00:00Z",
        "comments": {
            "totalCount": 32,
            "nodes": [
                {
                    "fullDatabaseId": "6065108504",
                    "author": { "login": "some-reviewer" },
                    "createdAt": "2026-11-04T10:00:00Z",
                    "bodyHTML": "<p>Which build?</p>",
                    "isMinimized": false,
                    "minimizedReason": null,
                },
                null,
                {
                    "fullDatabaseId": null,
                    "author": null,
                    "createdAt": "2026-11-04T11:00:00Z",
                    "bodyHTML": "<p>Debug</p>",
                    "isMinimized": false,
                    "minimizedReason": null,
                },
            ],
        },
    }));

    let content = github.issue_content(&cpython(), 7).unwrap();

    assert_eq!(
        content,
        IssueContent {
            id: Some(NodeId::new("I_7".to_owned())),
            body: String::new(),
            can_edit: false,
            body_html: "<p>It crashes</p>".to_owned(),
            comments: vec![
                IssueComment {
                    id: Some(CommentId::new(6_065_108_504)),
                    comment: Comment {
                        author: Some(Login::new("some-reviewer")),
                        created_at: moment("2026-11-04T10:00:00Z"),
                        body_html: "<p>Which build?</p>".to_owned(),
                        hidden: None,
                    },
                    body: String::new(),
                    node: None,
                },
                IssueComment {
                    id: None,
                    comment: Comment {
                        author: None,
                        created_at: moment("2026-11-04T11:00:00Z"),
                        body_html: "<p>Debug</p>".to_owned(),
                        hidden: None,
                    },
                    body: String::new(),
                    node: None,
                },
            ],
            earlier_comments: 30,
            events: vec![],
            earlier_events: 0,
            opened_at: Some(moment("2026-11-01T09:00:00Z")),
        }
    );
    let (operation, variables) = asked.recv().unwrap();
    assert_eq!(operation, "FetchIssueContent");
    assert_eq!(variables["number"], 7);
    assert_eq!(variables["owner"], "python");
}

#[test]
fn an_updated_issue_comment_answer_confirms_only_the_edited_comment() {
    let posted = PostedId::new("IC_1");
    let accepted = |data: Value, body: &str| {
        let answer: UpdatedIssueCommentAnswer = serde_json::from_value(data).unwrap();
        answer.accepted((&posted, body))
    };
    let comment = |id: &str, body: &str| {
        json!({
            "id": id,
            "fullDatabaseId": "6065108504",
            "body": body,
            "author": { "login": "octocat" },
            "createdAt": "2026-11-04T10:00:00Z",
            "bodyHTML": format!("<p>{body}</p>"),
            "isMinimized": false,
            "minimizedReason": null,
        })
    };

    let edited = accepted(
        json!({
            "updateIssueComment": { "issueComment": comment("IC_1", "A note\nwith spaces") }
        }),
        "A note\r\nwith spaces  ",
    )
    .unwrap();
    assert_eq!(edited.node, Some(PostedId::new("IC_1")));
    assert_eq!(edited.body, "A note\nwith spaces");

    let unconfirmed = |data: Value| {
        let problem = accepted(data, "A note").unwrap_err();
        assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
        assert_eq!(
            problem.message,
            "GitHub returned a comment that doesn't confirm the edit."
        );
    };
    for data in [
        json!({ "updateIssueComment": null }),
        json!({ "updateIssueComment": { "issueComment": null } }),
        json!({ "updateIssueComment": { "issueComment": comment("IC_other", "A note") } }),
        json!({ "updateIssueComment": { "issueComment": comment("IC_1", "Another note") } }),
    ] {
        unconfirmed(data);
    }
}

#[test]
fn reading_back_an_issue_comment_asks_by_node_id_and_checks_its_identity() {
    let posted = PostedId::new("IC_1");
    let node = |id: &str| {
        json!({ "node": {
            "__typename": "IssueComment",
            "id": id,
            "fullDatabaseId": "6065108504",
            "body": "A note",
            "author": { "login": "octocat" },
            "createdAt": "2026-11-04T10:00:00Z",
            "bodyHTML": "<p>A note</p>",
            "isMinimized": false,
            "minimizedReason": null,
        } })
    };
    let (script, asked) = Scripted::new(vec![answer(node("IC_1"), RATE_LIMIT)]);
    let found = github(script)
        .read_back_issue_comment(&posted)
        .unwrap()
        .unwrap();
    assert_eq!(
        asked.recv().unwrap(),
        ("ReadBackIssueComment".to_owned(), json!({ "id": "IC_1" }))
    );
    assert_eq!(found.node, Some(PostedId::new("IC_1")));
    assert_eq!(found.body, "A note");

    let mismatched = answer(node("IC_other"), RATE_LIMIT);
    let problem = github(Scripted::new(vec![mismatched]).0)
        .read_back_issue_comment(&posted)
        .unwrap_err();
    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(problem.message, "GitHub returned another comment.");

    for node in [
        json!({ "__typename": "Issue", "id": "I_1" }),
        json!({ "node": null }),
    ] {
        let data = if node.get("node").is_some() {
            node
        } else {
            json!({ "node": node })
        };
        assert_eq!(
            github(Scripted::new(vec![answer(data, RATE_LIMIT)]).0)
                .read_back_issue_comment(&posted)
                .unwrap(),
            None
        );
    }
}

#[test]
fn a_comment_number_that_isnt_digits_fails_the_read() {
    let (github, _asked) = answering(&json!({
        "id": "I_7",
        "bodyHTML": "",
        "createdAt": "2026-11-01T09:00:00Z",
        "comments": {
            "totalCount": 1,
            "nodes": [{
                "fullDatabaseId": "60x5",
                "author": null,
                "createdAt": "2026-11-04T10:00:00Z",
                "bodyHTML": "",
                "isMinimized": false,
                "minimizedReason": null,
            }],
        },
    }));

    let problem = github.issue_content(&cpython(), 7).unwrap_err();

    // The parser's words, which name the number, go to the log alone.
    assert_eq!(problem.kind, ErrorKind::Internal);
    assert!(
        problem.message.contains("can't read"),
        "{}",
        problem.message
    );
}

#[test]
fn an_issue_github_doesnt_have_is_not_found() {
    let (github, _asked) = answering(&Value::Null);

    let problem = github.issue_content(&cpython(), 7).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NotFound);
    assert!(problem.message.contains("#7"), "{}", problem.message);
}

#[test]
fn a_reference_whose_commit_is_gone_shows_nothing_and_an_unknown_close_reason_is_completed() {
    let (github, _asked) = answering(&json!({
        "id": "I_7",
        "bodyHTML": "",
        "createdAt": "2026-11-01T09:00:00Z",
        "comments": { "totalCount": 0, "nodes": [] },
        "events": {
            "totalCount": 2,
            "nodes": [
                {
                    "__typename": "ReferencedEvent",
                    "createdAt": "2026-11-02T09:00:00Z",
                    "actor": { "login": "some-author" },
                    "commit": null,
                },
                {
                    "__typename": "ClosedEvent",
                    "createdAt": "2026-11-03T09:00:00Z",
                    "actor": { "login": "some-author" },
                    "stateReason": "A_REASON_GITHUB_ADDS_LATER",
                },
            ],
        },
    }));

    let content = github.issue_content(&cpython(), 7).unwrap();

    assert_eq!(content.events.len(), 1);
    assert_eq!(
        content.events[0].kind,
        IssueEventKind::Closed { completed: true }
    );
    // The dropped reference came in the fetched page, so nothing older waits on GitHub.
    assert_eq!(content.earlier_events, 0);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn an_issue_reads_the_events_the_view_shows_with_what_they_name() {
    let (github, _asked) = answering(&json!({
        "id": "I_7",
        "bodyHTML": "",
        "createdAt": "2026-11-01T09:00:00Z",
        "comments": { "totalCount": 0, "nodes": [] },
        "events": {
            "totalCount": 13,
            "nodes": [
                {
                    "__typename": "CrossReferencedEvent",
                    "createdAt": "2026-11-02T09:00:00Z",
                    "actor": { "login": "some-author" },
                    "source": {
                        "__typename": "PullRequest",
                        "number": 12,
                        "title": "Fix it",
                        "url": "https://github.com/python/cpython/pull/12",
                        "repository": { "nameWithOwner": "python/cpython" },
                    },
                },
                {
                    "__typename": "ReferencedEvent",
                    "createdAt": "2026-11-03T09:00:00Z",
                    "actor": { "login": "some-author" },
                    "commit": {
                        "abbreviatedOid": "0123abc",
                        "messageHeadline": "Fix the crash",
                        "url": "https://github.com/python/cpython/commit/0123abcd",
                    },
                },
                {
                    "__typename": "ConnectedEvent",
                    "createdAt": "2026-11-04T09:00:00Z",
                    "actor": { "login": "some-author" },
                    "source": {
                        "__typename": "Issue",
                        "number": 7,
                        "title": "It crashes",
                        "url": "https://github.com/python/cpython/issues/7",
                        "repository": { "nameWithOwner": "python/cpython" },
                    },
                    "subject": {
                        "__typename": "PullRequest",
                        "number": 12,
                        "title": "Fix it",
                        "url": "https://github.com/python/cpython/pull/12",
                        "repository": { "nameWithOwner": "python/cpython" },
                    },
                },
                {
                    "__typename": "DisconnectedEvent",
                    "createdAt": "2026-11-05T09:00:00Z",
                    "actor": null,
                    "source": {
                        "__typename": "PullRequest",
                        "number": 12,
                        "title": "Fix it",
                        "url": "https://github.com/python/cpython/pull/12",
                        "repository": { "nameWithOwner": "python/cpython" },
                    },
                    "subject": {
                        "__typename": "Issue",
                        "number": 7,
                        "title": "It crashes",
                        "url": "https://github.com/python/cpython/issues/7",
                        "repository": { "nameWithOwner": "python/cpython" },
                    },
                },
                {
                    "__typename": "LabeledEvent",
                    "createdAt": "2026-11-06T09:00:00Z",
                    "actor": { "login": "some-author" },
                    "label": { "name": "type-bug" },
                },
                {
                    "__typename": "UnlabeledEvent",
                    "createdAt": "2026-11-07T09:00:00Z",
                    "actor": { "login": "some-author" },
                    "label": { "name": "type-bug" },
                },
                {
                    "__typename": "AssignedEvent",
                    "createdAt": "2026-11-08T09:00:00Z",
                    "actor": { "login": "some-author" },
                    "assignee": { "login": "some-assignee" },
                },
                {
                    "__typename": "UnassignedEvent",
                    "createdAt": "2026-11-09T09:00:00Z",
                    "actor": { "login": "some-author" },
                    "assignee": null,
                },
                {
                    "__typename": "ClosedEvent",
                    "createdAt": "2026-11-10T09:00:00Z",
                    "actor": { "login": "some-author" },
                    "stateReason": "COMPLETED",
                },
                {
                    "__typename": "ClosedEvent",
                    "createdAt": "2026-11-11T09:00:00Z",
                    "actor": { "login": "some-author" },
                    "stateReason": "NOT_PLANNED",
                },
                {
                    "__typename": "ReopenedEvent",
                    "createdAt": "2026-11-12T09:00:00Z",
                    "actor": { "login": "some-author" },
                },
                {
                    "__typename": "RenamedTitleEvent",
                    "createdAt": "2026-11-13T09:00:00Z",
                    "actor": { "login": "some-author" },
                    "previousTitle": "Old title",
                },
            ],
        },
    }));

    let content = github.issue_content(&cpython(), 7).unwrap();
    let reference = |number: u32, title: &str, url: &str| Reference {
        repository: cpython(),
        number,
        title: title.to_owned(),
        url: url.to_owned(),
    };
    let pull = reference(12, "Fix it", "https://github.com/python/cpython/pull/12");
    let kinds: Vec<IssueEventKind> = content
        .events
        .iter()
        .map(|event| event.kind.clone())
        .collect();
    assert_eq!(
        kinds,
        vec![
            IssueEventKind::CrossReferenced {
                reference: pull.clone()
            },
            IssueEventKind::Referenced {
                commit: CommitReference {
                    sha: "0123abc".to_owned(),
                    message: "Fix the crash".to_owned(),
                    url: "https://github.com/python/cpython/commit/0123abcd".to_owned(),
                },
            },
            IssueEventKind::Connected {
                reference: pull.clone()
            },
            IssueEventKind::Disconnected { reference: pull },
            IssueEventKind::Labeled {
                label: Label::new("type-bug")
            },
            IssueEventKind::Unlabeled {
                label: Label::new("type-bug")
            },
            IssueEventKind::Assigned {
                assignee: Some(Login::new("some-assignee"))
            },
            IssueEventKind::Unassigned { assignee: None },
            IssueEventKind::Closed { completed: true },
            IssueEventKind::Closed { completed: false },
            IssueEventKind::Reopened,
            IssueEventKind::Renamed {
                previous_title: "Old title".to_owned()
            },
        ]
    );
    assert_eq!(content.events[0].actor, Some(Login::new("some-author")));
    assert_eq!(content.events[3].actor, None);
    // One event's count is past the page, so the view can say that GitHub holds older ones.
    assert_eq!(content.earlier_events, 1);
}

#[test]
fn an_issue_query_asks_only_for_the_events_the_view_shows() {
    let query = Thread::Issue.query();
    for shown in [
        "CROSS_REFERENCED_EVENT",
        "REFERENCED_EVENT",
        "CONNECTED_EVENT",
        "DISCONNECTED_EVENT",
        "LABELED_EVENT",
        "UNLABELED_EVENT",
        "ASSIGNED_EVENT",
        "UNASSIGNED_EVENT",
        "CLOSED_EVENT",
        "REOPENED_EVENT",
        "RENAMED_TITLE_EVENT",
    ] {
        assert!(query.contains(shown), "{shown}");
    }
    for left_out in [
        "MENTIONED_EVENT",
        "SUBSCRIBED_EVENT",
        "ADDED_TO_PROJECT_V2_EVENT",
        "PROJECT_V2_ITEM_STATUS_CHANGED_EVENT",
        "MILESTONED_EVENT",
        "DEMILESTONED_EVENT",
        "LOCKED_EVENT",
        "PINNED_EVENT",
        "TRANSFERRED_EVENT",
        "MARKED_AS_DUPLICATE_EVENT",
        "COMMENT_DELETED_EVENT",
    ] {
        assert!(!query.contains(left_out), "{left_out}");
    }
    assert!(query.contains("timelineItems(last: 30"));
    // A PR's Conversation keeps its comments and Reviews, and its events wait for a later ticket.
    assert!(
        !Thread::PullRequest
            .query()
            .contains("timelineItems(last: 30")
    );
}

#[test]
fn a_missing_read_back_subject_cannot_confirm_that_no_comment_exists() {
    let (script, _) = Scripted::new(vec![answer(json!({"node": null}), RATE_LIMIT)]);
    let result = github(script).find_posted_comment(
        &NodeId::new("I_7".to_owned()),
        CommentMatch {
            body: "Thanks",
            since: OffsetDateTime::UNIX_EPOCH,
            account: None,
        },
    );
    assert_eq!(result.unwrap_err().kind, ErrorKind::NotFound);
}

#[test]
fn a_read_back_page_without_a_usable_previous_cursor_is_an_error() {
    for cursor in [Value::Null, json!("same")] {
        let page = || {
            answer(
                json!({"node": {"comments": {
                    "nodes": [],
                    "pageInfo": {"hasPreviousPage": true, "startCursor": cursor}
                }}}),
                RATE_LIMIT,
            )
        };
        let (script, _) = Scripted::new(vec![page(), page()]);
        let result = github(script).find_posted_comment(
            &NodeId::new("I_7".to_owned()),
            CommentMatch {
                body: "Thanks",
                since: OffsetDateTime::UNIX_EPOCH,
                account: None,
            },
        );
        assert_eq!(result.unwrap_err().kind, ErrorKind::QueryRefused);
    }
}

#[test]
fn read_back_without_recorded_account_falls_back_to_viewer_did_author() {
    let page = answer(
        json!({"node": {"comments": {
            "nodes": [
                {
                    "fullDatabaseId": "10",
                    "author": {"login": "other-user"},
                    "viewerDidAuthor": false,
                    "createdAt": "2026-06-01T12:00:05Z",
                    "body": "Legacy draft",
                    "bodyHTML": "<p>Legacy draft</p>",
                    "isMinimized": false,
                    "minimizedReason": null
                },
                {
                    "fullDatabaseId": "11",
                    "author": {"login": "sender-user"},
                    "viewerDidAuthor": true,
                    "createdAt": "2026-06-01T12:00:06Z",
                    "body": "Legacy draft",
                    "bodyHTML": "<p>Legacy draft</p>",
                    "isMinimized": false,
                    "minimizedReason": null
                }
            ],
            "pageInfo": {"hasPreviousPage": false, "startCursor": null}
        }}}),
        RATE_LIMIT,
    );
    let (script, _) = Scripted::new(vec![page]);
    let found = github(script)
        .find_posted_comment(
            &NodeId::new("I_7".to_owned()),
            CommentMatch {
                body: "Legacy draft",
                since: OffsetDateTime::UNIX_EPOCH,
                account: None,
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(found.id, Some(CommentId::new(11)));
}
