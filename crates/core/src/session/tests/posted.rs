//! Editing a posted Conversation comment (#1327): the accepted save, the checks before transport, and the
//! read-back of an unknown outcome, for a Conversation comment and for a submitted review comment.

use super::review_thread::{
    accepted_review_operations, saved_text, seeded_pr_named, submitted_review, thread_line,
};
use super::*;
use crate::facts::issue_content::{Comment, CommentId, IssueComment};
use crate::facts::pull_request_content::{Opening, PullRequestContent, Submission};
use crate::facts::pull_requests::NodeId;
use crate::facts::unsent::{
    PendingCommentCheck, PendingWriteTarget, PostedId, UnsentKey, UnsentPlace, UnsentState,
};
use crate::github::testing::{erring, written_comment};
use crate::github::{Reply, Unreachable};
/// The change Issue #7's write announced.
fn expect_posted_change(changes: &Receiver<crate::status::Change>) {
    assert_eq!(
        changes
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap(),
        crate::status::Change {
            repository: gcmon(),
            items: vec![7],
        }
    );
}
const POSTED: &str = "IC_1";
const SUBMITTED: &str = "PRRC_91";
const ORIGINAL: &str = "Old text";
const EDITED: &str = "New text";

fn posted_comment(id: &str, body: &str) -> IssueComment {
    IssueComment {
        id: Some(CommentId::new(7)),
        comment: Comment {
            author: Some(Login::new("octocat")),
            created_at: hours_ago(3),
            body_html: format!("<p>{body}</p>"),
            hidden: None,
        },
        body: body.to_owned(),
        node: Some(PostedId::new(id)),
    }
}

fn seeded_posted(name: &str) -> (Folders, TempPath) {
    let (folders, folder) = seeded_for_writes(name);
    let db = Store::open(&folders.database()).unwrap();
    db.save_issue_content(
        &gcmon(),
        7,
        IssueContent {
            id: Some(NodeId::new("I_7".to_owned())),
            comments: vec![posted_comment(POSTED, ORIGINAL)],
            ..empty_conversation()
        },
    )
    .unwrap();
    db.close();
    (folders, folder)
}

fn submitted_thread(id: &str, body: &str) -> crate::facts::pull_request_content::ThreadLine {
    let mut line = thread_line(id, Submission::Submitted);
    line.opening = Opening::Words {
        words: body.to_owned(),
    };
    line.comments[0].body = body.to_owned();
    line.comments[0].posted = Some(PostedId::new(SUBMITTED));
    line.comments[0].words = body.to_owned();
    line.opening_comment = line.comments.first().cloned();
    line
}

fn seeded_submitted(name: &str) -> (Folders, TempPath) {
    seeded_pr_named(
        name,
        vec![submitted_review(vec![submitted_thread(
            "PRRT_existing",
            ORIGINAL,
        )])],
        vec![],
        None,
    )
}

/// Seeds PR #8 with `comment` as its only Conversation comment, as a posted edit on a PR's
/// Conversation finds it (#1327).
fn seeded_pr_posted(name: &str, comment: IssueComment) -> (Folders, TempPath) {
    let (folders, folder) = seeded_for_writes(name);
    let db = Store::open(&folders.database()).unwrap();
    db.save_pull_requests(&gcmon(), vec![crate::testing::pr_facts(8)])
        .unwrap();
    db.save_pull_request_content(
        &gcmon(),
        8,
        (
            PullRequestContent {
                conversation: IssueContent {
                    id: Some(NodeId::new("PR_8".to_owned())),
                    comments: vec![comment],
                    ..empty_conversation()
                },
                reviews: vec![],
                earlier_reviews: 0,
                head: None,
                pending: vec![],
                pending_review_id: None,
            },
            hours_ago(1),
        ),
    )
    .unwrap();
    db.close();
    (folders, folder)
}

/// Sends a posted edit of `comment` on PR #8.
#[expect(
    clippy::too_many_arguments,
    reason = "a posted edit test sends the item, comment, original text, new text, revision and time together"
)]
fn send_pr_posted_edit(
    session: &Session,
    comment: &str,
    original: &str,
    body: &str,
    revision: i64,
    sent_at: OffsetDateTime,
) -> Result<(), Error> {
    session.fetching().edit_posted_comment(
        (gcmon(), 8),
        (
            PostedId::new(comment),
            original.to_owned(),
            body.to_owned(),
            UnsentRevision::new(revision),
            sent_at,
        ),
        None,
    )
}

fn posted_place(comment: &str) -> UnsentPlace {
    UnsentPlace::PostedEdit {
        comment: PostedId::new(comment),
    }
}

fn submitted_place(comment: &str) -> UnsentPlace {
    UnsentPlace::SubmittedEdit {
        comment: PostedId::new(comment),
    }
}

fn posted_text(folders: &Folders, comment: &str, body: &str, revision: i64) {
    let store = Store::open(&folders.database()).unwrap();
    let key = UnsentKey {
        repository: gcmon(),
        place: posted_place(comment),
    };
    store
        .save_unsent_text(key, Some(body.to_owned()), UnsentRevision::new(revision))
        .unwrap();
    store.close();
}

