use serde_json::{Value, json};

use super::*;
use crate::github::testing::{RATE_LIMIT, Scripted, answer, erring, github, replied};
use crate::github::{Reply, Unreachable};

const HEAD: &str = "8ca3cddf0d72a1dd64ae9978ab6bad133f24695d";

fn review(id: &str, comments: Vec<Value>) -> Value {
    json!({ "id": id, "comments": { "nodes": comments } })
}

fn draft_json(id: &str, body: &str, path: &str, line: Option<u32>) -> Value {
    json!({ "id": id, "body": body, "path": path, "line": line })
}

fn pending_read(reviews: Vec<Value>) -> Result<Reply, Unreachable> {
    answer(
        json!({
            "repository": {
                "pullRequest": {
                    "id": "PR_1",
                    "headRefOid": HEAD,
                    "reviews": { "nodes": reviews },
                },
            },
        }),
        RATE_LIMIT,
    )
}

fn added_thread(id: &str, comment: &str, review: &str) -> Value {
    json!({
        "id": id,
        "comments": {
            "nodes": [{ "id": comment, "pullRequestReview": { "id": review } }],
        },
    })
}

fn added_answer(thread: Value) -> Result<Reply, Unreachable> {
    answer(
        json!({ "addPullRequestReviewThread": { "thread": thread } }),
        RATE_LIMIT,
    )
}

fn deleted_answer() -> Result<Reply, Unreachable> {
    answer(
        json!({
            "deletePullRequestReviewComment": {
                "pullRequestReviewComment": { "id": "PRRC_1" },
                "pullRequestReview": { "id": "PRR_1" },
            },
        }),
        RATE_LIMIT,
    )
}

fn draft_in_pending() -> Result<Reply, Unreachable> {
    pending_read(vec![review(
        "PRR_1",
        vec![draft_json(
            "PRRC_1",
            CHECK_BODY,
            CHECK_PATH,
            Some(CHECK_LINE),
        )],
    )])
}

#[test]
fn the_write_check_writes_reads_back_and_deletes_its_draft() {
    let (transport, asked) = Scripted::new(vec![
        pending_read(vec![]),
        added_answer(added_thread("PRRT_1", "PRRC_1", "PRR_1")),
        draft_in_pending(),
        deleted_answer(),
        pending_read(vec![]),
    ]);

    check_write(&github(transport)).unwrap();

    assert_eq!(
        asked.recv().unwrap(),
        (
            "FetchPendingReview".to_owned(),
            json!({ "owner": "tsugiki", "name": "tsugiki", "number": 1173 }),
        )
    );
    assert_eq!(
        asked.recv().unwrap(),
        (
            "AddPullRequestReviewThread".to_owned(),
            json!({ "input": {
                "pullRequestId": "PR_1",
                "path": CHECK_PATH,
                "body": CHECK_BODY,
                "line": CHECK_LINE,
                "side": "RIGHT",
            } }),
        )
    );
    assert_eq!(asked.recv().unwrap().0, "FetchPendingReview");
    assert_eq!(
        asked.recv().unwrap(),
        (
            "DeletePullRequestReviewComment".to_owned(),
            json!({ "input": { "id": "PRRC_1" } }),
        )
    );
    assert_eq!(asked.recv().unwrap().0, "FetchPendingReview");
    assert!(asked.try_recv().is_err());
}

#[test]
fn the_write_check_stops_when_a_pending_review_is_already_open() {
    let (transport, asked) = Scripted::new(vec![pending_read(vec![review("PRR_old", vec![])])]);

    let problem = check_write(&github(transport)).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert!(problem.message.contains(FIXTURE_URL));
    assert!(problem.message.contains("PRR_old"));
    assert_eq!(asked.recv().unwrap().0, "FetchPendingReview");
    assert!(asked.try_recv().is_err());
}

#[test]
fn the_write_check_cleans_up_the_matching_draft_from_a_lost_response() {
    let (transport, asked) = Scripted::new(vec![
        pending_read(vec![]),
        Err(Unreachable::WriteOutcomeUnknown),
        pending_read(vec![review(
            "PRR_lost",
            vec![draft_json(
                "PRRC_lost",
                CHECK_BODY,
                CHECK_PATH,
                Some(CHECK_LINE),
            )],
        )]),
        deleted_answer(),
        pending_read(vec![]),
    ]);

    check_write(&github(transport)).unwrap();

    let mut deleted = None;
    while let Ok((operation, variables)) = asked.try_recv() {
        if operation == "DeletePullRequestReviewComment" {
            deleted = Some(variables);
        }
    }
    assert_eq!(deleted, Some(json!({ "input": { "id": "PRRC_lost" } })));
}

