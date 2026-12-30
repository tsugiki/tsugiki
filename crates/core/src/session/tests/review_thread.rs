//! New review threads and replies to existing ones (#400): their scripted GitHub answers, Store commits,
//! refusals and unknown outcomes.

use super::comment::start_watched;
use super::*;
use crate::facts::issue_content::Comment;
use crate::facts::pull_request_content::{
    Anchor, NewThreadStart, NewThreadTarget, Opening, Resolution, Review, SendMode, Side, Subject,
    Submission, ThreadAction, ThreadComment, ThreadCommentId, ThreadId, ThreadLine,
    ThreadPermissions,
};
use crate::facts::pull_requests::NodeId;
use crate::facts::unsent::{
    PendingCommentCheck, PendingWriteTarget, SavedUnsent, UnsentKey, UnsentPlace, UnsentRevision,
    UnsentState,
};
use crate::github::testing::{
    RATE_LIMIT, WrittenThread, answer, pr_content, pull_request_answer, read_back_threads_page,
    reply_ok, written_comment, written_thread as written_thread_json,
};
use crate::github::{Reply, Selection, Transport, Unreachable};
use crate::latest;
use crate::mirror::{Announce, MirrorRequests, Mirrors, Remotes};
use crate::read_only::WritableRepository;
use crate::repository_settings::RepositorySettings;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tsugiki_test_git::run_git;

const WAIT: Duration = Duration::from_secs(5);
const HEAD: &str = "1111111111111111111111111111111111111111";
const RETURNED_HEAD: &str = "2222222222222222222222222222222222222222";
const THREAD: &str = "PRRT_existing";
const NEW_THREAD: &str = "PRRT_new";
const PATH: &str = "Lib/ast.py";

fn head() -> CommitSha {
    CommitSha::parse(HEAD).unwrap()
}

fn single_target() -> NewThreadTarget {
    NewThreadTarget::Line {
        path: PATH.to_owned(),
        side: Side::Right,
        line: 12,
        start: None,
        head: head(),
    }
}

fn range_target() -> NewThreadTarget {
    NewThreadTarget::Line {
        path: PATH.to_owned(),
        side: Side::Right,
        line: 12,
        start: Some(NewThreadStart {
            side: Side::Left,
            line: 10,
        }),
        head: head(),
    }
}

fn file_target() -> NewThreadTarget {
    NewThreadTarget::File {
        path: PATH.to_owned(),
    }
}

fn comment(id: u64, submission: Submission) -> ThreadComment {
    ThreadComment {
        id: Some(ThreadCommentId::new(id)),
        comment: Comment {
            author: Some(Login::new("some-reviewer")),
            created_at: hours_ago(3),
            body_html: "<p>Why?</p>".to_owned(),
            hidden: None,
        },
        submission,
        body: String::new(),
        draft: None,
        posted: None,
        words: String::new(),
    }
}

pub(super) fn thread_line(id: &str, submission: Submission) -> ThreadLine {
    ThreadLine {
        id: ThreadId::new(id),
        path: PATH.to_owned(),
        subject: Subject::Line {
            side: Side::Right,
            line: Some(2),
            original: Some(2),
            start: None,
        },
        opening: Opening::Words {
            words: "Why?".to_owned(),
        },
        opening_comment: None,
        replies: 0,
        resolution: Resolution::Open,
        anchor: Anchor::Current,
        action: Some(ThreadAction::Resolve),
        permissions: ThreadPermissions::default(),
        comments: vec![comment(10, submission)],
        hunk: None,
        line_check: None,
    }
}

pub(super) fn seeded_pr(
    name: &str,
    reviews: Vec<Review>,
    pending: Vec<ThreadLine>,
) -> (Folders, TempPath) {
    seeded_pr_named(name, reviews, pending, None)
}

pub(super) fn seeded_pr_named(
    name: &str,
    reviews: Vec<Review>,
    pending: Vec<ThreadLine>,
    pending_review_id: Option<&str>,
) -> (Folders, TempPath) {
    let (folders, folder) = seeded_for_writes(name);
    let store = Store::open(&folders.database()).unwrap();
    let content = PullRequestContent {
        conversation: IssueContent {
            id: Some(NodeId::new("PR_8".to_owned())),
            ..empty_conversation()
        },
        reviews,
        earlier_reviews: 0,
        head: Some(head()),
        pending,
        pending_review_id: pending_review_id.map(|id| NodeId::new(id.to_owned())),
    };
    store
        .save_pull_request_content(&gcmon(), 8, (content, hours_ago(1)))
        .unwrap();
    store.close();
    (folders, folder)
}

pub(super) fn submitted_review(threads: Vec<ThreadLine>) -> Review {
    Review {
        id: None,
        author: Some(Login::new("some-reviewer")),
        state: ReviewState::Commented,
        commit: Some(head()),
        submitted_at: hours_ago(2),
        body_html: String::new(),
        hidden: None,
        threads,
    }
}

fn written_thread(id: &str, review: &str, review_state: &str, subject: Value) -> Value {
    written_thread_json(WrittenThread {
        id,
        review,
        review_state,
        head: RETURNED_HEAD,
        subject,
    })
}

fn line_subject() -> Value {
    json!({
        "path": PATH,
        "line": 12,
        "originalLine": 12,
        "diffSide": "RIGHT",
        "subjectType": "LINE",
    })
}

fn range_subject() -> Value {
    let mut subject = line_subject();
    subject["startLine"] = json!(10);
    subject["originalStartLine"] = json!(10);
    subject["startDiffSide"] = json!("LEFT");
    subject
}

fn file_subject() -> Value {
    json!({
        "path": PATH,
        "line": 1,
        "originalLine": 1,
        "startLine": null,
        "diffSide": "RIGHT",
        "subjectType": "FILE",
    })
}

fn new_thread_answer(thread: Value) -> Result<Reply, Unreachable> {
    answer(
        json!({ "addPullRequestReviewThread": { "thread": thread } }),
        RATE_LIMIT,
    )
}

fn reply_answer(
    id: &str,
    review: &str,
    review_state: &str,
    body: &str,
) -> Result<Reply, Unreachable> {
    let mut comment = written_comment(id, review, review_state, body);
    comment["pullRequest"] = json!({ "headRefOid": RETURNED_HEAD });
    answer(
        json!({ "addPullRequestReviewThreadReply": { "comment": comment } }),
        RATE_LIMIT,
    )
}

/// GitHub's answer to `addPullRequestReview` starting Pending review `id`.
fn started_review_answer(id: &str, state: &str) -> Result<Reply, Unreachable> {
    answer(
        json!({ "addPullRequestReview": { "pullRequestReview": { "id": id, "state": state } } }),
        RATE_LIMIT,
    )
}

/// GitHub's answer to `FindPendingReview`, naming `id` or no pending review.
fn find_pending_answer(id: Option<&str>) -> Result<Reply, Unreachable> {
    let nodes: Vec<Value> = id
        .map(|id| vec![json!({ "id": id, "state": "PENDING" })])
        .unwrap_or_default();
    answer(
        json!({ "repository": { "pullRequest": { "reviews": { "nodes": nodes } } } }),
        RATE_LIMIT,
    )
}

/// GitHub's answer to `FetchPullRequestContent` with Pending review `review` and no draft threads.
fn pending_review_content(review: &str) -> Result<Reply, Unreachable> {
    pull_request_answer(
        pr_content(&json!({
            "reviews": { "totalCount": 1, "nodes": [{
                "id": review,
                "author": { "login": "octocat" },
                "state": "PENDING",
                "submittedAt": null,
                "bodyHTML": "",
                "isMinimized": false,
                "minimizedReason": null,
                "commit": null,
            }] },
        })),
        RATE_LIMIT,
    )
}

/// GitHub's answer to `FetchPullRequestContent` with no Pending review and no draft threads.
fn no_pending_review_content() -> Result<Reply, Unreachable> {
    pull_request_answer(pr_content(&json!({})), RATE_LIMIT)
}

pub(super) fn saved_text(session: &Session, place: &UnsentPlace) -> Option<SavedUnsent> {
    let place = place.clone();
    session
        .reader()
        .read_snapshot(&gcmon(), move |snapshot| snapshot.unsent_text(&place))
        .unwrap()
}

pub(super) fn new_thread_place(target: &NewThreadTarget) -> UnsentPlace {
    UnsentPlace::NewThread {
        number: 8,
        target: target.clone(),
    }
}

pub(super) fn reply_place(thread: &str) -> UnsentPlace {
    UnsentPlace::Reply {
        number: 8,
        thread: ThreadId::new(thread),
    }
}

fn after_send() -> OffsetDateTime {
    OffsetDateTime::now_utc() + time::Duration::seconds(5)
}

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Left => "LEFT",
        Side::Right => "RIGHT",
    }
}

/// A review comment as the #732 read-back asks GitHub for it. `review_state` decides whether it is a draft
/// in a Pending review or a submitted reply.
#[expect(
    clippy::too_many_arguments,
    reason = "a test comment names its id, body, author, time and review state in order"
)]
pub(super) fn candidate_comment(
    id: &str,
    body: &str,
    author: &str,
    at: OffsetDateTime,
    review_state: &str,
) -> Value {
    let state = if review_state == "PENDING" {
        "PENDING"
    } else {
        "SUBMITTED"
    };
    json!({
        "fullDatabaseId": id,
        "state": state,
        "pullRequestReview": { "id": "PRR_recovered", "state": review_state },
        "author": { "login": author },
        "createdAt": at.format(&time::format_description::well_known::Rfc3339).unwrap(),
        "body": body,
        "bodyHTML": format!("<p>{body}</p>"),
        "bodyText": body,
        "isMinimized": false,
        "minimizedReason": null,
        "diffHunk": "",
        "viewerDidAuthor": author == "octocat",
    })
}

fn read_back_subject(target: &NewThreadTarget) -> Value {
    match target {
        NewThreadTarget::File { path } => json!({
            "path": path,
            "line": 1,
            "originalLine": 1,
            "startLine": null,
            "originalStartLine": null,
            "diffSide": "RIGHT",
            "startDiffSide": null,
            "subjectType": "FILE",
        }),
        NewThreadTarget::Line {
            path,
            side,
            line,
            start,
            ..
        } => json!({
            "path": path,
            "line": line,
            "originalLine": line,
            "startLine": start.map(|start| start.line),
            "originalStartLine": start.map(|start| start.line),
            "diffSide": side_name(*side),
            "startDiffSide": start.map(|start| side_name(start.side)),
            "subjectType": "LINE",
        }),
    }
}

fn thread_candidate_with_subject(id: &str, subject: Value, comment: Value, comments: u32) -> Value {
    let mut thread = json!({
        "id": id,
        "isResolved": false,
        "viewerCanResolve": false,
        "viewerCanUnresolve": false,
        "isOutdated": false,
        "pullRequest": { "headRefOid": RETURNED_HEAD },
        "comments": { "totalCount": comments, "nodes": [comment] },
    });
    for (key, value) in subject.as_object().unwrap() {
        thread[key] = value.clone();
    }
    thread
}

fn thread_candidate(id: &str, target: &NewThreadTarget, comment: Value, comments: u32) -> Value {
    thread_candidate_with_subject(id, read_back_subject(target), comment, comments)
}

fn read_back_threads(nodes: &[Value]) -> Result<Reply, Unreachable> {
    read_back_threads_page(nodes, None)
}

pub(super) fn read_back_replies_page(
    thread: &str,
    nodes: &[Value],
    previous: Option<&str>,
) -> Result<Reply, Unreachable> {
    answer(
        json!({
            "node": {
                "__typename": "PullRequestReviewThread",
                "id": thread,
                "pullRequest": { "headRefOid": RETURNED_HEAD },
                "comments": {
                    "nodes": nodes,
                    "pageInfo": {
                        "hasPreviousPage": previous.is_some(),
                        "startCursor": previous,
                    },
                },
            },
        }),
        RATE_LIMIT,
    )
}

pub(super) fn read_back_replies(thread: &str, nodes: &[Value]) -> Result<Reply, Unreachable> {
    read_back_replies_page(thread, nodes, None)
}

/// A saved composer's text and state before a write is read back.
pub(super) fn assert_locked(session: &Session, place: &UnsentPlace, body: &str, revision: i64) {
    let saved = saved_text(session, place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(revision));
    assert_eq!(
        saved.state,
        UnsentState::Checking {
            body: body.to_owned(),
        }
    );
}

pub(super) fn draft_new_thread(
    folders: &Folders,
    target: &NewThreadTarget,
    body: &str,
    revision: i64,
) {
    let store = Store::open(&folders.database()).unwrap();
    let key = UnsentKey::new_thread(gcmon(), 8, target.clone());
    drop(
        store
            .save_unsent_text(
                key,
                Some(body.to_owned()),
                UnsentRevision::new(revision),
                UnsentRevision::new(0),
            )
            .unwrap(),
    );
    store.close();
}

pub(super) fn draft_reply(folders: &Folders, thread: &str, body: &str, revision: i64) {
    let store = Store::open(&folders.database()).unwrap();
    let key = UnsentKey::reply(gcmon(), 8, ThreadId::new(thread));
    drop(
        store
            .save_unsent_text(
                key,
                Some(body.to_owned()),
                UnsentRevision::new(revision),
                UnsentRevision::new(0),
            )
            .unwrap(),
    );
    store.close();
}

fn send_new_thread(
    session: &Session,
    target: &NewThreadTarget,
    (body, revision): (&str, i64),
    sent_at: OffsetDateTime,
) -> Result<(), Error> {
    send_new_thread_in(
        session,
        target,
        (body, revision),
        SendMode::PendingReview,
        sent_at,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "a test send names its session, target, text, revision, mode and time in order"
)]
pub(super) fn send_new_thread_in(
    session: &Session,
    target: &NewThreadTarget,
    (body, revision): (&str, i64),
    mode: SendMode,
    sent_at: OffsetDateTime,
) -> Result<(), Error> {
    session.fetching().send_review_thread(
        (gcmon(), 8),
        (
            target.clone(),
            body.to_owned(),
            UnsentRevision::new(revision),
            mode,
            sent_at,
        ),
        None,
    )
}