fn submitted_text(folders: &Folders, comment: &str, body: &str, revision: i64) {
    let store = Store::open(&folders.database()).unwrap();
    let key = UnsentKey {
        repository: gcmon(),
        place: submitted_place(comment),
    };
    store
        .save_unsent_text(key, Some(body.to_owned()), UnsentRevision::new(revision))
        .unwrap();
    store.close();
}

#[expect(
    clippy::too_many_arguments,
    reason = "a posted edit test sends the comment, original text, new text, revision and time together"
)]
fn send_posted_edit(
    session: &Session,
    comment: &str,
    original: &str,
    body: &str,
    revision: i64,
    sent_at: OffsetDateTime,
) -> Result<(), Error> {
    session.fetching().edit_posted_comment(
        (gcmon(), 7),
        (
            PostedId::new(comment),
            original.to_owned(),
            body.to_owned(),
            UnsentRevision::new(revision),
            sent_at,
        ),
        None,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "a submitted edit test sends the comment, original text, new text, revision and time together"
)]
fn send_submitted_edit(
    session: &Session,
    comment: &str,
    original: &str,
    body: &str,
    revision: i64,
    sent_at: OffsetDateTime,
) -> Result<(), Error> {
    session.fetching().edit_submitted_comment(
        (gcmon(), 8),
        (
            PostedId::new(comment),
            original.to_owned(),
            body.to_owned(),
            UnsentRevision::new(revision),
            sent_at,
        ),
        None,
    )
}

/// GitHub's answer to `updateIssueComment` for comment `comment` with `body`.
fn updated_issue_answer(comment: &str, body: &str) -> Result<Reply, Unreachable> {
    answer(
        json!({
            "updateIssueComment": { "issueComment": {
                "id": comment,
                "fullDatabaseId": "7",
                "body": body,
                "author": { "login": "octocat" },
                "createdAt": "2026-11-04T10:00:00Z",
                "bodyHTML": format!("<p>{body}</p>"),
                "isMinimized": false,
                "minimizedReason": null,
            } }
        }),
        RATE_LIMIT,
    )
}

/// GitHub's answer to `ReadBackIssueComment` for comment `comment` with `body`.
fn read_back_issue_answer(comment: &str, body: &str) -> Result<Reply, Unreachable> {
    answer(
        json!({
            "node": {
                "__typename": "IssueComment",
                "id": comment,
                "fullDatabaseId": "7",
                "body": body,
                "author": { "login": "octocat" },
                "createdAt": "2026-11-04T10:00:00Z",
                "bodyHTML": format!("<p>{body}</p>"),
                "isMinimized": false,
                "minimizedReason": null,
            }
        }),
        RATE_LIMIT,
    )
}

/// GitHub's answer to `updatePullRequestReviewComment` for submitted comment `comment` with `body`.
fn updated_submitted_answer(comment: &str, body: &str) -> Result<Reply, Unreachable> {
    let mut written = written_comment("91", "PRR_1", "COMMENTED", body);
    written["id"] = json!(comment);
    written["body"] = json!(body);
    answer(
        json!({
            "updatePullRequestReviewComment": { "pullRequestReviewComment": written }
        }),
        RATE_LIMIT,
    )
}

/// GitHub's answer to `ReadBackSubmittedComment` for submitted comment `comment` with `body`.
fn read_back_submitted_answer(comment: &str, body: &str) -> Result<Reply, Unreachable> {
    let mut written = written_comment("91", "PRR_1", "COMMENTED", body);
    written["id"] = json!(comment);
    written["body"] = json!(body);
    written["__typename"] = json!("PullRequestReviewComment");
    answer(json!({ "node": written }), RATE_LIMIT)
}

#[test]
fn a_confirmed_posted_edit_saves_the_comment_and_clears_its_unsent_revision() {
    let (folders, _folder) = seeded_posted("posted-confirmed");
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    posted_text(&folders, POSTED, EDITED, 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![signed_in(), updated_issue_answer(POSTED, EDITED)],
    );
    let place = posted_place(POSTED);

    send_posted_edit(&session, POSTED, "Old text  ", EDITED, 1, sent_at).unwrap();

    expect_posted_change(&changes);
    assert!(changes.try_recv().is_err(), "one change is published");
    let read = session
        .reader()
        .issue_content(&gcmon(), 7)
        .unwrap()
        .unwrap();
    assert_eq!(read.comments.len(), 1);
    assert_eq!(read.comments[0].body, EDITED);
    assert_eq!(read.comments[0].node, Some(PostedId::new(POSTED)));
    let saved = saved_text(&session, &place).expect("Unsent text is saved after acceptance");
    assert_eq!(saved.revision, UnsentRevision::new(2));
    assert_eq!(saved.state, UnsentState::Empty);
    let activity = gcmon_activity(&session);
    assert_eq!(activity.last_seen.get(&7), Some(&sent_at));
    assert_eq!(activity.last_seen.get(&8), Some(&earlier));
    assert!(!activity.marked_unseen.contains_key(&7));
    assert_eq!(activity.marked_unseen.get(&8), Some(&flagged));
    let operations = asked_operations(&asked);
    assert_eq!(operations, ["Viewer", "UpdateIssueComment"]);
    session.stop(PLENTY);
}

