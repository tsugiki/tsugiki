//! Comment now (#419): a line, range or reply sent at once with no Pending review open, its saved
//! Review, its refusals, and the read-back of a send whose outcome was lost.

use super::comment::start_watched;
use super::review_thread::{
    accepted_review_operations, assert_locked, candidate_comment, draft_new_thread, draft_reply,
    new_thread_place, read_back_replies, reply_place, saved_text, seeded_pr, seeded_pr_named,
    send_new_thread_in, send_reply_in, submitted_review, thread_line, written_operations,
};
use super::submit::{
    gone_review_answer, read_back_review_answer_for, request_octocat_facts, store_facts,
    submitted_pr_node,
};
use super::*;
use crate::facts::pull_request_content::{Review, ReviewId, SendMode, Submission, ThreadId};
use crate::facts::pull_requests::NodeId;
use crate::facts::unsent::{PendingWriteTarget, UnsentKey, UnsentRevision, UnsentState};
use crate::github::testing::{
    RATE_LIMIT, answer, pr_content, pull_request_answer, reply_ok, written_comment,
};
use crate::github::{Reply, Unreachable};

const WAIT: Duration = Duration::from_secs(5);

const HEAD: &str = "1111111111111111111111111111111111111111";
const RETURNED_HEAD_LIKE: &str = "2222222222222222222222222222222222222222";
const COMMENT_NOW_REVIEW: &str = "PRR_comment_now";
const PATH: &str = "Lib/ast.py";
const THREAD: &str = "PRRT_existing";

fn head_sha() -> CommitSha {
    CommitSha::parse(HEAD).unwrap()
}

/// The PR's facts as the Comment now answer gave them: gcmon naming #8, the page now at
/// `RETURNED_HEAD_LIKE`, and octocat's review no longer requested.
fn commented_pr_node() -> Value {
    submitted_pr_node("COMMENTED", "APPROVED")
}

/// GitHub's answer to the Comment now mutation: a submitted COMMENTED Review whose one comment
/// sits at `line`, with `start_line` its range start when a range was sent.
fn commented_answer(line: u32, start_line: Option<u32>, body: &str) -> Result<Reply, Unreachable> {
    let mut comment = written_comment("91", COMMENT_NOW_REVIEW, "COMMENTED", body);
    // The mutation's answer selects `body` itself, which `written_comment` leaves to its default.
    comment["body"] = json!(body);
    comment["path"] = json!(PATH);
    comment["line"] = json!(line);
    comment["originalLine"] = json!(line);
    comment["startLine"] = json!(start_line);
    comment["originalStartLine"] = json!(start_line);
    comment["subjectType"] = json!("LINE");
    answer(
        json!({ "addPullRequestReview": { "pullRequestReview": {
            "id": COMMENT_NOW_REVIEW,
            "author": { "login": "octocat" },
            "fullDatabaseId": "78",
            "state": "COMMENTED",
            "submittedAt": "2026-11-04T10:00:00Z",
            "comments": { "nodes": [comment] },
            "pullRequest": commented_pr_node(),
        } } }),
        RATE_LIMIT,
    )
}

