//! Editing a draft comment in the user's Pending review (#417): the accepted save, the checks before
//! transport, the read-back of an unknown outcome, the stored check and the draft on the fixture PR.

use super::review_thread::{
    accepted_review_operations, saved_text, seeded_pr_named, submitted_review, thread_line,
};
use super::*;
use crate::facts::issue_content::Comment;
use crate::facts::pull_request_content::{
    Opening, Submission, ThreadComment, ThreadCommentId, ThreadLine,
};
use crate::facts::pull_requests::NodeId;
use crate::facts::unsent::{
    DraftId, PendingCommentCheck, PendingWriteTarget, SaveOutcome, UnsentKey, UnsentPlace,
    UnsentState,
};
use crate::github::testing::{erring, written_comment};
use crate::github::{Reply, Unreachable};
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(5);
const PENDING: &str = "PRR_pending";
const DRAFT: &str = "PRRC_1";
const ORIGINAL: &str = "Old draft";
const EDITED: &str = "New draft";

fn draft_thread(id: &str, draft: &str, body: &str) -> ThreadLine {
    let mut line = thread_line(id, Submission::Pending);
    line.opening = Opening::Words {
        words: body.to_owned(),
    };
    line.comments[0].body = body.to_owned();
    line.comments[0].draft = Some(DraftId::new(draft));
    line.comments[0].words = body.to_owned();
    line
}

fn seeded_draft(name: &str) -> (Folders, TempPath) {
    seeded_pr_named(
        name,
        vec![],
        vec![draft_thread("PRRT_draft", DRAFT, ORIGINAL)],
        Some(PENDING),
    )
}

fn reply_with_draft(id: &str, draft: &str, body: &str) -> ThreadLine {
    let mut line = thread_line(id, Submission::Submitted);
    line.comments.push(ThreadComment {
        id: Some(ThreadCommentId::new(92)),
        comment: Comment {
            author: Some(Login::new("octocat")),
            created_at: hours_ago(2),
            body_html: format!("<p>{body}</p>"),
            hidden: None,
        },
        submission: Submission::Pending,
        body: body.to_owned(),
        draft: Some(DraftId::new(draft)),
        posted: None,
        words: body.to_owned(),
    });
    line
}

fn draft_text(folders: &Folders, draft: &str, body: &str, revision: i64) {
    let store = Store::open(&folders.database()).unwrap();
    let key = UnsentKey {
        repository: gcmon(),
        place: UnsentPlace::DraftEdit {
            draft: DraftId::new(draft),
        },
    };
    assert_eq!(
        store
            .save_unsent_text(
                key,
                Some(body.to_owned()),
                UnsentRevision::new(revision),
                UnsentRevision::new(0),
            )
            .unwrap(),
        SaveOutcome::Saved
    );
    store.close();
}

fn edit_place(draft: &str) -> UnsentPlace {
    UnsentPlace::DraftEdit {
        draft: DraftId::new(draft),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "a draft edit test sends the draft, original text, new text, revision and time together"
)]
fn send_edit(
    session: &Session,
    draft: &str,
    original: &str,
    body: &str,
    revision: i64,
    sent_at: OffsetDateTime,
) -> Result<(), Error> {
    session.fetching().edit_review_comment(
        (gcmon(), 8),
        (
            DraftId::new(draft),
            original.to_owned(),
            body.to_owned(),
            UnsentRevision::new(revision),
            sent_at,
        ),
        None,
    )
}

/// GitHub's answer to `updatePullRequestReviewComment` for draft `draft` with `body`.
#[expect(
    clippy::too_many_arguments,
    reason = "a draft answer test names the draft, review, states and body together"
)]
fn updated_answer(
    draft: &str,
    review: &str,
    review_state: &str,
    state: &str,
    body: &str,
) -> Result<Reply, Unreachable> {
    let mut comment = written_comment("91", review, review_state, body);
    comment["id"] = json!(draft);
    comment["body"] = json!(body);
    comment["state"] = json!(state);
    answer(
        json!({
            "updatePullRequestReviewComment": { "pullRequestReviewComment": comment }
        }),
        RATE_LIMIT,
    )
}

