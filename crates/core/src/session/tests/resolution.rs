//! Resolving and unresolving a review thread, and the read-back it uses after an unknown outcome (#399).

use super::*;
use crate::facts::issue_content::Comment;
use crate::facts::pull_request_content::{
    Anchor, Opening, Resolution, Side, Subject, Submission, ThreadAction, ThreadComment, ThreadId,
    ThreadLine, ThreadPermissions,
};
use crate::facts::pull_requests::NodeId;
use crate::github::testing::answer;
use crate::github::{Selection, Write};
use crate::read_only::{TokenSeen, WritableRepository};
use crate::token::TokenKind;

const WAIT: Duration = Duration::from_secs(5);
const THREAD: &str = "PRRT_thread";

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a test helper's flag says whether the thread is in the user's Pending review"
)]
fn thread_line(
    resolution: Resolution,
    permissions: ThreadPermissions,
    pending: bool,
) -> ThreadLine {
    ThreadLine {
        id: ThreadId::new(THREAD),
        path: "Lib/ast.py".to_owned(),
        opening: Opening::Words {
            words: "Why?".to_owned(),
        },
        replies: 0,
        resolution,
        anchor: Anchor::Current,
        action: permissions.action(resolution),
        permissions,
        subject: Subject::Line {
            side: Side::Right,
            line: Some(2),
            original: Some(2),
        },
        comments: vec![ThreadComment {
            id: None,
            comment: Comment {
                author: Some(Login::new("some-reviewer")),
                created_at: hours_ago(3),
                body_html: "<p>Why?</p>".to_owned(),
                hidden: None,
            },
            submission: if pending {
                Submission::Pending
            } else {
                Submission::Submitted
            },
        }],
        hunk: None,
    }
}

/// PR #8 of gcmon with one review thread in `resolution` and with `permissions`, in the user's Pending
/// review when `pending`.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a test helper's flag says whether the thread is in the user's Pending review"
)]
fn seeded_thread(
    name: &str,
    resolution: Resolution,
    permissions: ThreadPermissions,
    pending: bool,
) -> (Folders, TempPath) {
    let (folders, folder) = seeded_for_writes(name);
    let store = Store::open(&folders.database()).unwrap();
    let thread = thread_line(resolution, permissions, pending);
    let mut content = PullRequestContent {
        conversation: IssueContent {
            id: Some(NodeId::new("PR_8".to_owned())),
            ..empty_conversation()
        },
        reviews: Vec::new(),
        earlier_reviews: 0,
        head: None,
        pending: Vec::new(),
    };
    if pending {
        content.pending.push(thread);
    } else {
        content.reviews.push(Review {
            id: None,
            author: Some(Login::new("some-reviewer")),
            state: ReviewState::Commented,
            commit: None,
            submitted_at: hours_ago(2),
            body_html: String::new(),
            hidden: None,
            threads: vec![thread],
        });
    }
    store
        .save_pull_request_content(&gcmon(), 8, (content, hours_ago(1)))
        .unwrap();
    store.close();
    (folders, folder)
}

fn only_resolve() -> ThreadPermissions {
    ThreadPermissions {
        can_resolve: true,
        can_unresolve: false,
    }
}

fn only_unresolve() -> ThreadPermissions {
    ThreadPermissions {
        can_resolve: false,
        can_unresolve: true,
    }
}

/// The action `action`, the thread's state before it, and the state it gives the thread.
fn states(action: ThreadAction) -> (Resolution, ThreadPermissions, ThreadPermissions) {
    match action {
        ThreadAction::Resolve => (Resolution::Open, only_resolve(), only_unresolve()),
        ThreadAction::Unresolve => (Resolution::Resolved, only_unresolve(), only_resolve()),
    }
}

fn operation(action: ThreadAction) -> &'static str {
    match action {
        ThreadAction::Resolve => "ResolveReviewThread",
        ThreadAction::Unresolve => "UnresolveReviewThread",
    }
}