/// The queued read's answer after a Comment now: the thread now under its submitted Review.
fn commented_content() -> Result<Reply, Unreachable> {
    let thread = crate::github::testing::written_thread(crate::github::testing::WrittenThread {
        id: THREAD,
        review: COMMENT_NOW_REVIEW,
        review_state: "COMMENTED",
        head: RETURNED_HEAD_LIKE,
        subject: json!({
            "path": PATH,
            "line": 12,
            "originalLine": 12,
            "diffSide": "RIGHT",
            "subjectType": "LINE",
        }),
    });
    pull_request_answer(
        pr_content(&json!({
            "headRefOid": RETURNED_HEAD_LIKE,
            "reviews": { "totalCount": 1, "nodes": [{
                "id": COMMENT_NOW_REVIEW,
                "fullDatabaseId": "78",
                "author": { "login": "octocat" },
                "state": "COMMENTED",
                "submittedAt": "2026-11-04T10:00:00Z",
                "bodyHTML": "",
                "isMinimized": false,
                "minimizedReason": null,
                "commit": { "oid": RETURNED_HEAD_LIKE },
            }] },
            "reviewThreads": { "nodes": [thread] },
        })),
        RATE_LIMIT,
    )
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_comment_now_line_posts_once_and_saves_its_review() {
    let (folders, _folder) = seeded_pr("comment-now-line", vec![], vec![]);
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    request_octocat_facts(&folders);
    let target = crate::facts::pull_request_content::NewThreadTarget::Line {
        path: PATH.to_owned(),
        side: crate::facts::pull_request_content::Side::Right,
        line: 12,
        start: None,
        head: head_sha(),
    };
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            commented_answer(12, None, "Looks good"),
            commented_content(),
        ],
    );

    send_new_thread_in(
        &session,
        &target,
        ("Looks good", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap();

    expect_written_change(&changes);
    assert_eq!(changes.recv_timeout(WAIT).unwrap().items, vec![8]);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert!(read.pending.is_empty(), "nothing is left pending");
    assert!(read.pending_review_id.is_none());
    assert_eq!(read.reviews.len(), 1);
    assert_eq!(read.reviews[0].state, ReviewState::Commented);
    assert_eq!(
        read.reviews[0].threads[0].comments[0].submission,
        Submission::Submitted
    );
    let facts = store_facts(&session);
    assert_eq!(facts.review_requests.len(), 0);
    assert_eq!(
        facts.latest_reviews,
        vec![crate::facts::pull_requests::LatestReview {
            author: Login::new("octocat"),
            state: ReviewState::Commented,
        }]
    );
    assert_eq!(
        facts.review_decision,
        Some(crate::facts::pull_requests::ReviewDecision::Approved)
    );
    let asked = accepted_review_operations(&session, &place, (earlier, flagged, sent_at), &asked);
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        ["Viewer", "AddPullRequestReview", "FetchPullRequestContent"],
        "one read of the PR follows the sent Comment now"
    );
    assert_eq!(
        asked[1].1,
        json!({ "input": {
            "pullRequestId": "PR_8",
            "commitOID": HEAD,
            "event": "COMMENT",
            "threads": [{
                "path": PATH,
                "body": "Looks good",
                "line": 12,
                "side": "RIGHT",
            }],
        } })
    );
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_comment_now_range_posts_once_and_saves_its_review() {
    let (folders, _folder) = seeded_pr("comment-now-range", vec![], vec![]);
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let target = crate::facts::pull_request_content::NewThreadTarget::Line {
        path: PATH.to_owned(),
        side: crate::facts::pull_request_content::Side::Right,
        line: 12,
        start: Some(crate::facts::pull_request_content::NewThreadStart {
            side: crate::facts::pull_request_content::Side::Left,
            line: 10,
        }),
        head: head_sha(),
    };
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            commented_answer(12, Some(10), "Looks good"),
            commented_content(),
        ],
    );

    send_new_thread_in(
        &session,
        &target,
        ("Looks good", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert!(read.pending.is_empty(), "nothing is left pending");
    assert_eq!(read.reviews.len(), 1);
    assert_eq!(read.reviews[0].state, ReviewState::Commented);
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(2));
    assert_eq!(saved.state, UnsentState::Empty);
    let asked = written_operations(&asked);
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        ["Viewer", "AddPullRequestReview", "FetchPullRequestContent"]
    );
    assert_eq!(
        asked[1].1,
        json!({ "input": {
            "pullRequestId": "PR_8",
            "commitOID": HEAD,
            "event": "COMMENT",
            "threads": [{
                "path": PATH,
                "body": "Looks good",
                "line": 12,
                "side": "RIGHT",
                "startLine": 10,
                "startSide": "LEFT",
            }],
        } })
    );
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_comment_now_reply_posts_once_with_no_review_named() {
    let (folders, _folder) = seeded_pr(
        "comment-now-reply",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let mut reply = written_comment("94", "PRR_submitted", "COMMENTED", "Thanks");
    reply["pullRequest"] = json!({ "headRefOid": RETURNED_HEAD_LIKE });
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            answer(
                json!({ "addPullRequestReviewThreadReply": { "comment": reply } }),
                RATE_LIMIT,
            ),
        ],
    );

    send_reply_in(
        &session,
        THREAD,
        ("Thanks", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap();

    expect_written_change(&changes);
    assert!(changes.try_recv().is_err(), "one change is published");
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.head, CommitSha::parse(RETURNED_HEAD_LIKE));
    assert!(read.pending_review_id.is_none());
    assert_eq!(read.reviews.len(), 1);
    let thread = &read.reviews[0].threads[0];
    assert_eq!(
        thread
            .comments
            .iter()
            .map(|comment| comment.submission)
            .collect::<Vec<_>>(),
        [Submission::Submitted, Submission::Submitted]
    );
    let asked = accepted_review_operations(&session, &place, (earlier, flagged, sent_at), &asked);
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        ["Viewer", "AddPullRequestReviewThreadReply"]
    );
    assert_eq!(
        asked[1].1,
        json!({ "input": {
            "pullRequestReviewThreadId": THREAD,
            "body": "Thanks",
        } })
    );
    session.stop(PLENTY);
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
fn a_comment_now_reply_into_a_pending_review_is_saved_and_said_so() {
    let (folders, _folder) = seeded_pr(
        "comment-now-reply-pending",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let mut reply = written_comment("95", "PRR_opened", "PENDING", "Thanks");
    reply["pullRequest"] = json!({ "headRefOid": RETURNED_HEAD_LIKE });
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            answer(
                json!({ "addPullRequestReviewThreadReply": { "comment": reply } }),
                RATE_LIMIT,
            ),
        ],
    );

    let problem = send_reply_in(
        &session,
        THREAD,
        ("Thanks", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "Your reply went into your Pending review. Submit it from the review bar when you're \
         ready."
    );
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some("PRR_opened")
    );
    let thread = &read.reviews[0].threads[0];
    assert_eq!(
        thread.comments[1].submission,
        Submission::Pending,
        "the reply stands in the Pending review for the user to submit"
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(sent_at), false, Some(earlier), Some(flagged))
    );
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Empty
    );
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "AddPullRequestReviewThreadReply"]
    );
    assert!(
        changes.try_recv().is_ok(),
        "the saved reply still publishes"
    );
    session.stop(PLENTY);
}

#[test]
fn a_comment_now_with_a_pending_review_sends_nothing_and_keeps_its_text() {
    let (folders, _folder) = seeded_pr_named(
        "comment-now-blocked",
        vec![],
        vec![thread_line("PRRT_draft", Submission::Pending)],
        Some("PRR_pending"),
    );
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let target = crate::facts::pull_request_content::NewThreadTarget::Line {
        path: PATH.to_owned(),
        side: crate::facts::pull_request_content::Side::Right,
        line: 12,
        start: None,
        head: head_sha(),
    };
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let (session, changes, asked) = write_session(folders, vec![signed_in()]);

    let problem = send_new_thread_in(
        &session,
        &target,
        ("Looks good", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "You now have a Pending review on GitHub. Add this comment to that review."
    );
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(1));
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: "Looks good".to_owned(),
            not_sent: false,
        }
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    assert!(
        changes.try_recv().is_ok(),
        "the Pending review is announced so the composer refreshes"
    );
    session.stop(PLENTY);
}

#[test]
fn a_comment_now_whole_file_comment_needs_a_pending_review() {
    let (folders, _folder) = seeded_pr("comment-now-file", vec![], vec![]);
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let target = crate::facts::pull_request_content::NewThreadTarget::File {
        path: PATH.to_owned(),
    };
    draft_new_thread(&folders, &target, "Looks good", 1);
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);

    let problem = send_new_thread_in(
        &session,
        &target,
        ("Looks good", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(
        problem.message,
        "A whole-file comment needs a Pending review."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    session.stop(PLENTY);
}

#[test]
fn a_null_comment_now_answer_reads_back_instead_of_refusing() {
    let (folders, _folder) = seeded_pr("comment-now-null", vec![], vec![]);
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let target = crate::facts::pull_request_content::NewThreadTarget::Line {
        path: PATH.to_owned(),
        side: crate::facts::pull_request_content::Side::Right,
        line: 12,
        start: None,
        head: head_sha(),
    };
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            answer(
                json!({ "addPullRequestReview": { "pullRequestReview": null } }),
                RATE_LIMIT,
            ),
            crate::github::testing::read_back_threads_page(&[], None),
        ],
    );

    let problem = send_new_thread_in(
        &session,
        &target,
        ("Looks good", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(problem.message, "Not sent");
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(1));
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: "Looks good".to_owned(),
            not_sent: true,
        }
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "AddPullRequestReview", "ReadBackCommentedThread"]
    );
    session.stop(PLENTY);
}

