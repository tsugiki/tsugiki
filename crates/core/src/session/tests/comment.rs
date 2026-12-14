//! Conversation writes and the read-back behavior they share with closes.

use super::*;
use crate::fetching::{CloseAction, WriteAction};
use crate::github::{Selection, Write};
use crate::read_only::WritableRepository;

const WAIT: Duration = Duration::from_secs(5);
const POSTED: &str = "2026-11-01T09:00:00Z";

fn accepted(id: &str) -> Result<Reply, Unreachable> {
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
    assert!(content.comments.is_empty());
    session.stop(PLENTY);
}

#[test]
fn gateway_errors_read_back_without_counting_a_comment_that_predates_the_send() {
    let (folders, _folder) = seeded_for_writes("comment-unmatched");
    let older = candidate(
        "20",
        "Thanks",
        "viewer",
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
    assert!(content.comments.is_empty());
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
    let (script, asked) = Scripted::new(vec![signed_in(), Err(Unreachable::Offline)]);
    let session = Session::start(quiet_board(), Ok(folders), reaching(access(script)), HOURLY);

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
            ("Thanks".to_owned(), OffsetDateTime::now_utc()),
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

fn candidate(id: &str, body: &str, author: &str, at: OffsetDateTime) -> Value {
    json!({
        "fullDatabaseId": id,
        "author": {"login": author},
        "createdAt": at.format(&time::format_description::well_known::Rfc3339).unwrap(),
        "body": body,
        "bodyHTML": "<p>Recovered</p>",
        "viewerDidAuthor": author == "viewer",
        "isMinimized": false
    })
}

fn read_back(nodes: &[Value]) -> Result<Reply, Unreachable> {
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
                candidate("22", "Other text", "viewer", after_send),
                Value::Null,
                candidate("23", "Thanks", "another-reviewer", after_send),
            ],
            Some("previous"),
        ),
        read_back(&[candidate("21", "Thanks", "viewer", after_send)]),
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
            ("Thanks".to_owned(), OffsetDateTime::now_utc()),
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

struct ReplayedComment(Replayer);

impl Transport for ReplayedComment {
    fn post(&self, _token: &Token, _request: &Request<'_>) -> Result<Reply, Unreachable> {
        signed_in()
    }

    fn write(
        &self,
        token: &Token,
        target: &WritableRepository,
        sent: (&Write, Selection<'_>),
    ) -> Result<Reply, Unreachable> {
        self.0.write(token, target, sent)
    }
}

#[test]
fn replays_the_comment_selected_by_the_live_recording() {
    let (folders, _folder) = seeded_for_writes("comment-replay");
    let transport = ReplayedComment(Replayer::new(recordings()));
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
        .send_comment((gcmon(), 8), ("Thanks".to_owned(), sent_at), None)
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
        read_back(&[candidate("21", "Thanks", "viewer", after_send)]),
        accepted("22"),
    ]);
    let session = Session::start(quiet_board(), Ok(folders), reaching(access(script)), HOURLY);

    // Refused write and unmatched read-back ("Not sent") both leave marks untouched.
    for _ in 0..2 {
        let _ = session
            .fetching()
            .send_comment((gcmon(), 7), ("Thanks".to_owned(), sent_at), None)
            .unwrap_err();
        let activity = gcmon_activity(&session);
        assert_eq!(activity.last_seen.get(&7), None);
        assert_eq!(activity.marked_unseen.get(&7), Some(&flagged));
    }

    // Confirmed read-back moves Last seen to the original `sent_at` and clears Marked unseen.
    session
        .fetching()
        .send_comment((gcmon(), 7), ("Thanks".to_owned(), sent_at), None)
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
        .send_comment((gcmon(), 7), ("Late".to_owned(), sent_at), None)
        .unwrap();
    assert_eq!(gcmon_activity(&session).last_seen.get(&7), Some(&later));
    session.stop(PLENTY);
}