/// GitHub's answer to a mutation that gave the thread `resolution` and `permissions`.
fn changed(resolution: Resolution, permissions: ThreadPermissions) -> Result<Reply, Unreachable> {
    let key = match resolution {
        Resolution::Resolved => "resolveReviewThread",
        Resolution::Open => "unresolveReviewThread",
    };
    answer(
        json!({ key: { "thread": {
            "id": THREAD,
            "isResolved": resolution == Resolution::Resolved,
            "viewerCanResolve": permissions.can_resolve,
            "viewerCanUnresolve": permissions.can_unresolve,
        } } }),
        RATE_LIMIT,
    )
}

/// GitHub's answer to a read-back of the thread with `resolution` and `permissions`.
fn read_back_thread(
    resolution: Resolution,
    permissions: ThreadPermissions,
) -> Result<Reply, Unreachable> {
    answer(
        json!({ "node": {
            "__typename": "PullRequestReviewThread",
            "id": THREAD,
            "isResolved": resolution == Resolution::Resolved,
            "viewerCanResolve": permissions.can_resolve,
            "viewerCanUnresolve": permissions.can_unresolve,
        } }),
        RATE_LIMIT,
    )
}

fn thread_of(session: &Session) -> ThreadLine {
    session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap()
        .reviews[0]
        .threads[0]
        .clone()
}

fn send(
    session: &Session,
    action: ThreadAction,
    sent_at: OffsetDateTime,
    checking: Option<Box<dyn FnOnce() + Send>>,
) -> Result<(), Error> {
    session.fetching().change_thread(
        (gcmon(), 8),
        (ThreadId::new(THREAD), action, sent_at),
        checking,
    )
}

#[test]
fn resolve_and_unresolve_save_githubs_answer_and_advance_last_seen() {
    for action in [ThreadAction::Resolve, ThreadAction::Unresolve] {
        let (initial, permissions, answer_permissions) = states(action);
        let name = format!("thread-{}", operation(action));
        let (folders, _folder) = seeded_thread(&name, initial, permissions, false);
        let (earlier, flagged, sent_at) = (hours_ago(6), hours_ago(5), hours_ago(2));
        seed_write_marks(&folders, Some((&[7, 8], earlier)), (&[7, 8], flagged));
        let desired = action.resolution();
        let (script, asked) =
            Scripted::new(vec![signed_in(), changed(desired, answer_permissions)]);
        let (board, changes) = changes_board();
        let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);

        send(&session, action, sent_at, None).unwrap();

        assert_eq!(
            changes.recv_timeout(WAIT).unwrap(),
            Change {
                repository: gcmon(),
                items: vec![8],
            }
        );
        let thread = thread_of(&session);
        let next = match action {
            ThreadAction::Resolve => Some(ThreadAction::Unresolve),
            ThreadAction::Unresolve => Some(ThreadAction::Resolve),
        };
        assert_eq!(thread.resolution, desired);
        assert_eq!(thread.permissions, answer_permissions);
        assert_eq!(thread.action, next);
        assert_eq!(
            gcmon_write_marks(&session),
            (Some(sent_at), false, Some(earlier), Some(flagged))
        );
        let operations: Vec<_> = asked.try_iter().collect();
        assert_eq!(operations[0].0, "Viewer");
        let expected = operation(action);
        assert_eq!(
            operations[1],
            (
                expected.to_owned(),
                json!({ "input": { "threadId": THREAD } })
            )
        );
        session.stop(PLENTY);
    }
}

