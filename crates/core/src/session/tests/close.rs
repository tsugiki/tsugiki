use super::*;
use crate::facts::pull_requests::PrState;
use crate::fetching::{CloseAction, WriteAction};

const WAIT: Duration = Duration::from_secs(5);

pub(super) fn closed_issue(reason: &str, duplicate: Value) -> Value {
    let mut issue = issue_item(7, &gcmon());
    issue["state"] = json!("CLOSED");
    issue["stateReason"] = json!(reason);
    issue["duplicateOf"] = duplicate;
    issue
}

pub(super) fn accepted_issue(issue: Value) -> Result<Reply, Unreachable> {
    answer(json!({ "closeIssue": { "issue": issue } }), RATE_LIMIT)
}

pub(super) fn canonical_issue(id: &str) -> Result<Reply, Unreachable> {
    answer(
        json!({ "repository": { "issue": {
            "id": id, "number": 22, "repository": { "nameWithOwner": cpython() }
        } } }),
        RATE_LIMIT,
    )
}

pub(super) fn duplicate() -> CloseAction {
    CloseAction::Duplicate {
        repository: cpython(),
        number: 22,
    }
}

#[test]
fn saves_and_announces_an_issue_close_with_the_requested_reason() {
    for (action, reason, state) in [
        (CloseAction::Completed, "COMPLETED", IssueState::Closed),
        (
            CloseAction::NotPlanned,
            "NOT_PLANNED",
            IssueState::NotPlanned,
        ),
        (duplicate(), "DUPLICATE", IssueState::Duplicate),
    ] {
        let (folders, _folder) = seeded_for_writes(&format!("close-issue-{reason}"));
        let store = Store::open(&folders.database()).unwrap();
        store.save_issues(&gcmon(), vec![issue_facts(7)]).unwrap();
        store.close();
        let duplicate = matches!(action, CloseAction::Duplicate { .. });
        let mut replies = vec![signed_in()];
        let mut expected = json!({ "issueId": "I_7", "stateReason": reason });
        let canonical = if duplicate {
            replies.push(canonical_issue("I_22"));
            expected["duplicateIssueId"] = json!("I_22");
            json!({ "id": "I_22" })
        } else {
            Value::Null
        };
        replies.push(accepted_issue(closed_issue(reason, canonical)));
        let (script, asked) = Scripted::new(replies);
        let (board, changed) = changes_board();
        let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);

        session
            .fetching()
            .write_item(
                (gcmon(), 7),
                (WriteAction::Close(action), OffsetDateTime::now_utc()),
                None,
            )
            .unwrap();

        assert_eq!(changed.recv_timeout(WAIT).unwrap().items, vec![7]);
        let facts = session.reader().work_facts(&gcmon()).unwrap();
        assert_eq!(facts.issues.first().unwrap().state, Some(state));
        drop(asked.recv_timeout(WAIT).unwrap());
        if duplicate {
            let (operation, variables) = asked.recv_timeout(WAIT).unwrap();
            assert_eq!(operation, "CanonicalIssue");
            assert_eq!(
                variables,
                json!({ "owner": cpython().owner(), "name": cpython().name(), "number": 22 })
            );
        }
        assert_eq!(
            asked.recv_timeout(WAIT).unwrap(),
            ("CloseIssue".to_owned(), json!({ "input": expected }))
        );
        assert!(asked.try_recv().is_err());
        session.stop(PLENTY);
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn closing_a_pr_saves_its_closed_state_and_applies_the_archive_rule() {
    for can_archive in [true, false] {
        let (folders, _folder) = seeded_for_writes(&format!("close-pr-{can_archive}"));
        let store = Store::open(&folders.database()).unwrap();
        let pr = PullRequestFacts {
            author: Some(me()),
            ..pr_facts(8)
        };
        store.save_pull_requests(&gcmon(), vec![pr]).unwrap();
        if !can_archive {
            crate::store::testing::refuse_archiving(&store);
        }
        store.close();
        let closed = pr_node(
            8,
            &json!({
                "__typename": "PullRequest", "state": "CLOSED", "author": { "login": me() },
                "repository": { "nameWithOwner": gcmon(), "defaultBranchRef": { "name": "main" } },
            }),
        );
        let (script, asked) = Scripted::new(vec![
            signed_in_as(me().as_str()),
            answer(
                json!({ "closePullRequest": { "pullRequest": closed } }),
                RATE_LIMIT,
            ),
        ]);
        let (board, changed) = changes_board();
        let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);

        session
            .fetching()
            .write_item(
                (gcmon(), 8),
                (
                    WriteAction::Close(CloseAction::PullRequest),
                    OffsetDateTime::now_utc(),
                ),
                None,
            )
            .unwrap();

        assert_eq!(changed.recv_timeout(WAIT).unwrap().items, vec![8]);
        let facts = session.reader().work_facts(&gcmon()).unwrap();
        assert_eq!(facts.pull_requests.first().unwrap().state, PrState::Closed);
        assert_eq!(
            facts
                .activity
                .archived
                .contains_key(&ItemKey::PullRequest { number: 8 }),
            can_archive
        );
        drop(asked.recv_timeout(WAIT).unwrap());
        assert_eq!(
            asked.recv_timeout(WAIT).unwrap(),
            (
                "ClosePullRequest".to_owned(),
                json!({ "input": { "pullRequestId": "PR_8" } }),
            )
        );
        let another = session.fetching().write_item(
            (gcmon(), 8),
            (
                WriteAction::Close(CloseAction::PullRequest),
                OffsetDateTime::now_utc(),
            ),
            None,
        );
        assert_eq!(another.unwrap_err().message, "This item is already closed.");
        assert!(asked.try_recv().is_err());
        session.stop(PLENTY);
    }
}