fn send_reply(
    session: &Session,
    thread: &str,
    (body, revision): (&str, i64),
    sent_at: OffsetDateTime,
) -> Result<(), Error> {
    send_reply_in(
        session,
        thread,
        (body, revision),
        SendMode::PendingReview,
        sent_at,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "a test send names its session, thread, text, revision, mode and time in order"
)]
pub(super) fn send_reply_in(
    session: &Session,
    thread: &str,
    (body, revision): (&str, i64),
    mode: SendMode,
    sent_at: OffsetDateTime,
) -> Result<(), Error> {
    session.fetching().send_review_reply(
        (gcmon(), 8),
        (
            ThreadId::new(thread),
            body.to_owned(),
            UnsentRevision::new(revision),
            mode,
            sent_at,
        ),
        None,
    )
}

pub(super) fn written_operations(asked: &Receiver<(String, Value)>) -> Vec<(String, Value)> {
    asked.try_iter().collect()
}

/// Checks an accepted review write cleared `place`'s Unsent text and advanced the PR's write marks,
/// and returns the operations GitHub was asked to run.
pub(super) fn accepted_review_operations(
    session: &Session,
    place: &UnsentPlace,
    (earlier, flagged, sent_at): (OffsetDateTime, OffsetDateTime, OffsetDateTime),
    asked: &Receiver<(String, Value)>,
) -> Vec<(String, Value)> {
    let saved = saved_text(session, place).expect("Unsent text is saved after acceptance");
    assert_eq!(saved.revision, UnsentRevision::new(2));
    assert_eq!(saved.state, UnsentState::Empty);
    assert_eq!(
        gcmon_write_marks(session),
        (Some(sent_at), false, Some(earlier), Some(flagged))
    );
    written_operations(asked)
}

fn assert_only_operation(asked: &Receiver<(String, Value)>, operation: &str) -> Value {
    let asked = written_operations(asked);
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        ["Viewer", operation]
    );
    asked[1].1.clone()
}

#[test]
#[expect(
    clippy::cognitive_complexity,
    reason = "a test checks one accepted write's store, text and GitHub request together"
)]
#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
fn a_single_line_thread_starts_a_pending_review_and_shows_it_before_refresh() {
    let (folders, _folder) = seeded_pr("review-thread-single", vec![], vec![]);
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let target = single_target();
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            new_thread_answer(written_thread(
                NEW_THREAD,
                "PRR_2",
                "PENDING",
                line_subject(),
            )),
        ],
    );

    send_new_thread(&session, &target, ("Looks good", 1), sent_at).unwrap();

    expect_written_change(&changes);
    assert!(changes.try_recv().is_err(), "one change is published");
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.head, CommitSha::parse(RETURNED_HEAD));
    assert_eq!(read.reviews.len(), 0);
    assert_eq!(read.pending.len(), 1);
    let thread = &read.pending[0];
    assert_eq!(thread.id, ThreadId::new(NEW_THREAD));
    assert_eq!(thread.path, PATH);
    assert_eq!(thread.action, Some(ThreadAction::Resolve));
    assert_eq!(thread.comments.len(), 1);
    assert_eq!(thread.comments[0].id, Some(ThreadCommentId::new(91)));
    assert_eq!(thread.comments[0].submission, Submission::Pending);
    assert_eq!(
        thread.subject,
        Subject::Line {
            side: Side::Right,
            line: Some(12),
            original: Some(12),
            start: None,
        }
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(sent_at), false, Some(earlier), Some(flagged))
    );
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(2));
    assert_eq!(saved.state, UnsentState::Empty);
    let variables = assert_only_operation(&asked, "AddPullRequestReviewThread");
    assert_eq!(
        variables,
        json!({ "input": {
            "pullRequestId": "PR_8",
            "path": PATH,
            "body": "Looks good",
            "line": 12,
            "side": "RIGHT",
        } })
    );
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_range_thread_joins_a_pending_review_started_on_github() {
    let (folders, _folder) = seeded_pr(
        "review-thread-range",
        vec![],
        vec![thread_line("PRRT_github", Submission::Pending)],
    );
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let target = range_target();
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            new_thread_answer(written_thread(
                NEW_THREAD,
                "PRR_2",
                "PENDING",
                range_subject(),
            )),
        ],
    );

    send_new_thread(&session, &target, ("Looks good", 1), sent_at).unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    let ids: Vec<_> = read
        .pending
        .iter()
        .map(|thread| thread.id.clone())
        .collect();
    assert_eq!(
        ids,
        [ThreadId::new("PRRT_github"), ThreadId::new(NEW_THREAD)]
    );
    assert_eq!(
        read.pending[0].comments[0].id,
        Some(ThreadCommentId::new(10))
    );
    assert_eq!(read.pending[1].comments[0].submission, Submission::Pending);
    assert_eq!(
        read.pending[1].subject,
        Subject::Line {
            side: Side::Right,
            line: Some(12),
            original: Some(12),
            start: Some(NewThreadStart {
                side: Side::Left,
                line: 10,
            }),
        }
    );
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.state, UnsentState::Empty);
    let variables = assert_only_operation(&asked, "AddPullRequestReviewThread");
    assert_eq!(
        variables,
        json!({ "input": {
            "pullRequestId": "PR_8",
            "path": PATH,
            "body": "Looks good",
            "line": 12,
            "side": "RIGHT",
            "startLine": 10,
            "startSide": "LEFT",
        } })
    );
    session.stop(PLENTY);
}

#[test]
fn a_file_thread_targets_the_file_without_a_line() {
    let (folders, _folder) = seeded_pr("review-thread-file", vec![], vec![]);
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let target = file_target();
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            new_thread_answer(written_thread(
                NEW_THREAD,
                "PRR_2",
                "PENDING",
                file_subject(),
            )),
        ],
    );

    send_new_thread(&session, &target, ("Looks good", 1), sent_at).unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.pending.len(), 1);
    assert_eq!(read.pending[0].subject, Subject::File);
    assert_eq!(read.pending[0].path, PATH);
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.state, UnsentState::Empty);
    let variables = assert_only_operation(&asked, "AddPullRequestReviewThread");
    assert_eq!(
        variables,
        json!({ "input": {
            "pullRequestId": "PR_8",
            "path": PATH,
            "body": "Looks good",
            "subjectType": "FILE",
        } })
    );
    session.stop(PLENTY);
}

#[test]
fn a_reply_joins_a_pending_review_and_clears_its_revision() {
    let (folders, _folder) = seeded_pr_named(
        "review-reply-pending",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
        Some("PRR_pending"),
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            reply_answer("95", "PRR_pending", "PENDING", "Thanks"),
        ],
    );

    send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap();

    expect_written_change(&changes);
    assert!(changes.try_recv().is_err(), "one change is published");
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.head, CommitSha::parse(RETURNED_HEAD));
    assert_eq!(read.pending.len(), 0);
    let thread = &read.reviews[0].threads[0];
    assert_eq!(thread.comments.len(), 2);
    assert_eq!(thread.comments[1].id, Some(ThreadCommentId::new(95)));
    assert_eq!(thread.comments[1].submission, Submission::Pending);
    assert_eq!(thread.replies, 0);
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(sent_at), false, Some(earlier), Some(flagged))
    );
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(2));
    assert_eq!(saved.state, UnsentState::Empty);
    let variables = assert_only_operation(&asked, "AddPullRequestReviewThreadReply");
    assert_eq!(
        variables,
        json!({ "input": {
            "pullRequestReviewId": "PRR_pending",
            "pullRequestReviewThreadId": THREAD,
            "body": "Thanks",
        } })
    );
    session.stop(PLENTY);
}

#[test]
fn a_reply_uses_the_returned_submitted_state_when_a_pending_review_was_cached() {
    let (folders, _folder) = seeded_pr_named(
        "review-reply-submitted",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![thread_line("PRRT_cached_pending", Submission::Pending)],
        Some("PRR_pending"),
    );
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            reply_answer("96", "PRR_pending", "COMMENTED", "Thanks"),
        ],
    );

    send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.head, CommitSha::parse(RETURNED_HEAD));
    assert_eq!(read.pending.len(), 1);
    assert_eq!(read.pending[0].id, ThreadId::new("PRRT_cached_pending"));
    assert_eq!(read.pending_review_id, None);
    assert_eq!(read.reviews.len(), 1, "a reply alone adds no Review row");
    let thread = &read.reviews[0].threads[0];
    assert_eq!(
        thread
            .comments
            .iter()
            .map(|comment| comment.submission)
            .collect::<Vec<_>>(),
        [Submission::Submitted; 2]
    );
    assert_eq!(thread.replies, 1);
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.state, UnsentState::Empty);
    let variables = assert_only_operation(&asked, "AddPullRequestReviewThreadReply");
    assert_eq!(
        variables,
        json!({ "input": {
            "pullRequestReviewId": "PRR_pending",
            "pullRequestReviewThreadId": THREAD,
            "body": "Thanks",
        } })
    );
    session.stop(PLENTY);
}

#[test]
fn a_submitted_reply_moves_a_cached_pending_thread_into_its_returned_review() {
    let (folders, _folder) = seeded_pr_named(
        "review-reply-moves-pending",
        vec![],
        vec![thread_line(THREAD, Submission::Pending)],
        Some("PRR_commented"),
    );
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            reply_answer("97", "PRR_commented", "COMMENTED", "Thanks"),
        ],
    );

    send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.pending.len(), 0);
    assert_eq!(read.reviews.len(), 1);
    assert_eq!(read.reviews[0].state, ReviewState::Commented);
    let thread = &read.reviews[0].threads[0];
    assert_eq!(thread.id, ThreadId::new(THREAD));
    assert_eq!(
        thread
            .comments
            .iter()
            .map(|comment| comment.submission)
            .collect::<Vec<_>>(),
        [Submission::Submitted; 2]
    );
    assert_eq!(thread.replies, 1);
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.state, UnsentState::Empty);
    drop(assert_only_operation(
        &asked,
        "AddPullRequestReviewThreadReply",
    ));
    session.stop(PLENTY);
}

#[test]
fn a_reply_is_refused_while_the_thread_has_a_pending_read_back() {
    let mut thread = thread_line(THREAD, Submission::Submitted);
    thread.permissions.can_resolve = true;
    thread.action = Some(ThreadAction::Resolve);
    let (folders, _folder) = seeded_pr(
        "review-reply-read-back",
        vec![submitted_review(vec![thread])],
        vec![],
    );
    draft_reply(&folders, THREAD, "Thanks", 1);
    let steps = vec![
        signed_in(),
        Err(Unreachable::WriteOutcomeUnknown),
        replied(503, "Unavailable"),
    ];
    let (script, asked) = Scripted::new(steps);
    let session = Session::start(quiet_board(), Ok(folders), reaching(access(script)), HOURLY);
    let fetching = session.fetching();
    let (checking, waiting) = mpsc::channel();
    let resolve = std::thread::spawn(move || {
        fetching.change_thread(
            (gcmon(), 8),
            (ThreadId::new(THREAD), ThreadAction::Resolve, hours_ago(1)),
            Some(Box::new(move || checking.send(()).unwrap_or(()))),
        )
    });
    waiting.recv_timeout(WAIT).unwrap();

    let problem = send_reply(&session, THREAD, ("Thanks", 1), hours_ago(1)).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
    session.stop(PLENTY);
    let failure = resolve.join().unwrap().unwrap_err();
    assert_eq!(failure.kind, ErrorKind::WriteOutcomeUnknown);
    let operations: Vec<_> = asked.try_iter().map(|(operation, _)| operation).collect();
    assert_eq!(
        operations.iter().map(String::as_str).collect::<Vec<_>>(),
        ["Viewer", "ResolveReviewThread", "ReadBackThread"],
        "the reply is not sent while the thread is read back"
    );
}

#[test]
fn a_reply_to_a_read_only_repository_refuses_before_starting_a_review() {
    let (folders, _folder) = seeded_pr(
        "review-reply-read-only",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
    );
    draft_reply(&folders, THREAD, "Thanks", 1);
    let (session, asked) = chosen_read_only_session(folders);
    let problem = send_reply(&session, THREAD, ("Thanks", 1), hours_ago(1)).unwrap_err();
    assert_chosen_read_only_refused(&problem, &asked);
    session.stop(PLENTY);
}

#[test]
fn review_writes_without_a_token_report_why_nothing_was_sent() {
    let (folders, _folder) = seeded_pr(
        "review-no-token",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
    );
    let (session, changes, asked) = no_token_session(folders);
    let target = single_target();

    let thread_problem =
        send_new_thread(&session, &target, ("Looks good", 1), hours_ago(1)).unwrap_err();
    assert_eq!(thread_problem.kind, ErrorKind::NoToken);
    assert_eq!(
        thread_problem.message,
        "Tsugiki needs a GitHub token to send a review comment."
    );
    let reply_problem = send_reply(&session, THREAD, ("Thanks", 1), hours_ago(1)).unwrap_err();
    assert_eq!(reply_problem.kind, ErrorKind::NoToken);
    assert_eq!(
        reply_problem.message,
        "Tsugiki needs a GitHub token to send a review comment."
    );
    assert!(asked.try_recv().is_err());
    assert!(changes.try_recv().is_err());
    session.stop(PLENTY);
}