/// What a read-back candidate comment says and sits in: its body, author, creation time and Review.
struct CandidateComment<'a> {
    body: &'a str,
    author: &'a str,
    created_at: OffsetDateTime,
    review: &'a str,
    review_database: &'a str,
}

/// A read-back candidate comment in a submitted Review, with the database ID GitHub gave it.
fn commented_candidate(id: &str, comment: CandidateComment<'_>) -> Value {
    let CandidateComment {
        body,
        author,
        created_at,
        review,
        review_database,
    } = comment;
    json!({
        "fullDatabaseId": id,
        "state": "SUBMITTED",
        "pullRequestReview": {
            "id": review,
            "fullDatabaseId": review_database,
            "state": "COMMENTED",
        },
        "author": { "login": author },
        "createdAt": created_at.format(&time::format_description::well_known::Rfc3339).unwrap(),
        "body": body,
        "bodyHTML": format!("<p>{body}</p>"),
        "bodyText": body,
        "isMinimized": false,
        "minimizedReason": null,
        "diffHunk": "",
        "viewerDidAuthor": author == "octocat",
    })
}

/// A read-back thread candidate at the single-line target's place, in Review `review`.
fn commented_thread_candidate(id: &str, comment: Value, review: &str) -> Value {
    json!({
        "id": id,
        "isResolved": false,
        "viewerCanResolve": false,
        "viewerCanUnresolve": false,
        "isOutdated": false,
        "path": PATH,
        "line": 12,
        "originalLine": 12,
        "startLine": null,
        "originalStartLine": null,
        "diffSide": "RIGHT",
        "startDiffSide": null,
        "subjectType": "LINE",
        "pullRequest": { "headRefOid": RETURNED_HEAD_LIKE },
        "comments": { "totalCount": 1, "nodes": [comment] },
        "pullRequestReview": { "id": review },
    })
}

fn after_send() -> OffsetDateTime {
    OffsetDateTime::now_utc() + time::Duration::seconds(5)
}