/// GitHub's answer to `ReadBackReviewComment` for draft `draft`, with its wire state `state` and review
/// `review` in `review_state`.
#[expect(
    clippy::too_many_arguments,
    reason = "a draft answer test names the draft, review, states and body together"
)]
fn read_back_answer(
    draft: &str,
    review: &str,
    review_state: &str,
    state: &str,
    body: &str,
) -> Result<Reply, Unreachable> {
    let mut comment = written_comment("91", review, review_state, body);
    comment["id"] = json!(draft);
    comment["body"] = json!(body);
    comment["state"] = json!(state);
    comment["__typename"] = json!("PullRequestReviewComment");
    answer(json!({ "node": comment }), RATE_LIMIT)
}

#[test]
fn a_confirmed_edit_saves_the_comment_and_clears_its_unsent_revision() {
    let (folders, _folder) = seeded_draft("draft-confirmed");
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    draft_text(&folders, DRAFT, EDITED, 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            updated_answer(DRAFT, PENDING, "PENDING", "PENDING", EDITED),
        ],
    );
    let place = edit_place(DRAFT);

    send_edit(&session, DRAFT, "Old draft  ", EDITED, 1, sent_at).unwrap();

    expect_written_change(&changes);
    assert!(changes.try_recv().is_err(), "one change is published");
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    let comment = &read.pending[0].comments[0];
    assert_eq!(comment.body, EDITED);
    assert_eq!(comment.words, EDITED);
    assert_eq!(comment.submission, Submission::Pending);
    assert_eq!(comment.draft, Some(DraftId::new(DRAFT)));
    assert_eq!(
        read.pending[0].opening,
        Opening::Words {
            words: EDITED.to_owned(),
        }
    );
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some(PENDING)
    );
    assert_eq!(
        read.head,
        Some(CommitSha::parse("1111111111111111111111111111111111111111").unwrap())
    );
    let operations =
        accepted_review_operations(&session, &place, (earlier, flagged, sent_at), &asked);
    assert_eq!(
        operations
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        ["Viewer", "UpdatePullRequestReviewComment"]
    );
    assert_eq!(
        operations[1].1,
        json!({ "input": { "pullRequestReviewCommentId": DRAFT, "body": EDITED } })
    );
    session.stop(PLENTY);
}

#[test]
fn a_confirmed_edit_updates_a_pending_reply_in_its_submitted_thread() {
    let (folders, _folder) = seeded_pr_named(
        "draft-confirmed-reply",
        vec![submitted_review(vec![reply_with_draft(
            "PRRT_existing",
            "PRRC_2",
            "Old reply",
        )])],
        vec![],
        Some(PENDING),
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    draft_text(&folders, "PRRC_2", "Old reply edited", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            updated_answer("PRRC_2", PENDING, "PENDING", "PENDING", "New reply"),
        ],
    );
    let place = edit_place("PRRC_2");

    send_edit(&session, "PRRC_2", "Old reply", "New reply", 1, sent_at).unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    let thread = &read.reviews[0].threads[0];
    assert_eq!(thread.comments[0].body, "");
    assert_eq!(thread.comments[1].body, "New reply");
    assert_eq!(thread.comments[1].draft, Some(DraftId::new("PRRC_2")));
    assert_eq!(thread.comments[1].submission, Submission::Pending);
    assert_eq!(
        thread.opening,
        Opening::Words {
            words: "Why?".to_owned(),
        }
    );
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some(PENDING)
    );
    let operations =
        accepted_review_operations(&session, &place, (earlier, flagged, sent_at), &asked);
    assert_eq!(operations.len(), 2);
    assert_eq!(operations[1].0, "UpdatePullRequestReviewComment");
    session.stop(PLENTY);
}