#[test]
fn a_permission_refusal_reports_githubs_reason_and_keeps_both_texts() {
    let (folders, _folder) = seeded_pr_named(
        "review-permission-refused",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
        Some("PRR_pending"),
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let target = single_target();
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let refusal =
        || reply_ok(r#"{"errors":[{"type":"FORBIDDEN","message":"Resource not accessible"}]}"#);
    let (session, changes, asked) = write_session(folders, vec![signed_in(), refusal(), refusal()]);

    let thread_problem =
        send_new_thread(&session, &target, ("Looks good", 1), sent_at).unwrap_err();
    assert_eq!(thread_problem.kind, ErrorKind::WriteRefused);
    assert_eq!(
        thread_problem.message,
        "GitHub said: Resource not accessible"
    );
    let reply_problem = send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap_err();
    assert_eq!(reply_problem.kind, ErrorKind::WriteRefused);
    assert_eq!(
        reply_problem.message,
        "GitHub said: Resource not accessible"
    );

    assert!(changes.try_recv().is_err());
    assert!(matches!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Draft { .. }
    ));
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "AddPullRequestReviewThread",
            "AddPullRequestReviewThreadReply"
        ]
    );
    session.stop(PLENTY);
}

#[test]
fn a_review_write_the_store_cannot_save_reports_unknown_and_keeps_its_text() {
    let (folders, _folder) = seeded_pr("review-save-failed", vec![], vec![]);
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let target = single_target();
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let (session, changes, asked) = write_session_refusing_review_writes(
        folders,
        vec![
            signed_in(),
            new_thread_answer(written_thread(
                NEW_THREAD,
                "PRR_2",
                "PENDING",
                line_subject(),
            )),
        ],
    );

    let problem = send_new_thread(&session, &target, ("Looks good", 1), sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
    assert_eq!(
        problem.message,
        concat!(
            "GitHub accepted the review comment, but Tsugiki couldn't save it. ",
            "Tsugiki can't write to its database"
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
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert!(changes.try_recv().is_err());
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "AddPullRequestReviewThread"]
    );
    session.stop(PLENTY);
}

#[test]
#[expect(
    clippy::cognitive_complexity,
    reason = "a test checks both refused write kinds and their retained text and marks"
)]
#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
fn a_null_new_thread_or_reply_refuses_and_keeps_the_text_and_last_seen() {
    let (folders, _folder) = seeded_pr("review-null-thread", vec![], vec![]);
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let target = single_target();
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            answer(
                json!({ "addPullRequestReviewThread": { "thread": null } }),
                RATE_LIMIT,
            ),
        ],
    );

    let problem = send_new_thread(&session, &target, ("Looks good", 1), sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(problem.message, "GitHub returned no review thread.");
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(1));
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: "Looks good".to_owned(),
            not_sent: false,
        }
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert!(changes.try_recv().is_err());
    drop(assert_only_operation(&asked, "AddPullRequestReviewThread"));
    session.stop(PLENTY);

    let (folders, _folder) = seeded_pr_named(
        "review-null-reply",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
        Some("PRR_pending"),
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            answer(
                json!({ "addPullRequestReviewThreadReply": { "comment": null } }),
                RATE_LIMIT,
            ),
            find_pending_answer(Some("PRR_pending")),
        ],
    );

    let problem = send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(problem.message, "GitHub returned no review comment.");
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(1));
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: "Thanks".to_owned(),
            not_sent: false,
        }
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert!(changes.try_recv().is_err());
    let asked = written_operations(&asked);
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        [
            "Viewer",
            "AddPullRequestReviewThreadReply",
            "FindPendingReview"
        ]
    );
    session.stop(PLENTY);
}

#[test]
fn a_new_thread_after_a_lost_reply_is_read_back_and_saved_without_sending_again() {
    let (folders, _folder) = seeded_pr("review-read-back-new-thread", vec![], vec![]);
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let target = single_target();
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let candidate = thread_candidate(
        "PRRT_recovered",
        &target,
        candidate_comment("71", "Looks good", "octocat", after_send(), "PENDING"),
        1,
    );
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_threads(&[candidate]),
        ],
    );

    send_new_thread(&session, &target, ("Looks good", 1), sent_at).unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.head, CommitSha::parse(RETURNED_HEAD));
    assert_eq!(read.pending.len(), 1);
    let thread = &read.pending[0];
    assert_eq!(thread.id, ThreadId::new("PRRT_recovered"));
    assert_eq!(thread.comments[0].id, Some(ThreadCommentId::new(71)));
    assert_eq!(thread.comments[0].submission, Submission::Pending);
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
            "AddPullRequestReviewThread",
            "ReadBackReviewThread"
        ]
    );
    session.stop(PLENTY);
}

#[test]
fn a_reply_in_a_pending_review_after_a_lost_reply_is_read_back_and_saved() {
    let (folders, _folder) = seeded_pr_named(
        "review-read-back-reply-pending",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
        Some("PRR_recovered"),
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let candidate = candidate_comment("95", "Thanks", "octocat", after_send(), "PENDING");
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_replies(THREAD, &[candidate]),
        ],
    );

    send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.head, CommitSha::parse(RETURNED_HEAD));
    assert_eq!(read.pending.len(), 0);
    let thread = &read.reviews[0].threads[0];
    assert_eq!(thread.comments.len(), 2);
    assert_eq!(thread.comments[1].id, Some(ThreadCommentId::new(95)));
    assert_eq!(thread.comments[1].submission, Submission::Pending);
    assert_eq!(thread.replies, 0);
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
            "AddPullRequestReviewThreadReply",
            "ReadBackReviewReply"
        ]
    );
    session.stop(PLENTY);
}

#[test]
fn a_submitted_reply_after_a_lost_reply_is_read_back_and_saved() {
    let (folders, _folder) = seeded_pr_named(
        "review-read-back-reply-submitted",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
        Some("PRR_recovered"),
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

    send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.head, CommitSha::parse(RETURNED_HEAD));
    let thread = &read.reviews[0].threads[0];
    assert_eq!(thread.comments.len(), 2);
    assert_eq!(thread.comments[1].id, Some(ThreadCommentId::new(96)));
    assert_eq!(thread.comments[1].submission, Submission::Submitted);
    assert_eq!(thread.replies, 1);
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
            "AddPullRequestReviewThreadReply",
            "ReadBackReviewReply"
        ]
    );
    session.stop(PLENTY);
}

#[test]
fn read_back_matches_file_and_range_targets() {
    let cases = [
        ("file", file_target(), "Looks good"),
        ("range", range_target(), "Looks good"),
    ];
    for (name, target, body) in cases {
        let (folders, _folder) = seeded_pr(&format!("review-read-back-{name}"), vec![], vec![]);
        let (_, _, sent_at) = mark_for_write_tests(&folders);
        let place = new_thread_place(&target);
        draft_new_thread(&folders, &target, body, 1);
        let candidate = thread_candidate(
            "PRRT_recovered",
            &target,
            candidate_comment("71", body, "octocat", after_send(), "PENDING"),
            1,
        );
        let (session, _changes, _asked) = write_session(
            folders,
            vec![
                signed_in(),
                Err(Unreachable::WriteOutcomeUnknown),
                read_back_threads(&[candidate]),
            ],
        );

        send_new_thread(&session, &target, (body, 1), sent_at).unwrap();

        let saved = saved_text(&session, &place).unwrap();
        assert_eq!(saved.revision, UnsentRevision::new(2), "{name}");
        assert_eq!(saved.state, UnsentState::Empty, "{name}");
        session.stop(PLENTY);
    }
}

#[test]
fn read_back_accepts_current_or_original_coordinates() {
    let target = range_target();
    let (folders, _folder) = seeded_pr("review-read-back-moved", vec![], vec![]);
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let mut subject = read_back_subject(&target);
    subject["line"] = json!(13);
    subject["originalLine"] = json!(12);
    subject["startLine"] = json!(11);
    subject["originalStartLine"] = json!(10);
    let candidate = thread_candidate_with_subject(
        "PRRT_recovered",
        subject,
        candidate_comment("71", "Looks good", "octocat", after_send(), "PENDING"),
        1,
    );
    let (session, _changes, _asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_threads(&[candidate]),
        ],
    );

    send_new_thread(&session, &target, ("Looks good", 1), sent_at).unwrap();

    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(2));
    assert_eq!(saved.state, UnsentState::Empty);
    session.stop(PLENTY);
}

#[test]
fn read_back_runs_the_returned_placement_check() {
    let pr = LocalPr::build("read-back-placement", BASE_FILE, OLD_FILE, SHIFTED_FILE);
    pr.seed_new();
    seed_local_pr(&pr.folders, &pr.old_head, "main");
    let (_, _, sent_at) = mark_for_write_tests(&pr.folders);
    let target = line_target(&pr.old_head, Side::Right, 7, None);
    draft_new_thread(&pr.folders, &target, "Looks good", 1);
    let mut candidate = thread_candidate(
        "PRRT_recovered",
        &target,
        candidate_comment("71", "Looks good", "octocat", after_send(), "PENDING"),
        1,
    );
    candidate["pullRequest"]["headRefOid"] = json!(pr.new_head.as_str());
    candidate["line"] = json!(8);
    candidate["originalLine"] = json!(7);
    let (session, changes, _asked) = write_session(
        pr.folders.clone(),
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_threads(&[candidate]),
        ],
    );

    send_new_thread(&session, &target, ("Looks good", 1), sent_at).unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending[0].line_check,
        Some(crate::facts::pull_request_content::DraftLineCheck::CheckItsLine)
    );
    session.stop(PLENTY);
}

#[test]
fn read_back_matches_a_normalized_body() {
    let (folders, _folder) = seeded_pr("review-read-back-normalized", vec![], vec![]);
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let target = single_target();
    let place = new_thread_place(&target);
    let body = "Looks good  \r\nsecond line  ";
    draft_new_thread(&folders, &target, body, 1);
    let candidate = thread_candidate(
        "PRRT_recovered",
        &target,
        candidate_comment(
            "71",
            "Looks good\nsecond line",
            "octocat",
            after_send(),
            "PENDING",
        ),
        1,
    );
    let (session, _changes, _asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_threads(&[candidate]),
        ],
    );

    send_new_thread(&session, &target, (body, 1), sent_at).unwrap();

    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(2));
    assert_eq!(saved.state, UnsentState::Empty);
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn read_back_rejects_another_author_older_comment_or_wrong_anchor() {
    let single = single_target();
    let range = range_target();
    let after_send = after_send();
    let older = hours_ago(2);
    let wrong_line = {
        let mut subject = read_back_subject(&single);
        subject["line"] = json!(13);
        subject["originalLine"] = json!(13);
        thread_candidate_with_subject(
            "PRRT_recovered",
            subject,
            candidate_comment("71", "Looks good", "octocat", after_send, "PENDING"),
            1,
        )
    };
    let wrong_endpoint = {
        let mut subject = read_back_subject(&range);
        subject["startDiffSide"] = json!("RIGHT");
        thread_candidate_with_subject(
            "PRRT_recovered",
            subject,
            candidate_comment("71", "Looks good", "octocat", after_send, "PENDING"),
            1,
        )
    };
    let wrong_kind = thread_candidate_with_subject(
        "PRRT_recovered",
        json!({
            "path": PATH,
            "line": 1,
            "originalLine": 1,
            "diffSide": "RIGHT",
            "subjectType": "FILE",
        }),
        candidate_comment("71", "Looks good", "octocat", after_send, "PENDING"),
        1,
    );
    let cases = [
        (
            "another-author",
            single.clone(),
            thread_candidate(
                "PRRT_recovered",
                &single,
                candidate_comment(
                    "71",
                    "Looks good",
                    "another-reviewer",
                    after_send,
                    "PENDING",
                ),
                1,
            ),
        ),
        (
            "older",
            single.clone(),
            thread_candidate(
                "PRRT_recovered",
                &single,
                candidate_comment("71", "Looks good", "octocat", older, "PENDING"),
                1,
            ),
        ),
        ("wrong-line", single.clone(), wrong_line),
        ("wrong-kind", single.clone(), wrong_kind),
        ("wrong-range-endpoint", range.clone(), wrong_endpoint),
    ];
    for (name, target, candidate) in cases {
        let (folders, _folder) = seeded_pr(&format!("review-read-back-{name}"), vec![], vec![]);
        let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
        let place = new_thread_place(&target);
        draft_new_thread(&folders, &target, "Looks good", 1);
        let (session, _changes, asked) = write_session(
            folders,
            vec![
                signed_in(),
                Err(Unreachable::WriteOutcomeUnknown),
                read_back_threads(&[candidate]),
            ],
        );

        let problem = send_new_thread(&session, &target, ("Looks good", 1), sent_at).unwrap_err();

        assert_eq!(problem.kind, ErrorKind::WriteRefused, "{name}");
        assert_eq!(problem.message, "Not sent", "{name}");
        let saved = saved_text(&session, &place).unwrap();
        assert_eq!(saved.revision, UnsentRevision::new(1), "{name}");
        assert_eq!(
            saved.state,
            UnsentState::Draft {
                body: "Looks good".to_owned(),
                not_sent: true,
            },
            "{name}"
        );
        assert_eq!(
            gcmon_write_marks(&session),
            (Some(earlier), true, Some(earlier), Some(flagged)),
            "{name}"
        );
        assert_eq!(
            asked_operations(&asked),
            [
                "Viewer",
                "AddPullRequestReviewThread",
                "ReadBackReviewThread"
            ],
            "{name}"
        );
        session.stop(PLENTY);
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn read_back_rejects_another_author_older_comment_or_another_thread() {
    let after_send = after_send();
    let older = hours_ago(2);
    let mut other_review = candidate_comment("95", "Thanks", "octocat", after_send, "PENDING");
    other_review["pullRequestReview"]["id"] = json!("PRR_other");
    let cases = [
        (
            "reply-another-author",
            THREAD,
            candidate_comment("95", "Thanks", "another-reviewer", after_send, "PENDING"),
        ),
        (
            "reply-older",
            THREAD,
            candidate_comment("95", "Thanks", "octocat", older, "PENDING"),
        ),
        (
            "reply-other-thread",
            "PRRT_other",
            candidate_comment("95", "Thanks", "octocat", after_send, "PENDING"),
        ),
        ("reply-other-review", THREAD, other_review),
    ];
    for (name, returned_thread, candidate) in cases {
        let (folders, _folder) = seeded_pr_named(
            &format!("review-read-back-{name}"),
            vec![submitted_review(vec![thread_line(
                THREAD,
                Submission::Submitted,
            )])],
            vec![],
            Some("PRR_recovered"),
        );
        let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
        let place = reply_place(THREAD);
        draft_reply(&folders, THREAD, "Thanks", 1);
        let (session, _changes, asked) = write_session(
            folders,
            vec![
                signed_in(),
                Err(Unreachable::WriteOutcomeUnknown),
                read_back_replies(returned_thread, &[candidate]),
            ],
        );

        let problem = send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap_err();

        assert_eq!(problem.kind, ErrorKind::WriteRefused, "{name}");
        assert_eq!(problem.message, "Not sent", "{name}");
        let saved = saved_text(&session, &place).unwrap();
        assert_eq!(saved.revision, UnsentRevision::new(1), "{name}");
        assert_eq!(
            saved.state,
            UnsentState::Draft {
                body: "Thanks".to_owned(),
                not_sent: true,
            },
            "{name}"
        );
        assert_eq!(
            gcmon_write_marks(&session),
            (Some(earlier), true, Some(earlier), Some(flagged)),
            "{name}"
        );
        assert_eq!(
            asked_operations(&asked),
            [
                "Viewer",
                "AddPullRequestReviewThreadReply",
                "ReadBackReviewReply"
            ],
            "{name}"
        );
        session.stop(PLENTY);
    }
}

#[test]
#[expect(
    clippy::cognitive_complexity,
    reason = "a restart test checks the saved record, locked state and resumed recovery in one flow"
)]
#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
fn a_stalled_new_thread_check_restores_locked_and_resumes_without_sending_again() {
    let (folders, _folder) = seeded_pr("review-stall-new-thread", vec![], vec![]);
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let target = single_target();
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
                SendMode::PendingReview,
                sent_at,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    let problem = stop_stalled(stalled);
    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);

    // The Sending record kept every field read-back needs after a restart.
    let store = Store::open(&folders.database()).unwrap();
    let checks = store.pending_comment_checks().unwrap();
    assert_eq!(checks.len(), 1);
    let check = &checks[0];
    assert_eq!(check.key, UnsentKey::new_thread(gcmon(), 8, target.clone()));
    assert_eq!(check.revision, UnsentRevision::new(1));
    assert_eq!(check.subject, NodeId::new("PR_8".to_owned()));
    assert_eq!(check.account, Some(Login::new("octocat")));
    assert!(check.since >= before_check);
    assert!(check.since <= OffsetDateTime::now_utc());
    assert_eq!(check.sent_at, sent_at);
    assert_eq!(check.body, "Looks good");
    assert!(matches!(
        &check.target,
        PendingWriteTarget::NewThread { target: saved, .. } if saved == &target
    ));
    store.close();

    let candidate = thread_candidate(
        "PRRT_recovered",
        &target,
        candidate_comment("71", "Looks good", "octocat", after_send(), "PENDING"),
        1,
    );
    let (session2, changed2, asked2) = start_watched(
        folders.clone(),
        vec![
            Err(Unreachable::Offline),
            signed_in(),
            read_back_threads(&[candidate]),
        ],
    );
    assert_locked(&session2, &place, "Looks good", 1);
    assert!(changed2.try_recv().is_err(), "no verdict while offline");
    let duplicate = send_new_thread(&session2, &target, ("Looks good", 1), sent_at).unwrap_err();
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
    assert_eq!(read.pending.len(), 1);
    assert_eq!(read.pending[0].id, ThreadId::new("PRRT_recovered"));
    assert_eq!(
        read.pending[0].comments[0].id,
        Some(ThreadCommentId::new(71))
    );
    assert_eq!(
        gcmon_write_marks(&session2),
        (Some(sent_at), false, Some(earlier), Some(flagged))
    );
    assert_eq!(
        asked_operations(&asked2),
        ["Viewer", "ReadBackReviewThread"]
    );
    session2.stop(PLENTY);
    let store = Store::open(&folders.database()).unwrap();
    assert_eq!(store.pending_comment_checks().unwrap().len(), 0);
    store.close();
}

