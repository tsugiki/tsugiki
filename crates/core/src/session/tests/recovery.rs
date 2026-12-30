//! Recovery of Conversation sends and Comment and close across quit or crash mid-send (#397).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::close::{accepted_issue, canonical_issue, closed_issue, duplicate};
use super::comment::{accepted, candidate, read_back, start_watched};
use super::*;
use crate::facts::issue_content::CommentId;
use crate::facts::unsent::{
    CloseAction, SaveOutcome, SavedCommentClose, SavedUnsent, UnsentKey, UnsentPlace,
    UnsentRevision, UnsentState,
};
use crate::fetching::WriteAction;
use crate::github::{Selection, Write};
use crate::read_only::WritableRepository;

const WAIT: Duration = Duration::from_secs(5);

fn read_unsent(session: &Session, number: u32) -> Option<SavedUnsent> {
    session
        .reader()
        .read_snapshot(&gcmon(), move |snapshot| {
            snapshot.unsent_text(&UnsentPlace::Conversation { number })
        })
        .unwrap()
}

fn read_pending_close(session: &Session, number: u32) -> Option<SavedCommentClose> {
    session
        .reader()
        .read_snapshot(&gcmon(), move |snapshot| {
            snapshot.pending_comment_close(number)
        })
        .unwrap()
}

fn read_unsent_at(db_path: &Path, number: u32) -> Option<SavedUnsent> {
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(db_path).unwrap();
    let saved = reader
        .read_snapshot(&gcmon(), move |snapshot| {
            snapshot.unsent_text(&UnsentPlace::Conversation { number })
        })
        .unwrap();
    open.close();
    saved
}

fn read_close_at(db_path: &Path, number: u32) -> Option<SavedCommentClose> {
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(db_path).unwrap();
    let saved = reader
        .read_snapshot(&gcmon(), move |snapshot| {
            snapshot.pending_comment_close(number)
        })
        .unwrap();
    open.close();
    saved
}

type SeenWrite = (String, Option<SavedUnsent>, Option<SavedCommentClose>);

/// Scripted transport step that can inspect the Store or simulate a mid-request crash or stall.
enum Step {
    Reply(Result<Reply, Unreachable>),
    Crash,
    Stall {
        entered: Sender<()>,
        release: Receiver<()>,
    },
}

struct InspectingTransport {
    db_path: PathBuf,
    steps: Mutex<VecDeque<Step>>,
    seen_unsent: Sender<SeenWrite>,
    item_number: u32,
}

impl InspectingTransport {
    fn new(db_path: PathBuf, item_number: u32, steps: Vec<Step>) -> (Self, Receiver<SeenWrite>) {
        let (seen_unsent, seen) = mpsc::channel();
        (
            Self {
                db_path,
                steps: Mutex::new(steps.into()),
                seen_unsent,
                item_number,
            },
            seen,
        )
    }

    fn next_step(&self, operation: &str) -> Result<Reply, Unreachable> {
        let unsent = read_unsent_at(&self.db_path, self.item_number);
        let close = read_close_at(&self.db_path, self.item_number);
        drop(self.seen_unsent.send((operation.to_owned(), unsent, close)));
        self.run_step(operation)
    }

    #[expect(
        clippy::panic_in_result_fn,
        clippy::unwrap_in_result,
        reason = "this test double deliberately panics on Step::Crash to simulate a mid-send crash"
    )]
    fn run_step(&self, operation: &str) -> Result<Reply, Unreachable> {
        let step = self.steps.lock().unwrap().pop_front().expect("script step");
        match step {
            Step::Reply(reply) => reply,
            Step::Crash => panic!("simulated crash during {operation}"),
            Step::Stall { entered, release } => {
                let _ = entered.send(()).ok();
                let _ = release.recv().ok();
                Err(Unreachable::WriteOutcomeUnknown)
            }
        }
    }
}

impl Transport for InspectingTransport {
    fn post(&self, _token: &Token, request: &Request<'_>) -> Result<Reply, Unreachable> {
        self.next_step(request.operation)
    }