#[test]
fn a_duplicate_close_refuses_the_source_as_target_and_requires_a_resolved_issue() {
    let (folders, _folder) = seeded_for_writes("close-invalid-target");
    let (script, asked) = Scripted::new(vec![
        signed_in(),
        canonical_issue("I_7"),
        answer(json!({ "repository": { "issue": null } }), RATE_LIMIT),
    ]);
    let session = Session::start(quiet_board(), Ok(folders), reaching(access(script)), HOURLY);
    let close = |action| {
        session.fetching().write_item(
            (gcmon(), 7),
            (WriteAction::Close(action), OffsetDateTime::now_utc()),
            None,
        )
    };

    let same_number = CloseAction::Duplicate {
        repository: gcmon(),
        number: 7,
    };
    assert_eq!(close(same_number).unwrap_err().kind, ErrorKind::Conflict);
    let invalid_number = CloseAction::Duplicate {
        repository: cpython(),
        number: u32::MAX,
    };
    assert_eq!(
        close(invalid_number).unwrap_err().kind,
        ErrorKind::QueryRefused
    );
    assert_eq!(close(duplicate()).unwrap_err().kind, ErrorKind::Conflict);
    assert_eq!(close(duplicate()).unwrap_err().kind, ErrorKind::NotFound);
    let operations: Vec<_> = asked.try_iter().map(|(operation, _)| operation).collect();
    assert_eq!(&operations[1..], ["CanonicalIssue", "CanonicalIssue"]);
    session.stop(PLENTY);
}

#[test]
fn an_empty_close_payload_reads_back_before_offering_to_close_an_open_pr_again() {
    let (folders, _folder) = seeded_for_writes("close-pr-open-after-read-back");
    let open = pr_node(
        8,
        &json!({
            "__typename": "PullRequest",
            "repository": { "nameWithOwner": gcmon(), "defaultBranchRef": { "name": "main" } },
        }),
    );
    let mut closed = open.clone();
    closed["state"] = json!("CLOSED");
    let (script, asked) = Scripted::new(vec![
        signed_in(),
        answer(
            json!({ "closePullRequest": { "pullRequest": null } }),
            RATE_LIMIT,
        ),
        answer(json!({ "node": open }), RATE_LIMIT),
        answer(
            json!({ "closePullRequest": { "pullRequest": closed } }),
            RATE_LIMIT,
        ),
    ]);
    let session = Session::start(quiet_board(), Ok(folders), reaching(access(script)), HOURLY);
    let close = || {
        session.fetching().write_item(
            (gcmon(), 8),
            (
                WriteAction::Close(CloseAction::PullRequest),
                OffsetDateTime::now_utc(),
            ),
            None,
        )
    };

    assert_eq!(
        close().unwrap_err().message,
        "GitHub reports that this item is still open."
    );
    close().unwrap();
    let operations: Vec<_> = asked.try_iter().map(|(operation, _)| operation).collect();
    assert_eq!(
        &operations[1..],
        ["ClosePullRequest", "ReadBackClose", "ClosePullRequest"]
    );
    session.stop(PLENTY);
}