#[test]
#[expect(
    clippy::cognitive_complexity,
    reason = "a restart test checks the saved record, locked state, conflicts and no-match verdict together"
)]
#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
fn a_rate_limited_reply_check_stays_locked_until_it_finds_no_match() {
    let (folders, _folder) = seeded_pr_named(
        "review-stall-reply",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
        Some("PRR_pending"),
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let reset1 = OffsetDateTime::now_utc() + time::Duration::seconds(60);
    let (session1, _changes1, _asked1) = write_session(
        folders.clone(),
        vec![
            rate_limit::signed_in_below_the_floor(reset1),
            replied(504, "Gateway Timeout"),
        ],
    );
    let fetching1 = session1.fetching();
    let (checking, waiting) = mpsc::channel();
    let send = std::thread::spawn(move || {
        fetching1.send_review_reply(
            (gcmon(), 8),
            (
                ThreadId::new(THREAD),
                "Thanks".to_owned(),
                UnsentRevision::new(1),
                SendMode::PendingReview,
                sent_at,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    let problem = stop_after_checking(session1, waiting, send);
    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
    let store = Store::open(&folders.database()).unwrap();
    let checks = store.pending_comment_checks().unwrap();
    assert_eq!(checks.len(), 1);
    assert_eq!(
        checks[0].target,
        PendingWriteTarget::Reply {
            thread: ThreadId::new(THREAD),
            review: Some(NodeId::new("PRR_pending".to_owned())),
        }
    );
    store.close();

    let reset2 = OffsetDateTime::now_utc() + time::Duration::seconds(2);
    let (session2, changed2, asked2) = start_watched(
        folders.clone(),
        vec![
            rate_limit::signed_in_below_the_floor(reset2),
            read_back_replies(THREAD, &[]),
        ],
    );
    assert_locked(&session2, &place, "Thanks", 1);
    assert!(
        changed2.try_recv().is_err(),
        "no verdict while the rate limit holds"
    );
    let duplicate = send_reply(&session2, THREAD, ("Thanks", 1), sent_at).unwrap_err();
    assert_eq!(duplicate.kind, ErrorKind::WriteOutcomeUnknown);
    let resolve = session2
        .fetching()
        .change_thread(
            (gcmon(), 8),
            (ThreadId::new(THREAD), ThreadAction::Resolve, sent_at),
            None,
        )
        .unwrap_err();
    assert_eq!(resolve.kind, ErrorKind::WriteOutcomeUnknown);

    assert_eq!(changed2.recv_timeout(WAIT).unwrap().items, vec![8]);
    let saved = saved_text(&session2, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(1));
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: "Thanks".to_owned(),
            not_sent: true,
        }
    );
    assert_eq!(
        gcmon_write_marks(&session2),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert_eq!(asked_operations(&asked2), ["ReadBackReviewReply"]);
    session2.stop(PLENTY);
    let store = Store::open(&folders.database()).unwrap();
    assert_eq!(store.pending_comment_checks().unwrap().len(), 0);
    store.close();
}

#[test]
fn a_pending_check_with_a_mismatched_place_is_ignored_on_startup() {
    let (folders, _folder) = seeded_pr("review-mismatched-pending", vec![], vec![]);
    let now = OffsetDateTime::now_utc();
    let store = Store::open(&folders.database()).unwrap();
    store
        .save_pending_comment_check(&PendingCommentCheck {
            key: UnsentKey::reply(gcmon(), 8, ThreadId::new(THREAD)),
            revision: UnsentRevision::new(1),
            subject: NodeId::new("PR_8".to_owned()),
            account: Some(Login::new("octocat")),
            since: now,
            sent_at: now,
            body: "Mismatched".to_owned(),
            close: None,
            target: PendingWriteTarget::NewThread {
                target: single_target(),
                target_branch: None,
            },
        })
        .unwrap();
    store.close();

    let (session, _changes, asked) = start_watched(folders, vec![signed_in()]);
    assert!(asked.try_iter().next().is_none());
    session.stop(PLENTY);
}

#[test]
fn failed_sending_commit_for_review_writes_keeps_both_texts_and_sends_no_mutation() {
    let (folders, _folder) = seeded_pr_named(
        "review-failed-sending-commit",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
        Some("PRR_pending"),
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let target = single_target();
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 2);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let store = Store::open(&folders.database()).unwrap();
    crate::store::testing::refuse_sending(&store);
    store.close();
    let (session, changes, asked) = write_session(folders, vec![signed_in()]);

    let thread_problem =
        send_new_thread(&session, &target, ("Looks good", 2), sent_at).unwrap_err();
    assert_eq!(thread_problem.kind, ErrorKind::Internal);
    let reply_problem = send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap_err();
    assert_eq!(reply_problem.kind, ErrorKind::Internal);

    assert_eq!(
        saved_text(&session, &place),
        Some(SavedUnsent {
            revision: UnsentRevision::new(2),
            state: UnsentState::Draft {
                body: "Looks good".to_owned(),
                not_sent: false,
            },
        })
    );
    assert_eq!(
        saved_text(&session, &reply_place(THREAD)),
        Some(SavedUnsent {
            revision: UnsentRevision::new(1),
            state: UnsentState::Draft {
                body: "Thanks".to_owned(),
                not_sent: false,
            },
        })
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    assert!(changes.try_recv().is_err());
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_write_queued_behind_another_is_refused_when_the_repository_turns_read_only() {
    let (folders, _folder) = seeded_pr("review-queued-read-only", vec![], vec![]);
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let first_target = single_target();
    let second_target = range_target();
    draft_new_thread(&folders, &first_target, "First", 1);
    draft_new_thread(&folders, &second_target, "Second", 1);
    let (script, asked) = Scripted::new(vec![
        signed_in(),
        new_thread_answer(written_thread(
            NEW_THREAD,
            "PRR_2",
            "PENDING",
            line_subject(),
        )),
    ]);
    let (started, started_rx) = mpsc::channel();
    let (release, release_rx) = mpsc::channel();
    let transport = BlockingWrite {
        inner: script,
        started,
        release: Mutex::new(release_rx),
        blocked: AtomicBool::new(false),
    };
    let (mut settings, view) = latest::channel(listing(vec![RepositorySettings::new(gcmon())]));
    let connections = Connections::new(access(transport), HeardRequests::new().0, view);
    let (board, changes) = changes_board();
    let session = Session::start(board, Ok(folders), connections, HOURLY);

    let fetching = session.fetching();
    let first_write = first_target.clone();
    let first = std::thread::spawn(move || {
        fetching.send_review_thread(
            (gcmon(), 8),
            (
                first_write,
                "First".to_owned(),
                UnsentRevision::new(1),
                SendMode::PendingReview,
                sent_at,
            ),
            None,
        )
    });
    started_rx.recv_timeout(WAIT).unwrap();
    settings.set(&listing(vec![RepositorySettings {
        read_only: true,
        ..RepositorySettings::new(gcmon())
    }]));
    let fetching = session.fetching();
    let second_write = second_target.clone();
    let second = std::thread::spawn(move || {
        fetching.send_review_thread(
            (gcmon(), 8),
            (
                second_write,
                "Second".to_owned(),
                UnsentRevision::new(1),
                SendMode::PendingReview,
                sent_at,
            ),
            None,
        )
    });
    std::thread::sleep(Duration::from_millis(100));
    release.send(()).unwrap();

    assert!(first.join().unwrap().is_ok());
    let problem = second.join().unwrap().unwrap_err();
    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(
        problem.message,
        "Tsugiki sent nothing, as you chose Read-only in some-maintainer/gcmon's settings."
    );
    expect_written_change(&changes);
    assert!(changes.try_recv().is_err());
    let first_saved = saved_text(&session, &new_thread_place(&first_target)).unwrap();
    assert_eq!(first_saved.state, UnsentState::Empty);
    let second_saved = saved_text(&session, &new_thread_place(&second_target)).unwrap();
    assert_eq!(second_saved.revision, UnsentRevision::new(1));
    assert_eq!(
        second_saved.state,
        UnsentState::Draft {
            body: "Second".to_owned(),
            not_sent: false,
        }
    );
    drop(assert_only_operation(&asked, "AddPullRequestReviewThread"));
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_reply_without_a_pending_review_starts_one_and_replies_in_it() {
    let (folders, _folder) = seeded_pr(
        "review-reply-no-pending",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            started_review_answer("PRR_started", "PENDING"),
            reply_answer("94", "PRR_started", "PENDING", "Thanks"),
        ],
    );

    send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap();

    expect_written_change(&changes);
    assert!(changes.try_recv().is_err(), "one change is published");
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.head, CommitSha::parse(RETURNED_HEAD));
    assert_eq!(read.pending.len(), 0);
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some("PRR_started")
    );
    assert_eq!(read.reviews.len(), 1);
    let thread = &read.reviews[0].threads[0];
    assert_eq!(
        thread
            .comments
            .iter()
            .map(|comment| comment.submission)
            .collect::<Vec<_>>(),
        [Submission::Submitted, Submission::Pending]
    );
    assert_eq!(thread.replies, 0);
    let asked = accepted_review_operations(&session, &place, (earlier, flagged, sent_at), &asked);
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        [
            "Viewer",
            "AddPullRequestReview",
            "AddPullRequestReviewThreadReply"
        ]
    );
    assert_eq!(
        asked[1].1,
        json!({ "input": { "pullRequestId": "PR_8", "commitOID": HEAD } })
    );
    assert_eq!(
        asked[2].1,
        json!({ "input": {
            "pullRequestReviewId": "PRR_started",
            "pullRequestReviewThreadId": THREAD,
            "body": "Thanks",
        } })
    );
    session.stop(PLENTY);
}

#[test]
fn a_reply_finds_the_pending_review_after_an_unconfirmed_start() {
    let (folders, _folder) = seeded_pr(
        "review-reply-start-unknown-found",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
    );
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            find_pending_answer(Some("PRR_started")),
            reply_answer("98", "PRR_started", "PENDING", "Thanks"),
        ],
    );

    send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap();

    expect_written_change(&changes);
    assert!(changes.try_recv().is_err(), "one change is published");
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some("PRR_started")
    );
    assert_eq!(
        read.reviews[0].threads[0].comments[1].submission,
        Submission::Pending
    );
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Empty
    );
    let asked = written_operations(&asked);
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        [
            "Viewer",
            "AddPullRequestReview",
            "FindPendingReview",
            "AddPullRequestReviewThreadReply"
        ]
    );
    assert_eq!(asked[2].1["number"], json!(8));
    assert_eq!(
        asked[3].1["input"]["pullRequestReviewId"],
        json!("PRR_started")
    );
    session.stop(PLENTY);
}