    fn write(
        &self,
        _token: &Token,
        _writable: &WritableRepository,
        (write, _): (&Write, Selection<'_>),
    ) -> Result<Reply, Unreachable> {
        self.next_step(write.operation())
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn transport_sees_sending_committed_before_mutation_and_refusal_clears_it() {
    let (folders, _folder) = seeded_for_writes("recovery-sending-before-transport");
    let now = OffsetDateTime::now_utc();
    let (transport, seen) = InspectingTransport::new(
        folders.database(),
        7,
        vec![
            Step::Reply(signed_in()),
            Step::Reply(replied(403, "Forbidden")),
            Step::Reply(accepted("51")),
        ],
    );
    let session = Session::start(
        quiet_board(),
        Ok(folders.clone()),
        reaching(access(transport)),
        HOURLY,
    );
    let key = UnsentKey::conversation(gcmon(), 7);
    drop(
        session
            .unsent_writer()
            .save_unsent_text(
                key,
                Some("Before transport".to_owned()),
                UnsentRevision::new(4),
                UnsentRevision::new(3),
            )
            .unwrap(),
    );

    let refused = session
        .fetching()
        .send_comment(
            (gcmon(), 7),
            (
                "Before transport".to_owned(),
                UnsentRevision::new(4),
                now,
                None,
            ),
            None,
        )
        .unwrap_err();
    assert_eq!(refused.kind, ErrorKind::WriteRefused);

    // Transport saw Sending committed (Checking state) before accepting the mutation.
    let _viewer = seen.recv_timeout(WAIT).unwrap();
    let (op, unsent_at_transport, _) = seen.recv_timeout(WAIT).unwrap();
    assert_eq!(op, "AddComment");
    assert_eq!(
        unsent_at_transport,
        Some(SavedUnsent {
            revision: UnsentRevision::new(4),
            state: UnsentState::Checking {
                body: "Before transport".to_owned(),
            },
        })
    );
    // Known refusal cleared Sending and kept the text editable.
    assert_eq!(
        read_unsent(&session, 7),
        Some(SavedUnsent {
            revision: UnsentRevision::new(4),
            state: UnsentState::Draft {
                body: "Before transport".to_owned(),
                not_sent: false,
            },
        })
    );

    // Accepted comment clears Sending and Unsent text in the same transaction.
    session
        .fetching()
        .send_comment(
            (gcmon(), 7),
            (
                "Before transport".to_owned(),
                UnsentRevision::new(4),
                now,
                None,
            ),
            None,
        )
        .unwrap();
    let (op, unsent_at_accept, _) = seen.recv_timeout(WAIT).unwrap();
    assert_eq!(op, "AddComment");
    assert_eq!(
        unsent_at_accept,
        Some(SavedUnsent {
            revision: UnsentRevision::new(4),
            state: UnsentState::Checking {
                body: "Before transport".to_owned(),
            },
        })
    );
    assert_eq!(
        read_unsent(&session, 7),
        Some(SavedUnsent {
            revision: UnsentRevision::new(5),
            state: UnsentState::Empty,
        })
    );
    session.stop(PLENTY);

    let store = Store::open(&folders.database()).unwrap();
    assert_eq!(store.pending_comment_checks().unwrap().len(), 0);
    store.close();
}

#[test]
fn failed_sending_store_commit_keeps_text_and_produces_zero_mutations() {
    let (folders, _folder) = seeded_for_writes("recovery-failed-commit");
    let store = Store::open(&folders.database()).unwrap();
    assert_eq!(
        store
            .save_unsent_text(
                UnsentKey::conversation(gcmon(), 7),
                Some("Keep me".to_owned()),
                UnsentRevision::new(2),
                UnsentRevision::new(0),
            )
            .unwrap(),
        SaveOutcome::Saved
    );
    crate::store::testing::refuse_sending(&store);
    store.close();

    let (script, asked) = Scripted::new(vec![signed_in()]);
    let session = Session::start(quiet_board(), Ok(folders), reaching(access(script)), HOURLY);
    let err = session
        .fetching()
        .send_comment(
            (gcmon(), 7),
            (
                "Keep me".to_owned(),
                UnsentRevision::new(2),
                OffsetDateTime::now_utc(),
                None,
            ),
            None,
        )
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::Internal);
    assert_eq!(
        read_unsent(&session, 7),
        Some(SavedUnsent {
            revision: UnsentRevision::new(2),
            state: UnsentState::Draft {
                body: "Keep me".to_owned(),
                not_sent: false,
            },
        })
    );
    let ops: Vec<_> = asked.try_iter().map(|(op, _)| op).collect();
    assert_eq!(ops, ["Viewer"]);
    session.stop(PLENTY);
}

#[derive(Clone, Copy)]
enum CrashStage {
    BeforeTransport,
    AfterAcceptBeforeReply,
    DuringReadBack,
}

impl CrashStage {
    const fn name(self) -> &'static str {
        match self {
            Self::BeforeTransport => "before-transport",
            Self::AfterAcceptBeforeReply => "after-accept",
            Self::DuringReadBack => "during-read-back",
        }
    }
}

#[derive(Clone, Copy)]
enum RecoveryVerdict {
    Matched,
    Unmatched,
}

impl RecoveryVerdict {
    const fn name(self) -> &'static str {
        match self {
            Self::Matched => "matched",
            Self::Unmatched => "unmatched",
        }
    }
}