#[test]
fn a_confirmed_submitted_edit_folds_the_comment_in_place() {
    let (folders, _folder) = seeded_submitted("submitted-confirmed");
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    submitted_text(&folders, SUBMITTED, EDITED, 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![signed_in(), updated_submitted_answer(SUBMITTED, EDITED)],
    );
    let place = submitted_place(SUBMITTED);

    send_submitted_edit(&session, SUBMITTED, ORIGINAL, EDITED, 1, sent_at).unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    let thread = &read.reviews[0].threads[0];
    assert_eq!(thread.comments[0].body, EDITED);
    assert_eq!(thread.comments[0].posted, Some(PostedId::new(SUBMITTED)));
    assert_eq!(
        thread.opening,
        Opening::Words {
            words: EDITED.to_owned(),
        }
    );
    assert_eq!(
        thread.opening_comment.as_ref().map(|comment| &comment.body),
        Some(&EDITED.to_owned())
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
        json!({ "input": { "pullRequestReviewCommentId": SUBMITTED, "body": EDITED } })
    );
    session.stop(PLENTY);
}

#[test]
fn a_posted_edit_refuses_before_transport_when_the_cached_comment_is_not_editable() {
    let (folders, _folder) = temp_folders("posted-no-content");
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);
    let problem =
        send_posted_edit(&session, POSTED, ORIGINAL, EDITED, 1, hours_ago(2)).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "Tsugiki hasn't read this item's comments from GitHub yet. Open it again, and try once it has."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    session.stop(PLENTY);

    let (folders, _folder) = seeded_posted("posted-other");
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);
    let problem =
        send_posted_edit(&session, "IC_other", ORIGINAL, EDITED, 1, hours_ago(2)).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "This comment is no longer in the Conversation Tsugiki holds. Reopen the item to see it."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    session.stop(PLENTY);

    let (folders, _folder) = seeded_posted("posted-changed");
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);
    let problem =
        send_posted_edit(&session, POSTED, "Different text", EDITED, 1, hours_ago(2)).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "This comment has changed on GitHub since you opened it. Reopen the item to see the change."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    session.stop(PLENTY);
}

#[test]
fn a_submitted_edit_refuses_before_transport_when_the_cached_comment_is_not_editable() {
    let (folders, _folder) = temp_folders("submitted-no-content");
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);
    let problem =
        send_submitted_edit(&session, SUBMITTED, ORIGINAL, EDITED, 1, hours_ago(2)).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "Tsugiki hasn't read this PR's reviews from GitHub yet. Open the PR again, and try once it has."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    session.stop(PLENTY);

    let (folders, _folder) = seeded_submitted("submitted-other");
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);
    let problem =
        send_submitted_edit(&session, "PRRC_other", ORIGINAL, EDITED, 1, hours_ago(2)).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "This comment is no longer in the PR Tsugiki holds. Reopen the PR to see it."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    session.stop(PLENTY);

    let (folders, _folder) = seeded_submitted("submitted-changed");
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);
    let problem = send_submitted_edit(
        &session,
        SUBMITTED,
        "Different text",
        EDITED,
        1,
        hours_ago(2),
    )
    .unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "This comment has changed on GitHub since you opened it. Reopen the PR to see the change."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    session.stop(PLENTY);
}

#[test]
fn an_unknown_posted_edit_reads_the_comment_back_and_counts_it_as_sent() {
    let (folders, _folder) = seeded_posted("posted-readback-match");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    posted_text(&folders, POSTED, EDITED, 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_issue_answer(POSTED, EDITED),
        ],
    );
    let place = posted_place(POSTED);

    send_posted_edit(&session, POSTED, ORIGINAL, EDITED, 1, sent_at).unwrap();

    expect_posted_change(&changes);
    let read = session
        .reader()
        .issue_content(&gcmon(), 7)
        .unwrap()
        .unwrap();
    assert_eq!(read.comments[0].body, EDITED);
    let saved = saved_text(&session, &place).expect("Unsent text is saved after acceptance");
    assert_eq!(saved.revision, UnsentRevision::new(2));
    assert_eq!(saved.state, UnsentState::Empty);
    let operations = asked_operations(&asked);
    assert_eq!(
        operations,
        ["Viewer", "UpdateIssueComment", "ReadBackIssueComment"]
    );
    session.stop(PLENTY);
}

#[test]
fn an_unknown_submitted_edit_reads_the_comment_back_and_counts_it_as_sent() {
    let (folders, _folder) = seeded_submitted("submitted-readback-match");
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    submitted_text(&folders, SUBMITTED, EDITED, 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_submitted_answer(SUBMITTED, EDITED),
        ],
    );
    let place = submitted_place(SUBMITTED);

    send_submitted_edit(&session, SUBMITTED, ORIGINAL, EDITED, 1, sent_at).unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.reviews[0].threads[0].comments[0].body, EDITED);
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
            "ReadBackSubmittedComment"
        ]
    );
    assert_eq!(operations[2].1, json!({ "id": SUBMITTED }));
    session.stop(PLENTY);
}