#[test]
fn an_unconfirmed_duplicate_checks_the_canonical_id_before_acknowledging() {
    for actual in ["I_22", "I_23"] {
        let (folders, _folder) = seeded_for_writes(&format!("close-read-back-{actual}"));
        let (script, asked) = Scripted::new(vec![
            signed_in(),
            canonical_issue("I_22"),
            Err(Unreachable::WriteOutcomeUnknown),
            answer(
                json!({ "node": closed_issue("DUPLICATE", json!({ "id": actual })) }),
                RATE_LIMIT,
            ),
        ]);
        let (board, changed) = changes_board();
        let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);

        let result = session.fetching().write_item(
            (gcmon(), 7),
            (WriteAction::Close(duplicate()), OffsetDateTime::now_utc()),
            None,
        );

        assert_eq!(result.is_ok(), actual == "I_22");
        assert_eq!(changed.recv_timeout(WAIT).unwrap().items, vec![7]);
        let facts = session.reader().work_facts(&gcmon()).unwrap();
        assert_eq!(
            facts.issues.first().unwrap().state,
            Some(IssueState::Duplicate)
        );
        let operations: Vec<_> = asked.try_iter().map(|(operation, _)| operation).collect();
        assert_eq!(
            &operations[1..],
            ["CanonicalIssue", "CloseIssue", "ReadBackClose"]
        );
        session.stop(PLENTY);
    }
}

#[test]
fn a_permission_refusal_does_not_change_the_issue_or_read_back() {
    let (folders, _folder) = seeded_for_writes("close-refused");
    let (script, asked) = Scripted::new(vec![
        signed_in(),
        reply_ok(r#"{"errors":[{"type":"FORBIDDEN","message":"Close permission required"}]}"#),
    ]);
    let (board, changed) = changes_board();
    let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);
    let refused = session
        .fetching()
        .write_item(
            (gcmon(), 7),
            (
                WriteAction::Close(CloseAction::Completed),
                OffsetDateTime::now_utc(),
            ),
            None,
        )
        .unwrap_err();
    assert_eq!(refused.message, "GitHub said: Close permission required");
    assert!(changed.try_recv().is_err());
    let operations: Vec<_> = asked.try_iter().map(|(operation, _)| operation).collect();
    assert_eq!(&operations[1..], ["CloseIssue"]);
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn close_updates_last_seen_only_when_confirmed_and_comment_and_close_handles_retry() {
    let (folders, _folder) = seeded_for_writes("close-last-seen-and-retry");
    let (earlier, flagged, comment_at, retry_at) =
        (hours_ago(6), hours_ago(5), hours_ago(2), hours_ago(1));
    let store = Store::open(&folders.database()).unwrap();
    store.save_issues(&gcmon(), vec![issue_facts(7)]).unwrap();
    store.close();
    seed_write_marks(&folders, Some((&[7, 8], earlier)), (&[7, 8], flagged));
    let comment_reply = reply_ok(
        &json!({
            "data": {"addComment": {"commentEdge": {"node": {
                "fullDatabaseId": "99",
                "author": { "login": "viewer" },
                "createdAt": "2026-11-01T09:00:00Z",
                "bodyHTML": "<p>Closing</p>",
                "isMinimized": false
            }}}}
        })
        .to_string(),
    );
    let (script, _) = Scripted::new(vec![
        signed_in(),
        comment_reply,
        Err(Unreachable::WriteOutcomeUnknown),
        answer(json!({ "node": issue_item(7, &gcmon()) }), RATE_LIMIT),
        Err(Unreachable::WriteOutcomeUnknown),
        answer(
            json!({ "node": closed_issue("COMPLETED", Value::Null) }),
            RATE_LIMIT,
        ),
    ]);
    let (board, changed) = changes_board();
    let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);
    let fetching = session.fetching();

    fetching
        .send_comment(
            (gcmon(), 7),
            (
                "Closing".to_owned(),
                crate::facts::unsent::UnsentRevision::new(1),
                comment_at,
                None,
            ),
            None,
        )
        .unwrap();
    let close_err = fetching
        .write_item(
            (gcmon(), 7),
            (WriteAction::Close(CloseAction::Completed), comment_at),
            None,
        )
        .unwrap_err();
    assert_eq!(
        close_err.message,
        "GitHub reports that this item is still open."
    );
    assert_eq!(changed.recv_timeout(WAIT).unwrap().items, vec![7]);
    assert_eq!(changed.recv_timeout(WAIT).unwrap().items, vec![7]);

    let facts = session.reader().work_facts(&gcmon()).unwrap();
    assert_eq!(facts.issues.first().unwrap().state, Some(IssueState::Open));
    assert_eq!(
        (
            facts.activity.last_seen.get(&7),
            facts.activity.acknowledged.get(&7),
            facts.activity.marked_unseen.contains_key(&7),
            facts.activity.last_seen.get(&8),
            facts.activity.marked_unseen.get(&8),
        ),
        (
            Some(&comment_at),
            Some(&earlier),
            false,
            Some(&earlier),
            Some(&flagged)
        )
    );

    fetching
        .write_item(
            (gcmon(), 7),
            (WriteAction::Close(CloseAction::Completed), retry_at),
            None,
        )
        .unwrap();
    assert_eq!(changed.recv_timeout(WAIT).unwrap().items, vec![7]);
    let facts = session.reader().work_facts(&gcmon()).unwrap();
    assert_eq!(
        facts.issues.first().unwrap().state,
        Some(IssueState::Closed)
    );
    assert_eq!(
        (
            facts.activity.last_seen.get(&7),
            facts.activity.acknowledged.get(&7),
            facts.activity.last_seen.get(&8),
            facts.activity.marked_unseen.get(&8),
        ),
        (
            Some(&retry_at),
            Some(&earlier),
            Some(&earlier),
            Some(&flagged)
        )
    );
    session.stop(PLENTY);
}