#[test]
fn a_reply_checks_for_a_pending_review_before_starting_again() {
    let (folders, _folder) = seeded_pr(
        "review-reply-start-unknown-recheck",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
    );
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            find_pending_answer(None),
            started_review_answer("PRR_second", "PENDING"),
            reply_answer("99", "PRR_second", "PENDING", "Thanks"),
        ],
    );

    send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some("PRR_second")
    );
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Empty
    );
    let asked = written_operations(&asked);
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        [
            "Viewer",
            "AddPullRequestReview",
            "FindPendingReview",
            "AddPullRequestReview",
            "AddPullRequestReviewThreadReply"
        ]
    );
    assert_eq!(
        asked[4].1["input"]["pullRequestReviewId"],
        json!("PRR_second")
    );
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_retry_checks_for_the_pending_review_of_an_unresolved_start_before_starting_again() {
    let (folders, _folder) = seeded_pr(
        "review-reply-start-unknown-retry-found",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
    );
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            Err(Unreachable::Offline),
            find_pending_answer(Some("PRR_found")),
            reply_answer("99", "PRR_found", "PENDING", "Thanks"),
        ],
    );

    let problem = send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Offline);
    assert!(
        session
            .reader()
            .pending_review_start_unknown(&gcmon(), 8)
            .unwrap(),
        "the unresolved start is kept"
    );
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Draft {
            body: "Thanks".to_owned(),
            not_sent: false,
        }
    );

    send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some("PRR_found")
    );
    assert!(
        !session
            .reader()
            .pending_review_start_unknown(&gcmon(), 8)
            .unwrap(),
        "saving the found review resolves the start"
    );
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Empty
    );
    let asked = written_operations(&asked);
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        [
            "Viewer",
            "AddPullRequestReview",
            "FindPendingReview",
            "FindPendingReview",
            "AddPullRequestReviewThreadReply"
        ]
    );
    assert_eq!(
        asked[4].1["input"]["pullRequestReviewId"],
        json!("PRR_found")
    );
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_retry_starts_a_review_after_checking_an_unresolved_start_finds_none() {
    let (folders, _folder) = seeded_pr(
        "review-reply-start-unknown-retry-none",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
    );
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            Err(Unreachable::Offline),
            find_pending_answer(None),
            started_review_answer("PRR_second", "PENDING"),
            reply_answer("100", "PRR_second", "PENDING", "Thanks"),
        ],
    );

    let problem = send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Offline);
    assert!(
        session
            .reader()
            .pending_review_start_unknown(&gcmon(), 8)
            .unwrap()
    );

    send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some("PRR_second")
    );
    assert!(
        !session
            .reader()
            .pending_review_start_unknown(&gcmon(), 8)
            .unwrap()
    );
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Empty
    );
    let asked = written_operations(&asked);
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        [
            "Viewer",
            "AddPullRequestReview",
            "FindPendingReview",
            "FindPendingReview",
            "AddPullRequestReview",
            "AddPullRequestReviewThreadReply"
        ]
    );
    assert_eq!(
        asked[5].1["input"]["pullRequestReviewId"],
        json!("PRR_second")
    );
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_reply_keeps_the_started_review_and_unsent_text_when_the_reply_fails() {
    let (folders, _folder) = seeded_pr(
        "review-reply-start-reply-refused",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            started_review_answer("PRR_started", "PENDING"),
            reply_ok(r#"{"errors":[{"type":"UNPROCESSABLE","message":"Validation failed"}]}"#),
            find_pending_answer(Some("PRR_started")),
            reply_answer("99", "PRR_started", "PENDING", "Thanks"),
        ],
    );

    let problem = send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(problem.message, "GitHub said: Validation failed");
    expect_written_change(&changes);
    assert!(changes.try_recv().is_err(), "one change is published");
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some("PRR_started")
    );
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Draft {
            body: "Thanks".to_owned(),
            not_sent: false,
        }
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );

    send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap();

    expect_written_change(&changes);
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Empty
    );
    let asked = written_operations(&asked);
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        [
            "Viewer",
            "AddPullRequestReview",
            "AddPullRequestReviewThreadReply",
            "FindPendingReview",
            "AddPullRequestReviewThreadReply"
        ]
    );
    assert_eq!(
        asked[4].1["input"]["pullRequestReviewId"],
        json!("PRR_started")
    );
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_reply_stays_unsent_when_github_closes_the_review_between_the_writes() {
    let (folders, _folder) = seeded_pr_named(
        "review-reply-review-closed-between",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![thread_line("PRRT_draft", Submission::Pending)],
        None,
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            started_review_answer("PRR_started", "PENDING"),
            reply_ok(
                r#"{"errors":[{"type":"NOT_FOUND","message":"Could not resolve to a node."}]}"#,
            ),
            find_pending_answer(None),
            no_pending_review_content(),
        ],
    );
    assert!(
        session.reader().pending_review(&gcmon(), 8).unwrap(),
        "cached drafts look like an open review before reconciliation"
    );

    let problem = send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NotFound);
    expect_written_change(&changes);
    assert_eq!(
        changes.recv_timeout(WAIT).unwrap().items,
        vec![8],
        "the refresh after reconciliation publishes its change"
    );
    assert!(changes.try_recv().is_err(), "two changes are published");
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.pending_review_id, None);
    assert!(
        read.pending.is_empty(),
        "the refresh removes the stale draft rows"
    );
    assert!(!session.reader().pending_review(&gcmon(), 8).unwrap());
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Draft {
            body: "Thanks".to_owned(),
            not_sent: false,
        }
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    let asked = written_operations(&asked);
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        [
            "Viewer",
            "AddPullRequestReview",
            "AddPullRequestReviewThreadReply",
            "FindPendingReview",
            "FetchPullRequestContent"
        ]
    );
    session.stop(PLENTY);
}

#[test]
fn a_reply_reports_two_review_starts_with_unknown_outcomes() {
    let (folders, _folder) = seeded_pr(
        "review-reply-start-unknown-twice",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            find_pending_answer(None),
            Err(Unreachable::WriteOutcomeUnknown),
            find_pending_answer(None),
        ],
    );

    let problem = send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(
        problem.message,
        "Tsugiki couldn't confirm whether GitHub started your review. Try again."
    );
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.pending_review_id, None);
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Draft {
            body: "Thanks".to_owned(),
            not_sent: false,
        }
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert!(changes.try_recv().is_err());
    let asked = written_operations(&asked);
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        [
            "Viewer",
            "AddPullRequestReview",
            "FindPendingReview",
            "AddPullRequestReview",
            "FindPendingReview"
        ]
    );
    session.stop(PLENTY);
}

#[test]
fn a_reply_keeps_a_started_review_when_saving_its_sending_record_fails() {
    let (folders, _folder) = seeded_pr(
        "review-reply-start-sending-fails",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let store = Store::open(&folders.database()).unwrap();
    crate::store::testing::refuse_sending(&store);
    store.close();
    let (session, changes, asked) = write_session(
        folders,
        vec![signed_in(), started_review_answer("PRR_started", "PENDING")],
    );

    let problem = send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Internal);
    expect_written_change(&changes);
    assert!(changes.try_recv().is_err(), "one change is published");
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some("PRR_started")
    );
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Draft {
            body: "Thanks".to_owned(),
            not_sent: false,
        }
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    let asked = written_operations(&asked);
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        ["Viewer", "AddPullRequestReview"]
    );
    session.stop(PLENTY);
}

#[test]
fn a_reply_refuses_when_the_started_review_is_not_pending() {
    let (folders, _folder) = seeded_pr(
        "review-reply-start-not-pending",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            started_review_answer("PRR_started", "COMMENTED"),
            find_pending_answer(None),
        ],
    );

    let problem = send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(
        problem.message,
        "GitHub returned a review that isn't pending."
    );
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.pending_review_id, None);
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Draft {
            body: "Thanks".to_owned(),
            not_sent: false,
        }
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert!(changes.try_recv().is_err());
    let asked = written_operations(&asked);
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        ["Viewer", "AddPullRequestReview", "FindPendingReview"]
    );
    session.stop(PLENTY);
}

#[test]
fn a_reply_keeps_the_start_refusal_when_the_pending_review_check_fails() {
    let (folders, _folder) = seeded_pr(
        "review-reply-start-refused-check-fails",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
    );
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            reply_ok(
                r#"{"errors":[{"type":"UNPROCESSABLE","message":"User can only have one pending review per pull request."}]}"#,
            ),
            Err(Unreachable::Offline),
        ],
    );

    let problem = send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(
        problem.message,
        "GitHub said: User can only have one pending review per pull request."
    );
    assert!(
        !session
            .reader()
            .pending_review_start_unknown(&gcmon(), 8)
            .unwrap()
    );
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Draft {
            body: "Thanks".to_owned(),
            not_sent: false,
        }
    );
    assert!(changes.try_recv().is_err());
    let asked = written_operations(&asked);
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        ["Viewer", "AddPullRequestReview", "FindPendingReview"]
    );
    session.stop(PLENTY);
}

#[test]
fn a_reply_joins_the_pending_review_github_names_when_starting_one_is_refused() {
    let (folders, _folder) = seeded_pr(
        "review-reply-start-refused-join",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            reply_ok(
                r#"{"errors":[{"type":"UNPROCESSABLE","message":"User can only have one pending review per pull request."}]}"#,
            ),
            find_pending_answer(Some("PRR_existing")),
            reply_answer("98", "PRR_existing", "PENDING", "Thanks"),
        ],
    );

    send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap();

    expect_written_change(&changes);
    assert!(changes.try_recv().is_err(), "one change is published");
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some("PRR_existing")
    );
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Empty
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(sent_at), false, Some(earlier), Some(flagged))
    );
    let asked = written_operations(&asked);
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        [
            "Viewer",
            "AddPullRequestReview",
            "FindPendingReview",
            "AddPullRequestReviewThreadReply"
        ]
    );
    assert_eq!(
        asked[3].1["input"]["pullRequestReviewId"],
        json!("PRR_existing")
    );
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_reply_whose_review_is_no_longer_pending_reconciles_with_github() {
    for (found, expected) in [(Some("PRR_other"), Some("PRR_other")), (None, None)] {
        let name = format!("review-reply-stale-{}", found.unwrap_or("none"));
        let (folders, _folder) = seeded_pr_named(
            &name,
            vec![submitted_review(vec![thread_line(
                THREAD,
                Submission::Submitted,
            )])],
            vec![thread_line("PRRT_draft", Submission::Pending)],
            None,
        );
        let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
        let place = reply_place(THREAD);
        draft_reply(&folders, THREAD, "Thanks", 1);
        let refresh = match found {
            Some(review) => pending_review_content(review),
            None => no_pending_review_content(),
        };
        let (session, changes, asked) = write_session(
            folders,
            vec![
                signed_in(),
                started_review_answer("PRR_started", "PENDING"),
                reply_ok(
                    r#"{"errors":[{"type":"UNPROCESSABLE","message":"Pull request review is not pending."}]}"#,
                ),
                find_pending_answer(found),
                refresh,
            ],
        );

        let problem = send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap_err();

        assert_eq!(problem.kind, ErrorKind::QueryRefused, "{name}");
        expect_written_change(&changes);
        assert_eq!(
            changes.recv_timeout(WAIT).unwrap().items,
            vec![8],
            "{name}: the refresh after reconciliation publishes its change"
        );
        assert!(
            changes.try_recv().is_err(),
            "{name}: two changes are published"
        );
        let read = session
            .reader()
            .pull_request_content(&gcmon(), 8)
            .unwrap()
            .unwrap();
        assert_eq!(
            read.pending_review_id.as_ref().map(NodeId::as_str),
            expected,
            "{name}"
        );
        assert!(
            read.pending.is_empty(),
            "{name}: the refresh removes the stale draft rows"
        );
        assert_eq!(
            session.reader().pending_review(&gcmon(), 8).unwrap(),
            expected.is_some(),
            "{name}"
        );
        assert_eq!(
            saved_text(&session, &place).unwrap().state,
            UnsentState::Draft {
                body: "Thanks".to_owned(),
                not_sent: false,
            },
            "{name}"
        );
        assert_eq!(
            gcmon_write_marks(&session),
            (Some(earlier), true, Some(earlier), Some(flagged)),
            "{name}"
        );
        let asked = written_operations(&asked);
        assert_eq!(
            asked
                .iter()
                .map(|(operation, _)| operation.as_str())
                .collect::<Vec<_>>(),
            [
                "Viewer",
                "AddPullRequestReview",
                "AddPullRequestReviewThreadReply",
                "FindPendingReview",
                "FetchPullRequestContent"
            ],
            "{name}"
        );
        session.stop(PLENTY);
    }
}

#[test]
fn a_reply_reports_a_started_review_the_store_cannot_save() {
    let (folders, _folder) = seeded_pr(
        "review-reply-save-review-fails",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let (session, changes, asked) = write_session_refusing_pending_reviews(
        folders,
        vec![signed_in(), started_review_answer("PRR_started", "PENDING")],
    );

    let problem = send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Internal);
    assert_eq!(
        problem.message,
        "GitHub started a Pending review, but Tsugiki couldn't save it. Tsugiki can't write to \
         its database"
    );
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.pending_review_id, None);
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Draft {
            body: "Thanks".to_owned(),
            not_sent: false,
        }
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert!(changes.try_recv().is_err());
    let asked = written_operations(&asked);
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        ["Viewer", "AddPullRequestReview"]
    );
    session.stop(PLENTY);
}

