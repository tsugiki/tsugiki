//! Conversation writes and the read-back behavior they share with closes.

use super::*;
use crate::facts::unsent::{SavedUnsent, UnsentKey, UnsentPlace, UnsentRevision, UnsentState};
use crate::fetching::{CloseAction, WriteAction};

const WAIT: Duration = Duration::from_secs(5);
const POSTED: &str = "2026-11-01T09:00:00Z";

pub(super) fn start_watched(
    folders: Folders,
    replies: Vec<Result<Reply, Unreachable>>,
) -> (Session, Receiver<Change>, Receiver<(String, Value)>) {
    let (script, asked) = Scripted::new(replies);
    let (board, changed) = changes_board();
    let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);
    assert_eq!(asked.recv_timeout(WAIT).unwrap().0, "Viewer");
    (session, changed, asked)
}

pub(super) fn accepted(id: &str) -> Result<Reply, Unreachable> {
    reply_ok(
        &json!({
            "data": {"addComment": {"commentEdge": {"node": {
                "fullDatabaseId": id,
                "author": { "login": "viewer" },
                "createdAt": POSTED,
                "bodyHTML": "<p>Thanks for the patch.</p>",
                "isMinimized": false
            }}}}
        })
        .to_string(),
    )
}

#[test]
fn acknowledges_a_comment_below_the_rate_floor_after_the_store_and_the_change_for_that_item() {
    let (folders, _folder) = seeded_for_writes("comment-ack");
    let below_floor = rate_limit::signed_in_below_the_floor(hours_ago(-1));
    let (script, asked) = Scripted::new(vec![below_floor, accepted("21")]);
    let (board, changed) = changes_board();
    let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);

    session
        .fetching()
        .post_comment(gcmon(), 7, "Thanks".to_owned())
        .unwrap();

    assert_eq!(
        changed.recv_timeout(WAIT).unwrap(),
        Change {
            repository: gcmon(),
            items: vec![7]
        }
    );
    let content = session
        .reader()
        .issue_content(&gcmon(), 7)
        .unwrap()
        .unwrap();
    assert_eq!(content.comments.len(), 1);
    assert_eq!(
        content.comments[0].comment.body_html,
        "<p>Thanks for the patch.</p>"
    );
    drop(asked.recv_timeout(WAIT).unwrap());
    let (operation, variables) = asked.recv_timeout(WAIT).unwrap();
    assert_eq!(operation, "AddComment");
    assert_eq!(
        variables,
        json!({ "input": { "subjectId": "I_7", "body": "Thanks" } })
    );
    session.stop(PLENTY);
}

#[test]
fn comments_on_a_pr_are_saved_and_two_writes_are_spaced_apart() {
    let (folders, _folder) = seeded_for_writes("comment-pr");
    let (script, _) = Scripted::new(vec![signed_in(), accepted("21"), accepted("22")]);
    let session = Session::start(quiet_board(), Ok(folders), reaching(access(script)), HOURLY);

    let started = Instant::now();
    session
        .fetching()
        .post_comment(gcmon(), 8, "First".to_owned())
        .unwrap();
    session
        .fetching()
        .post_comment(gcmon(), 8, "Second".to_owned())
        .unwrap();

    assert!(started.elapsed() >= Duration::from_secs(1));
    let content = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(content.conversation.comments.len(), 2);
    session.stop(PLENTY);
}

#[test]
fn a_comment_without_a_token_reports_why_nothing_was_sent() {
    let (folders, _folder) = seeded_for_writes("comment-no-token");
    let (script, asked) = Scripted::new(Vec::new());
    let access = GitHubAccess {
        token_from: NO_GH,
        ..access(script)
    };
    let session = Session::start(quiet_board(), Ok(folders), reaching(access), HOURLY);

    let problem = session
        .fetching()
        .post_comment(gcmon(), 7, "Thanks".to_owned())
        .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NoToken);
    let close = crate::fetching::WriteAction::Close(crate::fetching::CloseAction::Completed);
    let problem = session
        .fetching()
        .write_item((gcmon(), 7), (close, OffsetDateTime::now_utc()), None)
        .unwrap_err();
    assert_eq!(
        problem.message,
        "Tsugiki needs a GitHub token to close an item."
    );
    assert!(asked.try_recv().is_err());
    session.stop(PLENTY);
}