#[test]
#[expect(
    clippy::cognitive_complexity,
    reason = "one test checks every cached-draft condition that refuses an edit before transport"
)]
#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
fn an_edit_refuses_before_transport_when_the_cached_draft_is_not_editable() {
    let (folders, _folder) = temp_folders("draft-no-content");
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);
    let problem = send_edit(&session, DRAFT, ORIGINAL, EDITED, 1, hours_ago(2)).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "Tsugiki hasn't read this PR's reviews from GitHub yet. Open the PR again, and try once it has."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    session.stop(PLENTY);

    let (folders, _folder) = seeded_pr_named(
        "draft-no-pending-review",
        vec![],
        vec![draft_thread("PRRT_draft", DRAFT, ORIGINAL)],
        None,
    );
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);
    let problem = send_edit(&session, DRAFT, ORIGINAL, EDITED, 1, hours_ago(2)).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "Your Pending review has changed on GitHub. Reopen the PR to edit this draft."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    session.stop(PLENTY);

    let (folders, _folder) = seeded_pr_named(
        "draft-other",
        vec![],
        vec![draft_thread("PRRT_draft", "PRRC_other", ORIGINAL)],
        Some(PENDING),
    );
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);
    let problem = send_edit(&session, DRAFT, ORIGINAL, EDITED, 1, hours_ago(2)).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "This draft is no longer in your Pending review. Reopen the PR to see your drafts."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    session.stop(PLENTY);

    let (folders, _folder) = seeded_pr_named(
        "draft-submitted",
        vec![],
        vec![{
            let mut line = draft_thread("PRRT_draft", DRAFT, ORIGINAL);
            line.comments[0].submission = Submission::Submitted;
            line
        }],
        Some(PENDING),
    );
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);
    let problem = send_edit(&session, DRAFT, ORIGINAL, EDITED, 1, hours_ago(2)).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "This draft is no longer in your Pending review. Reopen the PR to see your drafts."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    session.stop(PLENTY);

    let (folders, _folder) = seeded_draft("draft-changed");
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);
    let problem =
        send_edit(&session, DRAFT, "Different text", EDITED, 1, hours_ago(2)).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "This draft has changed on GitHub since you opened it. Reopen the PR to see the change."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    session.stop(PLENTY);
}

#[test]
fn an_unknown_edit_reads_the_draft_back_and_counts_it_as_sent() {
    let (folders, _folder) = seeded_draft("draft-readback-match");
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    draft_text(&folders, DRAFT, EDITED, 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_answer(DRAFT, PENDING, "PENDING", "PENDING", EDITED),
        ],
    );
    let place = edit_place(DRAFT);

    send_edit(&session, DRAFT, ORIGINAL, EDITED, 1, sent_at).unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.pending[0].comments[0].body, EDITED);
    let operations =
        accepted_review_operations(&session, &place, (earlier, flagged, sent_at), &asked);
    assert_eq!(
        operations
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        [
            "Viewer",
            "UpdatePullRequestReviewComment",
            "ReadBackReviewComment"
        ]
    );
    assert_eq!(
        operations[2].1,
        json!({ "id": DRAFT }),
        "the draft is read back by its node ID"
    );
    session.stop(PLENTY);
}

