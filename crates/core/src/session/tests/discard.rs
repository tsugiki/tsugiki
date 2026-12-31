//! Discarding the user's Pending review (#416): the accepted save, its drafts, the read-back of an
//! unknown outcome, the review submitted or left Pending elsewhere, and the stored replacement.

use super::review_thread::{saved_text, seeded_pr_named, submitted_review, thread_line};
use super::submit::{gone_review_answer, read_back_review_answer_for, send_submit};
use super::*;
use crate::facts::pull_request_content::{Submission, ThreadCommentId};
use crate::facts::pull_requests::{NodeId, SubmitEvent};
use crate::facts::unsent::UnsentState;
use crate::github::testing::{
    RATE_LIMIT, answer, erring, pr_content, pull_request_answer, replied,
};
use crate::github::{Reply, Unreachable};
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(5);
const PENDING: &str = "PRR_pending";
const SUMMARY: &str = "Looks good overall.";

fn send_discard(session: &Session, review: &str, sent_at: OffsetDateTime) -> Result<(), Error> {
    session.fetching().discard_review(
        (gcmon(), 8),
        (NodeId::new(review.to_owned()), sent_at),
        None,
    )
}

fn deleted_answer(review: &str) -> Result<Reply, Unreachable> {
    answer(
        json!({ "deletePullRequestReview": { "pullRequestReview": { "id": review } } }),
        RATE_LIMIT,
    )
}

/// A PR whose Pending review `PENDING` has a draft thread and a pending reply on an existing thread.
fn seeded_discard(name: &str) -> (Folders, TempPath) {
    let mut review = submitted_review(vec![]);
    let mut thread = thread_line("PRRT_existing", Submission::Submitted);
    let mut reply = thread.comments[0].clone();
    reply.id = Some(ThreadCommentId::new(95));
    reply.submission = Submission::Pending;
    thread.comments.push(reply);
    review.threads.push(thread);
    seeded_pr_named(
        name,
        vec![review],
        vec![thread_line("PRRT_draft", Submission::Pending)],
        Some(PENDING),
    )
}

/// Asserts the PR's Submit summary is still Unsent text, not part of the review.
fn assert_summary_stays(session: &Session) {
    assert_eq!(
        saved_text(session, &summary_place()).unwrap().state,
        UnsentState::Draft {
            body: SUMMARY.to_owned(),
            not_sent: false,
        },
        "the PR's Unsent summary stays"
    );
}

#[test]
fn a_confirmed_discard_removes_the_review_and_its_drafts_and_keeps_the_summary() {
    let (folders, _folder) = seeded_discard("discard-confirmed");
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let (session, changes, asked) =
        write_session(folders, vec![signed_in(), deleted_answer(PENDING)]);

    send_discard(&session, PENDING, sent_at).unwrap();

    expect_written_change(&changes);
    assert!(changes.try_recv().is_err(), "one change is published");
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert!(read.pending.is_empty(), "the pending draft thread went");
    assert!(
        read.pending_review_id.is_none(),
        "the kept review ID cleared"
    );
    assert_eq!(read.reviews.len(), 1);
    assert_eq!(
        read.reviews[0].threads[0]
            .comments
            .iter()
            .map(|comment| comment.submission)
            .collect::<Vec<_>>(),
        [Submission::Submitted],
        "the pending reply went with the review"
    );
    assert_summary_stays(&session);
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(sent_at), false, Some(earlier), Some(flagged))
    );
    let operations: Vec<_> = asked.try_iter().collect();
    assert_eq!(operations.len(), 2);
    assert_eq!(operations[0].0, "Viewer");
    assert_eq!(operations[1].0, "DeletePullRequestReview");
    assert_eq!(
        operations[1].1,
        json!({ "input": { "pullRequestReviewId": PENDING } })
    );
    session.stop(PLENTY);
}

#[test]
fn an_unknown_discard_absent_on_read_back_is_discarded_and_never_sent_twice() {
    let (folders, _folder) = seeded_discard("discard-readback-gone");
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            gone_review_answer(),
        ],
    );

    send_discard(&session, PENDING, sent_at).unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.pending.len(), 0);
    assert!(read.pending_review_id.is_none());
    assert_eq!(
        read.reviews[0].threads[0]
            .comments
            .iter()
            .map(|comment| comment.submission)
            .collect::<Vec<_>>(),
        [Submission::Submitted]
    );
    assert_summary_stays(&session);
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(sent_at), false, Some(earlier), Some(flagged))
    );
    let operations: Vec<_> = asked.try_iter().collect();
    assert_eq!(operations.len(), 3);
    assert_eq!(operations[0].0, "Viewer");
    assert_eq!(operations[1].0, "DeletePullRequestReview");
    assert_eq!(operations[2].0, "ReadBackReview");
    assert_eq!(operations[2].1, json!({ "id": PENDING }));
    session.stop(PLENTY);
}