#[test]
fn a_posted_edit_read_back_that_finds_another_text_or_no_comment_keeps_the_unsent_edit() {
    for (name, verdict, message) in [
        (
            "other-text",
            read_back_issue_answer(POSTED, "Something else"),
            "GitHub has a different text for this comment. Your edit was not saved.",
        ),
        (
            "gone",
            answer(json!({ "node": Value::Null }), RATE_LIMIT),
            "This comment is no longer in the Conversation. Your edit was not saved.",
        ),
    ] {
        let (folders, _folder) = seeded_posted(&format!("posted-readback-{name}"));
        let (_, _, sent_at) = mark_for_write_tests(&folders);
        posted_text(&folders, POSTED, EDITED, 1);
        let (session, _changes, asked) = write_session(
            folders,
            vec![signed_in(), Err(Unreachable::WriteOutcomeUnknown), verdict],
        );
        let place = posted_place(POSTED);

        let problem = send_posted_edit(&session, POSTED, ORIGINAL, EDITED, 1, sent_at).unwrap_err();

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
                    needs_placement: false,
                },
            ),
            "{name}: the edit stays available, marked not sent"
        );
        let operations = asked_operations(&asked);
        assert_eq!(
            operations
                .iter()
                .filter(|operation| operation.as_str() == "UpdateIssueComment")
                .count(),
            1,
            "{name}: the edit is sent once"
        );
        assert!(
            operations
                .iter()
                .any(|operation| operation == "ReadBackIssueComment")
        );
        session.stop(PLENTY);
    }
}

#[test]
fn a_submitted_edit_read_back_that_finds_another_text_or_no_comment_keeps_the_unsent_edit() {
    for (name, verdict, message) in [
        (
            "other-text",
            read_back_submitted_answer(SUBMITTED, "Something else"),
            "GitHub has a different text for this comment. Your edit was not saved.",
        ),
        (
            "gone",
            answer(json!({ "node": Value::Null }), RATE_LIMIT),
            "This comment is no longer in the PR. Your edit was not saved.",
        ),
    ] {
        let (folders, _folder) = seeded_submitted(&format!("submitted-readback-{name}"));
        let (_, _, sent_at) = mark_for_write_tests(&folders);
        submitted_text(&folders, SUBMITTED, EDITED, 1);
        let (session, _changes, asked) = write_session(
            folders,
            vec![signed_in(), Err(Unreachable::WriteOutcomeUnknown), verdict],
        );
        let place = submitted_place(SUBMITTED);

        let problem =
            send_submitted_edit(&session, SUBMITTED, ORIGINAL, EDITED, 1, sent_at).unwrap_err();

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
                    needs_placement: false,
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
                .any(|operation| operation == "ReadBackSubmittedComment")
        );
        session.stop(PLENTY);
    }
}

#[test]
fn a_posted_edit_answer_that_confirms_nothing_reads_the_comment_back() {
    let (folders, _folder) = seeded_posted("posted-unconfirmed");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    posted_text(&folders, POSTED, EDITED, 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            updated_issue_answer("IC_other", EDITED),
            read_back_issue_answer(POSTED, EDITED),
        ],
    );

    send_posted_edit(&session, POSTED, ORIGINAL, EDITED, 1, sent_at).unwrap();

    expect_posted_change(&changes);
    let read = session
        .reader()
        .issue_content(&gcmon(), 7)
        .unwrap()
        .unwrap();
    assert_eq!(read.comments[0].body, EDITED);
    let operations = asked_operations(&asked);
    assert_eq!(
        operations,
        ["Viewer", "UpdateIssueComment", "ReadBackIssueComment"],
        "one mutation, then the read-back"
    );
    session.stop(PLENTY);
}

#[test]
fn accepted_posted_edit_keeps_a_newer_local_edit_and_only_clears_the_submitted_revision() {
    let (folders, _folder) = seeded_posted("posted-newer-edit");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    posted_text(&folders, POSTED, EDITED, 1);
    let (session, _changes, _asked) = write_session(
        folders,
        vec![signed_in(), updated_issue_answer(POSTED, EDITED)],
    );
    let key = UnsentKey {
        repository: gcmon(),
        place: posted_place(POSTED),
    };

    send_posted_edit(&session, POSTED, ORIGINAL, EDITED, 1, sent_at).unwrap();

    // A newer local edit saved while the older save checks stays intact.
    session
        .unsent_writer()
        .save_unsent_text(
            key.clone(),
            Some("Newer edit".to_owned()),
            UnsentRevision::new(3),
        )
        .unwrap();
    let saved = saved_text(&session, &posted_place(POSTED)).unwrap();
    assert_eq!(
        (saved.revision, saved.state),
        (
            UnsentRevision::new(3),
            UnsentState::Draft {
                body: "Newer edit".to_owned(),
                not_sent: false,
                needs_placement: false,
            },
        )
    );
    session.stop(PLENTY);
}