#[test]
fn an_edit_answer_that_confirms_nothing_reads_the_draft_back_and_sends_no_second_mutation() {
    let (folders, _folder) = seeded_draft("draft-unconfirmed");
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    draft_text(&folders, DRAFT, EDITED, 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            updated_answer(DRAFT, PENDING, "COMMENTED", "PENDING", EDITED),
            read_back_answer(DRAFT, PENDING, "PENDING", "PENDING", EDITED),
        ],
    );
    let place = edit_place(DRAFT);

    send_edit(&session, DRAFT, ORIGINAL, EDITED, 1, sent_at).unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.pending[0].comments[0].body, EDITED);
    let operations =
        accepted_review_operations(&session, &place, (earlier, flagged, sent_at), &asked);
    assert_eq!(
        operations
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        [
            "Viewer",
            "UpdatePullRequestReviewComment",
            "ReadBackReviewComment"
        ],
        "one mutation, then the read-back"
    );
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn an_edit_read_back_that_finds_another_text_or_no_draft_keeps_the_unsent_edit() {
    for (name, verdict, message) in [
        (
            "other-text",
            read_back_answer(DRAFT, PENDING, "PENDING", "PENDING", "Something else"),
            "GitHub has a different text for this draft. Your edit was not saved.",
        ),
        (
            "gone",
            answer(json!({ "node": Value::Null }), RATE_LIMIT),
            "This draft is no longer in your Pending review. Your edit was not saved.",
        ),
        (
            "submitted",
            read_back_answer(DRAFT, PENDING, "PENDING", "SUBMITTED", EDITED),
            "This draft is no longer in your Pending review. Your edit was not saved.",
        ),
        (
            "other-review",
            read_back_answer(DRAFT, "PRR_other", "PENDING", "PENDING", EDITED),
            "This draft is no longer in your Pending review. Your edit was not saved.",
        ),
    ] {
        let (folders, _folder) = seeded_draft(&format!("draft-readback-{name}"));
        let (_, _, sent_at) = mark_for_write_tests(&folders);
        draft_text(&folders, DRAFT, EDITED, 1);
        let (session, _changes, asked) = write_session(
            folders,
            vec![signed_in(), Err(Unreachable::WriteOutcomeUnknown), verdict],
        );
        let place = edit_place(DRAFT);

        let problem = send_edit(&session, DRAFT, ORIGINAL, EDITED, 1, sent_at).unwrap_err();

        assert_eq!(problem.kind, ErrorKind::WriteRefused, "{name}");
        assert_eq!(problem.message, message, "{name}");
        let saved = saved_text(&session, &place).unwrap();
        assert_eq!(
            (saved.revision, saved.state),
            (
                UnsentRevision::new(1),
                UnsentState::Draft {
                    body: EDITED.to_owned(),
                    not_sent: true,
                },
            ),
            "{name}: the edit stays available, marked not sent"
        );
        let operations = asked_operations(&asked);
        assert_eq!(
            operations
                .iter()
                .filter(|operation| operation.as_str() == "UpdatePullRequestReviewComment")
                .count(),
            1,
            "{name}: the edit is sent once"
        );
        assert!(
            operations
                .iter()
                .any(|operation| operation == "ReadBackReviewComment")
        );
        session.stop(PLENTY);
    }
}

#[test]
fn a_not_found_edit_reads_the_pr_again_and_keeps_the_unsent_text() {
    let (folders, _folder) = seeded_draft("draft-not-found");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_text(&folders, DRAFT, EDITED, 1);
    let gone = || {
        erring(
            json!({ "updatePullRequestReviewComment": { "pullRequestReviewComment": Value::Null } }),
            ("NOT_FOUND", "Could not find pullRequestReviewComment"),
            json!(["updatePullRequestReviewComment", "pullRequestReviewComment"]),
        )
    };
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            gone(),
            pull_request_answer(pr_content(&json!({})), RATE_LIMIT),
        ],
    );
    let place = edit_place(DRAFT);

    let problem = send_edit(&session, DRAFT, ORIGINAL, EDITED, 1, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NotFound);
    assert_eq!(
        problem.message,
        "This draft is no longer in your Pending review. Your edit was not saved."
    );
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Draft {
            body: EDITED.to_owned(),
            not_sent: false,
        }
    );
    expect_written_change(&changes);
    let operations = asked_operations(&asked);
    assert_eq!(
        operations,
        [
            "Viewer",
            "UpdatePullRequestReviewComment",
            "FetchPullRequestContent"
        ],
        "the review is refreshed after the draft went"
    );
    session.stop(PLENTY);
}

#[test]
fn a_refused_edit_keeps_the_unsent_text_editable() {
    let (folders, _folder) = seeded_draft("draft-refused");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_text(&folders, DRAFT, EDITED, 1);
    let (session, _changes, asked) =
        write_session(folders, vec![signed_in(), replied(403, "Forbidden")]);
    let place = edit_place(DRAFT);

    let problem = send_edit(&session, DRAFT, ORIGINAL, EDITED, 1, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Draft {
            body: EDITED.to_owned(),
            not_sent: false,
        }
    );
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "UpdatePullRequestReviewComment"]
    );
    session.stop(PLENTY);
}