#[test]
fn the_refusals_leave_the_cached_conversation_as_it_was() {
    let (folders, _folder) = seeded_for_writes("comment-refused");
    let replies = vec![
        signed_in(),
        reply_ok(r#"{"data":{"addComment":{"commentEdge":{"node":null}}}}"#),
        reply_ok(r#"{"errors":[{"type":"FORBIDDEN","message":"Read-only"}]}"#),
        replied(403, "Forbidden"),
        reply_ok(r#"{"errors":[{"type":"RATE_LIMITED","message":"rate limit"}]}"#),
    ];
    let (script, asked) = Scripted::new(replies);
    let session = Session::start(quiet_board(), Ok(folders), reaching(access(script)), HOURLY);
    let post = || {
        session
            .fetching()
            .post_comment(gcmon(), 7, "Thanks".to_owned())
            .unwrap_err()
    };

    assert_eq!(post().message, "GitHub returned no comment.");
    assert_eq!(post().message, "GitHub said: Read-only");
    assert_eq!(post().kind, ErrorKind::WriteRefused);
    let limited = post();
    assert!(matches!(
        limited.kind,
        ErrorKind::RateLimited { resets_at: Some(_) }
    ));
    assert_eq!(post(), limited);
    assert_eq!(asked.try_iter().count(), 5);
    let content = session
        .reader()
        .issue_content(&gcmon(), 7)
        .unwrap()
        .unwrap();
    assert_eq!(content.comments.len(), 0);
    session.stop(PLENTY);
}

#[test]
fn gateway_errors_read_back_without_counting_a_comment_that_predates_the_send() {
    let (folders, _folder) = seeded_for_writes("comment-unmatched");
    let older = candidate(
        "20",
        "Thanks",
        "octocat",
        OffsetDateTime::now_utc() - time::Duration::minutes(1),
    );
    let (script, asked) = Scripted::new(vec![
        signed_in(),
        replied(502, "Bad Gateway"),
        read_back(&[older]),
        replied(504, "Gateway Timeout"),
        read_back(&[]),
    ]);
    let session = Session::start(quiet_board(), Ok(folders), reaching(access(script)), HOURLY);

    for _ in 0..2 {
        let result = session
            .fetching()
            .post_comment(gcmon(), 7, "Thanks".to_owned());
        assert_eq!(result.unwrap_err().message, "Not sent");
    }
    let operations: Vec<_> = asked.try_iter().map(|(operation, _)| operation).collect();
    assert_eq!(
        &operations[1..],
        [
            "AddComment",
            "ReadBackComment",
            "AddComment",
            "ReadBackComment"
        ]
    );
    let content = session
        .reader()
        .issue_content(&gcmon(), 7)
        .unwrap()
        .unwrap();
    assert_eq!(content.comments.len(), 0);
    session.stop(PLENTY);
}

#[test]
fn a_comment_accepted_by_github_without_a_store_commit_cannot_be_retried() {
    let (folders, _folder) = seeded_for_writes("comment-store-failed");
    let store = Store::open(&folders.database()).unwrap();
    crate::store::testing::refuse_new_comments(&store);
    store.close();
    let (script, _) = Scripted::new(vec![signed_in(), accepted("21")]);
    let session = Session::start(quiet_board(), Ok(folders), reaching(access(script)), HOURLY);

    let problem = session
        .fetching()
        .post_comment(gcmon(), 7, "Thanks".to_owned())
        .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
    assert!(problem.message.starts_with("GitHub accepted the comment."));
    session.stop(PLENTY);
}

#[test]
fn a_connection_refused_before_the_send_does_not_read_back() {
    let (folders, _folder) = seeded_for_writes("comment-connection-refused");
    let (session, asked) = offline_after_viewer(folders);

    let problem = session
        .fetching()
        .post_comment(gcmon(), 7, "Thanks".to_owned())
        .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Offline);
    let operations: Vec<_> = asked.try_iter().map(|(operation, _)| operation).collect();
    assert_eq!(&operations[1..], ["AddComment"]);
    session.stop(PLENTY);
}

#[test]
fn waits_for_the_rate_floor_to_lift_before_reading_back() {
    let (folders, _folder) = seeded_for_writes("comment-read-back-held");
    let reset = OffsetDateTime::now_utc() + time::Duration::milliseconds(1500);
    let (script, asked) = Scripted::new(vec![
        rate_limit::signed_in_below_the_floor(reset),
        replied(504, "Gateway Timeout"),
        read_back(&[]),
    ]);
    let session = Session::start(quiet_board(), Ok(folders), reaching(access(script)), HOURLY);
    let fetching = session.fetching();
    let (checking, waiting) = mpsc::channel();
    let send = std::thread::spawn(move || {
        fetching.send_comment(
            (gcmon(), 7),
            (
                "Thanks".to_owned(),
                UnsentRevision::new(1),
                OffsetDateTime::now_utc(),
                None,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });

    waiting.recv_timeout(WAIT).unwrap();
    let operations: Vec<_> = asked.try_iter().map(|(operation, _)| operation).collect();
    assert_eq!(&operations[1..], ["AddComment"]);
    assert_eq!(send.join().unwrap().unwrap_err().message, "Not sent");
    assert_eq!(asked.recv_timeout(WAIT).unwrap().0, "ReadBackComment");
    assert!(asked.try_recv().is_err());
    session.stop(PLENTY);
}

pub(super) fn candidate(id: &str, body: &str, author: &str, at: OffsetDateTime) -> Value {
    json!({
        "fullDatabaseId": id,
        "author": {"login": author},
        "createdAt": at.format(&time::format_description::well_known::Rfc3339).unwrap(),
        "body": body,
        "bodyHTML": "<p>Recovered</p>",
        "viewerDidAuthor": author == "octocat",
        "isMinimized": false
    })
}

pub(super) fn read_back(nodes: &[Value]) -> Result<Reply, Unreachable> {
    read_back_page(nodes, None)
}

fn read_back_page(nodes: &[Value], previous: Option<&str>) -> Result<Reply, Unreachable> {
    reply_ok(
        &json!({
            "data": {"node": {"comments": {
                "nodes": nodes,
                "pageInfo": {"hasPreviousPage": previous.is_some(), "startCursor": previous}
            }}}
        })
        .to_string(),
    )
}

#[test]
fn recovers_a_post_after_the_connection_dropped_without_sending_again() {
    let (folders, _folder) = seeded_for_writes("comment-recovered");
    let now = OffsetDateTime::now_utc();
    let after_send = now + time::Duration::seconds(5);
    let (script, asked) = Scripted::new(vec![
        signed_in(),
        Err(Unreachable::WriteOutcomeUnknown),
        read_back_page(
            &[
                candidate("22", "Other text", "octocat", after_send),
                Value::Null,
                candidate("23", "Thanks", "another-reviewer", after_send),
            ],
            Some("previous"),
        ),
        read_back(&[candidate("21", "Thanks", "octocat", after_send)]),
    ]);
    let (board, changed) = changes_board();
    let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);

    session
        .fetching()
        .post_comment(gcmon(), 7, "Thanks".to_owned())
        .unwrap();

    assert_eq!(changed.recv_timeout(WAIT).unwrap().items, vec![7]);
    let conversation = session
        .reader()
        .issue_content(&gcmon(), 7)
        .unwrap()
        .unwrap();
    assert_eq!(conversation.comments.len(), 1);
    assert_eq!(
        conversation.comments[0].id,
        Some(crate::facts::issue_content::CommentId::new(21))
    );
    drop(asked.recv_timeout(WAIT).unwrap());
    assert_eq!(asked.recv_timeout(WAIT).unwrap().0, "AddComment");
    assert_eq!(
        asked.recv_timeout(WAIT).unwrap(),
        (
            "ReadBackComment".to_owned(),
            json!({"id": "I_7", "before": null})
        )
    );
    assert_eq!(
        asked.recv_timeout(WAIT).unwrap(),
        (
            "ReadBackComment".to_owned(),
            json!({"id": "I_7", "before": "previous"})
        )
    );
    assert!(asked.try_recv().is_err());
    session.stop(PLENTY);
}

#[test]
fn waits_offline_and_resumes_the_check_on_refresh() {
    let (folders, _folder) = seeded_for_writes("comment-read-back-offline");
    let (script, asked) = Scripted::new(vec![
        signed_in(),
        Err(Unreachable::WriteOutcomeUnknown),
        Err(Unreachable::Offline),
        signed_in(),
        read_back(&[]),
    ]);
    let session = Session::start(quiet_board(), Ok(folders), reaching(access(script)), HOURLY);
    let fetching = session.fetching();
    let (checking, waiting) = mpsc::channel();
    let send = std::thread::spawn(move || {
        fetching.send_comment(
            (gcmon(), 7),
            (
                "Thanks".to_owned(),
                UnsentRevision::new(1),
                OffsetDateTime::now_utc(),
                None,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });

    waiting.recv_timeout(WAIT).unwrap();
    let operations: Vec<_> = asked.try_iter().map(|(operation, _)| operation).collect();
    assert_eq!(&operations[1..], ["AddComment", "ReadBackComment"]);
    let duplicate = session
        .fetching()
        .post_comment(
            RepositoryName::parse(&gcmon().to_string().to_ascii_uppercase()).unwrap(),
            7,
            "Thanks".to_owned(),
        )
        .unwrap_err();
    assert_eq!(duplicate.kind, ErrorKind::WriteOutcomeUnknown);

    session.fetching().refresh();
    assert_eq!(send.join().unwrap().unwrap_err().message, "Not sent");
    let operations: Vec<_> = asked.try_iter().map(|(operation, _)| operation).collect();
    assert_eq!(operations.len(), 2);
    assert_eq!(operations[1], "ReadBackComment");
    session.stop(PLENTY);
}

#[test]
fn a_read_back_error_blocks_a_second_write_of_the_same_kind() {
    let comment = || WriteAction::Comment {
        body: "Thanks".to_owned(),
        revision: UnsentRevision::new(1),
        close: None,
    };
    for (first, second, operations) in [
        (comment(), comment(), ["AddComment", "ReadBackComment"]),
        (
            WriteAction::Close(CloseAction::Completed),
            WriteAction::Close(CloseAction::NotPlanned),
            ["CloseIssue", "ReadBackClose"],
        ),
    ] {
        let (folders, _folder) = seeded_for_writes("write-read-back-error");
        let (script, asked) = Scripted::new(vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            replied(503, "Unavailable"),
        ]);
        let session = Session::start(quiet_board(), Ok(folders), reaching(access(script)), HOURLY);
        let fetching = session.fetching();
        let (checking, waiting) = mpsc::channel();
        let send = std::thread::spawn(move || {
            fetching.write_item(
                (gcmon(), 7),
                (first, OffsetDateTime::now_utc()),
                Some(Box::new(move || checking.send(()).unwrap())),
            )
        });

        waiting.recv_timeout(WAIT).unwrap();
        assert!(!send.is_finished());
        let duplicate =
            session
                .fetching()
                .write_item((gcmon(), 7), (second, OffsetDateTime::now_utc()), None);
        assert_eq!(duplicate.unwrap_err().kind, ErrorKind::WriteOutcomeUnknown);
        session.stop(PLENTY);
        assert_eq!(
            send.join().unwrap().unwrap_err().kind,
            ErrorKind::WriteOutcomeUnknown
        );
        let asked: Vec<_> = asked.try_iter().map(|(operation, _)| operation).collect();
        assert_eq!(&asked[1..], operations);
    }
}

#[test]
fn replays_the_comment_selected_by_the_live_recording() {
    let (folders, _folder) = seeded_for_writes("comment-replay");
    let transport = ReplayedWrites(Replayer::new(recordings()));
    let session = Session::start(
        quiet_board(),
        Ok(folders),
        reaching(access(transport)),
        HOURLY,
    );

    session
        .fetching()
        .post_comment(gcmon(), 7, "Thanks".to_owned())
        .unwrap();

    let content = session
        .reader()
        .issue_content(&gcmon(), 7)
        .unwrap()
        .unwrap();
    assert_eq!(content.comments.len(), 1);
    assert!(
        content.comments[0]
            .comment
            .body_html
            .starts_with("Lorem ipsum")
    );
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn direct_accept_and_read_back_clear_matching_revision_and_keep_refused_and_newer_edits() {
    let (folders, _folder) = seeded_for_writes("comment-unsent-revisions");
    let now = OffsetDateTime::now_utc();
    let after_send = now + time::Duration::seconds(5);
    let (script, _) = Scripted::new(vec![
        signed_in(),
        replied(403, "Forbidden"),
        accepted("31"),
        Err(Unreachable::WriteOutcomeUnknown),
        read_back(&[candidate("32", "Second", "octocat", after_send)]),
        accepted("33"),
    ]);
    let session = Session::start(quiet_board(), Ok(folders), reaching(access(script)), HOURLY);
    let key = UnsentKey::conversation(gcmon(), 7);
    let read_unsent = || {
        session
            .reader()
            .read_snapshot(&gcmon(), |snapshot| {
                snapshot.unsent_text(&UnsentPlace::Conversation { number: 7 })
            })
            .unwrap()
    };

    // Known refusal keeps Unsent text intact.
    drop(
        session
            .unsent_writer()
            .save_unsent_text(
                key.clone(),
                Some("First".to_owned()),
                UnsentRevision::new(1),
                UnsentRevision::new(0),
            )
            .unwrap(),
    );
    let refused = session
        .fetching()
        .send_comment(
            (gcmon(), 7),
            ("First".to_owned(), UnsentRevision::new(1), now, None),
            None,
        )
        .unwrap_err();
    assert_eq!(refused.kind, ErrorKind::WriteRefused);
    assert_eq!(
        read_unsent(),
        Some(SavedUnsent {
            revision: UnsentRevision::new(1),
            state: UnsentState::Draft {
                body: "First".to_owned(),
                not_sent: false,
            },
        })
    );

    // Direct accept clears matching revision 1 in the comment's transaction.
    session
        .fetching()
        .send_comment(
            (gcmon(), 7),
            ("First".to_owned(), UnsentRevision::new(1), now, None),
            None,
        )
        .unwrap();
    assert_eq!(
        read_unsent(),
        Some(SavedUnsent {
            revision: UnsentRevision::new(2),
            state: UnsentState::Empty,
        })
    );

    // #396 read-back match clears matching revision 3 in the same accepted-comment transaction.
    drop(
        session
            .unsent_writer()
            .save_unsent_text(
                key.clone(),
                Some("Second".to_owned()),
                UnsentRevision::new(3),
                UnsentRevision::new(2),
            )
            .unwrap(),
    );
    session
        .fetching()
        .send_comment(
            (gcmon(), 7),
            ("Second".to_owned(), UnsentRevision::new(3), now, None),
            None,
        )
        .unwrap();
    assert_eq!(
        read_unsent(),
        Some(SavedUnsent {
            revision: UnsentRevision::new(4),
            state: UnsentState::Empty,
        })
    );

    // An older confirmation for revision 5 leaves a newer revision 6 intact. The rev-6 edit is based
    // on the rev-4 tombstone the second accept left, so its save still applies (#1400).
    drop(
        session
            .unsent_writer()
            .save_unsent_text(
                key,
                Some("Newer edit".to_owned()),
                UnsentRevision::new(6),
                UnsentRevision::new(4),
            )
            .unwrap(),
    );
    session
        .fetching()
        .send_comment(
            (gcmon(), 7),
            ("Older".to_owned(), UnsentRevision::new(5), now, None),
            None,
        )
        .unwrap();
    assert_eq!(
        read_unsent(),
        Some(SavedUnsent {
            revision: UnsentRevision::new(6),
            state: UnsentState::Draft {
                body: "Newer edit".to_owned(),
                not_sent: false,
            },
        })
    );
    session.stop(PLENTY);
}

#[test]
fn accepted_comment_moves_last_seen_to_submission_time_only_on_the_written_item() {
    let (folders, _folder) = seeded_for_writes("comment-last-seen");
    let (earlier, flagged, sent_at) = (hours_ago(4), hours_ago(3), hours_ago(1));
    seed_write_marks(&folders, Some((&[7, 8], earlier)), (&[7, 8], flagged));
    let (script, _) = Scripted::new(vec![signed_in(), accepted("21")]);
    let (board, changed) = changes_board();
    let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);

    session
        .fetching()
        .send_comment(
            (gcmon(), 8),
            ("Thanks".to_owned(), UnsentRevision::new(1), sent_at, None),
            None,
        )
        .unwrap();

    assert_eq!(changed.recv_timeout(WAIT).unwrap().items, vec![8]);
    assert!(changed.try_recv().is_err());
    let activity = gcmon_activity(&session);
    assert_eq!(activity.last_seen.get(&8), Some(&sent_at));
    assert_eq!(activity.acknowledged.get(&8), Some(&earlier));
    assert!(!activity.marked_unseen.contains_key(&8));
    // Writing on PR #8 leaves Issue #7 untouched.
    assert_eq!(activity.last_seen.get(&7), Some(&earlier));
    assert_eq!(activity.marked_unseen.get(&7), Some(&flagged));
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn restart_while_uncertain_comment_waits_offline_resumes_check_and_sends_no_second_mutation() {
    let (folders, _folder) = seeded_for_writes("comment-restart-offline");
    let now = OffsetDateTime::now_utc();
    let after_send = now + time::Duration::seconds(5);
    let key = UnsentKey::conversation(gcmon(), 7);

    // First session: comment becomes uncertain and read-back is blocked by Offline.
    let (script1, _) = Scripted::new(vec![
        signed_in(),
        Err(Unreachable::WriteOutcomeUnknown),
        Err(Unreachable::Offline),
    ]);
    let session1 = Session::start(
        quiet_board(),
        Ok(folders.clone()),
        reaching(access(script1)),
        HOURLY,
    );
    drop(
        session1
            .unsent_writer()
            .save_unsent_text(
                key.clone(),
                Some("Persisted uncertain".to_owned()),
                UnsentRevision::new(2),
                UnsentRevision::new(1),
            )
            .unwrap(),
    );
    let fetching1 = session1.fetching();
    let (checking, waiting) = mpsc::channel();
    let send = std::thread::spawn(move || {
        fetching1.send_comment(
            (gcmon(), 7),
            (
                "Persisted uncertain".to_owned(),
                UnsentRevision::new(2),
                now,
                None,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    let problem = stop_after_checking(session1, waiting, send);
    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);

    // Second session (restart): starts Offline, restores locked state, then recovers match on Refresh.
    let (session2, changed2, asked2) = start_watched(
        folders,
        vec![
            Err(Unreachable::Offline),
            signed_in(),
            read_back(&[candidate(
                "41",
                "Persisted uncertain",
                "octocat",
                after_send,
            )]),
        ],
    );

    // View model reports Checking so the composer restores locked.
    let before = session2
        .reader()
        .read_snapshot(&gcmon(), |snapshot| {
            snapshot.unsent_text(&UnsentPlace::Conversation { number: 7 })
        })
        .unwrap();
    assert_eq!(
        before,
        Some(SavedUnsent {
            revision: UnsentRevision::new(2),
            state: UnsentState::Checking {
                body: "Persisted uncertain".to_owned(),
            },
        })
    );

    // Duplicate send while recovered check is waiting sends no second mutation.
    let duplicate = session2
        .fetching()
        .send_comment(
            (gcmon(), 7),
            (
                "Persisted uncertain".to_owned(),
                UnsentRevision::new(2),
                now,
                None,
            ),
            None,
        )
        .unwrap_err();
    assert_eq!(duplicate.kind, ErrorKind::WriteOutcomeUnknown);

    // Coming back online resumes the check and clears Unsent text when found.
    session2.fetching().refresh();
    assert_eq!(changed2.recv_timeout(WAIT).unwrap().items, vec![7]);
    let after = session2
        .reader()
        .read_snapshot(&gcmon(), |snapshot| {
            snapshot.unsent_text(&UnsentPlace::Conversation { number: 7 })
        })
        .unwrap();
    assert_eq!(
        after,
        Some(SavedUnsent {
            revision: UnsentRevision::new(3),
            state: UnsentState::Empty,
        })
    );
    let content = session2
        .reader()
        .issue_content(&gcmon(), 7)
        .unwrap()
        .unwrap();
    assert_eq!(content.comments.len(), 1);
    assert_eq!(
        content.comments[0].id,
        Some(crate::facts::issue_content::CommentId::new(41))
    );
    let operations: Vec<_> = asked2.try_iter().map(|(op, _)| op).collect();
    assert_eq!(operations, ["Viewer", "ReadBackComment"]);
    session2.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn restart_while_uncertain_comment_waits_on_rate_limit_marks_not_sent_when_unmatched() {
    let (folders, _folder) = seeded_for_writes("comment-restart-rate-limit");
    let now = OffsetDateTime::now_utc();
    let reset1 = now + time::Duration::seconds(60);
    let key = UnsentKey::conversation(gcmon(), 7);

    // First session: comment gets 504 while rate limit gate holds read-back.
    let (script1, _) = Scripted::new(vec![
        rate_limit::signed_in_below_the_floor(reset1),
        replied(504, "Gateway Timeout"),
    ]);
    let session1 = Session::start(
        quiet_board(),
        Ok(folders.clone()),
        reaching(access(script1)),
        HOURLY,
    );
    drop(
        session1
            .unsent_writer()
            .save_unsent_text(
                key,
                Some("Lost post".to_owned()),
                UnsentRevision::new(3),
                UnsentRevision::new(2),
            )
            .unwrap(),
    );
    let fetching1 = session1.fetching();
    let (checking, waiting) = mpsc::channel();
    let send = std::thread::spawn(move || {
        fetching1.send_comment(
            (gcmon(), 7),
            ("Lost post".to_owned(), UnsentRevision::new(3), now, None),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    let problem = stop_after_checking(session1, waiting, send);
    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);

    // Second session (restart): rate-limited for under a second, then resumes check and finds nothing.
    let reset2 = OffsetDateTime::now_utc() + time::Duration::milliseconds(800);
    let (session2, changed2, asked2) = start_watched(
        folders,
        vec![
            rate_limit::signed_in_below_the_floor(reset2),
            read_back(&[]),
        ],
    );

    // Once the rate-limit hold lifts, ReadBackComment runs and marks the kept draft as not_sent.
    assert_eq!(changed2.recv_timeout(WAIT).unwrap().items, vec![7]);
    let after = session2
        .reader()
        .read_snapshot(&gcmon(), |snapshot| {
            snapshot.unsent_text(&UnsentPlace::Conversation { number: 7 })
        })
        .unwrap();
    assert_eq!(
        after,
        Some(SavedUnsent {
            revision: UnsentRevision::new(3),
            state: UnsentState::Draft {
                body: "Lost post".to_owned(),
                not_sent: true,
            },
        })
    );
    let content = session2
        .reader()
        .issue_content(&gcmon(), 7)
        .unwrap()
        .unwrap();
    assert_eq!(content.comments.len(), 0);
    let operations: Vec<_> = asked2.try_iter().map(|(op, _)| op).collect();
    assert_eq!(operations, ["ReadBackComment"]);
    session2.stop(PLENTY);
}

#[test]
fn comment_read_back_uses_original_submission_time_and_refusal_keeps_marks() {
    let (folders, _folder) = seeded_for_writes("comment-read-back-last-seen");
    let (flagged, sent_at, later) = (hours_ago(4), hours_ago(2), hours_ago(1));
    let after_send = OffsetDateTime::now_utc() + time::Duration::seconds(5);
    seed_write_marks(&folders, None, (&[7], flagged));
    let (script, _) = Scripted::new(vec![
        signed_in(),
        replied(403, "Forbidden"),
        Err(Unreachable::WriteOutcomeUnknown),
        read_back(&[]),
        Err(Unreachable::WriteOutcomeUnknown),
        read_back(&[candidate("21", "Thanks", "octocat", after_send)]),
        accepted("22"),
    ]);
    let session = Session::start(quiet_board(), Ok(folders), reaching(access(script)), HOURLY);

    // Refused write and unmatched read-back ("Not sent") both leave marks untouched.
    for _ in 0..2 {
        let _ = session
            .fetching()
            .send_comment(
                (gcmon(), 7),
                ("Thanks".to_owned(), UnsentRevision::new(1), sent_at, None),
                None,
            )
            .unwrap_err();
        let activity = gcmon_activity(&session);
        assert_eq!(activity.last_seen.get(&7), None);
        assert_eq!(activity.marked_unseen.get(&7), Some(&flagged));
    }

    // Confirmed read-back moves Last seen to the original `sent_at` and clears Marked unseen.
    session
        .fetching()
        .send_comment(
            (gcmon(), 7),
            ("Thanks".to_owned(), UnsentRevision::new(1), sent_at, None),
            None,
        )
        .unwrap();
    let activity = gcmon_activity(&session);
    assert_eq!(activity.last_seen.get(&7), Some(&sent_at));
    assert!(!activity.marked_unseen.contains_key(&7));

    // A later Last seen stays when an earlier-stamped confirmation lands.
    session.fetching().mark_seen(
        gcmon(),
        crate::work::SeenMark {
            numbers: vec![7],
            up_to: Some(later),
            findings: vec![],
        },
        None,
    );
    session
        .fetching()
        .send_comment(
            (gcmon(), 7),
            ("Late".to_owned(), UnsentRevision::new(1), sent_at, None),
            None,
        )
        .unwrap();
    assert_eq!(gcmon_activity(&session).last_seen.get(&7), Some(&later));
    session.stop(PLENTY);
}

fn fine_grained_access(transport: impl Transport + 'static) -> GitHubAccess {
    GitHubAccess {
        transport: Box::new(transport),
        token_from: crate::github::testing::FINE_GRAINED,
    }
}

fn fine_grained_reply(
    reply: Result<Reply, Unreachable>,
    expires: Option<OffsetDateTime>,
) -> Result<Reply, Unreachable> {
    reply.map(|reply| Reply {
        grant: crate::github::Grant {
            scopes: None,
            expires,
        },
        ..reply
    })
}

fn graphql_refusal(
    field: &str,
    kind: &str,
    message: &str,
    expires: Option<OffsetDateTime>,
) -> Result<Reply, Unreachable> {
    let body = json!({
        "data": { field: null },
        "errors": [{
            "type": kind,
            "path": [field],
            "message": message,
        }],
    })
    .to_string();
    fine_grained_reply(reply_ok(&body), expires)
}

fn read_conversation_unsent(session: &Session, number: u32) -> Option<SavedUnsent> {
    session
        .reader()
        .read_snapshot(&gcmon(), move |snapshot| {
            snapshot.unsent_text(&UnsentPlace::Conversation { number })
        })
        .unwrap()
}

fn assert_mark_survives_same_token_and_clears_on_replacement(
    folders: Folders,
    expires: Option<OffsetDateTime>,
) {
    // Restarting with the same fine-grained token preserves the mark.
    let (same_script, same_asked) = Scripted::new(vec![fine_grained_reply(signed_in(), expires)]);
    let same = Session::start(
        quiet_board(),
        Ok(folders.clone()),
        reaching(fine_grained_access(same_script)),
        HOURLY,
    );
    assert_eq!(same_asked.recv_timeout(WAIT).unwrap().0, "Viewer");
    let still_blocked = same
        .fetching()
        .post_comment(gcmon(), 7, "Blocked after restart".to_owned())
        .unwrap_err();
    assert_eq!(still_blocked.kind, ErrorKind::WriteRefused);
    assert!(same_asked.try_recv().is_err());
    same.stop(PLENTY);

    // Replacing the token with another kind clears the mark.
    let (other_script, other_asked) = Scripted::new(vec![signed_in(), accepted("52")]);
    let (other_board, other_changed) = changes_board();
    let replaced = Session::start(
        other_board,
        Ok(folders),
        reaching(access(other_script)),
        HOURLY,
    );
    assert_eq!(other_asked.recv_timeout(WAIT).unwrap().0, "Viewer");
    assert_eq!(
        other_changed.recv_timeout(WAIT).unwrap(),
        Change {
            repository: gcmon(),
            items: vec![],
        }
    );
    assert!(!replaced.reader().token_cant_write(&gcmon()).unwrap());
    replaced
        .fetching()
        .post_comment(gcmon(), 7, "Writable again".to_owned())
        .unwrap();
    replaced.stop(PLENTY);
}

fn seed_cpython_issue(folders: &Folders) {
    let db = Store::open(&folders.database()).unwrap();
    db.save_issue_content(
        &cpython(),
        7,
        IssueContent {
            id: Some(crate::facts::pull_requests::NodeId::new(
                "I_CP_7".to_owned(),
            )),
            ..empty_conversation()
        },
    )
    .unwrap();
    db.close();
}

fn assert_gcmon_blocked_and_cpython_writable(session: &Session, asked: &Receiver<(String, Value)>) {
    assert_eq!(
        read_conversation_unsent(session, 7),
        Some(SavedUnsent {
            revision: UnsentRevision::new(1),
            state: UnsentState::Draft {
                body: "Unsent comment".to_owned(),
                not_sent: false,
            },
        })
    );
    assert!(session.reader().token_cant_write(&gcmon()).unwrap());
    assert!(!session.reader().token_cant_write(&cpython()).unwrap());

    let blocked = session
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
    assert_eq!(blocked.kind, ErrorKind::WriteRefused);
    assert!(asked.try_recv().is_err());

    session
        .fetching()
        .post_comment(cpython(), 7, "Still writable".to_owned())
        .unwrap();
    assert_eq!(asked.recv_timeout(WAIT).unwrap().0, "AddComment");
}

fn assert_fine_grained_comment_refusal(name: &str, kind: &str) {
    let expires = OffsetDateTime::from_unix_timestamp(2_100_000_000).ok();
    let (folders, _folder) = seeded_for_writes(name);
    seed_cpython_issue(&folders);

    let (script, asked) = Scripted::new(vec![
        fine_grained_reply(signed_in(), expires),
        // A read returning FORBIDDEN/INSUFFICIENT_SCOPES must not mark Read-only.
        graphql_refusal("repository", kind, "Cannot read field", expires),
        graphql_refusal("addComment", kind, "Token lacks write access", expires),
        fine_grained_reply(accepted("51"), expires),
    ]);
    let (board, changed) = changes_board();
    let session = Session::start(
        board,
        Ok(folders.clone()),
        reaching(fine_grained_access(script)),
        HOURLY,
    );
    assert_eq!(asked.recv_timeout(WAIT).unwrap().0, "Viewer");

    // Trigger a read refusal first and verify no Read-only mark is created.
    session.fetching().fetch_issue(gcmon(), 7);
    assert_eq!(asked.recv_timeout(WAIT).unwrap().0, "FetchIssueContent");
    assert!(!session.reader().token_cant_write(&gcmon()).unwrap());

    // Save Unsent text and send a comment that receives the permission refusal.
    let key = UnsentKey::conversation(gcmon(), 7);
    drop(
        session
            .unsent_writer()
            .save_unsent_text(
                key,
                Some("Unsent comment".to_owned()),
                UnsentRevision::new(1),
                UnsentRevision::new(0),
            )
            .unwrap(),
    );
    let refused = session
        .fetching()
        .send_comment(
            (gcmon(), 7),
            (
                "Unsent comment".to_owned(),
                UnsentRevision::new(1),
                OffsetDateTime::now_utc(),
                None,
            ),
            None,
        )
        .unwrap_err();
    assert_eq!(refused.kind, ErrorKind::WriteRefused);
    assert_eq!(refused.message, "GitHub said: Token lacks write access");
    assert_eq!(asked.recv_timeout(WAIT).unwrap().0, "AddComment");
    assert_eq!(
        changed.recv_timeout(WAIT).unwrap(),
        Change {
            repository: gcmon(),
            items: vec![],
        }
    );

    assert_gcmon_blocked_and_cpython_writable(&session, &asked);
    session.stop(PLENTY);

    assert_mark_survives_same_token_and_clears_on_replacement(folders, expires);
}

#[test]
fn fine_grained_comment_refusal_marks_read_only_clears_sending_and_follows_token_replacement() {
    for (name, kind) in [
        ("comment-fg-forbidden", "FORBIDDEN"),
        ("comment-fg-insufficient", "INSUFFICIENT_SCOPES"),
    ] {
        assert_fine_grained_comment_refusal(name, kind);
    }
}

fn assert_failed_close_state(session: &Session, expected_message: &str) {
    let content = session
        .reader()
        .issue_content(&gcmon(), 7)
        .unwrap()
        .unwrap();
    assert_eq!(content.comments.len(), 1);
    assert_eq!(
        read_conversation_unsent(session, 7),
        Some(SavedUnsent {
            revision: UnsentRevision::new(2),
            state: UnsentState::Empty,
        })
    );
    let pending_close = session
        .reader()
        .read_snapshot(&gcmon(), |snapshot| snapshot.pending_comment_close(7))
        .unwrap();
    assert!(matches!(
        pending_close,
        Some(crate::facts::unsent::SavedCommentClose::Failed { ref message, .. })
            if message == expected_message
    ));
    assert!(session.reader().token_cant_write(&gcmon()).unwrap());
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn fine_grained_close_refusal_after_posted_comment_marks_read_only_without_restoring_text() {
    let expires = OffsetDateTime::from_unix_timestamp(2_100_000_000).ok();
    let (folders, _folder) = seeded_for_writes("comment-close-fg-refused");
    let (script, asked) = Scripted::new(vec![
        fine_grained_reply(signed_in(), expires),
        fine_grained_reply(accepted("61"), expires),
        graphql_refusal("closeIssue", "FORBIDDEN", "Cannot close issue", expires),
    ]);
    let (board, changed) = changes_board();
    let session = Session::start(
        board,
        Ok(folders),
        reaching(fine_grained_access(script)),
        HOURLY,
    );
    assert_eq!(asked.recv_timeout(WAIT).unwrap().0, "Viewer");

    let key = UnsentKey::conversation(gcmon(), 7);
    let now = OffsetDateTime::now_utc();
    drop(
        session
            .unsent_writer()
            .save_unsent_text(
                key,
                Some("Closing note".to_owned()),
                UnsentRevision::new(1),
                UnsentRevision::new(0),
            )
            .unwrap(),
    );

    // Comment succeeds and clears Unsent text, recording the follow-up close.
    session
        .fetching()
        .send_comment(
            (gcmon(), 7),
            (
                "Closing note".to_owned(),
                UnsentRevision::new(1),
                now,
                Some(CloseAction::Completed),
            ),
            None,
        )
        .unwrap();
    assert_eq!(asked.recv_timeout(WAIT).unwrap().0, "AddComment");
    assert_eq!(changed.recv_timeout(WAIT).unwrap().items, vec![7]);

    // Follow-up close receives FORBIDDEN -> marks Read-only, saves Failed close, keeps Unsent empty.
    let close_err = session
        .fetching()
        .write_item(
            (gcmon(), 7),
            (WriteAction::Close(CloseAction::Completed), now),
            None,
        )
        .unwrap_err();
    assert_eq!(close_err.kind, ErrorKind::WriteRefused);
    assert_eq!(close_err.message, "GitHub said: Cannot close issue");
    assert_eq!(asked.recv_timeout(WAIT).unwrap().0, "CloseIssue");

    let events = [
        changed.recv_timeout(WAIT).unwrap(),
        changed.recv_timeout(WAIT).unwrap(),
    ];
    assert!(events.contains(&Change {
        repository: gcmon(),
        items: vec![7],
    }));
    assert!(events.contains(&Change {
        repository: gcmon(),
        items: vec![],
    }));

    assert_failed_close_state(&session, "GitHub said: Cannot close issue");

    // Subsequent close attempt is blocked before transport.
    let blocked = session
        .fetching()
        .write_item(
            (gcmon(), 7),
            (WriteAction::Close(CloseAction::Completed), now),
            None,
        )
        .unwrap_err();
    assert_eq!(blocked.kind, ErrorKind::WriteRefused);
    assert!(asked.try_recv().is_err());
    session.stop(PLENTY);
}