#[test]
fn an_unknown_resolve_reads_the_thread_back_and_counts_it_as_sent_when_resolved() {
    let (folders, _folder) = seeded_thread(
        "thread-readback-desired",
        Resolution::Open,
        only_resolve(),
        false,
    );
    let (earlier, flagged, sent_at) = (hours_ago(6), hours_ago(5), hours_ago(2));
    seed_write_marks(&folders, Some((&[7, 8], earlier)), (&[7, 8], flagged));
    let (script, asked) = Scripted::new(vec![
        signed_in(),
        Err(Unreachable::WriteOutcomeUnknown),
        read_back_thread(Resolution::Resolved, only_unresolve()),
    ]);
    let (board, changes) = changes_board();
    let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);

    send(&session, ThreadAction::Resolve, sent_at, None).unwrap();

    assert_eq!(
        changes.recv_timeout(WAIT).unwrap(),
        Change {
            repository: gcmon(),
            items: vec![8],
        }
    );
    let thread = thread_of(&session);
    assert_eq!(thread.resolution, Resolution::Resolved);
    assert_eq!(thread.action, Some(ThreadAction::Unresolve));
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(sent_at), false, Some(earlier), Some(flagged))
    );
    let operations: Vec<_> = asked.try_iter().map(|(operation, _)| operation).collect();
    assert_eq!(
        operations,
        ["Viewer", "ResolveReviewThread", "ReadBackThread"]
    );
    session.stop(PLENTY);
}

#[test]
fn a_read_back_of_the_original_state_retries_once_and_saves_a_confirmed_retry() {
    let (folders, _folder) = seeded_thread(
        "thread-readback-retry",
        Resolution::Open,
        only_resolve(),
        false,
    );
    let sent_at = hours_ago(2);
    let (script, asked) = Scripted::new(vec![
        signed_in(),
        Err(Unreachable::WriteOutcomeUnknown),
        read_back_thread(Resolution::Open, only_resolve()),
        changed(Resolution::Resolved, only_unresolve()),
    ]);
    let (board, changes) = changes_board();
    let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);

    send(&session, ThreadAction::Resolve, sent_at, None).unwrap();

    assert_eq!(changes.recv_timeout(WAIT).unwrap().items, vec![8]);
    let thread = thread_of(&session);
    assert_eq!(thread.resolution, Resolution::Resolved);
    let activity = gcmon_activity(&session);
    assert_eq!(activity.last_seen.get(&8), Some(&sent_at));
    let operations: Vec<_> = asked.try_iter().collect();
    assert_eq!(
        operations
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        [
            "Viewer",
            "ResolveReviewThread",
            "ReadBackThread",
            "ResolveReviewThread"
        ]
    );
    for (operation, variables) in &operations[1..] {
        if operation == "ResolveReviewThread" {
            assert_eq!(
                variables,
                &json!({ "input": { "threadId": THREAD } }),
                "the retry sends the same mutation"
            );
        } else {
            assert_eq!(variables, &json!({ "id": THREAD }));
        }
    }
    session.stop(PLENTY);
}

#[test]
fn a_retry_with_an_unknown_outcome_reads_back_once_more_and_stops_when_the_original_remains() {
    for action in [ThreadAction::Resolve, ThreadAction::Unresolve] {
        let (initial, permissions, _) = states(action);
        let name = format!("thread-retry-still-{}", operation(action));
        let (folders, _folder) = seeded_thread(&name, initial, permissions, false);
        let sent_at = hours_ago(2);
        let (script, asked) = Scripted::new(vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_thread(initial, permissions),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_thread(initial, permissions),
        ]);
        let (board, changes) = changes_board();
        let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);

        let problem = send(&session, action, sent_at, None).unwrap_err();

        assert_eq!(problem.kind, ErrorKind::WriteRefused);
        let expected = match action {
            ThreadAction::Resolve => "GitHub reports that this review thread is still unresolved.",
            ThreadAction::Unresolve => "GitHub reports that this review thread is still resolved.",
        };
        assert_eq!(problem.message, expected);
        assert!(changes.try_recv().is_err());
        let thread = thread_of(&session);
        assert_eq!(thread.resolution, initial);
        assert_eq!(thread.action, Some(action));
        let operations: Vec<_> = asked.try_iter().map(|(operation, _)| operation).collect();
        let mutation = operation(action);
        assert_eq!(
            operations,
            [
                "Viewer",
                mutation,
                "ReadBackThread",
                mutation,
                "ReadBackThread"
            ]
        );
        session.stop(PLENTY);
    }
}