#[test]
fn a_reply_reports_a_stale_review_the_store_cannot_clear() {
    let (folders, _folder) = seeded_pr_named(
        "review-reply-clear-stale-fails",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
        Some("PRR_pending"),
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let (session, changes, asked) = write_session_refusing_pending_reviews(
        folders,
        vec![
            signed_in(),
            reply_ok(
                r#"{"errors":[{"type":"NOT_FOUND","message":"Could not resolve to a node."}]}"#,
            ),
            find_pending_answer(None),
        ],
    );

    let problem = send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NotFound);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some("PRR_pending")
    );
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Draft {
            body: "Thanks".to_owned(),
            not_sent: false,
        }
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert!(changes.try_recv().is_err());
    let asked = written_operations(&asked);
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        [
            "Viewer",
            "AddPullRequestReviewThreadReply",
            "FindPendingReview"
        ]
    );
    session.stop(PLENTY);
}

#[test]
fn a_not_found_reply_keeps_a_pending_review_that_is_still_open() {
    let (folders, _folder) = seeded_pr_named(
        "review-reply-not-found-thread-gone",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
        Some("PRR_pending"),
    );
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            reply_ok(
                r#"{"errors":[{"type":"NOT_FOUND","message":"Could not resolve to a node."}]}"#,
            ),
            find_pending_answer(Some("PRR_pending")),
        ],
    );

    let problem = send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NotFound);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some("PRR_pending")
    );
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Draft {
            body: "Thanks".to_owned(),
            not_sent: false,
        }
    );
    assert!(changes.try_recv().is_err());
    let asked = written_operations(&asked);
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        [
            "Viewer",
            "AddPullRequestReviewThreadReply",
            "FindPendingReview"
        ]
    );
    session.stop(PLENTY);
}

#[test]
fn success_preserves_text_newer_than_the_submitted_revision() {
    let (folders, _folder) = seeded_pr("review-thread-newer-text", vec![], vec![]);
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let target = single_target();
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Newer", 2);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            new_thread_answer(written_thread(
                NEW_THREAD,
                "PRR_2",
                "PENDING",
                line_subject(),
            )),
        ],
    );

    send_new_thread(&session, &target, ("Looks good", 1), sent_at).unwrap();

    expect_written_change(&changes);
    assert!(changes.try_recv().is_err(), "one change is published");
    let saved = saved_text(&session, &place).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(2));
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: "Newer".to_owned(),
            not_sent: false,
        }
    );
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.pending.len(), 1);
    drop(assert_only_operation(&asked, "AddPullRequestReviewThread"));
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn replays_the_scripted_review_thread_fixtures() {
    for (scenario, target, subject) in [
        (
            "thread-single-line",
            single_target(),
            Subject::Line {
                side: Side::Right,
                line: Some(1),
                original: Some(1),
                start: None,
            },
        ),
        (
            "thread-range",
            range_target(),
            Subject::Line {
                side: Side::Right,
                line: Some(3),
                original: Some(3),
                start: Some(NewThreadStart {
                    side: Side::Right,
                    line: 1,
                }),
            },
        ),
        ("thread-file", file_target(), Subject::File),
    ] {
        let (folders, _folder) = seeded_pr(&format!("replay-{scenario}"), vec![], vec![]);
        let (_, _, sent_at) = mark_for_write_tests(&folders);
        draft_new_thread(&folders, &target, "Fixture thread", 1);
        let dir = recordings().join("pr-1173").join(scenario);
        let recording: Value = serde_json::from_str(
            &std::fs::read_to_string(dir.join("AddPullRequestReviewThread.json")).unwrap(),
        )
        .unwrap();
        let fixture_head = recording["body"]["data"]["addPullRequestReviewThread"]["thread"]
            ["pullRequest"]["headRefOid"]
            .as_str()
            .and_then(CommitSha::parse)
            .unwrap();
        let (board, changes) = changes_board();
        let session = Session::start(
            board,
            Ok(folders),
            reaching(access(ReplayedWrites(Replayer::new(dir)))),
            HOURLY,
        );

        send_new_thread(&session, &target, ("Fixture thread", 1), sent_at).unwrap();

        expect_written_change(&changes);
        let read = session
            .reader()
            .pull_request_content(&gcmon(), 8)
            .unwrap()
            .unwrap();
        assert_eq!(read.head, Some(fixture_head), "{scenario}");
        assert_eq!(read.pending.len(), 1, "{scenario}");
        assert_eq!(read.pending[0].path, "test-fixture.txt", "{scenario}");
        assert_eq!(read.pending[0].subject, subject, "{scenario}");
        assert_eq!(
            read.pending[0].comments[0].submission,
            Submission::Pending,
            "{scenario}"
        );
        assert_eq!(
            saved_text(&session, &new_thread_place(&target))
                .unwrap()
                .state,
            UnsentState::Empty,
            "{scenario}"
        );
        session.stop(PLENTY);
    }
}

#[test]
#[expect(
    clippy::cognitive_complexity,
    reason = "a test replays the reply scenarios and both null-payload fixtures"
)]
#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
fn replays_the_scripted_review_reply_and_null_fixtures() {
    for (scenario, cached, replies) in [("reply-start", false, 0), ("reply-pending", true, 0)] {
        let dir = recordings().join("pr-1173").join(scenario);
        let recorded: Value = serde_json::from_str(
            &std::fs::read_to_string(dir.join("AddPullRequestReviewThreadReply.json")).unwrap(),
        )
        .unwrap();
        let review_id = recorded["body"]["data"]["addPullRequestReviewThreadReply"]["comment"]
            ["pullRequestReview"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let (folders, _folder) = seeded_pr_named(
            &format!("replay-{scenario}"),
            vec![submitted_review(vec![thread_line(
                THREAD,
                Submission::Submitted,
            )])],
            vec![],
            cached.then_some(review_id.as_str()),
        );
        let (_, _, sent_at) = mark_for_write_tests(&folders);
        draft_reply(&folders, THREAD, "Thanks", 1);
        let (board, changes) = changes_board();
        let session = Session::start(
            board,
            Ok(folders),
            reaching(access(ReplayedWrites(Replayer::new(dir)))),
            HOURLY,
        );

        send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap();

        expect_written_change(&changes);
        assert!(changes.try_recv().is_err(), "one change is published");
        let read = session
            .reader()
            .pull_request_content(&gcmon(), 8)
            .unwrap()
            .unwrap();
        assert_eq!(
            read.pending_review_id.as_ref().map(NodeId::as_str),
            Some(review_id.as_str()),
            "{scenario}"
        );
        assert!(read.pending.is_empty(), "{scenario}");
        let thread = &read.reviews[0].threads[0];
        assert_eq!(thread.comments.len(), 2, "{scenario}");
        assert_eq!(
            thread.comments[1].submission,
            Submission::Pending,
            "{scenario}"
        );
        assert_eq!(thread.replies, replies, "{scenario}");
        session.stop(PLENTY);
    }

    let (folders, _folder) = seeded_pr("replay-thread-null", vec![], vec![]);
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let target = single_target();
    let place = new_thread_place(&target);
    draft_new_thread(&folders, &target, "Looks good", 1);
    let dir = recordings().join("pr-1173").join("thread-null");
    let (board, changes) = changes_board();
    let session = Session::start(
        board,
        Ok(folders),
        reaching(access(ReplayedWrites(Replayer::new(dir)))),
        HOURLY,
    );

    let problem = send_new_thread(&session, &target, ("Looks good", 1), sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(problem.message, "GitHub returned no review thread.");
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Draft {
            body: "Looks good".to_owned(),
            not_sent: false,
        }
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert!(changes.try_recv().is_err());
    session.stop(PLENTY);

    let (folders, _folder) = seeded_pr_named(
        "replay-reply-null",
        vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        vec![],
        Some("PRR_pending"),
    );
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let place = reply_place(THREAD);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let dir = recordings().join("pr-1173").join("reply-null");
    let (board, changes) = changes_board();
    let session = Session::start(
        board,
        Ok(folders),
        reaching(access(ReplayedWrites(Replayer::new(dir)))),
        HOURLY,
    );

    let problem = send_reply(&session, THREAD, ("Thanks", 1), sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(problem.message, "GitHub returned no review comment.");
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Draft {
            body: "Thanks".to_owned(),
            not_sent: false,
        }
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert!(changes.try_recv().is_err());
    session.stop(PLENTY);
}

struct BlockingWrite {
    inner: Scripted,
    started: Sender<()>,
    release: Mutex<Receiver<()>>,
    blocked: AtomicBool,
}

impl Transport for BlockingWrite {
    fn post(&self, token: &Token, request: &Request<'_>) -> Result<Reply, Unreachable> {
        self.inner.post(token, request)
    }

    fn write(
        &self,
        token: &Token,
        writable: &WritableRepository,
        sent: (&crate::github::Write, Selection<'_>),
    ) -> Result<Reply, Unreachable> {
        if !self.blocked.swap(true, Ordering::SeqCst) {
            self.started.send(()).unwrap_or(());
            let release = self
                .release
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            release.recv_timeout(WAIT).unwrap_or(());
        }
        self.inner.write(token, writable, sent)
    }
}

#[test]
fn a_mixed_side_range_may_have_a_larger_start_line_number() {
    let mixed = NewThreadTarget::Line {
        path: PATH.to_owned(),
        side: Side::Right,
        line: 5,
        start: Some(NewThreadStart {
            side: Side::Left,
            line: 6,
        }),
        head: head(),
    };
    assert_eq!(mixed.refusal(), None);

    let reversed = NewThreadTarget::Line {
        path: PATH.to_owned(),
        side: Side::Right,
        line: 5,
        start: Some(NewThreadStart {
            side: Side::Right,
            line: 6,
        }),
        head: head(),
    };
    assert_eq!(
        reversed.refusal(),
        Some("A review thread's range must start at or before its end line.")
    );
}

#[test]
#[expect(
    clippy::cognitive_complexity,
    reason = "a test checks each invalid target and the thread of another PR before transport"
)]
#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
fn an_invalid_target_or_a_thread_of_another_pr_is_refused_before_transport() {
    let (folders, _folder) = seeded_pr("review-invalid-target", vec![], vec![]);
    let store = Store::open(&folders.database()).unwrap();
    let other = PullRequestContent {
        conversation: IssueContent {
            id: Some(NodeId::new("PR_9".to_owned())),
            ..empty_conversation()
        },
        reviews: vec![submitted_review(vec![thread_line(
            THREAD,
            Submission::Submitted,
        )])],
        earlier_reviews: 0,
        head: Some(head()),
        pending: Vec::new(),
        pending_review_id: None,
    };
    store
        .save_pull_request_content(&gcmon(), 9, (other, hours_ago(1)))
        .unwrap();
    store.close();
    let target = single_target();
    draft_new_thread(&folders, &target, "Looks good", 1);
    draft_reply(&folders, THREAD, "Thanks", 1);
    let (session, changes, asked) = write_session(folders, vec![signed_in()]);

    for (invalid, expected) in [
        (
            NewThreadTarget::Line {
                path: String::new(),
                side: Side::Right,
                line: 1,
                start: None,
                head: head(),
            },
            "A review thread needs a file path.",
        ),
        (
            NewThreadTarget::Line {
                path: PATH.to_owned(),
                side: Side::Right,
                line: 0,
                start: None,
                head: head(),
            },
            "A review thread's line must be between 1 and 2147483647.",
        ),
        (
            NewThreadTarget::Line {
                path: PATH.to_owned(),
                side: Side::Right,
                line: 5,
                start: Some(NewThreadStart {
                    side: Side::Right,
                    line: 6,
                }),
                head: head(),
            },
            "A review thread's range must start at or before its end line.",
        ),
        (
            NewThreadTarget::Line {
                path: PATH.to_owned(),
                side: Side::Right,
                line: 5,
                start: Some(NewThreadStart {
                    side: Side::Left,
                    line: 0,
                }),
                head: head(),
            },
            "A review thread's start line must be between 1 and 2147483647.",
        ),
    ] {
        let problem =
            send_new_thread(&session, &invalid, ("Looks good", 1), hours_ago(1)).unwrap_err();
        assert_eq!(problem.kind, ErrorKind::QueryRefused);
        assert_eq!(problem.message, expected);
    }
    let problem = send_reply(&session, THREAD, ("Thanks", 1), hours_ago(1)).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "Tsugiki hasn't read this review thread from GitHub yet. Open the PR again, and try once it has."
    );

    assert!(changes.try_recv().is_err());
    let asked = written_operations(&asked);
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        ["Viewer"]
    );
    let saved = saved_text(&session, &new_thread_place(&target)).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(1));
    assert!(matches!(saved.state, UnsentState::Draft { .. }));
    let saved_reply = saved_text(&session, &reply_place(THREAD)).unwrap();
    assert_eq!(saved_reply.revision, UnsentRevision::new(1));
    assert!(matches!(saved_reply.state, UnsentState::Draft { .. }));
    session.stop(PLENTY);
}

const BASE_FILE: &str = "alpha\nbravo\ncharlie\ndelta\necho\nfoxtrot\ngolf\nhotel\nindia\njuliet\n";
const OLD_FILE: &str =
    "alpha\nbravo\ncharlie\ndelta\nxray\necho\nfoxtrot\ngolf\nhotel\nindia\njuliet\n";
const SHIFTED_FILE: &str = "inserted one\ninserted two\nalpha\nbravo\ncharlie\ndelta\nxray\necho\nfoxtrot\ngolf\nhotel\nindia\njuliet\n";
const CHANGED_FILE: &str =
    "alpha\nbravo\ncharlie\ndelta\nxray\necho\nfoxtrot changed\ngolf\nhotel\nindia\njuliet\n";