#[test]
fn an_unknown_discard_still_pending_on_read_back_stays_visible_and_is_not_confirmed() {
    let (folders, _folder) = seeded_discard("discard-readback-pending");
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_review_answer_for(PENDING, "PENDING"),
        ],
    );

    let problem = send_discard(&session, PENDING, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(
        problem.message,
        "GitHub still has your Pending review. Discard was not confirmed."
    );
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some(PENDING)
    );
    assert_eq!(read.pending.len(), 1);
    assert_eq!(
        read.reviews[0].threads[0]
            .comments
            .iter()
            .map(|comment| comment.submission)
            .collect::<Vec<_>>(),
        [Submission::Submitted, Submission::Pending],
        "the review and its pending replies stay"
    );
    assert_summary_stays(&session);
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert!(changes.try_recv().is_err(), "no verdict changes the view");
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "DeletePullRequestReview", "ReadBackReview"]
    );
    session.stop(PLENTY);
}

#[test]
fn a_discard_submitted_on_github_reports_that_outcome_and_refreshes_the_pr() {
    let (folders, _folder) = seeded_discard("discard-submitted");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_review_answer_for(PENDING, "COMMENTED"),
            pull_request_answer(pr_content(&json!({})), RATE_LIMIT),
        ],
    );

    let problem = send_discard(&session, PENDING, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(
        problem.message,
        "Your Pending review was submitted on GitHub."
    );
    assert_eq!(
        asked_operations_through_fetch(&asked),
        [
            "Viewer",
            "DeletePullRequestReview",
            "ReadBackReview",
            "FetchPullRequestContent"
        ],
        "the submitted review is read back, then the PR refreshes"
    );
    session.stop(PLENTY);
}

#[test]
fn a_confirmed_discard_read_back_whose_save_fails_reports_the_failed_save_and_keeps_the_review() {
    let (folders, _folder) = seeded_discard("discard-readback-save-fails");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let store = Store::open(&folders.database()).unwrap();
    crate::store::testing::refuse_pending_reviews(&store);
    store.close();
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            gone_review_answer(),
        ],
    );

    let problem = send_discard(&session, PENDING, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
    assert!(
        problem
            .message
            .starts_with("GitHub deleted the review, but Tsugiki couldn't save it."),
        "the failed save is named: {}",
        problem.message
    );
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some(PENDING),
        "the failed save leaves the Pending review held"
    );
    assert_summary_stays(&session);
    assert!(changes.try_recv().is_err(), "no change is published");
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "DeletePullRequestReview", "ReadBackReview"]
    );
    session.stop(PLENTY);
}

#[test]
fn a_discard_whose_read_back_the_gate_calls_final_settles_done_err_and_keeps_the_review() {
    let (folders, _folder) = seeded_discard("discard-readback-final");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            erring(
                json!({ "node": Value::Null }),
                (
                    "FORBIDDEN",
                    "Resource not accessible by personal access token",
                ),
                json!(["node"]),
            ),
        ],
    );

    let problem = send_discard(&session, PENDING, sent_at).unwrap_err();

    assert_eq!(
        problem.kind,
        ErrorKind::QueryRefused,
        "a final read-back failure settles the check done Err with the failure itself"
    );
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some(PENDING),
        "a final read-back failure settles nothing: the Pending review stays held"
    );
    assert_summary_stays(&session);
    assert!(changes.try_recv().is_err(), "no change is published");
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "DeletePullRequestReview", "ReadBackReview"]
    );
    session.stop(PLENTY);
}

#[test]
fn a_delete_answer_naming_another_review_reads_back_the_one_it_targeted() {
    let (folders, _folder) = seeded_discard("discard-wrong-answer");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            deleted_answer("PRR_other"),
            gone_review_answer(),
        ],
    );

    send_discard(&session, PENDING, sent_at).unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert!(read.pending_review_id.is_none());
    assert_eq!(read.pending.len(), 0);
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "DeletePullRequestReview", "ReadBackReview"],
        "an answer naming another review confirms nothing, so the exact one is read back"
    );
    session.stop(PLENTY);
}

#[test]
fn replays_the_discard_recording_against_the_fixture_pr() {
    let dir = recordings().join("pr-1173").join("discard-review");
    let recording: Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join("DeletePullRequestReview.json")).unwrap(),
    )
    .unwrap();
    let fixture_review = recording["body"]["data"]["deletePullRequestReview"]["pullRequestReview"]
        ["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (folders, _folder) = seeded_pr_named(
        "discard-replay",
        vec![submitted_review(vec![])],
        vec![thread_line("PRRT_draft", Submission::Pending)],
        Some(&fixture_review),
    );
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let (board, changes) = changes_board();
    let session = Session::start(
        board,
        Ok(folders),
        reaching(access(ReplayedWrites(Replayer::new(dir)))),
        HOURLY,
    );

    send_discard(&session, &fixture_review, sent_at).unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.pending.len(), 0);
    assert!(read.pending_review_id.is_none());
    session.stop(PLENTY);
}

#[test]
fn a_discard_for_a_review_other_than_the_one_read_is_refused_before_transport() {
    let (folders, _folder) = seeded_discard("discard-mismatch");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);

    let problem = send_discard(&session, "PRR_other_pending", sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "Your Pending review has changed on GitHub. Reopen the PR, and discard the review it \
         shows now."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some(PENDING)
    );
    session.stop(PLENTY);
}