#[test]
fn a_retried_unknown_mutation_reads_back_the_desired_state_and_succeeds() {
    let (folders, _folder) = seeded_thread(
        "thread-retry-desired",
        Resolution::Open,
        only_resolve(),
        false,
    );
    let sent_at = hours_ago(2);
    let (script, asked) = Scripted::new(vec![
        signed_in(),
        Err(Unreachable::WriteOutcomeUnknown),
        read_back_thread(Resolution::Open, only_resolve()),
        Err(Unreachable::WriteOutcomeUnknown),
        read_back_thread(Resolution::Resolved, only_unresolve()),
    ]);
    let (board, changes) = changes_board();
    let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);

    send(&session, ThreadAction::Resolve, sent_at, None).unwrap();

    assert_eq!(changes.recv_timeout(WAIT).unwrap().items, vec![8]);
    let thread = thread_of(&session);
    assert_eq!(thread.resolution, Resolution::Resolved);
    assert_eq!(gcmon_activity(&session).last_seen.get(&8), Some(&sent_at));
    let operations: Vec<_> = asked.try_iter().map(|(operation, _)| operation).collect();
    assert_eq!(
        operations,
        [
            "Viewer",
            "ResolveReviewThread",
            "ReadBackThread",
            "ResolveReviewThread",
            "ReadBackThread"
        ]
    );
    session.stop(PLENTY);
}

#[test]
fn a_refused_retry_leaves_the_thread_as_it_was() {
    let (folders, _folder) = seeded_thread(
        "thread-retry-refused",
        Resolution::Open,
        only_resolve(),
        false,
    );
    let (script, asked) = Scripted::new(vec![
        signed_in(),
        Err(Unreachable::WriteOutcomeUnknown),
        read_back_thread(Resolution::Open, only_resolve()),
        reply_ok(r#"{"errors":[{"type":"FORBIDDEN","message":"Resolve permission required"}]}"#),
    ]);
    let (board, changes) = changes_board();
    let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);

    let problem = send(&session, ThreadAction::Resolve, hours_ago(1), None).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(problem.message, "GitHub said: Resolve permission required");
    assert!(changes.try_recv().is_err());
    assert_eq!(thread_of(&session).resolution, Resolution::Open);
    let operations: Vec<_> = asked.try_iter().map(|(operation, _)| operation).collect();
    assert_eq!(
        operations,
        [
            "Viewer",
            "ResolveReviewThread",
            "ReadBackThread",
            "ResolveReviewThread"
        ]
    );
    session.stop(PLENTY);
}

#[test]
fn an_unreadable_read_back_leaves_the_thread_at_its_last_confirmed_state() {
    let replies = [
        (
            answer(json!({ "node": null }), RATE_LIMIT),
            ErrorKind::NotFound,
        ),
        (
            answer(
                json!({ "node": {
                    "__typename": "PullRequestReviewThread",
                    "id": "another-thread",
                    "isResolved": true,
                    "viewerCanResolve": false,
                    "viewerCanUnresolve": true,
                } }),
                RATE_LIMIT,
            ),
            ErrorKind::QueryRefused,
        ),
    ];
    for (at, (reply, kind)) in replies.into_iter().enumerate() {
        let (folders, _folder) = seeded_thread(
            &format!("thread-readback-unreadable-{at}"),
            Resolution::Open,
            only_resolve(),
            false,
        );
        let (flagged, sent_at) = (hours_ago(4), hours_ago(2));
        seed_write_marks(&folders, None, (&[8], flagged));
        let (script, asked) = Scripted::new(vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            reply,
        ]);
        let (board, changes) = changes_board();
        let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);

        let problem = send(&session, ThreadAction::Resolve, sent_at, None).unwrap_err();

        assert_eq!(problem.kind, kind);
        assert!(changes.try_recv().is_err());
        let thread = thread_of(&session);
        assert_eq!(thread.resolution, Resolution::Open);
        assert_eq!(thread.action, Some(ThreadAction::Resolve));
        let activity = gcmon_activity(&session);
        assert_eq!(
            (activity.last_seen.get(&8), activity.marked_unseen.get(&8)),
            (None, Some(&flagged))
        );
        let operations: Vec<_> = asked.try_iter().map(|(operation, _)| operation).collect();
        assert_eq!(
            operations,
            ["Viewer", "ResolveReviewThread", "ReadBackThread"]
        );
        session.stop(PLENTY);
    }
}