#[test]
fn a_stored_posted_edit_check_reads_back_and_never_sends_the_mutation_again() {
    let (folders, _folder) = seeded_posted("posted-restart");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    posted_text(&folders, POSTED, EDITED, 1);
    let place = posted_place(POSTED);
    let store = Store::open(&folders.database()).unwrap();
    store
        .save_pending_comment_check(&PendingCommentCheck {
            key: UnsentKey {
                repository: gcmon(),
                place: place.clone(),
            },
            revision: UnsentRevision::new(1),
            subject: NodeId::new("I_7".to_owned()),
            account: Some(Login::new("octocat")),
            since: sent_at,
            sent_at,
            body: EDITED.to_owned(),
            close: None,
            target: PendingWriteTarget::PostedEdit {
                comment: PostedId::new(POSTED),
            },
        })
        .unwrap();
    store.close();
    let (session, changes, asked) = write_session(
        folders,
        vec![signed_in(), read_back_issue_answer(POSTED, EDITED)],
    );

    expect_posted_change(&changes);

    let read = session
        .reader()
        .issue_content(&gcmon(), 7)
        .unwrap()
        .unwrap();
    assert_eq!(read.comments[0].body, EDITED);
    let saved = saved_text(&session, &place).expect("Unsent text is saved after acceptance");
    assert_eq!(saved.revision, UnsentRevision::new(2));
    assert_eq!(saved.state, UnsentState::Empty);
    let operations = asked_operations(&asked);
    assert_eq!(
        operations,
        ["Viewer", "ReadBackIssueComment"],
        "the recovery reads the comment back and sends no mutation"
    );
    session.stop(PLENTY);
}

#[test]
fn a_stored_submitted_edit_check_reads_back_and_never_sends_the_mutation_again() {
    let (folders, _folder) = seeded_submitted("submitted-restart");
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    submitted_text(&folders, SUBMITTED, EDITED, 1);
    let place = submitted_place(SUBMITTED);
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
            target: PendingWriteTarget::SubmittedEdit {
                comment: PostedId::new(SUBMITTED),
            },
        })
        .unwrap();
    store.close();
    let (session, changes, asked) = write_session(
        folders,
        vec![signed_in(), read_back_submitted_answer(SUBMITTED, EDITED)],
    );

    expect_written_change(&changes);

    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.reviews[0].threads[0].comments[0].body, EDITED);
    let operations =
        accepted_review_operations(&session, &place, (earlier, flagged, sent_at), &asked);
    assert_eq!(
        operations
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        ["Viewer", "ReadBackSubmittedComment"],
        "the recovery reads the comment back and sends no mutation"
    );
    session.stop(PLENTY);
}

#[test]
fn a_submitted_edit_refuses_before_transport_when_the_cached_comment_is_only_pending() {
    let (folders, _folder) = seeded_pr_named(
        "submitted-pending",
        vec![],
        vec![{
            let mut line = thread_line("PRRT_pending", Submission::Pending);
            line.comments[0].posted = Some(PostedId::new(SUBMITTED));
            line.comments[0].body = ORIGINAL.to_owned();
            line
        }],
        Some("PRR_1"),
    );
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);

    let problem =
        send_submitted_edit(&session, SUBMITTED, ORIGINAL, EDITED, 1, hours_ago(2)).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "This comment is no longer submitted. Reopen the PR to see its state."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    session.stop(PLENTY);
}

#[test]
fn a_submitted_edit_answer_that_confirms_nothing_reads_the_comment_back() {
    let (folders, _folder) = seeded_submitted("submitted-unconfirmed");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    submitted_text(&folders, SUBMITTED, EDITED, 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            updated_submitted_answer("PRRC_other", EDITED),
            read_back_submitted_answer(SUBMITTED, EDITED),
        ],
    );

    send_submitted_edit(&session, SUBMITTED, ORIGINAL, EDITED, 1, sent_at).unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.reviews[0].threads[0].comments[0].body, EDITED);
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "UpdatePullRequestReviewComment",
            "ReadBackSubmittedComment"
        ],
        "one mutation, then the read-back"
    );
    session.stop(PLENTY);
}

#[test]
fn a_posted_edit_the_store_cannot_save_reports_unknown_and_keeps_its_checking_text() {
    let (folders, _folder) = seeded_posted("posted-save-failed");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    posted_text(&folders, POSTED, EDITED, 1);
    let store = Store::open(&folders.database()).unwrap();
    crate::store::testing::refuse_comment_updates(&store);
    store.close();
    let (session, changes, asked) = write_session(
        folders,
        vec![signed_in(), updated_issue_answer(POSTED, EDITED)],
    );
    let place = posted_place(POSTED);

    let problem = send_posted_edit(&session, POSTED, ORIGINAL, EDITED, 1, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
    assert_eq!(
        problem.message,
        "GitHub accepted the edit, but Tsugiki couldn't save it. Tsugiki can't write to its database"
    );
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(
        (saved.revision, saved.state),
        (
            UnsentRevision::new(1),
            UnsentState::Checking {
                body: EDITED.to_owned()
            }
        )
    );
    assert!(changes.try_recv().is_err());
    assert_eq!(asked_operations(&asked), ["Viewer", "UpdateIssueComment"]);
    session.stop(PLENTY);
}

#[test]
fn a_submitted_edit_the_store_cannot_save_reports_unknown_and_keeps_its_checking_text() {
    let (folders, _folder) = seeded_submitted("submitted-save-failed");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    submitted_text(&folders, SUBMITTED, EDITED, 1);
    let store = Store::open(&folders.database()).unwrap();
    crate::store::testing::refuse_review_writes(&store);
    store.close();
    let (session, changes, asked) = write_session(
        folders,
        vec![signed_in(), updated_submitted_answer(SUBMITTED, EDITED)],
    );
    let place = submitted_place(SUBMITTED);

    let problem =
        send_submitted_edit(&session, SUBMITTED, ORIGINAL, EDITED, 1, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
    assert!(problem.message.starts_with("GitHub accepted"));
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(
        (saved.revision, saved.state),
        (
            UnsentRevision::new(1),
            UnsentState::Checking {
                body: EDITED.to_owned()
            }
        )
    );
    assert!(changes.try_recv().is_err());
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "UpdatePullRequestReviewComment"]
    );
    session.stop(PLENTY);
}