#[test]
fn a_draft_edit_in_a_read_only_repository_is_refused_before_transport() {
    let (folders, _folder) = seeded_draft("draft-read-only");
    draft_text(&folders, DRAFT, EDITED, 1);
    let (session, asked) = chosen_read_only_session(folders);

    let problem = send_edit(&session, DRAFT, ORIGINAL, EDITED, 1, hours_ago(1)).unwrap_err();

    assert_chosen_read_only_refused(&problem, &asked);
    session.stop(PLENTY);
}

#[test]
fn an_edit_read_back_without_a_final_answer_keeps_the_check() {
    let (folders, _folder) = seeded_draft("draft-readback-error");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_text(&folders, DRAFT, EDITED, 1);
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_answer("PRRC_other", PENDING, "PENDING", "PENDING", EDITED),
        ],
    );
    let place = edit_place(DRAFT);

    let problem = send_edit(&session, DRAFT, ORIGINAL, EDITED, 1, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(problem.message, "GitHub returned another review comment.");
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Checking {
            body: EDITED.to_owned(),
        }
    );
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "UpdatePullRequestReviewComment",
            "ReadBackReviewComment"
        ]
    );
    session.stop(PLENTY);
}

#[test]
fn an_edit_without_a_token_reports_why_nothing_was_sent() {
    let (folders, _folder) = seeded_draft("draft-no-token");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_text(&folders, DRAFT, EDITED, 1);
    let (session, _changes, asked) = no_token_session(folders);

    let problem = send_edit(&session, DRAFT, ORIGINAL, EDITED, 1, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NoToken);
    assert_eq!(
        problem.message,
        "Tsugiki needs a GitHub token to edit a draft comment."
    );
    let deletion = session.fetching().delete_draft(
        (gcmon(), 8),
        (DraftId::new(DRAFT), ORIGINAL.to_owned(), sent_at),
        None,
    );
    assert_eq!(deletion.unwrap_err().kind, ErrorKind::NoToken);
    assert!(asked.try_recv().is_err());
    session.stop(PLENTY);
}

#[test]
fn a_stored_draft_edit_check_reads_back_and_never_sends_the_mutation_again() {
    let (folders, _folder) = seeded_draft("draft-restart");
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    draft_text(&folders, DRAFT, EDITED, 1);
    let place = edit_place(DRAFT);
    let store = Store::open(&folders.database()).unwrap();
    store
        .save_pending_comment_check(&PendingCommentCheck {
            key: UnsentKey {
                repository: gcmon(),
                place: place.clone(),
            },
            revision: UnsentRevision::new(1),
            subject: NodeId::new("PR_8".to_owned()),
            account: Some(Login::new("octocat")),
            since: sent_at,
            sent_at,
            body: EDITED.to_owned(),
            close: None,
            target: PendingWriteTarget::DraftEdit {
                draft: DraftId::new(DRAFT),
                review: NodeId::new(PENDING.to_owned()),
            },
        })
        .unwrap();
    store.close();
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            read_back_answer(DRAFT, PENDING, "PENDING", "PENDING", EDITED),
        ],
    );

    expect_written_change(&changes);

    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.pending[0].comments[0].body, EDITED);
    let operations =
        accepted_review_operations(&session, &place, (earlier, flagged, sent_at), &asked);
    assert_eq!(
        operations
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        ["Viewer", "ReadBackReviewComment"],
        "the recovery reads the draft back and sends no mutation"
    );
    session.stop(PLENTY);
}