#[test]
fn a_pending_thread_resolve_sends_even_when_github_allows_no_resolve() {
    let (folders, _folder) = seeded_thread(
        "thread-pending",
        Resolution::Open,
        ThreadPermissions::default(),
        true,
    );
    let (script, asked) = Scripted::new(vec![
        signed_in(),
        changed(Resolution::Resolved, only_unresolve()),
    ]);
    let (board, changes) = changes_board();
    let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);
    let content = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(
        content.pending[0].action,
        Some(ThreadAction::Resolve),
        "the user may resolve a thread of their own Pending review"
    );

    send(&session, ThreadAction::Resolve, hours_ago(1), None).unwrap();

    assert_eq!(changes.recv_timeout(WAIT).unwrap().items, vec![8]);
    let content = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(content.pending[0].resolution, Resolution::Resolved);
    assert_eq!(content.pending[0].action, Some(ThreadAction::Unresolve));
    assert_eq!(asked.recv_timeout(WAIT).unwrap().0, "Viewer");
    assert_eq!(
        asked.recv_timeout(WAIT).unwrap(),
        (
            "ResolveReviewThread".to_owned(),
            json!({ "input": { "threadId": THREAD } })
        )
    );
    session.stop(PLENTY);
}

#[test]
fn thread_writes_respect_read_only_and_missing_thread_gates_and_send_nothing() {
    let (folders, _folder) =
        seeded_thread("thread-read-only", Resolution::Open, only_resolve(), false);
    let read_only = RepositorySettings {
        read_only: true,
        ..RepositorySettings::new(gcmon())
    };
    let (script, asked) = Scripted::new(vec![signed_in()]);
    let connections = Connections::new(
        access(script),
        HeardRequests::new().0,
        listed(vec![read_only]),
    );
    let session = Session::start(quiet_board(), Ok(folders.clone()), connections, HOURLY);
    let problem = send(&session, ThreadAction::Resolve, hours_ago(1), None).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(
        problem.message,
        "Tsugiki sent nothing, as you chose Read-only in some-maintainer/gcmon's settings."
    );
    assert_eq!(asked.recv_timeout(WAIT).unwrap().0, "Viewer");
    assert!(asked.try_recv().is_err());
    session.stop(PLENTY);

    let store = Store::open(&folders.database()).unwrap();
    assert!(
        store
            .mark_read_only(
                TokenSeen {
                    kind: TokenKind::OAuth,
                    expires: None,
                },
                &gcmon(),
            )
            .unwrap()
    );
    store.close();
    let (script, asked) = Scripted::new(vec![signed_in()]);
    let session = Session::start(quiet_board(), Ok(folders), reaching(access(script)), HOURLY);
    let problem = send(&session, ThreadAction::Resolve, hours_ago(1), None).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::WriteRefused, "{}", problem.message);
    assert_eq!(
        problem.message,
        "Tsugiki sent nothing, as your token can't write to some-maintainer/gcmon."
    );
    assert_eq!(asked.recv_timeout(WAIT).unwrap().0, "Viewer");
    assert!(asked.try_recv().is_err());
    let missing = session
        .fetching()
        .change_thread(
            (gcmon(), 8),
            (
                ThreadId::new("missing"),
                ThreadAction::Resolve,
                hours_ago(1),
            ),
            None,
        )
        .unwrap_err();
    assert_eq!(missing.kind, ErrorKind::Conflict);
    assert_eq!(
        missing.message,
        "Tsugiki hasn't read this review thread from GitHub yet. Open the PR again, and try once it has."
    );
    session.stop(PLENTY);
}