#[test]
fn a_posted_edit_read_back_that_answers_for_another_comment_keeps_the_check() {
    let (folders, _folder) = seeded_posted("posted-readback-final");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    posted_text(&folders, POSTED, EDITED, 1);
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_issue_answer("IC_other", EDITED),
        ],
    );
    let place = posted_place(POSTED);

    let problem = send_posted_edit(&session, POSTED, ORIGINAL, EDITED, 1, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(problem.message, "GitHub returned another comment.");
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Checking {
            body: EDITED.to_owned()
        }
    );
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "UpdateIssueComment", "ReadBackIssueComment"]
    );
    session.stop(PLENTY);
}

#[test]
fn a_posted_edit_read_back_that_fails_transiently_keeps_the_check() {
    let (folders, _folder) = seeded_posted("posted-readback-transient");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    posted_text(&folders, POSTED, EDITED, 1);
    let place = posted_place(POSTED);
    let RefusedReadBackWrite {
        session,
        asked,
        waiting,
        changes: _changes,
        send,
    } = refused_read_back_write(folders, move |fetching, checking| {
        fetching.edit_posted_comment(
            (gcmon(), 7),
            (
                PostedId::new(POSTED),
                ORIGINAL.to_owned(),
                EDITED.to_owned(),
                UnsentRevision::new(1),
                sent_at,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    waiting
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();

    let mut operations = Vec::new();
    while !operations
        .iter()
        .any(|operation: &String| operation == "ReadBackIssueComment")
    {
        let (operation, _) = asked
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        operations.push(operation);
    }
    assert_eq!(
        operations,
        ["Viewer", "UpdateIssueComment", "ReadBackIssueComment"]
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
fn a_submitted_edit_read_back_that_answers_for_another_comment_keeps_the_check() {
    let (folders, _folder) = seeded_submitted("submitted-readback-final");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    submitted_text(&folders, SUBMITTED, EDITED, 1);
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_submitted_answer("PRRC_other", EDITED),
        ],
    );
    let place = submitted_place(SUBMITTED);

    let problem =
        send_submitted_edit(&session, SUBMITTED, ORIGINAL, EDITED, 1, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(problem.message, "GitHub returned another review comment.");
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Checking {
            body: EDITED.to_owned()
        }
    );
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "UpdatePullRequestReviewComment",
            "ReadBackSubmittedComment"
        ]
    );
    session.stop(PLENTY);
}

#[test]
fn a_submitted_edit_read_back_that_fails_transiently_keeps_the_check() {
    let (folders, _folder) = seeded_submitted("submitted-readback-transient");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    submitted_text(&folders, SUBMITTED, EDITED, 1);
    let place = submitted_place(SUBMITTED);
    let RefusedReadBackWrite {
        session,
        asked,
        waiting,
        changes: _changes,
        send,
    } = refused_read_back_write(folders, move |fetching, checking| {
        fetching.edit_submitted_comment(
            (gcmon(), 8),
            (
                PostedId::new(SUBMITTED),
                ORIGINAL.to_owned(),
                EDITED.to_owned(),
                UnsentRevision::new(1),
                sent_at,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    waiting
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();

    let mut operations = Vec::new();
    while !operations
        .iter()
        .any(|operation: &String| operation == "ReadBackSubmittedComment")
    {
        let (operation, _) = asked
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        operations.push(operation);
    }
    assert_eq!(
        operations,
        [
            "Viewer",
            "UpdatePullRequestReviewComment",
            "ReadBackSubmittedComment"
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
fn a_posted_edit_read_back_the_store_cannot_save_keeps_the_checking_text() {
    let (folders, _folder) = seeded_posted("posted-readback-save-failed");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    posted_text(&folders, POSTED, EDITED, 1);
    let store = Store::open(&folders.database()).unwrap();
    crate::store::testing::refuse_comment_updates(&store);
    store.close();
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_issue_answer(POSTED, EDITED),
        ],
    );
    let place = posted_place(POSTED);

    let problem = send_posted_edit(&session, POSTED, ORIGINAL, EDITED, 1, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
    assert!(
        problem.message.starts_with("GitHub accepted the edit"),
        "{}",
        problem.message
    );
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Checking {
            body: EDITED.to_owned()
        }
    );
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "UpdateIssueComment", "ReadBackIssueComment"]
    );
    session.stop(PLENTY);
}

#[test]
fn a_not_found_posted_edit_reads_the_item_again_and_keeps_the_unsent_text() {
    let (folders, _folder) = seeded_posted("posted-not-found");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    posted_text(&folders, POSTED, EDITED, 1);
    let gone = || {
        erring(
            json!({ "updateIssueComment": { "issueComment": Value::Null } }),
            ("NOT_FOUND", "Could not find issueComment"),
            json!(["updateIssueComment", "issueComment"]),
        )
    };
    let (session, changes, asked) =
        write_session(folders, vec![signed_in(), gone(), issue_content_reply()]);
    let place = posted_place(POSTED);

    let problem = send_posted_edit(&session, POSTED, ORIGINAL, EDITED, 1, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NotFound);
    assert_eq!(
        problem.message,
        "This comment is no longer in the Conversation. Your edit was not saved."
    );
    expect_posted_change(&changes);
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(
        (saved.revision, saved.state),
        (
            UnsentRevision::new(1),
            UnsentState::Draft {
                body: EDITED.to_owned(),
                not_sent: false,
                needs_placement: false,
            }
        ),
        "the edit stays editable"
    );
    let operations = asked_operations(&asked);
    assert_eq!(
        operations,
        ["Viewer", "UpdateIssueComment", "FetchIssueContent"],
        "the item is read again"
    );
    session.stop(PLENTY);
}

#[test]
fn a_not_found_posted_edit_on_a_pr_conversation_reads_the_pr_again_and_keeps_the_unsent_text() {
    let (folders, _folder) =
        seeded_pr_posted("pr-posted-not-found", posted_comment(POSTED, ORIGINAL));
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    posted_text(&folders, POSTED, EDITED, 1);
    let gone = || {
        erring(
            json!({ "updateIssueComment": { "issueComment": Value::Null } }),
            ("NOT_FOUND", "Could not find issueComment"),
            json!(["updateIssueComment", "issueComment"]),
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
    let place = posted_place(POSTED);

    let problem = send_pr_posted_edit(&session, POSTED, ORIGINAL, EDITED, 1, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NotFound);
    assert_eq!(
        problem.message,
        "This comment is no longer in the Conversation. Your edit was not saved."
    );
    expect_written_change(&changes);
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(
        (saved.revision, saved.state),
        (
            UnsentRevision::new(1),
            UnsentState::Draft {
                body: EDITED.to_owned(),
                not_sent: false,
                needs_placement: false,
            }
        ),
        "the edit stays editable"
    );
    let operations = asked_operations(&asked);
    assert_eq!(
        operations,
        ["Viewer", "UpdateIssueComment", "FetchPullRequestContent"],
        "the PR is read again as a PR, with no issue read in between"
    );
    session.stop(PLENTY);
}

#[test]
fn a_posted_edit_on_a_pr_conversation_read_back_as_gone_reads_the_pr_again() {
    let (folders, _folder) =
        seeded_pr_posted("pr-posted-readback-gone", posted_comment(POSTED, ORIGINAL));
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    posted_text(&folders, POSTED, EDITED, 1);
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            answer(json!({ "node": Value::Null }), RATE_LIMIT),
            pull_request_answer(pr_content(&json!({})), RATE_LIMIT),
        ],
    );
    let place = posted_place(POSTED);

    let problem = send_pr_posted_edit(&session, POSTED, ORIGINAL, EDITED, 1, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(
        problem.message,
        "This comment is no longer in the Conversation. Your edit was not saved."
    );
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(
        (saved.revision, saved.state),
        (
            UnsentRevision::new(1),
            UnsentState::Draft {
                body: EDITED.to_owned(),
                not_sent: true,
                needs_placement: false,
            }
        ),
        "the edit stays available, marked not sent"
    );
    let mut operations = Vec::new();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    for (operation, _) in crate::deadline::received_until(&asked, until) {
        let done = operation == "FetchPullRequestContent";
        operations.push(operation);
        if done {
            break;
        }
    }
    assert_eq!(
        operations,
        [
            "Viewer",
            "UpdateIssueComment",
            "ReadBackIssueComment",
            "FetchPullRequestContent"
        ],
        "the PR is read again as a PR, with no issue read in between"
    );
    session.stop(PLENTY);
}

#[test]
fn a_not_found_submitted_edit_reads_the_pr_again_and_keeps_the_unsent_text() {
    let (folders, _folder) = seeded_submitted("submitted-not-found");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    submitted_text(&folders, SUBMITTED, EDITED, 1);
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
    let place = submitted_place(SUBMITTED);

    let problem =
        send_submitted_edit(&session, SUBMITTED, ORIGINAL, EDITED, 1, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NotFound);
    assert_eq!(
        problem.message,
        "This comment is no longer in the PR. Your edit was not saved."
    );
    expect_written_change(&changes);
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(
        (saved.revision, saved.state),
        (
            UnsentRevision::new(1),
            UnsentState::Draft {
                body: EDITED.to_owned(),
                not_sent: false,
                needs_placement: false,
            }
        ),
        "the edit stays editable"
    );
    let operations = asked_operations(&asked);
    assert_eq!(
        operations,
        [
            "Viewer",
            "UpdatePullRequestReviewComment",
            "FetchPullRequestContent"
        ],
        "the PR is read again"
    );
    session.stop(PLENTY);
}

#[test]
fn a_refused_posted_edit_keeps_the_unsent_text_editable() {
    let (folders, _folder) = seeded_posted("posted-refused");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    posted_text(&folders, POSTED, EDITED, 1);
    let (session, _changes, asked) =
        write_session(folders, vec![signed_in(), replied(403, "Forbidden")]);
    let place = posted_place(POSTED);

    let problem = send_posted_edit(&session, POSTED, ORIGINAL, EDITED, 1, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(
        (saved.revision, saved.state),
        (
            UnsentRevision::new(1),
            UnsentState::Draft {
                body: EDITED.to_owned(),
                not_sent: false,
                needs_placement: false,
            }
        ),
        "the edit stays editable"
    );
    assert_eq!(asked_operations(&asked), ["Viewer", "UpdateIssueComment"]);
    session.stop(PLENTY);
}

#[test]
fn a_refused_submitted_edit_keeps_the_unsent_text_editable() {
    let (folders, _folder) = seeded_submitted("submitted-refused");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    submitted_text(&folders, SUBMITTED, EDITED, 1);
    let (session, _changes, asked) =
        write_session(folders, vec![signed_in(), replied(403, "Forbidden")]);
    let place = submitted_place(SUBMITTED);

    let problem =
        send_submitted_edit(&session, SUBMITTED, ORIGINAL, EDITED, 1, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(
        (saved.revision, saved.state),
        (
            UnsentRevision::new(1),
            UnsentState::Draft {
                body: EDITED.to_owned(),
                not_sent: false,
                needs_placement: false,
            }
        ),
        "the edit stays editable"
    );
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "UpdatePullRequestReviewComment"]
    );
    session.stop(PLENTY);
}

#[test]
fn a_second_posted_edit_of_one_comment_while_its_check_is_stalled_is_unknown() {
    let (folders, _folder) = seeded_posted("posted-stalled-duplicate");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    posted_text(&folders, POSTED, EDITED, 1);
    let stalled = stalled_write(folders, move |fetching, checking| {
        fetching.edit_posted_comment(
            (gcmon(), 7),
            (
                PostedId::new(POSTED),
                ORIGINAL.to_owned(),
                EDITED.to_owned(),
                UnsentRevision::new(1),
                sent_at,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });

    stalled
        .waiting
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    assert!(!stalled.send.is_finished());
    let duplicate = send_posted_edit(&stalled.session, POSTED, ORIGINAL, EDITED, 1, sent_at);
    assert_eq!(duplicate.unwrap_err().kind, ErrorKind::WriteOutcomeUnknown);
    stalled.session.stop(PLENTY);
    assert_eq!(
        stalled.send.join().unwrap().unwrap_err().kind,
        ErrorKind::WriteOutcomeUnknown
    );
}

#[test]
fn a_second_submitted_edit_of_one_comment_while_its_check_is_stalled_is_unknown() {
    let (folders, _folder) = seeded_submitted("submitted-stalled-duplicate");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    submitted_text(&folders, SUBMITTED, EDITED, 1);
    let stalled = stalled_write(folders, move |fetching, checking| {
        fetching.edit_submitted_comment(
            (gcmon(), 8),
            (
                PostedId::new(SUBMITTED),
                ORIGINAL.to_owned(),
                EDITED.to_owned(),
                UnsentRevision::new(1),
                sent_at,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });

    stalled
        .waiting
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    assert!(!stalled.send.is_finished());
    let duplicate = send_submitted_edit(&stalled.session, SUBMITTED, ORIGINAL, EDITED, 1, sent_at);
    assert_eq!(duplicate.unwrap_err().kind, ErrorKind::WriteOutcomeUnknown);
    stalled.session.stop(PLENTY);
    assert_eq!(
        stalled.send.join().unwrap().unwrap_err().kind,
        ErrorKind::WriteOutcomeUnknown
    );
}

#[test]
fn a_posted_edit_without_a_token_reports_why_nothing_was_sent() {
    let (folders, _folder) = seeded_posted("posted-no-token");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    posted_text(&folders, POSTED, EDITED, 1);
    let (session, _changes, asked) = no_token_session(folders);

    let problem = send_posted_edit(&session, POSTED, ORIGINAL, EDITED, 1, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NoToken);
    assert_eq!(
        problem.message,
        "Tsugiki needs a GitHub token to edit a comment."
    );
    assert!(asked.try_recv().is_err());
    session.stop(PLENTY);
}

#[test]
fn a_submitted_edit_without_a_token_reports_why_nothing_was_sent() {
    let (folders, _folder) = seeded_submitted("submitted-no-token");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    submitted_text(&folders, SUBMITTED, EDITED, 1);
    let (session, _changes, asked) = no_token_session(folders);

    let problem =
        send_submitted_edit(&session, SUBMITTED, ORIGINAL, EDITED, 1, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NoToken);
    assert_eq!(
        problem.message,
        "Tsugiki needs a GitHub token to edit a comment."
    );
    assert!(asked.try_recv().is_err());
    session.stop(PLENTY);
}