fn read_back_pr_answer() -> Result<Reply, Unreachable> {
    pull_request_answer(
        pr_content(&json!({
            "headRefOid": RETURNED_HEAD_LIKE,
            "reviews": { "totalCount": 1, "nodes": [{
                "id": COMMENT_NOW_REVIEW,
                "fullDatabaseId": "78",
                "author": { "login": "octocat" },
                "state": "COMMENTED",
                "submittedAt": "2026-11-04T10:00:00Z",
                "bodyHTML": "",
                "isMinimized": false,
                "minimizedReason": null,
                "commit": { "oid": RETURNED_HEAD_LIKE },
            }] },
        })),
        RATE_LIMIT,
    )
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_lost_comment_now_reply_is_read_back_and_saved_without_sending_again() {
    let (folders, _folder) = seeded_pr("comment-now-line-lost", vec![], vec![]);
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    request_octocat_facts(&folders);
    let target = crate::facts::pull_request_content::NewThreadTarget::Line {
        path: PATH.to_owned(),
        side: crate::facts::pull_request_content::Side::Right,
        line: 12,
        start: None,
        head: head_sha(),
    };
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let candidate = commented_thread_candidate(
        "PRRT_recovered",
        commented_candidate(
            "71",
            CandidateComment {
                body: "Looks good",
                author: "octocat",
                created_at: after_send(),
                review: COMMENT_NOW_REVIEW,
                review_database: "78",
            },
        ),
        COMMENT_NOW_REVIEW,
    );
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            crate::github::testing::read_back_threads_page(&[candidate], None),
            read_back_review_answer_for(COMMENT_NOW_REVIEW, "COMMENTED"),
            read_back_pr_answer(),
            commented_content(),
        ],
    );

    send_new_thread_in(
        &session,
        &target,
        ("Looks good", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert!(read.pending.is_empty(), "nothing is left pending");
    assert_eq!(read.reviews.len(), 1);
    assert_eq!(read.reviews[0].state, ReviewState::Commented);
    assert_eq!(
        read.reviews[0].threads[0].id,
        crate::facts::pull_request_content::ThreadId::new("PRRT_recovered")
    );
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(2));
    assert_eq!(saved.state, UnsentState::Empty);
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(sent_at), false, Some(earlier), Some(flagged))
    );
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "AddPullRequestReview",
            "ReadBackCommentedThread",
            "ReadBackReview",
            "FetchPullRequestContent",
            "FetchPullRequestContent"
        ]
    );
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_lost_comment_now_whose_confirmed_save_fails_reports_the_failed_save_and_keeps_the_text() {
    let (folders, _folder) = seeded_pr("comment-now-save-fails", vec![], vec![]);
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    request_octocat_facts(&folders);
    let target = crate::facts::pull_request_content::NewThreadTarget::Line {
        path: PATH.to_owned(),
        side: crate::facts::pull_request_content::Side::Right,
        line: 12,
        start: None,
        head: head_sha(),
    };
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let candidate = commented_thread_candidate(
        "PRRT_recovered",
        commented_candidate(
            "71",
            CandidateComment {
                body: "Looks good",
                author: "octocat",
                created_at: after_send(),
                review: COMMENT_NOW_REVIEW,
                review_database: "78",
            },
        ),
        COMMENT_NOW_REVIEW,
    );
    let (session, _changes, asked) = write_session_refusing_review_writes(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            crate::github::testing::read_back_threads_page(&[candidate], None),
            read_back_review_answer_for(COMMENT_NOW_REVIEW, "COMMENTED"),
            read_back_pr_answer(),
        ],
    );

    let problem = send_new_thread_in(
        &session,
        &target,
        ("Looks good", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
    assert!(
        problem
            .message
            .starts_with("GitHub accepted the review comment, but Tsugiki couldn't save it."),
        "the failed save is named: {}",
        problem.message
    );
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(1));
    assert_eq!(
        saved.state,
        UnsentState::Checking {
            body: "Looks good".to_owned(),
        },
        "the failed save leaves the check locked, ready to resume"
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "AddPullRequestReview",
            "ReadBackCommentedThread",
            "ReadBackReview",
            "FetchPullRequestContent"
        ]
    );
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_lost_comment_now_whose_found_review_read_fails_keeps_the_check_for_the_next_try() {
    let (folders, _folder) = seeded_pr("comment-now-found-review-fails", vec![], vec![]);
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    request_octocat_facts(&folders);
    let target = crate::facts::pull_request_content::NewThreadTarget::Line {
        path: PATH.to_owned(),
        side: crate::facts::pull_request_content::Side::Right,
        line: 12,
        start: None,
        head: head_sha(),
    };
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let candidate = commented_thread_candidate(
        "PRRT_recovered",
        commented_candidate(
            "71",
            CandidateComment {
                body: "Looks good",
                author: "octocat",
                created_at: after_send(),
                review: COMMENT_NOW_REVIEW,
                review_database: "78",
            },
        ),
        COMMENT_NOW_REVIEW,
    );
    // The found-review read fails transiently once: the confirmed settlement's
    // `?` ends the check with that failure, the queue keeps the Sending record
    // locked for the next try, and the send still reports only that its
    // outcome was lost. The session is stopped on the checking callback, as a
    // stalled read-back is, before the retry can ask anything more.
    let kept = folders.clone();
    let (session1, _changes1, asked1) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            crate::github::testing::read_back_threads_page(
                &[commented_thread_candidate(
                    "PRRT_recovered",
                    commented_candidate(
                        "71",
                        CandidateComment {
                            body: "Looks good",
                            author: "octocat",
                            created_at: after_send(),
                            review: COMMENT_NOW_REVIEW,
                            review_database: "78",
                        },
                    ),
                    COMMENT_NOW_REVIEW,
                )],
                None,
            ),
            replied(503, "Unavailable"),
        ],
    );
    let fetching1 = session1.fetching();
    let (checking, waiting) = mpsc::channel();
    let sending = std::thread::spawn(move || {
        fetching1.send_review_thread(
            (gcmon(), 8),
            (
                target,
                "Looks good".to_owned(),
                UnsentRevision::new(1),
                SendMode::CommentNow,
                sent_at,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    waiting.recv_timeout(WAIT).unwrap();

    assert_eq!(
        saved_text(&session1, &place).unwrap().state,
        UnsentState::Checking {
            body: "Looks good".to_owned(),
        },
        "the failed found-review read leaves the comment locked in Checking"
    );
    assert_eq!(
        asked_operations(&asked1),
        [
            "Viewer",
            "AddPullRequestReview",
            "ReadBackCommentedThread",
            "ReadBackReview"
        ]
    );
    session1.stop(PLENTY);
    assert_eq!(
        sending.join().unwrap().unwrap_err().kind,
        ErrorKind::WriteOutcomeUnknown
    );

    assert_sending_record_kept(&kept);
    let (session, changed, asked) = start_watched(
        kept,
        vec![
            signed_in(),
            crate::github::testing::read_back_threads_page(&[candidate], None),
            read_back_review_answer_for(COMMENT_NOW_REVIEW, "COMMENTED"),
            read_back_pr_answer(),
            commented_content(),
        ],
    );
    assert_locked(&session, &place, "Looks good", 1);
    session.fetching().refresh();
    assert_eq!(changed.recv_timeout(WAIT).unwrap().items, vec![8]);
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(
        saved.state,
        UnsentState::Empty,
        "the resumed read-back confirms and saves the recovered thread"
    );
    assert_eq!(
        asked_operations(&asked),
        [
            "ReadBackCommentedThread",
            "ReadBackReview",
            "FetchPullRequestContent"
        ],
        "the restart resumes the locked check without sending again"
    );
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_lost_comment_now_whose_pr_read_after_the_found_review_fails_keeps_the_check_for_the_next_try()
{
    let (folders, _folder) = seeded_pr("comment-now-pr-read-fails", vec![], vec![]);
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    request_octocat_facts(&folders);
    let target = crate::facts::pull_request_content::NewThreadTarget::Line {
        path: PATH.to_owned(),
        side: crate::facts::pull_request_content::Side::Right,
        line: 12,
        start: None,
        head: head_sha(),
    };
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let kept = folders.clone();
    // The thread is found and its Review reads back confirmed, then the PR read
    // behind the settlement fails transiently: the settlement's `?` ends the
    // check with that failure, and the queue keeps the Sending record locked.
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            crate::github::testing::read_back_threads_page(
                &[commented_thread_candidate(
                    "PRRT_recovered",
                    commented_candidate(
                        "71",
                        CandidateComment {
                            body: "Looks good",
                            author: "octocat",
                            created_at: after_send(),
                            review: COMMENT_NOW_REVIEW,
                            review_database: "78",
                        },
                    ),
                    COMMENT_NOW_REVIEW,
                )],
                None,
            ),
            read_back_review_answer_for(COMMENT_NOW_REVIEW, "COMMENTED"),
            replied(503, "Unavailable"),
        ],
    );
    let fetching = session.fetching();
    let (checking, waiting) = mpsc::channel();
    let sending = std::thread::spawn(move || {
        fetching.send_review_thread(
            (gcmon(), 8),
            (
                target,
                "Looks good".to_owned(),
                UnsentRevision::new(1),
                SendMode::CommentNow,
                sent_at,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    waiting.recv_timeout(WAIT).unwrap();

    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Checking {
            body: "Looks good".to_owned(),
        },
        "the failed PR read leaves the comment locked in Checking"
    );
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "AddPullRequestReview",
            "ReadBackCommentedThread",
            "ReadBackReview",
            "FetchPullRequestContent"
        ]
    );
    session.stop(PLENTY);
    assert_eq!(
        sending.join().unwrap().unwrap_err().kind,
        ErrorKind::WriteOutcomeUnknown
    );

    // The Sending record still stands, so a restart resumes the check.
    assert_sending_record_kept(&kept);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_lost_comment_now_does_not_match_an_older_comment() {
    let prior = Review {
        id: Some(ReviewId::new(77)),
        author: Some(Login::new("octocat")),
        state: ReviewState::Commented,
        commit: None,
        submitted_at: hours_ago(2),
        body_html: String::new(),
        hidden: None,
        threads: vec![],
    };
    let (folders, _folder) = seeded_pr("comment-now-line-older", vec![prior], vec![]);
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let target = crate::facts::pull_request_content::NewThreadTarget::Line {
        path: PATH.to_owned(),
        side: crate::facts::pull_request_content::Side::Right,
        line: 12,
        start: None,
        head: head_sha(),
    };
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    // The only match sits in the baseline Review itself: an older send, not this one.
    let candidate = commented_thread_candidate(
        "PRRT_older",
        commented_candidate(
            "70",
            CandidateComment {
                body: "Looks good",
                author: "octocat",
                created_at: after_send(),
                review: "PRR_prior",
                review_database: "77",
            },
        ),
        "PRR_prior",
    );
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            crate::github::testing::read_back_threads_page(&[candidate], None),
        ],
    );

    let problem = send_new_thread_in(
        &session,
        &target,
        ("Looks good", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(problem.message, "Not sent");
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(1));
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: "Looks good".to_owned(),
            not_sent: true,
        }
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "AddPullRequestReview", "ReadBackCommentedThread"]
    );
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_lost_comment_now_without_a_prior_review_does_not_match_an_intervening_one() {
    // The account had no submitted Review when the send went out, so the baseline is the newest
    // Review anyone had then (id 40). A same-author comment at the same anchor in that Review,
    // created after the send began, is not this send's: it never confirms, and the text stays.
    let prior = Review {
        id: Some(ReviewId::new(40)),
        author: Some(Login::new("some-reviewer")),
        state: ReviewState::Commented,
        commit: None,
        submitted_at: hours_ago(2),
        body_html: String::new(),
        hidden: None,
        threads: vec![],
    };
    let (folders, _folder) = seeded_pr("comment-now-no-baseline-older", vec![prior], vec![]);
    let (_earlier, _flagged, sent_at) = mark_for_write_tests(&folders);
    let target = crate::facts::pull_request_content::NewThreadTarget::Line {
        path: PATH.to_owned(),
        side: crate::facts::pull_request_content::Side::Right,
        line: 12,
        start: None,
        head: head_sha(),
    };
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let candidate = commented_thread_candidate(
        "PRRT_intervening",
        commented_candidate(
            "72",
            CandidateComment {
                body: "Looks good",
                author: "octocat",
                created_at: after_send(),
                review: "PRR_theirs",
                review_database: "40",
            },
        ),
        "PRR_theirs",
    );
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            crate::github::testing::read_back_threads_page(&[candidate], None),
        ],
    );

    let problem = send_new_thread_in(
        &session,
        &target,
        ("Looks good", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(problem.message, "Not sent");
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(1));
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: "Looks good".to_owned(),
            not_sent: true,
        }
    );
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "AddPullRequestReview", "ReadBackCommentedThread"]
    );
    session.stop(PLENTY);
}