#[test]
fn thread_writes_report_offline_and_no_token_without_reading_back() {
    let (folders, _folder) =
        seeded_thread("thread-offline", Resolution::Open, only_resolve(), false);
    let (session, asked) = offline_after_viewer(folders);
    let offline = send(&session, ThreadAction::Resolve, hours_ago(1), None).unwrap_err();
    assert_eq!(offline.kind, ErrorKind::Offline);
    let operations: Vec<_> = asked.try_iter().map(|(operation, _)| operation).collect();
    assert_eq!(operations, ["Viewer", "ResolveReviewThread"]);
    assert_eq!(thread_of(&session).resolution, Resolution::Open);
    session.stop(PLENTY);

    let (folders, _folder) =
        seeded_thread("thread-no-token", Resolution::Open, only_resolve(), false);
    let (script, asked) = Scripted::new(Vec::new());
    let no_token = GitHubAccess {
        token_from: NO_GH,
        ..access(script)
    };
    let (board, changes) = changes_board();
    let session = Session::start(board, Ok(folders), reaching(no_token), HOURLY);
    let problem = send(&session, ThreadAction::Resolve, hours_ago(1), None).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::NoToken);
    assert_eq!(
        problem.message,
        "Tsugiki needs a GitHub token to change a review thread."
    );
    assert!(asked.try_recv().is_err());
    assert!(changes.try_recv().is_err());
    session.stop(PLENTY);
}

#[test]
fn a_thread_permission_refusal_leaves_the_thread_and_reads_no_back() {
    let (folders, _folder) =
        seeded_thread("thread-refused", Resolution::Open, only_resolve(), false);
    let (script, asked) = Scripted::new(vec![
        signed_in(),
        reply_ok(r#"{"errors":[{"type":"FORBIDDEN","message":"Resolve permission required"}]}"#),
    ]);
    let (board, changes) = changes_board();
    let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);
    let refused = send(&session, ThreadAction::Resolve, hours_ago(1), None).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::WriteRefused);
    assert_eq!(refused.message, "GitHub said: Resolve permission required");
    assert!(changes.try_recv().is_err());
    let thread = thread_of(&session);
    assert_eq!(thread.resolution, Resolution::Open);
    assert_eq!(thread.action, Some(ThreadAction::Resolve));
    let operations: Vec<_> = asked.try_iter().map(|(operation, _)| operation).collect();
    assert_eq!(operations, ["Viewer", "ResolveReviewThread"]);
    session.stop(PLENTY);
}

#[test]
fn an_offline_read_back_waits_for_the_connection_and_suppresses_changes_to_the_thread() {
    let (folders, _folder) = seeded_thread(
        "thread-offline-read-back",
        Resolution::Open,
        only_resolve(),
        false,
    );
    let sent_at = hours_ago(2);
    let (script, asked) = Scripted::new(vec![
        signed_in(),
        Err(Unreachable::WriteOutcomeUnknown),
        Err(Unreachable::Offline),
        signed_in(),
        read_back_thread(Resolution::Resolved, only_unresolve()),
    ]);
    let (board, changes) = changes_board();
    let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);
    let fetching = session.fetching();
    let (checking, told) = mpsc::channel();
    let sender = thread::spawn(move || {
        fetching.change_thread(
            (gcmon(), 8),
            (ThreadId::new(THREAD), ThreadAction::Resolve, sent_at),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });

    told.recv_timeout(WAIT).unwrap();
    let suppressed = send(&session, ThreadAction::Resolve, sent_at, None).unwrap_err();
    assert_eq!(suppressed.kind, ErrorKind::WriteOutcomeUnknown);
    assert_eq!(thread_of(&session).resolution, Resolution::Open);
    session.fetching().refresh();
    assert!(sender.join().unwrap().is_ok());

    assert_eq!(thread_of(&session).resolution, Resolution::Resolved);
    assert_eq!(changes.recv_timeout(WAIT).unwrap().items, vec![8]);
    let operations: Vec<_> = asked.try_iter().map(|(operation, _)| operation).collect();
    assert_eq!(
        operations,
        [
            "Viewer",
            "ResolveReviewThread",
            "ReadBackThread",
            "Viewer",
            "ReadBackThread"
        ]
    );
    session.stop(PLENTY);
}