fn run_crashing_send(folders: &Folders, stage: CrashStage, sent_at: OffsetDateTime) {
    let first_steps = match stage {
        CrashStage::BeforeTransport | CrashStage::AfterAcceptBeforeReply => {
            vec![Step::Reply(signed_in()), Step::Crash]
        }
        CrashStage::DuringReadBack => vec![
            Step::Reply(signed_in()),
            Step::Reply(Err(Unreachable::WriteOutcomeUnknown)),
            Step::Crash,
        ],
    };
    let (transport1, seen1) = InspectingTransport::new(folders.database(), 7, first_steps);
    let session1 = Session::start(
        quiet_board(),
        Ok(folders.clone()),
        reaching(access(transport1)),
        HOURLY,
    );
    drop(
        session1
            .unsent_writer()
            .save_unsent_text(
                UnsentKey::conversation(gcmon(), 7),
                Some("Crash draft".to_owned()),
                UnsentRevision::new(3),
                UnsentRevision::new(2),
            )
            .unwrap(),
    );
    let err = session1
        .fetching()
        .send_comment(
            (gcmon(), 7),
            (
                "Crash draft".to_owned(),
                UnsentRevision::new(3),
                sent_at,
                None,
            ),
            None,
        )
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::WriteOutcomeUnknown);
    let _viewer = seen1.recv_timeout(WAIT).unwrap();
    let (op, unsent_at_crash, _) = seen1.recv_timeout(WAIT).unwrap();
    assert_eq!(op, "AddComment");
    assert_eq!(
        unsent_at_crash,
        Some(SavedUnsent {
            revision: UnsentRevision::new(3),
            state: UnsentState::Checking {
                body: "Crash draft".to_owned(),
            },
        })
    );
    session1.stop(PLENTY);
}

fn assert_stage_outcome(session: &Session, verdict: RecoveryVerdict, sent_at: OffsetDateTime) {
    let content7 = session
        .reader()
        .issue_content(&gcmon(), 7)
        .unwrap()
        .unwrap();
    match verdict {
        RecoveryVerdict::Matched => {
            assert_eq!(content7.comments.len(), 1);
            assert_eq!(content7.comments[0].id, Some(CommentId::new(61)));
            assert_eq!(
                read_unsent(session, 7),
                Some(SavedUnsent {
                    revision: UnsentRevision::new(4),
                    state: UnsentState::Empty,
                })
            );
            assert_eq!(gcmon_activity(session).last_seen.get(&7), Some(&sent_at));
        }
        RecoveryVerdict::Unmatched => {
            assert_eq!(content7.comments.len(), 0);
            assert_eq!(
                read_unsent(session, 7),
                Some(SavedUnsent {
                    revision: UnsentRevision::new(3),
                    state: UnsentState::Draft {
                        body: "Crash draft".to_owned(),
                        not_sent: true,
                    },
                })
            );
        }
    }
}

fn verify_stage_recovery(stage: CrashStage, verdict: RecoveryVerdict) {
    let name = format!("recovery-stage-{}-{}", stage.name(), verdict.name());
    let (folders, _folder) = seeded_for_writes(&name);
    let sent_at = hours_ago(1);
    let after_send = OffsetDateTime::now_utc() + time::Duration::seconds(5);
    run_crashing_send(&folders, stage, sent_at);

    // Reopen the same Store and send a new write on #8; recovery must read first.
    let read_back_reply = match verdict {
        RecoveryVerdict::Matched => {
            read_back(&[candidate("61", "Crash draft", "octocat", after_send)])
        }
        RecoveryVerdict::Unmatched => read_back(&[]),
    };
    let (script2, asked2) = Scripted::new(vec![signed_in(), read_back_reply, accepted("62")]);
    let (board2, changed2) = changes_board();
    let session2 = Session::start(board2, Ok(folders), reaching(access(script2)), HOURLY);
    session2
        .fetching()
        .post_comment(gcmon(), 8, "New comment".to_owned())
        .unwrap();
    let _ = changed2.recv_timeout(WAIT).unwrap();

    let ops: Vec<_> = asked2.try_iter().map(|(op, _)| op).collect();
    assert_eq!(ops, ["Viewer", "ReadBackComment", "AddComment"]);
    assert_stage_outcome(&session2, verdict, sent_at);
    session2.stop(PLENTY);
}

#[test]
fn crash_at_each_send_stage_recovers_before_new_write_for_match_and_no_match() {
    for (stage, verdict) in [
        (CrashStage::BeforeTransport, RecoveryVerdict::Unmatched),
        (CrashStage::AfterAcceptBeforeReply, RecoveryVerdict::Matched),
        (CrashStage::DuringReadBack, RecoveryVerdict::Matched),
        (CrashStage::DuringReadBack, RecoveryVerdict::Unmatched),
    ] {
        verify_stage_recovery(stage, verdict);
    }
}