/// A local remote and its mirror for `gcmon`'s PR #8, with two PR commits: `old_head`, whose file is
/// `old`, and `new_head`, whose file is `new`. The mirror starts with `main` and `old_head`, while the
/// remote's PR ref points at `new_head`, so the Mirror worker fetches it when asked.
struct LocalPr {
    folders: Folders,
    remotes: PathBuf,
    mirror: PathBuf,
    old_head: CommitSha,
    new_head: CommitSha,
    _root: TempPath,
}

impl LocalPr {
    fn build(name: &str, base: &str, old: &str, new: &str) -> Self {
        let root = crate::testing::temp_path(&format!("review-remap-{name}"));
        let folders = one_folder(&root.join("data"));
        fs::create_dir_all(&folders.data).unwrap();
        let remotes = root.join("remotes");
        fs::create_dir_all(&remotes).unwrap();
        let repository = gcmon().to_string();
        tsugiki_test_git::remote(&remotes, &repository);
        let work = remotes.join("work").join(&repository);
        let bare_mirror = remotes.join(format!("{repository}.git"));
        write_file(&work, PATH, base);
        run_git(&work, &["add", PATH]);
        run_git(&work, &["commit", "-qm", "Base file"]);
        let bare_text = bare_mirror.to_string_lossy().into_owned();
        run_git(&work, &["push", "-q", &bare_text, "HEAD:refs/heads/main"]);
        run_git(&work, &["switch", "-qc", "pr"]);
        write_file(&work, PATH, old);
        let old_head = CommitSha::parse(&tsugiki_test_git::commit(&work, "PR one")).unwrap();
        run_git(&work, &["push", "-q", &bare_text, "HEAD:refs/pull/8/head"]);
        write_file(&work, PATH, new);
        let new_head = CommitSha::parse(&tsugiki_test_git::commit(&work, "PR two")).unwrap();
        let mirror = folders.mirror(&gcmon());
        fs::create_dir_all(mirror.parent().unwrap()).unwrap();
        let mirror_text = mirror.to_string_lossy().into_owned();
        run_git(&root, &["clone", "-q", "--bare", &bare_text, &mirror_text]);
        run_git(
            &mirror,
            &[
                "fetch",
                "-q",
                "origin",
                "+refs/pull/8/head:refs/tsugiki/pull/8/head",
            ],
        );
        run_git(&work, &["push", "-q", &bare_text, "HEAD:refs/pull/8/head"]);
        Self {
            folders,
            remotes,
            mirror,
            old_head,
            new_head,
            _root: root,
        }
    }

    /// Fetches `new_head` into the mirror, as a diff of the newer head would have.
    fn seed_new(&self) {
        run_git(
            &self.mirror,
            &[
                "fetch",
                "-q",
                "origin",
                "+refs/pull/8/head:refs/tsugiki/pull/8/head",
            ],
        );
    }

    fn start_mirrors(&self) -> Mirrors {
        Mirrors::start(
            Ok(self.folders.clone()),
            Remotes::under(tsugiki_test_git::url(&self.remotes)),
            Announce::cloning_only(Box::new(|_| {})),
        )
    }
}