#[test]
fn the_write_check_reports_a_lost_response_with_no_matching_draft() {
    for (reviews, says) in [
        (Vec::new(), "no draft or review IDs"),
        (
            vec![review(
                "PRR_other",
                vec![draft_json(
                    "PRRC_other",
                    "Someone else's draft.",
                    CHECK_PATH,
                    Some(1),
                )],
            )],
            "PRRC_other",
        ),
    ] {
        let (transport, asked) = Scripted::new(vec![
            pending_read(vec![]),
            Err(Unreachable::WriteOutcomeUnknown),
            pending_read(reviews),
        ]);

        let problem = check_write(&github(transport)).unwrap_err();

        assert_eq!(problem.kind, ErrorKind::Conflict);
        assert!(problem.message.contains(FIXTURE_URL));
        assert!(problem.message.contains(says));
        assert_eq!(asked.try_recv().unwrap().0, "FetchPendingReview");
        assert_eq!(asked.try_recv().unwrap().0, "AddPullRequestReviewThread");
        assert_eq!(asked.try_recv().unwrap().0, "FetchPendingReview");
        assert!(asked.try_recv().is_err());
    }
}

#[test]
fn the_write_check_refuses_ambiguous_matches_after_a_lost_response() {
    let (transport, asked) = Scripted::new(vec![
        pending_read(vec![]),
        Err(Unreachable::WriteOutcomeUnknown),
        pending_read(vec![review(
            "PRR_lost",
            vec![
                draft_json("PRRC_one", CHECK_BODY, CHECK_PATH, Some(CHECK_LINE)),
                draft_json("PRRC_two", CHECK_BODY, CHECK_PATH, Some(CHECK_LINE)),
            ],
        )]),
    ]);

    let problem = check_write(&github(transport)).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert!(problem.message.contains(FIXTURE_URL));
    assert!(problem.message.contains("PRRC_one"));
    assert!(problem.message.contains("PRRC_two"));
    assert_eq!(asked.try_recv().unwrap().0, "FetchPendingReview");
    assert_eq!(asked.try_recv().unwrap().0, "AddPullRequestReviewThread");
    assert_eq!(asked.try_recv().unwrap().0, "FetchPendingReview");
    assert!(asked.try_recv().is_err());
}

#[test]
fn the_write_check_reports_a_lost_response_when_the_read_back_fails() {
    let (transport, _) = Scripted::new(vec![
        pending_read(vec![]),
        Err(Unreachable::WriteOutcomeUnknown),
        Err(Unreachable::Offline),
    ]);

    let problem = check_write(&github(transport)).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Offline);
    assert!(problem.message.contains(FIXTURE_URL));
    assert!(problem.message.contains("lost"));
}

#[test]
fn the_write_check_refuses_a_draft_answer_without_ids() {
    for (reply, kind) in [
        (
            answer(json!({ "addPullRequestReviewThread": null }), RATE_LIMIT),
            ErrorKind::WriteRefused,
        ),
        (
            answer(
                json!({ "addPullRequestReviewThread": { "thread": null } }),
                RATE_LIMIT,
            ),
            ErrorKind::WriteRefused,
        ),
        (
            added_answer(json!({ "id": "PRRT_1", "comments": { "nodes": [] } })),
            ErrorKind::QueryRefused,
        ),
        (
            added_answer(json!({
                "id": "PRRT_1",
                "comments": { "nodes": [{ "id": "PRRC_1", "pullRequestReview": null }] },
            })),
            ErrorKind::QueryRefused,
        ),
    ] {
        let (transport, asked) = Scripted::new(vec![pending_read(vec![]), reply]);

        let problem = check_write(&github(transport)).unwrap_err();

        assert_eq!(problem.kind, kind);
        assert!(problem.message.contains(FIXTURE_URL));
        assert_eq!(asked.try_recv().unwrap().0, "FetchPendingReview");
        assert_eq!(asked.try_recv().unwrap().0, "AddPullRequestReviewThread");
        assert!(asked.try_recv().is_err());
    }
}

#[test]
fn the_write_check_reports_a_refused_draft_write() {
    for reply in [
        replied(403, "Forbidden"),
        erring(
            json!({ "addPullRequestReviewThread": null }),
            (
                "FORBIDDEN",
                "Resource not accessible by personal access token",
            ),
            json!(["addPullRequestReviewThread"]),
        ),
    ] {
        let (transport, asked) = Scripted::new(vec![pending_read(vec![]), reply]);

        let problem = check_write(&github(transport)).unwrap_err();

        assert_eq!(problem.kind, ErrorKind::WriteRefused);
        assert!(problem.message.contains(FIXTURE_URL));
        assert_eq!(asked.try_recv().unwrap().0, "FetchPendingReview");
        assert_eq!(asked.try_recv().unwrap().0, "AddPullRequestReviewThread");
        assert!(asked.try_recv().is_err());
    }
}