#[test]
fn read_back_matches_the_sending_account_across_restarts() {
    let (folders, _folder) = seeded_for_writes("recovery-sending-account");
    let now = OffsetDateTime::now_utc();
    let after_send = now + time::Duration::seconds(5);
    let (transport1, _seen1) = InspectingTransport::new(
        folders.database(),
        7,
        vec![Step::Reply(signed_in_as("sender-account")), Step::Crash],
    );
    let session1 = Session::start(
        quiet_board(),
        Ok(folders.clone()),
        reaching(access(transport1)),
        HOURLY,
    );
    assert_eq!(
        session1
            .fetching()
            .send_comment(
                (gcmon(), 7),
                ("Same body".to_owned(), UnsentRevision::new(1), now, None),
                None,
            )
            .unwrap_err()
            .kind,
        ErrorKind::WriteOutcomeUnknown
    );
    session1.stop(PLENTY);

    // Restart signed in as a different account: its own comment must not match, while sender's does.
    let other_comment = json!({
        "fullDatabaseId": "70",
        "author": {"login": "other-account"},
        "createdAt": after_send.format(&time::format_description::well_known::Rfc3339).unwrap(),
        "body": "Same body",
        "bodyHTML": "<p>Other</p>",
        "viewerDidAuthor": true,
        "isMinimized": false
    });
    let sender_comment = json!({
        "fullDatabaseId": "71",
        "author": {"login": "sender-account"},
        "createdAt": after_send.format(&time::format_description::well_known::Rfc3339).unwrap(),
        "body": "Same body",
        "bodyHTML": "<p>Sender</p>",
        "viewerDidAuthor": false,
        "isMinimized": false
    });
    let (script2, _asked2) = Scripted::new(vec![
        signed_in_as("other-account"),
        read_back(&[sender_comment, other_comment]),
    ]);
    let (board2, changed2) = changes_board();
    let session2 = Session::start(board2, Ok(folders), reaching(access(script2)), HOURLY);
    assert_eq!(changed2.recv_timeout(WAIT).unwrap().items, vec![7]);
    let content = session2
        .reader()
        .issue_content(&gcmon(), 7)
        .unwrap()
        .unwrap();
    assert_eq!(content.comments.len(), 1);
    assert_eq!(content.comments[0].id, Some(CommentId::new(71)));
    session2.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn blocked_launch_check_stays_locked_and_survives_another_restart_and_quit_does_not_wait() {
    let (folders, _folder) = seeded_for_writes("recovery-blocked-and-quit");
    let now = OffsetDateTime::now_utc();
    let after_send = now + time::Duration::seconds(5);
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (transport1, _seen1) = InspectingTransport::new(
        folders.database(),
        7,
        vec![
            Step::Reply(signed_in()),
            Step::Stall {
                entered: entered_tx,
                release: release_rx,
            },
        ],
    );
    let session1 = Session::start(
        quiet_board(),
        Ok(folders.clone()),
        reaching(access(transport1)),
        HOURLY,
    );
    let fetching1 = session1.fetching();
    let send = std::thread::spawn(move || {
        fetching1.send_comment(
            (gcmon(), 7),
            ("Stalled send".to_owned(), UnsentRevision::new(2), now, None),
            None,
        )
    });
    entered_rx.recv_timeout(WAIT).unwrap();

    // Quitting with a stalled send returns without waiting for GitHub.
    let started_stop = Instant::now();
    session1.stop(Duration::from_millis(50));
    assert!(started_stop.elapsed() < Duration::from_secs(1));
    // Unblock the stalled transport double so the in-process Store closes for reopen.
    release_tx.send(()).unwrap();
    assert_eq!(
        send.join().unwrap().unwrap_err().kind,
        ErrorKind::WriteOutcomeUnknown
    );
    drop(session1);

    // First restart: blocked by a transient 503 failure -> stays locked and survives another restart.
    let (script2, asked2) = Scripted::new(vec![signed_in(), replied(503, "Service Unavailable")]);
    let session2 = Session::start(
        quiet_board(),
        Ok(folders.clone()),
        reaching(access(script2)),
        HOURLY,
    );
    assert_eq!(asked2.recv_timeout(WAIT).unwrap().0, "Viewer");
    assert_eq!(asked2.recv_timeout(WAIT).unwrap().0, "ReadBackComment");
    assert_eq!(
        read_unsent(&session2, 7),
        Some(SavedUnsent {
            revision: UnsentRevision::new(2),
            state: UnsentState::Checking {
                body: "Stalled send".to_owned(),
            },
        })
    );
    session2.stop(PLENTY);

    // Second restart: blocked by Offline -> still locked and rejects new write ahead of recovery.
    let (session3, changed3, _asked3) = start_watched(
        folders,
        vec![
            Err(Unreachable::Offline),
            signed_in(),
            read_back(&[candidate("81", "Stalled send", "octocat", after_send)]),
        ],
    );
    assert_eq!(
        read_unsent(&session3, 7),
        Some(SavedUnsent {
            revision: UnsentRevision::new(2),
            state: UnsentState::Checking {
                body: "Stalled send".to_owned(),
            },
        })
    );
    let new_write = session3
        .fetching()
        .post_comment(gcmon(), 8, "Blocked while offline".to_owned())
        .unwrap_err();
    assert_eq!(new_write.kind, ErrorKind::Offline);

    // Back online -> resumes check and confirms one comment.
    session3.fetching().refresh();
    assert_eq!(changed3.recv_timeout(WAIT).unwrap().items, vec![7]);
    assert_eq!(
        read_unsent(&session3, 7),
        Some(SavedUnsent {
            revision: UnsentRevision::new(3),
            state: UnsentState::Empty,
        })
    );
    session3.stop(PLENTY);
}

#[test]
fn crash_during_comment_and_close_duplicate_continues_close_after_comment_confirms() {
    let (folders, _folder) = seeded_for_writes("recovery-comment-and-close-duplicate");
    let store = Store::open(&folders.database()).unwrap();
    store.save_issues(&gcmon(), vec![issue_facts(7)]).unwrap();
    store.close();
    let sent_at = hours_ago(1);
    let after_send = OffsetDateTime::now_utc() + time::Duration::seconds(5);

    // Crash after committing Sending (with Duplicate close) and accepting AddComment before reply.
    let (transport1, _seen1) = InspectingTransport::new(
        folders.database(),
        7,
        vec![Step::Reply(signed_in()), Step::Crash],
    );
    let session1 = Session::start(
        quiet_board(),
        Ok(folders.clone()),
        reaching(access(transport1)),
        HOURLY,
    );
    assert_eq!(
        session1
            .fetching()
            .send_comment(
                (gcmon(), 7),
                (
                    "Closing as dup".to_owned(),
                    UnsentRevision::new(1),
                    sent_at,
                    Some(duplicate()),
                ),
                None,
            )
            .unwrap_err()
            .kind,
        ErrorKind::WriteOutcomeUnknown
    );
    session1.stop(PLENTY);

    // Reopen: ReadBackComment finds the comment, then continues CanonicalIssue + CloseIssue.
    let (script2, asked2) = Scripted::new(vec![
        signed_in(),
        read_back(&[candidate("91", "Closing as dup", "octocat", after_send)]),
        canonical_issue("I_22"),
        accepted_issue(closed_issue("DUPLICATE", json!({ "id": "I_22" }))),
    ]);
    let (board2, changed2) = changes_board();
    let session2 = Session::start(board2, Ok(folders), reaching(access(script2)), HOURLY);
    assert_eq!(changed2.recv_timeout(WAIT).unwrap().items, vec![7]);
    assert_eq!(changed2.recv_timeout(WAIT).unwrap().items, vec![7]);

    let ops: Vec<_> = asked2.try_iter().map(|(op, _)| op).collect();
    assert_eq!(
        ops,
        ["Viewer", "ReadBackComment", "CanonicalIssue", "CloseIssue"]
    );
    let facts = session2.reader().work_facts(&gcmon()).unwrap();
    assert_eq!(
        facts.issues.first().unwrap().state,
        Some(IssueState::Duplicate)
    );
    assert_eq!(facts.activity.last_seen.get(&7), Some(&sent_at));
    assert_eq!(read_pending_close(&session2, 7), None);
    session2.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn refused_or_unconfirmed_comment_and_close_leaves_item_open() {
    let (folders, _folder) = seeded_for_writes("recovery-comment-close-open");
    let store = Store::open(&folders.database()).unwrap();
    store.save_issues(&gcmon(), vec![issue_facts(7)]).unwrap();
    store.close();
    let now = OffsetDateTime::now_utc();

    // Known refusal on AddComment clears Sending (and its close) and leaves the item open.
    let (script1, asked1) = Scripted::new(vec![signed_in(), replied(403, "Forbidden")]);
    let session1 = Session::start(
        quiet_board(),
        Ok(folders.clone()),
        reaching(access(script1)),
        HOURLY,
    );
    let refused = session1
        .fetching()
        .send_comment(
            (gcmon(), 7),
            (
                "Nope".to_owned(),
                UnsentRevision::new(1),
                now,
                Some(duplicate()),
            ),
            None,
        )
        .unwrap_err();
    assert_eq!(refused.kind, ErrorKind::WriteRefused);
    assert_eq!(
        asked1.try_iter().map(|(op, _)| op).collect::<Vec<_>>(),
        ["Viewer", "AddComment"]
    );
    assert_eq!(
        session1
            .reader()
            .work_facts(&gcmon())
            .unwrap()
            .issues
            .first()
            .unwrap()
            .state,
        Some(IssueState::Open)
    );
    assert_eq!(read_pending_close(&session1, 7), None);
    session1.stop(PLENTY);

    // Crash on Comment and close where read-back finds no comment leaves the item open with Not sent.
    let (transport2, _seen2) = InspectingTransport::new(
        folders.database(),
        7,
        vec![Step::Reply(signed_in()), Step::Crash],
    );
    let session2 = Session::start(
        quiet_board(),
        Ok(folders.clone()),
        reaching(access(transport2)),
        HOURLY,
    );
    assert_eq!(
        session2
            .fetching()
            .send_comment(
                (gcmon(), 7),
                (
                    "Lost dup".to_owned(),
                    UnsentRevision::new(2),
                    now,
                    Some(duplicate()),
                ),
                None,
            )
            .unwrap_err()
            .kind,
        ErrorKind::WriteOutcomeUnknown
    );
    session2.stop(PLENTY);

    let (script3, asked3) = Scripted::new(vec![signed_in(), read_back(&[])]);
    let (board3, changed3) = changes_board();
    let session3 = Session::start(board3, Ok(folders), reaching(access(script3)), HOURLY);
    assert_eq!(changed3.recv_timeout(WAIT).unwrap().items, vec![7]);
    assert_eq!(
        asked3.try_iter().map(|(op, _)| op).collect::<Vec<_>>(),
        ["Viewer", "ReadBackComment"]
    );
    assert_eq!(
        read_unsent(&session3, 7),
        Some(SavedUnsent {
            revision: UnsentRevision::new(2),
            state: UnsentState::Draft {
                body: "Lost dup".to_owned(),
                not_sent: true,
            },
        })
    );
    assert_eq!(read_pending_close(&session3, 7), None);
    assert_eq!(
        session3
            .reader()
            .work_facts(&gcmon())
            .unwrap()
            .issues
            .first()
            .unwrap()
            .state,
        Some(IssueState::Open)
    );
    session3.stop(PLENTY);
}

fn crash_during_duplicate_close(folders: &Folders, comment_at: OffsetDateTime) {
    let (transport1, seen1) = InspectingTransport::new(
        folders.database(),
        7,
        vec![
            Step::Reply(signed_in()),
            Step::Reply(accepted("95")),
            Step::Reply(canonical_issue("I_22")),
            Step::Crash,
        ],
    );
    let session1 = Session::start(
        quiet_board(),
        Ok(folders.clone()),
        reaching(access(transport1)),
        HOURLY,
    );
    session1
        .fetching()
        .send_comment(
            (gcmon(), 7),
            (
                "Dup comment".to_owned(),
                UnsentRevision::new(1),
                comment_at,
                Some(duplicate()),
            ),
            None,
        )
        .unwrap();
    let close_err = session1
        .fetching()
        .write_item(
            (gcmon(), 7),
            (WriteAction::Close(duplicate()), comment_at),
            None,
        )
        .unwrap_err();
    assert_eq!(close_err.kind, ErrorKind::WriteOutcomeUnknown);

    // Transport double saw pending_comment_closes committed as Checking before CloseIssue went out.
    let ops_seen: Vec<_> = seen1.try_iter().collect();
    let close_seen = ops_seen
        .iter()
        .find(|(op, _, _)| op == "CloseIssue")
        .unwrap();
    assert_eq!(close_seen.2, Some(SavedCommentClose::Checking));
    session1.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn crash_during_close_reads_back_before_retry_and_retry_sends_no_comment() {
    let (folders, _folder) = seeded_for_writes("recovery-interrupted-close");
    let store = Store::open(&folders.database()).unwrap();
    store.save_issues(&gcmon(), vec![issue_facts(7)]).unwrap();
    store.close();
    let comment_at = hours_ago(2);
    let retry_at = hours_ago(1);

    crash_during_duplicate_close(&folders, comment_at);

    // Reopen Offline first: pending_close stays Checking and Retry close is not yet offered.
    let (session2, changed2, asked2) = start_watched(
        folders,
        vec![
            Err(Unreachable::Offline),
            signed_in(),
            answer(json!({ "node": issue_item(7, &gcmon()) }), RATE_LIMIT),
            canonical_issue("I_22"),
            accepted_issue(closed_issue("DUPLICATE", json!({ "id": "I_22" }))),
        ],
    );
    assert_eq!(
        read_pending_close(&session2, 7),
        Some(SavedCommentClose::Checking)
    );

    // Back online: ReadBackClose runs and finds the issue still open -> offers Retry close.
    session2.fetching().refresh();
    assert_eq!(changed2.recv_timeout(WAIT).unwrap().items, vec![7]);
    assert_eq!(
        read_pending_close(&session2, 7),
        Some(SavedCommentClose::Failed {
            action: duplicate(),
            message: "GitHub reports that this item is still open.".to_owned(),
            resets_at: None,
        })
    );

    // Retry close sends ONLY the close (no AddComment), closes the issue, and clears pending_close.
    session2
        .fetching()
        .write_item(
            (gcmon(), 7),
            (WriteAction::Close(duplicate()), retry_at),
            None,
        )
        .unwrap();
    assert_eq!(changed2.recv_timeout(WAIT).unwrap().items, vec![7]);
    let ops: Vec<_> = asked2.try_iter().map(|(op, _)| op).collect();
    assert_eq!(
        ops,
        ["Viewer", "ReadBackClose", "CanonicalIssue", "CloseIssue"]
    );
    assert_eq!(read_pending_close(&session2, 7), None);
    let facts = session2.reader().work_facts(&gcmon()).unwrap();
    assert_eq!(
        facts.issues.first().unwrap().state,
        Some(IssueState::Duplicate)
    );
    assert_eq!(facts.activity.last_seen.get(&7), Some(&retry_at));
    assert_eq!(
        session2
            .reader()
            .issue_content(&gcmon(), 7)
            .unwrap()
            .unwrap()
            .comments
            .len(),
        1
    );
    session2.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn crash_during_close_confirmed_by_read_back_sends_no_retry_or_comment() {
    let (folders, _folder) = seeded_for_writes("recovery-close-confirmed-readback");
    let store = Store::open(&folders.database()).unwrap();
    store.save_issues(&gcmon(), vec![issue_facts(7)]).unwrap();
    store.close();
    let comment_at = hours_ago(2);

    let (transport1, _seen1) = InspectingTransport::new(
        folders.database(),
        7,
        vec![
            Step::Reply(signed_in()),
            Step::Reply(accepted("96")),
            Step::Crash,
        ],
    );
    let session1 = Session::start(
        quiet_board(),
        Ok(folders.clone()),
        reaching(access(transport1)),
        HOURLY,
    );
    session1
        .fetching()
        .send_comment(
            (gcmon(), 7),
            (
                "Done".to_owned(),
                UnsentRevision::new(1),
                comment_at,
                Some(CloseAction::Completed),
            ),
            None,
        )
        .unwrap();
    assert_eq!(
        session1
            .fetching()
            .write_item(
                (gcmon(), 7),
                (WriteAction::Close(CloseAction::Completed), comment_at),
                None,
            )
            .unwrap_err()
            .kind,
        ErrorKind::WriteOutcomeUnknown
    );
    session1.stop(PLENTY);

    // Reopen: ReadBackClose sees Completed -> saves closed issue, clears pending_close, zero writes.
    let (script2, asked2) = Scripted::new(vec![
        signed_in(),
        answer(
            json!({ "node": closed_issue("COMPLETED", Value::Null) }),
            RATE_LIMIT,
        ),
    ]);
    let (board2, changed2) = changes_board();
    let session2 = Session::start(board2, Ok(folders), reaching(access(script2)), HOURLY);
    assert_eq!(changed2.recv_timeout(WAIT).unwrap().items, vec![7]);
    assert_eq!(
        asked2.try_iter().map(|(op, _)| op).collect::<Vec<_>>(),
        ["Viewer", "ReadBackClose"]
    );
    assert_eq!(read_pending_close(&session2, 7), None);
    let facts = session2.reader().work_facts(&gcmon()).unwrap();
    assert_eq!(
        facts.issues.first().unwrap().state,
        Some(IssueState::Closed)
    );
    assert_eq!(facts.activity.last_seen.get(&7), Some(&comment_at));
    session2.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn recovered_comment_and_close_respects_read_only_write_gate_and_offers_retry() {
    let (folders, _folder) = seeded_for_writes("recovery-close-read-only");
    let store = Store::open(&folders.database()).unwrap();
    store.save_issues(&gcmon(), vec![issue_facts(7)]).unwrap();
    store.close();
    let now = OffsetDateTime::now_utc();
    let after_send = now + time::Duration::seconds(5);

    let (transport1, _seen1) = InspectingTransport::new(
        folders.database(),
        7,
        vec![Step::Reply(signed_in()), Step::Crash],
    );
    let session1 = Session::start(
        quiet_board(),
        Ok(folders.clone()),
        reaching(access(transport1)),
        HOURLY,
    );
    assert_eq!(
        session1
            .fetching()
            .send_comment(
                (gcmon(), 7),
                (
                    "Posted before readonly".to_owned(),
                    UnsentRevision::new(1),
                    now,
                    Some(CloseAction::NotPlanned),
                ),
                None,
            )
            .unwrap_err()
            .kind,
        ErrorKind::WriteOutcomeUnknown
    );
    session1.stop(PLENTY);

    // Reopen with the Repository marked Read-only in settings: comment confirms, close is refused.
    let read_only = RepositorySettings {
        read_only: true,
        ..RepositorySettings::new(gcmon())
    };
    let (script2, asked2) = Scripted::new(vec![
        signed_in(),
        read_back(&[candidate(
            "97",
            "Posted before readonly",
            "octocat",
            after_send,
        )]),
    ]);
    let (board2, changed2) = changes_board();
    let connections = Connections::new(
        access(script2),
        HeardRequests::new().0,
        listed(vec![read_only]),
    );
    let session2 = Session::start(board2, Ok(folders), connections, HOURLY);
    assert_eq!(changed2.recv_timeout(WAIT).unwrap().items, vec![7]);
    assert_eq!(changed2.recv_timeout(WAIT).unwrap().items, vec![7]);
    assert_eq!(
        asked2.try_iter().map(|(op, _)| op).collect::<Vec<_>>(),
        ["Viewer", "ReadBackComment"]
    );
    assert!(matches!(
        read_pending_close(&session2, 7),
        Some(SavedCommentClose::Failed {
            action: CloseAction::NotPlanned,
            ..
        })
    ));
    session2.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn local_close_validation_and_failed_close_sending_commit_produce_zero_mutations() {
    let (folders, _folder) = seeded_for_writes("recovery-close-validation-and-commit");
    let store = Store::open(&folders.database()).unwrap();
    store.save_issues(&gcmon(), vec![issue_facts(7)]).unwrap();
    store.close();
    let now = OffsetDateTime::now_utc();

    // Self-duplicate Comment and close fails local checks before Sending commit or transport.
    let (script1, asked1) = Scripted::new(vec![signed_in()]);
    let session1 = Session::start(
        quiet_board(),
        Ok(folders.clone()),
        reaching(access(script1)),
        HOURLY,
    );
    let self_dup = CloseAction::Duplicate {
        repository: gcmon(),
        number: 7,
    };
    let err = session1
        .fetching()
        .send_comment(
            (gcmon(), 7),
            (
                "Self dup".to_owned(),
                UnsentRevision::new(1),
                now,
                Some(self_dup),
            ),
            None,
        )
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::Conflict);
    assert_eq!(
        asked1.try_iter().map(|(op, _)| op).collect::<Vec<_>>(),
        ["Viewer"]
    );
    session1.stop(PLENTY);

    // Comment succeeds (persisting Ready follow-up close), then a restart with a failing Store commit
    // refuses before CloseIssue reaches transport and leaves pending_close intact.
    let (script2, _asked2) = Scripted::new(vec![signed_in(), accepted("98")]);
    let session2 = Session::start(
        quiet_board(),
        Ok(folders.clone()),
        reaching(access(script2)),
        HOURLY,
    );
    session2
        .fetching()
        .send_comment(
            (gcmon(), 7),
            (
                "Posted then restart".to_owned(),
                UnsentRevision::new(1),
                now,
                Some(CloseAction::Completed),
            ),
            None,
        )
        .unwrap();
    assert_eq!(
        read_pending_close(&session2, 7),
        Some(SavedCommentClose::Closing)
    );
    session2.stop(PLENTY);

    let store = Store::open(&folders.database()).unwrap();
    crate::store::testing::refuse_sending_close(&store);
    store.close();
    let (script3, asked3) = Scripted::new(vec![signed_in()]);
    let session3 = Session::start(
        quiet_board(),
        Ok(folders),
        reaching(access(script3)),
        HOURLY,
    );
    assert_eq!(asked3.recv_timeout(WAIT).unwrap().0, "Viewer");
    // Give the startup follow-up close a moment to hit the trigger and confirm zero mutations go out.
    let err = session3
        .fetching()
        .write_item(
            (gcmon(), 7),
            (WriteAction::Close(CloseAction::Completed), now),
            None,
        )
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::Internal);
    assert!(asked3.try_recv().is_err());
    assert_eq!(
        read_pending_close(&session3, 7),
        Some(SavedCommentClose::Closing)
    );
    session3.stop(PLENTY);
}