#[test]
fn unconfirmed_duplicate_read_back_leaves_last_seen_and_marked_unseen_alone() {
    let (folders, _folder) = seeded_for_writes("close-unconfirmed-duplicate-marks");
    let (flagged, sent_at) = (hours_ago(4), hours_ago(1));
    seed_write_marks(&folders, None, (&[7], flagged));
    let (script, _) = Scripted::new(vec![
        signed_in(),
        canonical_issue("I_22"),
        Err(Unreachable::WriteOutcomeUnknown),
        answer(
            json!({ "node": closed_issue("DUPLICATE", json!({ "id": "I_23" })) }),
            RATE_LIMIT,
        ),
    ]);
    let session = Session::start(quiet_board(), Ok(folders), reaching(access(script)), HOURLY);

    let result = session.fetching().write_item(
        (gcmon(), 7),
        (WriteAction::Close(duplicate()), sent_at),
        None,
    );
    assert!(result.is_err());
    let activity = gcmon_activity(&session);
    assert_eq!(
        (activity.last_seen.get(&7), activity.marked_unseen.get(&7)),
        (None, Some(&flagged))
    );
    session.stop(PLENTY);
}

#[test]
fn closing_a_pr_moves_last_seen_on_that_pr_alone_and_keeps_a_later_last_seen() {
    let (folders, _folder) = seeded_for_writes("close-pr-last-seen");
    let (flagged, sent_at, later) = (hours_ago(5), hours_ago(2), hours_ago(1));
    let store = Store::open(&folders.database()).unwrap();
    store.save_issues(&gcmon(), vec![issue_facts(7)]).unwrap();
    store
        .save_pull_requests(&gcmon(), vec![pr_facts(8)])
        .unwrap();
    store.close();
    seed_write_marks(&folders, Some((&[8], later)), (&[7, 8], flagged));
    let closed = pr_node(
        8,
        &json!({
            "__typename": "PullRequest", "state": "CLOSED", "author": { "login": me() },
            "repository": { "nameWithOwner": gcmon(), "defaultBranchRef": { "name": "main" } },
        }),
    );
    let (script, _) = Scripted::new(vec![
        signed_in_as(me().as_str()),
        answer(
            json!({ "closePullRequest": { "pullRequest": closed } }),
            RATE_LIMIT,
        ),
    ]);
    let session = Session::start(quiet_board(), Ok(folders), reaching(access(script)), HOURLY);

    session
        .fetching()
        .write_item(
            (gcmon(), 8),
            (WriteAction::Close(CloseAction::PullRequest), sent_at),
            None,
        )
        .unwrap();

    assert_eq!(
        gcmon_write_marks(&session),
        (Some(later), false, None, Some(flagged))
    );
    session.stop(PLENTY);
}