#[expect(
    clippy::cognitive_complexity,
    reason = "a restart test checks the saved record, locked state and resumed recovery in one flow"
)]
#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_stalled_comment_now_check_restores_locked_and_resumes_without_sending_again() {
    let (folders, _folder) = seeded_pr("comment-now-stall", vec![], vec![]);
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    request_octocat_facts(&folders);
    let target = crate::facts::pull_request_content::NewThreadTarget::Line {
        path: PATH.to_owned(),
        side: crate::facts::pull_request_content::Side::Right,
        line: 12,
        start: None,
        head: head_sha(),
    };
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let before_check = OffsetDateTime::now_utc() - time::Duration::seconds(1);
    let write_target = target.clone();
    let stalled = stalled_write(folders.clone(), move |fetching1, checking| {
        fetching1.send_review_thread(
            (gcmon(), 8),
            (
                write_target,
                "Looks good".to_owned(),
                UnsentRevision::new(1),
                SendMode::CommentNow,
                sent_at,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    let problem = stop_stalled(stalled);
    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);

    // The Sending record kept every field the read-back needs after a restart.
    let store = Store::open(&folders.database()).unwrap();
    let checks = store.pending_comment_checks().unwrap();
    assert_eq!(checks.len(), 1);
    let check = &checks[0];
    assert_eq!(check.key, UnsentKey::new_thread(gcmon(), 8, target.clone()));
    assert_eq!(check.revision, UnsentRevision::new(1));
    assert_eq!(
        check.subject,
        crate::facts::pull_requests::NodeId::new("PR_8".to_owned())
    );
    assert_eq!(check.account, Some(Login::new("octocat")));
    assert!(check.since >= before_check);
    assert!(check.since <= OffsetDateTime::now_utc());
    assert_eq!(check.sent_at, sent_at);
    assert_eq!(check.body, "Looks good");
    assert!(matches!(
        &check.target,
        PendingWriteTarget::CommentNowThread { target: saved, baseline, .. } if saved == &target && *baseline == Some(ReviewId::new(0))
    ));
    store.close();

    let candidate = commented_thread_candidate(
        "PRRT_recovered",
        commented_candidate(
            "71",
            CandidateComment {
                body: "Looks good",
                author: "octocat",
                created_at: after_send(),
                review: COMMENT_NOW_REVIEW,
                review_database: "78",
            },
        ),
        COMMENT_NOW_REVIEW,
    );
    let (session2, changed2, asked2) = start_watched(
        folders.clone(),
        vec![
            Err(Unreachable::Offline),
            signed_in(),
            crate::github::testing::read_back_threads_page(&[candidate], None),
            read_back_review_answer_for(COMMENT_NOW_REVIEW, "COMMENTED"),
            read_back_pr_answer(),
            commented_content(),
        ],
    );
    assert_locked(&session2, &place, "Looks good", 1);
    assert!(changed2.try_recv().is_err(), "no verdict while offline");
    let duplicate = send_new_thread_in(
        &session2,
        &target,
        ("Looks good", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap_err();
    assert_eq!(duplicate.kind, ErrorKind::WriteOutcomeUnknown);

    session2.fetching().refresh();
    assert_eq!(changed2.recv_timeout(WAIT).unwrap().items, vec![8]);
    let saved = saved_text(&session2, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(2));
    assert_eq!(saved.state, UnsentState::Empty);
    let read = session2
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert!(read.pending.is_empty(), "nothing is left pending");
    assert_eq!(read.reviews.len(), 1);
    assert_eq!(
        gcmon_write_marks(&session2),
        (Some(sent_at), false, Some(earlier), Some(flagged))
    );
    assert_eq!(
        asked_operations(&asked2),
        [
            "Viewer",
            "ReadBackCommentedThread",
            "ReadBackReview",
            "FetchPullRequestContent",
            "FetchPullRequestContent"
        ]
    );
    session2.stop(PLENTY);
    let store = Store::open(&folders.database()).unwrap();
    assert_eq!(store.pending_comment_checks().unwrap().len(), 0);
    store.close();
}

#[test]
fn a_lost_comment_now_reply_is_read_back_and_saved_without_sending_twice() {
    let (folders, _folder) = seeded_pr(
        "comment-now-reply-lost",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let candidate = candidate_comment("96", "Thanks", "octocat", after_send(), "COMMENTED");
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_replies(THREAD, &[candidate]),
        ],
    );

    send_reply_in(
        &session,
        THREAD,
        ("Thanks", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap();

    expect_written_change(&changes);
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(2));
    assert_eq!(saved.state, UnsentState::Empty);
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(sent_at), false, Some(earlier), Some(flagged))
    );
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    let thread = &read.reviews[0].threads[0];
    assert_eq!(
        thread
            .comments
            .iter()
            .map(|comment| comment.submission)
            .collect::<Vec<_>>(),
        [Submission::Submitted, Submission::Submitted]
    );
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "AddPullRequestReviewThreadReply",
            "ReadBackReviewReply"
        ]
    );
    session.stop(PLENTY);
}