#[test]
fn a_discard_in_a_read_only_repository_is_refused_before_transport() {
    let (folders, _folder) = seeded_discard("discard-read-only");
    let (session, asked) = chosen_read_only_session(folders);

    let problem = send_discard(&session, PENDING, hours_ago(1)).unwrap_err();

    assert_chosen_read_only_refused(&problem, &asked);
    session.stop(PLENTY);
}

#[test]
fn a_refused_discard_keeps_the_pending_review_and_sends_nothing_more() {
    let (folders, _folder) = seeded_discard("discard-refused");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let (session, _changes, asked) =
        write_session(folders, vec![signed_in(), replied(403, "Forbidden")]);

    let problem = send_discard(&session, PENDING, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "DeletePullRequestReview"]
    );
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some(PENDING)
    );
    session.stop(PLENTY);
}

#[test]
fn a_not_found_discard_reads_the_exact_review_back_and_counts_it_discarded() {
    let (folders, _folder) = seeded_discard("discard-not-found");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let gone = || {
        erring(
            json!({ "deletePullRequestReview": { "pullRequestReview": Value::Null } }),
            ("NOT_FOUND", "Could not find pullRequestReview"),
            json!(["deletePullRequestReview", "pullRequestReview"]),
        )
    };
    let (session, changes, asked) =
        write_session(folders, vec![signed_in(), gone(), gone_review_answer()]);

    send_discard(&session, PENDING, sent_at).unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.pending.len(), 0);
    assert!(read.pending_review_id.is_none());
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "DeletePullRequestReview", "ReadBackReview"]
    );
    session.stop(PLENTY);
}

#[test]
fn a_discard_read_back_error_keeps_the_review_visible() {
    let (folders, _folder) = seeded_discard("discard-readback-error");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let no_pr = answer(
        json!({ "node": {
            "__typename": "PullRequestReview",
            "id": PENDING,
            "state": "PENDING",
            "pullRequest": Value::Null,
        } }),
        RATE_LIMIT,
    );
    let (session, changes, asked) = write_session(
        folders,
        vec![signed_in(), Err(Unreachable::WriteOutcomeUnknown), no_pr],
    );

    let problem = send_discard(&session, PENDING, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(problem.message, "GitHub returned no PR for this review.");
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some(PENDING)
    );
    assert!(changes.try_recv().is_err());
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "DeletePullRequestReview", "ReadBackReview"]
    );
    session.stop(PLENTY);
}

#[test]
fn a_discard_read_back_offline_keeps_the_command_checking_until_stopped() {
    let (folders, _folder) = seeded_discard("discard-readback-offline");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let stalled = stalled_write(folders, move |fetching, checking| {
        fetching.discard_review(
            (gcmon(), 8),
            (NodeId::new(PENDING.to_owned()), sent_at),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });

    let problem = stop_stalled(stalled);

    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
}

#[test]
fn a_discard_the_store_cannot_save_reports_unknown_and_keeps_the_review() {
    let (folders, _folder) = seeded_discard("discard-save-fails");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let (session, changes, asked) =
        write_session_refusing_pending_reviews(folders, vec![signed_in(), deleted_answer(PENDING)]);

    let problem = send_discard(&session, PENDING, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
    assert!(
        problem
            .message
            .starts_with("GitHub deleted the review, but Tsugiki couldn't save it.")
    );
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some(PENDING)
    );
    assert_eq!(read.pending.len(), 1);
    assert!(changes.try_recv().is_err());
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "DeletePullRequestReview"]
    );
    session.stop(PLENTY);
}

#[test]
fn a_discard_without_a_token_reports_why_nothing_was_sent() {
    let (folders, _folder) = seeded_discard("discard-no-token");
    let (session, _changes, asked) = no_token_session(folders);

    let problem = send_discard(&session, PENDING, hours_ago(1)).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NoToken);
    assert_eq!(
        problem.message,
        "Tsugiki needs a GitHub token to discard a pending review."
    );
    assert!(asked.try_recv().is_err());
    session.stop(PLENTY);
}

#[test]
fn a_submit_is_refused_while_a_discard_reads_back() {
    let (folders, _folder) = seeded_discard("discard-conflict");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let RefusedReadBackWrite {
        session,
        asked,
        waiting,
        changes: _changes,
        send,
    } = refused_read_back_write(folders, move |fetching, checking| {
        fetching.discard_review(
            (gcmon(), 8),
            (NodeId::new(PENDING.to_owned()), sent_at),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    waiting.recv_timeout(WAIT).unwrap();

    let problem = send_submit(&session, SubmitEvent::Approve, (None, None), sent_at).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
    let duplicate = send_discard(&session, PENDING, sent_at).unwrap_err();
    assert_eq!(duplicate.kind, ErrorKind::WriteOutcomeUnknown);

    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "DeletePullRequestReview", "ReadBackReview"],
        "neither the Submit nor a second Discard is sent while the discard reads back"
    );
    session.stop(PLENTY);
    let _sent = send.join().unwrap();
}