fn write_file(work: &Path, relative: &str, text: &str) {
    let path = work.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn seed_local_pr(folders: &Folders, head: &CommitSha, target_branch: &str) {
    let store = Store::open(&folders.database()).unwrap();
    let content = PullRequestContent {
        conversation: IssueContent {
            id: Some(NodeId::new("PR_8".to_owned())),
            ..empty_conversation()
        },
        reviews: Vec::new(),
        earlier_reviews: 0,
        head: Some(head.clone()),
        pending: Vec::new(),
        pending_review_id: None,
    };
    store
        .save_pull_request_content(&gcmon(), 8, (content, hours_ago(1)))
        .unwrap();
    store
        .save_pull_requests(
            &gcmon(),
            vec![PullRequestFacts {
                head: Some(head.clone()),
                target_branch: target_branch.to_owned(),
                ..pr_facts(8)
            }],
        )
        .unwrap();
    store.close();
}

fn line_target(
    head: &CommitSha,
    side: Side,
    line: u32,
    start: Option<(Side, u32)>,
) -> NewThreadTarget {
    NewThreadTarget::Line {
        path: PATH.to_owned(),
        side,
        line,
        start: start.map(|(side, line)| NewThreadStart { side, line }),
        head: head.clone(),
    }
}

fn written_thread_at(head: &CommitSha, line: u32, side: &str) -> Value {
    written_thread_span_at(head, (line, side), None)
}

/// GitHub's written thread on lines `end` at `head`, starting at `start` when it covers a range.
fn written_thread_span_at(
    head: &CommitSha,
    (line, side): (u32, &str),
    start: Option<(u32, &str)>,
) -> Value {
    let mut subject = json!({
        "path": PATH,
        "line": line,
        "originalLine": line,
        "diffSide": side,
        "subjectType": "LINE",
    });
    if let Some((start_line, start_side)) = start {
        subject["startLine"] = json!(start_line);
        subject["originalStartLine"] = json!(start_line);
        subject["startDiffSide"] = json!(start_side);
    }
    written_thread_json(WrittenThread {
        id: NEW_THREAD,
        review: "PRR_2",
        review_state: "PENDING",
        head: head.as_str(),
        subject,
    })
}

fn local_session(
    folders: Folders,
    requests: MirrorRequests,
    replies: Vec<Result<Reply, Unreachable>>,
) -> (Session, Receiver<Change>, Receiver<(String, Value)>) {
    let (script, asked) = Scripted::new(replies);
    let connections = Connections::new(
        access(script),
        requests,
        listed(vec![RepositorySettings::new(gcmon())]),
    );
    let (board, changes) = changes_board();
    let session = Session::start(board, Ok(folders), connections, HOURLY);
    (session, changes, asked)
}

fn reopened_pending(folders: &Folders) -> Vec<ThreadLine> {
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(&folders.database()).unwrap();
    let content = reader
        .read_snapshot(&gcmon(), |snapshot| snapshot.pull_request_content(8))
        .unwrap()
        .unwrap();
    open.close();
    content.pending
}

#[test]
fn inserted_lines_above_a_selection_shift_the_review_thread_payload() {
    let pr = LocalPr::build("single-shift", BASE_FILE, OLD_FILE, SHIFTED_FILE);
    seed_local_pr(&pr.folders, &pr.new_head, "main");
    let (_, _, sent_at) = mark_for_write_tests(&pr.folders);
    let target = line_target(&pr.old_head, Side::Right, 7, None);
    let place = new_thread_place(&target);
    draft_new_thread(&pr.folders, &target, "Looks good", 1);
    let mirrors = pr.start_mirrors();
    let (session, changes, asked) = local_session(
        pr.folders.clone(),
        mirrors.requests(),
        vec![
            signed_in(),
            new_thread_answer(written_thread_at(&pr.new_head, 9, "RIGHT")),
        ],
    );

    send_new_thread(&session, &target, ("Looks good", 1), sent_at).unwrap();

    expect_written_change(&changes);
    assert!(changes.try_recv().is_err());
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    let thread = &read.pending[0];
    assert_eq!(thread.path, PATH);
    assert_eq!(
        thread.subject,
        Subject::Line {
            side: Side::Right,
            line: Some(9),
            original: Some(9),
            start: None,
        }
    );
    assert_eq!(thread.line_check, None);
    let variables = assert_only_operation(&asked, "AddPullRequestReviewThread");
    assert_eq!(
        variables,
        json!({ "input": {
            "pullRequestId": "PR_8",
            "path": PATH,
            "body": "Looks good",
            "line": 9,
            "side": "RIGHT",
        } })
    );
    assert_eq!(
        saved_text(&session, &place).unwrap().state,
        UnsentState::Empty
    );
    session.stop(PLENTY);
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn a_mixed_range_maps_its_left_and_right_endpoints() {
    let pr = LocalPr::build("mixed-shift", BASE_FILE, OLD_FILE, SHIFTED_FILE);
    seed_local_pr(&pr.folders, &pr.new_head, "main");
    let (_, _, sent_at) = mark_for_write_tests(&pr.folders);
    let target = line_target(&pr.old_head, Side::Right, 8, Some((Side::Left, 5)));
    draft_new_thread(&pr.folders, &target, "Looks good", 1);
    let mirrors = pr.start_mirrors();
    let (session, changes, asked) = local_session(
        pr.folders.clone(),
        mirrors.requests(),
        vec![
            signed_in(),
            new_thread_answer(written_thread_span_at(
                &pr.new_head,
                (10, "RIGHT"),
                Some((5, "LEFT")),
            )),
        ],
    );

    send_new_thread(&session, &target, ("Looks good", 1), sent_at).unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending[0].subject,
        Subject::Line {
            side: Side::Right,
            line: Some(10),
            original: Some(10),
            start: Some(NewThreadStart {
                side: Side::Left,
                line: 5,
            }),
        }
    );
    let variables = assert_only_operation(&asked, "AddPullRequestReviewThread");
    assert_eq!(
        variables,
        json!({ "input": {
            "pullRequestId": "PR_8",
            "path": PATH,
            "body": "Looks good",
            "line": 10,
            "side": "RIGHT",
            "startLine": 5,
            "startSide": "LEFT",
        } })
    );
    session.stop(PLENTY);
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn changed_selected_and_interior_lines_refuse_without_writing() {
    let pr = LocalPr::build("changed", BASE_FILE, OLD_FILE, CHANGED_FILE);
    seed_local_pr(&pr.folders, &pr.new_head, "main");
    let (_, _, sent_at) = mark_for_write_tests(&pr.folders);
    let selected = line_target(&pr.old_head, Side::Right, 7, None);
    let interior = line_target(&pr.old_head, Side::Right, 8, Some((Side::Left, 5)));
    draft_new_thread(&pr.folders, &selected, "On selected", 1);
    draft_new_thread(&pr.folders, &interior, "On interior", 1);
    let mirrors = pr.start_mirrors();
    let (session, changes, asked) =
        local_session(pr.folders.clone(), mirrors.requests(), vec![signed_in()]);

    for (target, body) in [(&selected, "On selected"), (&interior, "On interior")] {
        let problem = send_new_thread(&session, target, (body, 1), sent_at).unwrap_err();
        assert_eq!(problem.kind, ErrorKind::Conflict);
        assert_eq!(problem.message, "These lines changed in the newer push.");
    }

    assert!(changes.try_recv().is_err());
    let (operation, _) = asked.recv_timeout(WAIT).unwrap();
    assert_eq!(operation, "Viewer");
    assert!(asked.try_recv().is_err(), "no write reaches GitHub");
    for (target, body) in [(&selected, "On selected"), (&interior, "On interior")] {
        let saved = saved_text(&session, &new_thread_place(target)).unwrap();
        assert_eq!(saved.revision, UnsentRevision::new(1));
        assert_eq!(
            saved.state,
            UnsentState::Stranded {
                body: body.to_owned(),
                not_sent: false,
            }
        );
    }
    session.stop(PLENTY);
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn a_selection_outside_the_new_diff_refuses_without_writing() {
    let pr = LocalPr::build("outside", BASE_FILE, OLD_FILE, BASE_FILE);
    seed_local_pr(&pr.folders, &pr.new_head, "main");
    let (_, _, sent_at) = mark_for_write_tests(&pr.folders);
    let target = line_target(&pr.old_head, Side::Right, 7, None);
    draft_new_thread(&pr.folders, &target, "Looks good", 1);
    let mirrors = pr.start_mirrors();
    let (session, changes, asked) =
        local_session(pr.folders.clone(), mirrors.requests(), vec![signed_in()]);

    let problem = send_new_thread(&session, &target, ("Looks good", 1), sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(problem.message, "These lines changed in the newer push.");
    assert!(changes.try_recv().is_err());
    let (operation, _) = asked.recv_timeout(WAIT).unwrap();
    assert_eq!(operation, "Viewer");
    assert!(asked.try_recv().is_err());
    assert_eq!(
        saved_text(&session, &new_thread_place(&target))
            .unwrap()
            .state,
        UnsentState::Stranded {
            body: "Looks good".to_owned(),
            not_sent: false,
        }
    );
    session.stop(PLENTY);
    mirrors.stop_cleanly(PLENTY);
}

/// Moves #8's stored head to `head` the first time GitHub is asked for anything, the Viewer
/// sign-in ask between prepare and `before_send`, then answers through `inner` (#1331). The send
/// announces itself in flight before `before_send` runs, so a send prepared at the old head meets the
/// moved head at its send-time
/// check, as a push landing between prepare and send would move it. The move goes through a second
/// connection on the same file: the session's Store holds the lock, and opening a second Store here
/// would be refused as another Tsugiki.
struct HeadMovedOnAsk {
    inner: Scripted,
    database: PathBuf,
    head: CommitSha,
    moved: std::sync::atomic::AtomicBool,
}

impl HeadMovedOnAsk {
    fn new(database: PathBuf, head: CommitSha, script: Scripted) -> Self {
        Self {
            inner: script,
            database,
            head,
            moved: std::sync::atomic::AtomicBool::new(false),
        }
    }
}

/// Moves #8's stored head in `database` to `head` through a second connection on the same file. A
/// test only, and only because the session's own Store holds the database lock.
#[expect(
    clippy::disallowed_types,
    reason = "the session's Store holds the lock, so the move reaches the file through a second connection"
)]
fn move_stored_head(database: &Path, head: &CommitSha) {
    let connection = rusqlite::Connection::open(database).unwrap();
    connection
        .pragma_update(None, "busy_timeout", 10_000)
        .unwrap();
    let updated = connection
        .execute(
            "UPDATE pull_requests SET head = ?1 WHERE repository = ?2 AND number = 8",
            rusqlite::params![head.as_str(), gcmon().to_string()],
        )
        .unwrap();
    assert_eq!(updated, 1);
}

impl Transport for HeadMovedOnAsk {
    fn post(&self, token: &Token, request: &Request<'_>) -> Result<Reply, Unreachable> {
        if !self.moved.swap(true, Ordering::SeqCst) {
            move_stored_head(&self.database, &self.head.clone());
        }
        self.inner.post(token, request)
    }

    fn write(
        &self,
        token: &Token,
        writable: &crate::read_only::WritableRepository,
        sent: (&crate::github::Write, crate::github::Selection<'_>),
    ) -> Result<Reply, Unreachable> {
        self.inner.write(token, writable, sent)
    }
}

#[test]
fn a_head_moved_at_send_time_strands_the_text_without_writing_to_github() {
    // Through the real send path (#1331 review): the thread was prepared by mapping its old anchor
    // (`old_head`, line 7) to `new_head` line 9, then the Store's head moved past `new_head` before
    // `before_send` ran, so the send-time check refuses as changed against the mapped target and
    // strands the text at that anchor. Anchor and mapped target differ here, so swapping them (or
    // the revision) at either `before_send` call site would strand at the mapped target, or not at
    // all, and this would fail.
    let pr = LocalPr::build("moved-at-send", BASE_FILE, OLD_FILE, SHIFTED_FILE);
    pr.seed_new();
    seed_local_pr(&pr.folders, &pr.new_head, "main");
    let (_, _, sent_at) = mark_for_write_tests(&pr.folders);
    let anchor = line_target(&pr.old_head, Side::Right, 7, None);
    let mapped = line_target(&pr.new_head, Side::Right, 9, None);
    draft_new_thread(&pr.folders, &anchor, "Looks good", 1);
    let mirrors = pr.start_mirrors();
    let (script, asked) = Scripted::new(vec![signed_in(), signed_in()]);
    // The head moves past the head the send was mapped to, as a push landing between prepare and send.
    let later = CommitSha::parse("3333333333333333333333333333333333333333").unwrap();
    let transport = HeadMovedOnAsk::new(pr.folders.database(), later, script);
    let connections = Connections::new(
        access(transport),
        mirrors.requests(),
        listed(vec![plain_gcmon()]),
    );
    let (board, changes) = changes_board();
    let session = Session::start(board, Ok(pr.folders.clone()), connections, HOURLY);

    let problem = send_new_thread_in(
        &session,
        &anchor,
        ("Looks good", 1),
        SendMode::PendingReview,
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(problem.message, "These lines changed in the newer push.");
    assert!(changes.try_recv().is_err());
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    assert_eq!(
        saved_text(&session, &new_thread_place(&anchor))
            .unwrap()
            .state,
        UnsentState::Stranded {
            body: "Looks good".to_owned(),
            not_sent: false,
        }
    );
    assert_eq!(saved_text(&session, &new_thread_place(&mapped)), None);
    session.stop(PLENTY);
    mirrors.stop_cleanly(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "one scenario: two sends against one stalled read-back, so its setup, steps, and checks stay together"
)]
#[test]
fn a_second_thread_mapping_to_the_same_line_is_unknown_while_the_first_reads_back() {
    // The first send was prepared at `old_head` line 7 and mapped to `new_head` line 9, then its
    // reply was lost and its read-back refused, so the check waits. A second send at the mapped
    // line itself (a different anchor, the same target) would duplicate it, so it is refused
    // unknown before anything goes (#1393).
    let pr = LocalPr::build(
        "remap-conflict-second-disjunct",
        BASE_FILE,
        OLD_FILE,
        SHIFTED_FILE,
    );
    seed_local_pr(&pr.folders, &pr.new_head, "main");
    let (_, _, sent_at) = mark_for_write_tests(&pr.folders);
    let anchor = line_target(&pr.old_head, Side::Right, 7, None);
    let mapped = line_target(&pr.new_head, Side::Right, 9, None);
    draft_new_thread(&pr.folders, &anchor, "First", 1);
    draft_new_thread(&pr.folders, &mapped, "Second", 1);
    let mirrors = pr.start_mirrors();
    let (script, asked) = Scripted::new(vec![
        signed_in(),
        Err(Unreachable::WriteOutcomeUnknown),
        replied(503, "Unavailable"),
    ]);
    let connections = Connections::new(
        access(script),
        mirrors.requests(),
        listed(vec![plain_gcmon()]),
    );
    let (board, _changes) = changes_board();
    let session = Session::start(board, Ok(pr.folders.clone()), connections, HOURLY);
    let fetching = session.fetching();
    let (checking, waiting) = mpsc::channel();
    let first = std::thread::spawn(move || {
        fetching.send_review_thread(
            (gcmon(), 8),
            (
                anchor,
                "First".to_owned(),
                UnsentRevision::new(1),
                SendMode::PendingReview,
                sent_at,
            ),
            Some(Box::new(move || checking.send(()).unwrap_or(()))),
        )
    });
    waiting.recv_timeout(WAIT).unwrap();

    let problem = send_new_thread(&session, &mapped, ("Second", 1), sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "AddPullRequestReviewThread",
            "ReadBackReviewThread"
        ],
        "the second thread is not sent while the first reads back"
    );
    assert_eq!(
        saved_text(&session, &new_thread_place(&mapped))
            .unwrap()
            .state,
        UnsentState::Draft {
            body: "Second".to_owned(),
            not_sent: false,
        }
    );
    session.stop(PLENTY);
    let first_problem = first.join().unwrap().unwrap_err();
    assert_eq!(first_problem.kind, ErrorKind::WriteOutcomeUnknown);
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn a_head_moved_at_send_time_strands_a_comment_now_without_writing_to_github() {
    // The Comment now send shares the closure (#1331 review): prepared at `old_head`, refused at
    // send time after the head moves, stranded at the anchor, and no mutation reaches GitHub.
    let pr = LocalPr::build(
        "moved-at-send-comment-now",
        BASE_FILE,
        OLD_FILE,
        SHIFTED_FILE,
    );
    seed_local_pr(&pr.folders, &pr.old_head, "main");
    let (_, _, sent_at) = mark_for_write_tests(&pr.folders);
    let target = line_target(&pr.old_head, Side::Right, 7, None);
    draft_new_thread(&pr.folders, &target, "Looks good", 1);
    let (script, asked) = Scripted::new(vec![signed_in(), signed_in()]);
    let transport = HeadMovedOnAsk::new(pr.folders.database(), pr.new_head.clone(), script);
    let connections = Connections::new(
        access(transport),
        HeardRequests::new().0,
        listed(vec![plain_gcmon()]),
    );
    let (board, changes) = changes_board();
    let session = Session::start(board, Ok(pr.folders.clone()), connections, HOURLY);

    let problem = send_new_thread_in(
        &session,
        &target,
        ("Looks good", 1),
        SendMode::CommentNow,
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(problem.message, "These lines changed in the newer push.");
    assert!(changes.try_recv().is_err());
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    assert_eq!(
        saved_text(&session, &new_thread_place(&target))
            .unwrap()
            .state,
        UnsentState::Stranded {
            body: "Looks good".to_owned(),
            not_sent: false,
        }
    );
    session.stop(PLENTY);
}

#[test]
fn an_unavailable_mirror_refuses_and_keeps_the_text() {
    let pr = LocalPr::build("unavailable", BASE_FILE, OLD_FILE, SHIFTED_FILE);
    seed_local_pr(&pr.folders, &pr.new_head, "main");
    let (_, _, sent_at) = mark_for_write_tests(&pr.folders);
    let target = line_target(&pr.old_head, Side::Right, 7, None);
    draft_new_thread(&pr.folders, &target, "Looks good", 1);
    fs::remove_dir_all(&pr.mirror).unwrap();
    let (session, changes, asked) = write_session(pr.folders.clone(), vec![signed_in()]);

    let problem = send_new_thread(&session, &target, ("Looks good", 1), sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "Tsugiki couldn't check this line against the newer push."
    );
    assert!(changes.try_recv().is_err());
    let (operation, _) = asked.recv_timeout(WAIT).unwrap();
    assert_eq!(operation, "Viewer");
    assert!(asked.try_recv().is_err());
    assert_eq!(
        saved_text(&session, &new_thread_place(&target))
            .unwrap()
            .state,
        UnsentState::Draft {
            body: "Looks good".to_owned(),
            not_sent: false,
        }
    );
    session.stop(PLENTY);
}

#[test]
fn a_returned_head_that_matches_the_selection_saves_without_warning() {
    let pr = LocalPr::build("returned-match", BASE_FILE, OLD_FILE, SHIFTED_FILE);
    pr.seed_new();
    seed_local_pr(&pr.folders, &pr.old_head, "main");
    let (_, _, sent_at) = mark_for_write_tests(&pr.folders);
    let target = line_target(&pr.old_head, Side::Right, 7, None);
    draft_new_thread(&pr.folders, &target, "Looks good", 1);
    let (session, changes, asked) = write_session(
        pr.folders.clone(),
        vec![
            signed_in(),
            new_thread_answer(written_thread_at(&pr.new_head, 9, "RIGHT")),
        ],
    );

    send_new_thread(&session, &target, ("Looks good", 1), sent_at).unwrap();

    expect_written_change(&changes);
    assert!(changes.try_recv().is_err());
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.pending[0].line_check, None);
    let variables = assert_only_operation(&asked, "AddPullRequestReviewThread");
    assert_eq!(
        variables,
        json!({ "input": {
            "pullRequestId": "PR_8",
            "path": PATH,
            "body": "Looks good",
            "line": 7,
            "side": "RIGHT",
        } })
    );
    session.stop(PLENTY);
    let pending = reopened_pending(&pr.folders);
    assert_eq!(
        pending
            .iter()
            .find(|thread| thread.id == ThreadId::new(NEW_THREAD))
            .unwrap()
            .line_check,
        None
    );
}

#[test]
fn a_returned_head_that_mismatches_the_selection_saves_check_its_line() {
    let pr = LocalPr::build("returned-mismatch", BASE_FILE, OLD_FILE, SHIFTED_FILE);
    pr.seed_new();
    seed_local_pr(&pr.folders, &pr.old_head, "main");
    let (_, _, sent_at) = mark_for_write_tests(&pr.folders);
    let target = line_target(&pr.old_head, Side::Right, 7, None);
    draft_new_thread(&pr.folders, &target, "Looks good", 1);
    let (session, changes, asked) = write_session(
        pr.folders.clone(),
        vec![
            signed_in(),
            new_thread_answer(written_thread_at(&pr.new_head, 8, "RIGHT")),
        ],
    );

    send_new_thread(&session, &target, ("Looks good", 1), sent_at).unwrap();

    expect_written_change(&changes);
    assert!(changes.try_recv().is_err());
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending[0].line_check,
        Some(crate::facts::pull_request_content::DraftLineCheck::CheckItsLine)
    );
    assert_eq!(
        assert_only_operation(&asked, "AddPullRequestReviewThread")["input"]["line"],
        json!(7)
    );
    session.stop(PLENTY);
    let pending = reopened_pending(&pr.folders);
    assert_eq!(
        pending
            .iter()
            .find(|thread| thread.id == ThreadId::new(NEW_THREAD))
            .unwrap()
            .line_check,
        Some(crate::facts::pull_request_content::DraftLineCheck::CheckItsLine)
    );
}

#[test]
fn a_returned_head_fetched_after_the_write_updates_a_pending_check() {
    let pr = LocalPr::build("returned-fetch", BASE_FILE, OLD_FILE, SHIFTED_FILE);
    seed_local_pr(&pr.folders, &pr.old_head, "main");
    let (_, _, sent_at) = mark_for_write_tests(&pr.folders);
    let target = line_target(&pr.old_head, Side::Right, 7, None);
    draft_new_thread(&pr.folders, &target, "Looks good", 1);
    let mirrors = pr.start_mirrors();
    let (session, changes, asked) = local_session(
        pr.folders.clone(),
        mirrors.requests(),
        vec![
            signed_in(),
            new_thread_answer(written_thread_at(&pr.new_head, 8, "RIGHT")),
        ],
    );

    send_new_thread(&session, &target, ("Looks good", 1), sent_at).unwrap();

    expect_written_change(&changes);
    assert_eq!(changes.recv_timeout(WAIT).unwrap().items, [8]);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending[0].line_check,
        Some(crate::facts::pull_request_content::DraftLineCheck::CheckItsLine)
    );
    assert_eq!(
        assert_only_operation(&asked, "AddPullRequestReviewThread")["input"]["line"],
        json!(7)
    );
    session.stop(PLENTY);
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn a_returned_head_the_mirror_cannot_check_stays_pending() {
    let pr = LocalPr::build("returned-pending", BASE_FILE, OLD_FILE, SHIFTED_FILE);
    seed_local_pr(&pr.folders, &pr.old_head, "main");
    let (_, _, sent_at) = mark_for_write_tests(&pr.folders);
    let target = line_target(&pr.old_head, Side::Right, 7, None);
    draft_new_thread(&pr.folders, &target, "Looks good", 1);
    fs::remove_dir_all(&pr.mirror).unwrap();
    let (session, changes, asked) = write_session(
        pr.folders.clone(),
        vec![
            signed_in(),
            new_thread_answer(written_thread_at(&pr.new_head, 9, "RIGHT")),
        ],
    );

    send_new_thread(&session, &target, ("Looks good", 1), sent_at).unwrap();

    expect_written_change(&changes);
    assert!(changes.try_recv().is_err());
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending[0].line_check,
        Some(crate::facts::pull_request_content::DraftLineCheck::Pending)
    );
    assert_eq!(
        assert_only_operation(&asked, "AddPullRequestReviewThread")["input"]["line"],
        json!(7)
    );
    session.stop(PLENTY);
    let pending = reopened_pending(&pr.folders);
    assert_eq!(
        pending
            .iter()
            .find(|thread| thread.id == ThreadId::new(NEW_THREAD))
            .unwrap()
            .line_check,
        Some(crate::facts::pull_request_content::DraftLineCheck::Pending)
    );
}