#[test]
fn a_lost_comment_now_reply_found_in_a_pending_review_is_saved_and_said_so() {
    let (folders, _folder) = seeded_pr(
        "comment-now-reply-lost-pending",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let candidate = candidate_comment("97", "Thanks", "octocat", after_send(), "PENDING");
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_replies(THREAD, &[candidate]),
        ],
    );

    let problem = send_reply_in(
        &session,
        THREAD,
        ("Thanks", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "Your reply went into your Pending review. Submit it from the review bar when you're \
         ready."
    );
    expect_written_change(&changes);
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(2));
    assert_eq!(saved.state, UnsentState::Empty);
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(sent_at), false, Some(earlier), Some(flagged))
    );
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.reviews[0].threads[0].comments[1].submission,
        Submission::Pending
    );
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "AddPullRequestReviewThreadReply",
            "ReadBackReviewReply"
        ]
    );
    session.stop(PLENTY);
}

#[test]
fn a_lost_comment_now_reply_that_is_nowhere_keeps_its_text() {
    let (folders, _folder) = seeded_pr(
        "comment-now-reply-lost-none",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_replies(THREAD, &[]),
        ],
    );

    let problem = send_reply_in(
        &session,
        THREAD,
        ("Thanks", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(problem.message, "Not sent");
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(1));
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: "Thanks".to_owned(),
            not_sent: true,
        }
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "AddPullRequestReviewThreadReply",
            "ReadBackReviewReply"
        ]
    );
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_comment_now_review_read_back_that_git_hub_no_longer_returns_keeps_its_text() {
    let (folders, _folder) = seeded_pr("comment-now-review-gone", vec![], vec![]);
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    request_octocat_facts(&folders);
    let target = crate::facts::pull_request_content::NewThreadTarget::Line {
        path: PATH.to_owned(),
        side: crate::facts::pull_request_content::Side::Right,
        line: 12,
        start: None,
        head: head_sha(),
    };
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let candidate = commented_thread_candidate(
        "PRRT_recovered",
        commented_candidate(
            "71",
            CandidateComment {
                body: "Looks good",
                author: "octocat",
                created_at: after_send(),
                review: COMMENT_NOW_REVIEW,
                review_database: "78",
            },
        ),
        COMMENT_NOW_REVIEW,
    );
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            crate::github::testing::read_back_threads_page(&[candidate], None),
            gone_review_answer(),
        ],
    );

    let problem = send_new_thread_in(
        &session,
        &target,
        ("Looks good", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(problem.message, "Not sent");
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(1));
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: "Looks good".to_owned(),
            not_sent: true,
        }
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "AddPullRequestReview",
            "ReadBackCommentedThread",
            "ReadBackReview"
        ]
    );
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_comment_now_read_back_with_no_stored_facts_keeps_its_text() {
    // No facts row is saved: the thread and review read back, but there is no PR facts to save
    // the confirmed Review through, so the check settles unmatched and the text stays.
    let (folders, _folder) = seeded_pr("comment-now-no-facts", vec![], vec![]);
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let target = crate::facts::pull_request_content::NewThreadTarget::Line {
        path: PATH.to_owned(),
        side: crate::facts::pull_request_content::Side::Right,
        line: 12,
        start: None,
        head: head_sha(),
    };
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let candidate = commented_thread_candidate(
        "PRRT_recovered",
        commented_candidate(
            "71",
            CandidateComment {
                body: "Looks good",
                author: "octocat",
                created_at: after_send(),
                review: COMMENT_NOW_REVIEW,
                review_database: "78",
            },
        ),
        COMMENT_NOW_REVIEW,
    );
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            crate::github::testing::read_back_threads_page(&[candidate], None),
            read_back_review_answer_for(COMMENT_NOW_REVIEW, "COMMENTED"),
            read_back_pr_answer(),
        ],
    );

    let problem = send_new_thread_in(
        &session,
        &target,
        ("Looks good", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "Tsugiki no longer holds this PR. Open the PR again to read it."
    );
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(1));
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: "Looks good".to_owned(),
            not_sent: true,
        }
    );
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "AddPullRequestReview",
            "ReadBackCommentedThread",
            "ReadBackReview",
            "FetchPullRequestContent"
        ]
    );
    session.stop(PLENTY);
}