#[test]
fn the_write_check_reports_a_draft_missing_from_the_read_back() {
    let (transport, _) = Scripted::new(vec![
        pending_read(vec![]),
        added_answer(added_thread("PRRT_1", "PRRC_1", "PRR_1")),
        pending_read(vec![]),
    ]);

    let problem = check_write(&github(transport)).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert!(problem.message.contains(FIXTURE_URL));
    assert!(problem.message.contains("PRRC_1"));
    assert!(problem.message.contains("PRR_1"));
    assert!(problem.message.contains("PRRT_1"));
}

#[test]
fn the_write_check_reports_a_read_back_that_fails_to_find_the_draft() {
    let (transport, _) = Scripted::new(vec![
        pending_read(vec![]),
        added_answer(added_thread("PRRT_1", "PRRC_1", "PRR_1")),
        Err(Unreachable::Offline),
    ]);

    let problem = check_write(&github(transport)).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Offline);
    assert!(problem.message.contains(FIXTURE_URL));
    assert!(problem.message.contains("PRRC_1"));
    assert!(problem.message.contains("PRR_1"));
}

#[test]
fn the_write_check_reports_when_the_draft_remains_after_deletion() {
    for (reply, kind) in [
        (deleted_answer(), ErrorKind::Conflict),
        (replied(403, "Forbidden"), ErrorKind::WriteRefused),
    ] {
        let (transport, _) = Scripted::new(vec![
            pending_read(vec![]),
            added_answer(added_thread("PRRT_1", "PRRC_1", "PRR_1")),
            draft_in_pending(),
            reply,
            draft_in_pending(),
        ]);

        let problem = check_write(&github(transport)).unwrap_err();

        assert_eq!(problem.kind, kind);
        assert!(problem.message.contains(FIXTURE_URL));
        assert!(problem.message.contains("PRRC_1"));
        assert!(problem.message.contains("PRR_1"));
        assert!(problem.message.contains("PRRT_1"));
    }
}

#[test]
fn the_write_check_reports_when_cleanup_cannot_be_verified() {
    let (transport, _) = Scripted::new(vec![
        pending_read(vec![]),
        added_answer(added_thread("PRRT_1", "PRRC_1", "PRR_1")),
        draft_in_pending(),
        deleted_answer(),
        Err(Unreachable::Offline),
    ]);

    let problem = check_write(&github(transport)).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Offline);
    assert!(problem.message.contains(FIXTURE_URL));
    assert!(problem.message.contains("PRRC_1"));
    assert!(problem.message.contains("PRR_1"));
}

#[test]
fn the_write_check_reports_a_pending_review_left_behind() {
    let (transport, _) = Scripted::new(vec![
        pending_read(vec![]),
        added_answer(added_thread("PRRT_1", "PRRC_1", "PRR_1")),
        draft_in_pending(),
        deleted_answer(),
        pending_read(vec![review("PRR_left", vec![])]),
    ]);

    let problem = check_write(&github(transport)).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert!(problem.message.contains(FIXTURE_URL));
    assert!(problem.message.contains("PRR_left"));
    assert!(problem.message.contains("PRRC_1"));
    assert!(problem.message.contains("PRR_1"));
    assert!(problem.message.contains("Pending review remains"));
}

#[test]
fn the_pending_review_read_reports_a_missing_pr_or_bad_head() {
    let repository = RepositoryName::parse(FIXTURE_REPOSITORY).unwrap();
    let (transport, _) = Scripted::new(vec![answer(
        json!({ "repository": { "pullRequest": null } }),
        RATE_LIMIT,
    )]);
    let problem = github(transport)
        .pending_review(&repository, FIXTURE_PR)
        .unwrap_err();
    assert_eq!(problem.kind, ErrorKind::NotFound);

    let (transport, _) = Scripted::new(vec![answer(
        json!({
            "repository": {
                "pullRequest": {
                    "id": "PR_1",
                    "headRefOid": "not-a-sha",
                    "reviews": { "nodes": [] },
                },
            },
        }),
        RATE_LIMIT,
    )]);
    let problem = github(transport)
        .pending_review(&repository, FIXTURE_PR)
        .unwrap_err();
    assert_eq!(problem.kind, ErrorKind::QueryRefused);
}