#[test]
fn a_mutation_answer_that_does_not_confirm_the_desired_state_is_read_back() {
    let replies = [
        answer(
            json!({ "resolveReviewThread": { "thread": null } }),
            RATE_LIMIT,
        ),
        answer(
            json!({ "resolveReviewThread": { "thread": {
                "id": THREAD,
                "isResolved": false,
                "viewerCanResolve": true,
                "viewerCanUnresolve": false,
            } } }),
            RATE_LIMIT,
        ),
    ];
    for (at, reply) in replies.into_iter().enumerate() {
        let (folders, _folder) = seeded_thread(
            &format!("thread-unconfirmed-answer-{at}"),
            Resolution::Open,
            only_resolve(),
            false,
        );
        let (script, asked) = Scripted::new(vec![
            signed_in(),
            reply,
            read_back_thread(Resolution::Resolved, only_unresolve()),
        ]);
        let (board, changes) = changes_board();
        let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);

        send(&session, ThreadAction::Resolve, hours_ago(2), None).unwrap();

        assert_eq!(changes.recv_timeout(WAIT).unwrap().items, vec![8]);
        let thread = thread_of(&session);
        assert_eq!(thread.resolution, Resolution::Resolved);
        assert_eq!(thread.action, Some(ThreadAction::Unresolve));
        let operations: Vec<_> = asked.try_iter().map(|(operation, _)| operation).collect();
        assert_eq!(
            operations,
            ["Viewer", "ResolveReviewThread", "ReadBackThread"]
        );
        session.stop(PLENTY);
    }
}

#[test]
fn a_retry_made_read_only_while_the_read_back_waits_sends_nothing() {
    struct ReadOnlyOnReadBack {
        inner: Scripted,
        settings: std::sync::Mutex<crate::latest::LatestWriter<crate::settings::SettingsView>>,
    }
    impl Transport for ReadOnlyOnReadBack {
        fn post(&self, token: &Token, request: &Request<'_>) -> Result<Reply, Unreachable> {
            if request.operation == "ReadBackThread" {
                let mut writer = self
                    .settings
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                writer.set(&listing(vec![RepositorySettings {
                    read_only: true,
                    ..RepositorySettings::new(gcmon())
                }]));
            }
            self.inner.post(token, request)
        }

        fn write(
            &self,
            token: &Token,
            writable: &WritableRepository,
            sent: (&Write, Selection<'_>),
        ) -> Result<Reply, Unreachable> {
            self.inner.write(token, writable, sent)
        }
    }
    let (folders, _folder) = seeded_thread(
        "thread-retry-read-only",
        Resolution::Open,
        only_resolve(),
        false,
    );
    let (script, asked) = Scripted::new(vec![
        signed_in(),
        Err(Unreachable::WriteOutcomeUnknown),
        read_back_thread(Resolution::Open, only_resolve()),
    ]);
    let (writer, view) = crate::latest::channel(listing(vec![RepositorySettings::new(gcmon())]));
    let transport = ReadOnlyOnReadBack {
        inner: script,
        settings: std::sync::Mutex::new(writer),
    };
    let connections = Connections::new(access(transport), HeardRequests::new().0, view);
    let (board, changes) = changes_board();
    let session = Session::start(board, Ok(folders), connections, HOURLY);

    let problem = send(&session, ThreadAction::Resolve, hours_ago(1), None).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(
        problem.message,
        "Tsugiki sent nothing, as you chose Read-only in some-maintainer/gcmon's settings."
    );
    assert!(changes.try_recv().is_err());
    assert_eq!(thread_of(&session).resolution, Resolution::Open);
    let operations: Vec<_> = asked.try_iter().map(|(operation, _)| operation).collect();
    assert_eq!(
        operations,
        ["Viewer", "ResolveReviewThread", "ReadBackThread"]
    );
    session.stop(PLENTY);
}