#[test]
fn a_refused_comment_now_line_clears_its_sending_record_and_keeps_its_text() {
    let (folders, _folder) = seeded_pr("comment-now-line-refused", vec![], vec![]);
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    request_octocat_facts(&folders);
    let target = crate::facts::pull_request_content::NewThreadTarget::Line {
        path: PATH.to_owned(),
        side: crate::facts::pull_request_content::Side::Right,
        line: 12,
        start: None,
        head: head_sha(),
    };
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let refusal =
        || reply_ok(r#"{"errors":[{"type":"FORBIDDEN","message":"Resource not accessible"}]}"#);
    let (session, _changes, asked) = write_session(folders.clone(), vec![signed_in(), refusal()]);

    let problem = send_new_thread_in(
        &session,
        &target,
        ("Looks good", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(problem.message, "GitHub said: Resource not accessible");
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(1));
    assert!(matches!(saved.state, UnsentState::Draft { .. }));
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert_eq!(asked_operations(&asked), ["Viewer", "AddPullRequestReview"]);
    session.stop(PLENTY);
    let store = Store::open(&folders.database()).unwrap();
    assert_eq!(store.pending_comment_checks().unwrap().len(), 0);
    store.close();
}

#[test]
fn a_refused_comment_now_reply_clears_its_sending_record_and_keeps_its_text() {
    let (folders, _folder) = seeded_pr(
        "comment-now-reply-refused",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let refusal =
        || reply_ok(r#"{"errors":[{"type":"FORBIDDEN","message":"Resource not accessible"}]}"#);
    let (session, _changes, asked) = write_session(folders.clone(), vec![signed_in(), refusal()]);

    let problem = send_reply_in(
        &session,
        THREAD,
        ("Thanks", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(problem.message, "GitHub said: Resource not accessible");
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(1));
    assert!(matches!(saved.state, UnsentState::Draft { .. }));
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "AddPullRequestReviewThreadReply"]
    );
    session.stop(PLENTY);
    let store = Store::open(&folders.database()).unwrap();
    assert_eq!(store.pending_comment_checks().unwrap().len(), 0);
    store.close();
}

#[test]
fn a_comment_now_with_a_kept_pending_draft_and_no_review_id_sends_nothing() {
    let (folders, _folder) = seeded_pr_named(
        "comment-now-kept-draft",
        vec![],
        vec![thread_line("PRRT_draft", Submission::Pending)],
        None,
    );
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let target = crate::facts::pull_request_content::NewThreadTarget::Line {
        path: PATH.to_owned(),
        side: crate::facts::pull_request_content::Side::Right,
        line: 12,
        start: None,
        head: head_sha(),
    };
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);

    let problem = send_new_thread_in(
        &session,
        &target,
        ("Looks good", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "Tsugiki hasn't read this PR's Pending review from GitHub yet. Open the PR again, \
         and send once it has."
    );
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(1));
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: "Looks good".to_owned(),
            not_sent: false,
        }
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    session.stop(PLENTY);
}

#[test]
fn a_comment_now_without_a_read_of_the_pr_sends_nothing() {
    // The facts row carries the head a mapped target needs, but no content has been read:
    // whether a Pending review stands is unknown, so nothing is sent.
    let (folders, _folder) = temp_folders("comment-now-no-content");
    let store = Store::open(&folders.database()).unwrap();
    let mut facts = crate::testing::pr_facts(8);
    facts.head = Some(head_sha());
    store.save_pull_requests(&gcmon(), vec![facts]).unwrap();
    store.close();
    let target = crate::facts::pull_request_content::NewThreadTarget::Line {
        path: PATH.to_owned(),
        side: crate::facts::pull_request_content::Side::Right,
        line: 12,
        start: None,
        head: head_sha(),
    };
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);

    let problem = send_new_thread_in(
        &session,
        &target,
        ("Looks good", 1),
        SendMode::CommentNow,
        sent_at_now(),
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "Tsugiki hasn't read this PR's Pending review from GitHub yet. Open the PR again, \
         and send once it has."
    );
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(1));
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: "Looks good".to_owned(),
            not_sent: false,
        }
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    session.stop(PLENTY);
}

fn sent_at_now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