#[test]
fn another_edit_of_the_same_draft_is_refused_while_it_reads_back() {
    let (folders, _folder) = seeded_draft("draft-conflict");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_text(&folders, DRAFT, EDITED, 1);
    let RefusedReadBackWrite {
        session,
        asked,
        waiting,
        changes: _changes,
        send,
    } = refused_read_back_write(folders, move |fetching, checking| {
        fetching.edit_review_comment(
            (gcmon(), 8),
            (
                DraftId::new(DRAFT),
                ORIGINAL.to_owned(),
                EDITED.to_owned(),
                UnsentRevision::new(1),
                sent_at,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    waiting.recv_timeout(WAIT).unwrap();

    let problem = send_edit(&session, DRAFT, ORIGINAL, EDITED, 1, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
    let deletion = session
        .fetching()
        .delete_draft(
            (gcmon(), 8),
            (DraftId::new(DRAFT), ORIGINAL.to_owned(), sent_at),
            None,
        )
        .unwrap_err();
    assert_eq!(deletion.kind, ErrorKind::WriteOutcomeUnknown);
    let operations = asked_operations(&asked);
    assert_eq!(
        operations
            .iter()
            .filter(|operation| operation.as_str() == "UpdatePullRequestReviewComment")
            .count(),
        1,
        "the second edit is not sent while the first reads back"
    );
    session.stop(PLENTY);
    let _sent = send.join().unwrap();
}

#[test]
fn an_edit_read_back_that_fails_transiently_keeps_the_check() {
    let (folders, _folder) = seeded_draft("draft-readback-transient");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_text(&folders, DRAFT, EDITED, 1);
    let place = edit_place(DRAFT);
    let RefusedReadBackWrite {
        session,
        asked,
        waiting,
        changes: _changes,
        send,
    } = refused_read_back_write(folders, move |fetching, checking| {
        fetching.edit_review_comment(
            (gcmon(), 8),
            (
                DraftId::new(DRAFT),
                ORIGINAL.to_owned(),
                EDITED.to_owned(),
                UnsentRevision::new(1),
                sent_at,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    waiting.recv_timeout(WAIT).unwrap();

    let mut operations = Vec::new();
    while !operations
        .iter()
        .any(|operation: &String| operation == "ReadBackReviewComment")
    {
        let (operation, _) = asked.recv_timeout(WAIT).unwrap();
        operations.push(operation);
    }
    assert_eq!(
        operations,
        [
            "Viewer",
            "UpdatePullRequestReviewComment",
            "ReadBackReviewComment"
        ]
    );
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Checking {
            body: EDITED.to_owned(),
        }
    );
    session.stop(PLENTY);
    let problem = send.join().unwrap().unwrap_err();
    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
}

#[test]
fn deleting_the_last_draft_reads_back_both_ids_after_a_lost_reply() {
    let (folders, _folder) = seeded_draft("delete-last-draft");
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            read_back_answer(DRAFT, PENDING, "PENDING", "PENDING", ORIGINAL),
            Err(Unreachable::WriteOutcomeUnknown),
            answer(
                json!({"nodes": [{"__typename": "PullRequest", "id": "PR_8"}, null, null]}),
                RATE_LIMIT,
            ),
        ],
    );
    session
        .fetching()
        .delete_draft(
            (gcmon(), 8),
            (DraftId::new(DRAFT), ORIGINAL.to_owned(), hours_ago(1)),
            None,
        )
        .unwrap();
    let content = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(content.pending.len(), 0);
    assert!(content.pending_review_id.is_none());
    let operations: Vec<_> = asked.try_iter().take(4).collect();
    assert_eq!(
        operations[2],
        (
            "DeletePullRequestReviewComment".into(),
            json!({"input": {"id": DRAFT}})
        )
    );
    assert_eq!(
        operations[3],
        (
            "ReadDeletedDraft".into(),
            json!({"ids":["PR_8",DRAFT,PENDING]})
        )
    );
    session.stop(PLENTY);
}

#[test]
fn deleting_a_submitted_comment_is_not_confirmed() {
    let (folders, _folder) = seeded_draft("delete-submitted");
    let (session, _changes, _asked) = write_session(
        folders,
        vec![
            signed_in(),
            read_back_answer(DRAFT, PENDING, "PENDING", "PENDING", ORIGINAL),
            Err(Unreachable::WriteOutcomeUnknown),
            answer(
                json!({"nodes":[{"__typename":"PullRequest","id":"PR_8"},
            {"__typename":"PullRequestReviewComment","id":DRAFT,"commentState":"SUBMITTED",
             "pullRequestReview":{"id":PENDING,"state":"COMMENTED"}},
            {"__typename":"PullRequestReview","id":PENDING,"state":"COMMENTED"}]}),
                RATE_LIMIT,
            ),
        ],
    );
    let result = session.fetching().delete_draft(
        (gcmon(), 8),
        (DraftId::new(DRAFT), ORIGINAL.to_owned(), hours_ago(1)),
        None,
    );
    assert_eq!(
        result.unwrap_err().message,
        "This comment is no longer a draft."
    );
    session.stop(PLENTY);
}

#[test]
fn restarting_with_a_pending_delete_checks_a_reply_without_sending_again() {
    let (folders, _folder) = seeded_pr_named(
        "delete-reply-restart",
        vec![submitted_review(vec![reply_with_draft(
            "PRRT_existing",
            DRAFT,
            ORIGINAL,
        )])],
        vec![],
        Some(PENDING),
    );
    let store = Store::open(&folders.database()).unwrap();
    let (draft, review) = (DraftId::new(DRAFT), NodeId::new(PENDING.to_owned()));
    let sent_at = hours_ago(1);
    let place = UnsentPlace::DraftDelete { number: 8, draft };
    let check = PendingCommentCheck {
        key: UnsentKey {
            repository: gcmon(),
            place: place.clone(),
        },
        revision: UnsentRevision::new(0),
        subject: NodeId::new("PR_8".to_owned()),
        account: None,
        since: sent_at,
        sent_at,
        body: ORIGINAL.to_owned(),
        close: None,
        target: PendingWriteTarget::DraftDelete { review },
    };
    store.save_pending_comment_check(&check).unwrap();
    store.close();
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            answer(
                json!({"nodes":[{"__typename":"PullRequest","id":"PR_8"},null,
        {"__typename":"PullRequestReview","id":PENDING,"state":"PENDING"}]}),
                RATE_LIMIT,
            ),
        ],
    );
    expect_written_change(&changes);
    let content = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(content.reviews[0].threads[0].comments.len(), 1);
    assert_eq!(
        content.pending_review_id.as_ref().map(NodeId::as_str),
        Some(PENDING)
    );
    assert!(saved_text(&session, &place).is_none());
    assert!(
        !asked_operations(&asked)
            .iter()
            .any(|op| op == "DeletePullRequestReviewComment")
    );
    session.stop(PLENTY);
}

#[test]
fn the_same_draft_cannot_be_edited_or_deleted_during_a_delete_read_back() {
    let (folders, _folder) = seeded_draft("delete-conflict");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_text(&folders, DRAFT, EDITED, 1);
    let (session, _, asked) = write_session(
        folders,
        vec![
            signed_in(),
            read_back_answer(DRAFT, PENDING, "PENDING", "PENDING", ORIGINAL),
            Err(Unreachable::WriteOutcomeUnknown),
            replied(503, "Unavailable"),
        ],
    );
    let (checking, waiting) = mpsc::channel();
    let fetching = session.fetching();
    let sending = std::thread::spawn(move || {
        fetching.delete_draft(
            (gcmon(), 8),
            (DraftId::new(DRAFT), ORIGINAL.to_owned(), sent_at),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    waiting.recv_timeout(WAIT).unwrap();

    let edit = send_edit(&session, DRAFT, ORIGINAL, EDITED, 1, sent_at).unwrap_err();
    let deletion = session
        .fetching()
        .delete_draft(
            (gcmon(), 8),
            (DraftId::new(DRAFT), ORIGINAL.to_owned(), sent_at),
            None,
        )
        .unwrap_err();
    assert_eq!(edit.kind, ErrorKind::WriteOutcomeUnknown);
    assert_eq!(deletion.kind, ErrorKind::WriteOutcomeUnknown);
    let operations = asked_operations(&asked);
    assert_eq!(
        operations
            .iter()
            .filter(|op| op.as_str() == "DeletePullRequestReviewComment")
            .count(),
        1,
    );
    assert!(
        !operations
            .iter()
            .any(|op| op == "UpdatePullRequestReviewComment")
    );
    session.stop(PLENTY);
    assert_eq!(
        sending.join().unwrap().unwrap_err().kind,
        ErrorKind::WriteOutcomeUnknown
    );
}

#[test]
fn delete_checks_the_fresh_draft_and_clears_a_refused_write() {
    for (name, fetched, answers, expected) in [
        ("changed", "Other body", vec![], ErrorKind::Conflict),
        (
            "refused",
            ORIGINAL,
            vec![replied(403, "Forbidden")],
            ErrorKind::WriteRefused,
        ),
        (
            "still-pending",
            ORIGINAL,
            vec![
                answer(json!({"deletePullRequestReviewComment":{}}), RATE_LIMIT),
                answer(
                    json!({"nodes":[{"__typename":"PullRequest","id":"PR_8"},
              {"__typename":"PullRequestReviewComment","id":DRAFT,"commentState":"PENDING",
               "pullRequestReview":{"id":PENDING,"state":"PENDING"}},
              {"__typename":"PullRequestReview","id":PENDING,"state":"PENDING"}]}),
                    RATE_LIMIT,
                ),
            ],
            ErrorKind::WriteRefused,
        ),
    ] {
        let (folders, _folder) = seeded_draft(&format!("delete-{name}"));
        let mut replies = vec![
            signed_in(),
            read_back_answer(DRAFT, PENDING, "PENDING", "PENDING", fetched),
        ];
        replies.extend(answers);
        let (session, _changes, _asked) = write_session(folders, replies);
        let draft = DraftId::new(DRAFT);
        let error = session
            .fetching()
            .delete_draft(
                (gcmon(), 8),
                (draft.clone(), ORIGINAL.to_owned(), hours_ago(1)),
                None,
            )
            .unwrap_err();
        assert_eq!(error.kind, expected, "{name}");
        assert!(saved_text(&session, &UnsentPlace::DraftDelete { number: 8, draft }).is_none());
        session.stop(PLENTY);
    }
}

#[test]
fn a_delete_whose_still_pending_clear_fails_keeps_the_check_for_the_next_try() {
    let (folders, _folder) = seeded_draft("delete-clear-fails");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_text(&folders, DRAFT, EDITED, 1);
    let kept = folders.clone();
    // The store refuses the clear the still-pending read-back asks for, as a
    // damaged database would: the `?` ends the check with that failure, the
    // queue keeps the Sending record locked, and the send reports only that
    // its outcome was lost.
    let store = Store::open(&folders.database()).unwrap();
    crate::store::testing::refuse_check_delete(&store);
    store.close();
    // The delete's reply is lost, and the read-back finds the draft still
    // Pending on GitHub, as the refused-write case above asks it.
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            read_back_answer(DRAFT, PENDING, "PENDING", "PENDING", ORIGINAL),
            Err(Unreachable::WriteOutcomeUnknown),
            answer(
                json!({"nodes":[{"__typename":"PullRequest","id":"PR_8"},
              {"__typename":"PullRequestReviewComment","id":DRAFT,"commentState":"PENDING",
               "pullRequestReview":{"id":PENDING,"state":"PENDING"}},
              {"__typename":"PullRequestReview","id":PENDING,"state":"PENDING"}]}),
                RATE_LIMIT,
            ),
        ],
    );
    let (checking, waiting) = mpsc::channel();
    let fetching = session.fetching();
    let sending = std::thread::spawn(move || {
        fetching.delete_draft(
            (gcmon(), 8),
            (DraftId::new(DRAFT), ORIGINAL.to_owned(), sent_at),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    waiting.recv_timeout(WAIT).unwrap();

    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "ReadBackReviewComment",
            "DeletePullRequestReviewComment",
            "ReadDeletedDraft"
        ],
        "the refused clear follows the still-pending read-back"
    );
    session.stop(PLENTY);
    assert_eq!(
        sending.join().unwrap().unwrap_err().kind,
        ErrorKind::WriteOutcomeUnknown
    );

    // The Sending record still stands, so a restart resumes the check.
    assert_sending_record_kept(&kept);
}