#[expect(
    clippy::cognitive_complexity,
    reason = "a restart test checks the saved record, locked state and resumed recovery in one flow"
)]
#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_stalled_comment_now_reply_check_restores_locked_and_resumes_without_sending_again() {
    let (folders, _folder) = seeded_pr(
        "comment-now-reply-stall",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let stalled = stalled_write(folders.clone(), move |fetching1, checking| {
        fetching1.send_review_reply(
            (gcmon(), 8),
            (
                ThreadId::new(THREAD),
                "Thanks".to_owned(),
                UnsentRevision::new(1),
                SendMode::CommentNow,
                sent_at,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    let problem = stop_stalled(stalled);
    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);

    // The Sending record kept the thread the read-back needs after a restart.
    let store = Store::open(&folders.database()).unwrap();
    let checks = store.pending_comment_checks().unwrap();
    assert_eq!(checks.len(), 1);
    assert_eq!(
        checks[0].key,
        UnsentKey::reply(gcmon(), 8, ThreadId::new(THREAD))
    );
    assert_eq!(
        checks[0].target,
        PendingWriteTarget::CommentNowReply {
            thread: ThreadId::new(THREAD),
        }
    );
    store.close();

    let candidate = candidate_comment("98", "Thanks", "octocat", after_send(), "COMMENTED");
    let (session2, changed2, asked2) = start_watched(
        folders.clone(),
        vec![
            Err(Unreachable::Offline),
            signed_in(),
            read_back_replies(THREAD, &[candidate]),
        ],
    );
    assert_locked(&session2, &place, "Thanks", 1);
    assert!(changed2.try_recv().is_err(), "no verdict while offline");
    let duplicate = send_reply_in(
        &session2,
        THREAD,
        ("Thanks", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap_err();
    assert_eq!(duplicate.kind, ErrorKind::WriteOutcomeUnknown);
    let resolve = session2
        .fetching()
        .change_thread(
            (gcmon(), 8),
            (
                ThreadId::new(THREAD),
                crate::facts::pull_request_content::ThreadAction::Resolve,
                sent_at,
            ),
            None,
        )
        .unwrap_err();
    assert_eq!(resolve.kind, ErrorKind::WriteOutcomeUnknown);

    session2.fetching().refresh();
    assert_eq!(changed2.recv_timeout(WAIT).unwrap().items, vec![8]);
    let saved = saved_text(&session2, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(2));
    assert_eq!(saved.state, UnsentState::Empty);
    assert_eq!(
        gcmon_write_marks(&session2),
        (Some(sent_at), false, Some(earlier), Some(flagged))
    );
    assert_eq!(asked_operations(&asked2), ["Viewer", "ReadBackReviewReply"]);
    session2.stop(PLENTY);
    let store = Store::open(&folders.database()).unwrap();
    assert_eq!(store.pending_comment_checks().unwrap().len(), 0);
    store.close();
}

#[test]
fn a_comment_now_answer_older_than_the_held_facts_keeps_its_text() {
    // The held facts were read after the Comment now answer's own snapshot: saving the accepted
    // send would roll the PR backwards, so the save is refused and the text stands.
    let (folders, _folder) = seeded_pr("comment-now-stale-facts", vec![], vec![]);
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let store = Store::open(&folders.database()).unwrap();
    let mut facts = crate::testing::pr_facts(8);
    facts.author = Some(Login::new("some-author"));
    facts.review_requests = vec![Login::new("octocat")];
    facts.updated_at = crate::testing::moment("2026-12-01T10:00:00Z");
    facts.head = Some(head_sha());
    store.save_pull_requests(&gcmon(), vec![facts]).unwrap();
    store.close();
    let target = crate::facts::pull_request_content::NewThreadTarget::Line {
        path: PATH.to_owned(),
        side: crate::facts::pull_request_content::Side::Right,
        line: 12,
        start: None,
        head: head_sha(),
    };
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let (session, _changes, asked) = write_session(
        folders,
        vec![signed_in(), commented_answer(12, None, "Looks good")],
    );

    let problem = send_new_thread_in(
        &session,
        &target,
        ("Looks good", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
    assert_eq!(
        problem.message,
        concat!(
            "GitHub accepted the review comment, but Tsugiki couldn't save it. ",
            "Tsugiki has a newer read of this PR than its Comment now answer. Open the PR \
             again, and send once it has settled."
        )
    );
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(1));
    assert_eq!(
        saved.state,
        UnsentState::Checking {
            body: "Looks good".to_owned(),
        }
    );
    assert_eq!(asked_operations(&asked), ["Viewer", "AddPullRequestReview"]);
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_comment_now_read_back_the_store_cannot_read_stays_locked_for_the_next_try() {
    // The thread reads back, but the store can't read the PR's facts to save it through: a
    // transient failure, so the check stays queued and the text locked, with the Sending record
    // kept for the next try. No second mutation goes out (#419, as #402 for a Submit).
    let (folders, _folder) = seeded_pr("comment-now-readback-store-fails", vec![], vec![]);
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    request_octocat_facts(&folders);
    let target = crate::facts::pull_request_content::NewThreadTarget::Line {
        path: PATH.to_owned(),
        side: crate::facts::pull_request_content::Side::Right,
        line: 12,
        start: None,
        head: head_sha(),
    };
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let target2 = target.clone();
    let stalled = stalled_write(folders.clone(), move |fetching1, checking| {
        fetching1.send_review_thread(
            (gcmon(), 8),
            (
                target2,
                "Looks good".to_owned(),
                UnsentRevision::new(1),
                SendMode::CommentNow,
                sent_at,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    let problem = stop_stalled(stalled);
    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
    let store = Store::open(&folders.database()).unwrap();
    crate::store::testing::refuse_pull_request_reads(&store);
    store.close();

    let candidate = commented_thread_candidate(
        "PRRT_recovered",
        commented_candidate(
            "71",
            CandidateComment {
                body: "Looks good",
                author: "octocat",
                created_at: after_send(),
                review: COMMENT_NOW_REVIEW,
                review_database: "78",
            },
        ),
        COMMENT_NOW_REVIEW,
    );
    let (session2, _changed2, asked2) = start_watched(
        folders.clone(),
        vec![
            Err(Unreachable::Offline),
            signed_in(),
            crate::github::testing::read_back_threads_page(&[candidate], None),
            read_back_review_answer_for(COMMENT_NOW_REVIEW, "COMMENTED"),
            read_back_pr_answer(),
        ],
    );
    assert_locked(&session2, &place, "Looks good", 1);
    session2.fetching().refresh();
    // The read-back runs to the PR read, then the store refusal defers it; no reply settles it.
    let mut operations = Vec::new();
    while operations.len() < 4 {
        let (operation, _) = asked2
            .recv_timeout(WAIT)
            .expect("the read-back asks until the PR read");
        operations.push(operation);
    }
    assert_eq!(
        operations,
        [
            "Viewer",
            "ReadBackCommentedThread",
            "ReadBackReview",
            "FetchPullRequestContent"
        ],
        "one read-back, no second mutation"
    );
    assert_locked(&session2, &place, "Looks good", 1);
    session2.stop(PLENTY);
    let store = Store::open(&folders.database()).unwrap();
    assert_eq!(
        store.pending_comment_checks().unwrap().len(),
        1,
        "the Sending record stays for the next try"
    );
    store.close();
}
