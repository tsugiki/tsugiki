use time::OffsetDateTime;

use crate::facts::CommitSha;
use crate::facts::issue_content::{Comment, CommentId, IssueComment, IssueContent};
use crate::facts::pull_request_content::{Side, ThreadId};
use crate::facts::pull_requests::NodeId;
use crate::facts::unsent::{
    DraftId, PendingCommentCheck, SavedUnsent, UnsentKey, UnsentPlace, UnsentRevision, UnsentState,
};
use crate::login::Login;
use crate::repository::RepositoryName;
use crate::store::testing::{OpenStore, temp_database};
use crate::store::{Store, reader, writer};
use crate::testing::{cpython, gcmon};

fn rev(n: i64) -> UnsentRevision {
    UnsentRevision::new(n)
}

fn comment(id: u64, html: &str) -> IssueComment {
    IssueComment {
        id: Some(CommentId::new(id)),
        comment: Comment {
            author: Some(Login::new("octocat")),
            created_at: OffsetDateTime::UNIX_EPOCH,
            body_html: html.to_owned(),
            hidden: None,
        },
    }
}

#[test]
fn all_composer_places_and_repositories_stay_separate_across_restarts() {
    let (path, _folder) = temp_database("unsent-places");
    let head = CommitSha::parse("0123abc").unwrap();
    let places = [
        (
            UnsentKey::conversation(cpython(), 42),
            "cpython #42 conversation",
        ),
        (
            UnsentKey::conversation(gcmon(), 42),
            "gcmon #42 conversation",
        ),
        (
            UnsentKey {
                repository: cpython(),
                place: UnsentPlace::Reply {
                    thread: ThreadId::new("PRRT_1"),
                },
            },
            "reply body",
        ),
        (
            UnsentKey {
                repository: cpython(),
                place: UnsentPlace::NewThread {
                    path: "Lib/ast.py".to_owned(),
                    side: Side::Right,
                    line: 45,
                    start_line: Some(40),
                    head: head.clone(),
                },
            },
            "range thread body",
        ),
        (
            UnsentKey {
                repository: cpython(),
                place: UnsentPlace::NewThread {
                    path: "Lib/ast.py".to_owned(),
                    side: Side::Right,
                    line: 45,
                    start_line: None,
                    head,
                },
            },
            "single line body",
        ),
        (
            UnsentKey {
                repository: cpython(),
                place: UnsentPlace::DraftEdit {
                    draft: DraftId::new("PRRC_9"),
                },
            },
            "draft edit body",
        ),
        (
            UnsentKey {
                repository: cpython(),
                place: UnsentPlace::SubmitSummary { number: 42 },
            },
            "submit summary body",
        ),
    ];

    let store = Store::open(&path).unwrap();
    for (key, body) in &places {
        store
            .save_unsent_text(key.clone(), Some((*body).to_owned()), rev(1))
            .unwrap();
    }
    store.close();

    // Reopen the same database file to verify persistence across restarts.
    let reopened = Store::open(&path).unwrap();
    let (to_open, reader) = reader();
    let open = to_open.open(&path).unwrap();
    for (key, expected) in &places {
        let place = key.place.clone();
        let saved = reader
            .read_snapshot(&key.repository, move |snapshot| {
                snapshot.unsent_text(&place)
            })
            .unwrap();
        assert_eq!(
            saved,
            Some(SavedUnsent {
                revision: rev(1),
                state: UnsentState::Draft {
                    body: (*expected).to_owned(),
                    not_sent: false,
                },
            })
        );
    }
    // Repository names ignore letter case.
    let upper = RepositoryName::parse("PYTHON/CPYTHON").unwrap();
    let saved = reader
        .read_snapshot(&upper, |snapshot| {
            snapshot.unsent_text(&UnsentPlace::Conversation { number: 42 })
        })
        .unwrap();
    assert_eq!(
        saved.unwrap().state,
        UnsentState::Draft {
            body: "cpython #42 conversation".to_owned(),
            not_sent: false,
        }
    );
    open.close();
    reopened.close();
}

#[test]
fn delayed_saves_cannot_overwrite_newer_edits_or_restore_cleared_text() {
    let db = OpenStore::new("unsent-revisions");
    let key = UnsentKey::conversation(cpython(), 7);
    let read = || {
        db.reader
            .read_snapshot(&cpython(), |snapshot| {
                snapshot.unsent_text(&UnsentPlace::Conversation { number: 7 })
            })
            .unwrap()
    };

    db.store
        .save_unsent_text(key.clone(), Some("newer".to_owned()), rev(2))
        .unwrap();
    // Delayed save with older revision is ignored.
    db.store
        .save_unsent_text(key.clone(), Some("older".to_owned()), rev(1))
        .unwrap();
    assert_eq!(
        read(),
        Some(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Draft {
                body: "newer".to_owned(),
                not_sent: false,
            },
        })
    );

    // Clearing the box stores an empty tombstone at revision 3.
    db.store
        .save_unsent_text(key.clone(), Some(String::new()), rev(3))
        .unwrap();
    assert_eq!(
        read(),
        Some(SavedUnsent {
            revision: rev(3),
            state: UnsentState::Empty,
        })
    );

    // A delayed save from before the clear cannot restore cleared text.
    db.store
        .save_unsent_text(key.clone(), Some("ghost".to_owned()), rev(2))
        .unwrap();
    assert_eq!(
        read(),
        Some(SavedUnsent {
            revision: rev(3),
            state: UnsentState::Empty,
        })
    );

    // A newer edit after the clear succeeds.
    db.store
        .save_unsent_text(key, Some("fresh".to_owned()), rev(4))
        .unwrap();
    assert_eq!(
        read(),
        Some(SavedUnsent {
            revision: rev(4),
            state: UnsentState::Draft {
                body: "fresh".to_owned(),
                not_sent: false,
            },
        })
    );
    db.close();
}

#[test]
fn accepted_comment_clears_matching_revision_and_keeps_newer_edit_intact() {
    let db = OpenStore::new("unsent-accepted");
    let key = UnsentKey::conversation(cpython(), 1);
    let empty_content = IssueContent {
        id: None,
        body_html: "<p>Issue</p>".to_owned(),
        comments: vec![],
        earlier_comments: 0,
        events: vec![],
        earlier_events: 0,
        opened_at: None,
    };
    db.store
        .save_issue_content(&cpython(), 1, empty_content)
        .unwrap();
    db.store
        .save_unsent_text(key.clone(), Some("First draft".to_owned()), rev(2))
        .unwrap();

    // Matching revision clears unsent text and bumps tombstone revision in the comment's transaction.
    db.store
        .save_accepted_comment(
            (&cpython(), 1),
            comment(10, "<p>First draft</p>"),
            (Some(rev(2)), OffsetDateTime::now_utc()),
        )
        .unwrap();
    let after_match = db
        .reader
        .read_snapshot(&cpython(), |snapshot| {
            snapshot.unsent_text(&UnsentPlace::Conversation { number: 1 })
        })
        .unwrap();
    assert_eq!(
        after_match,
        Some(SavedUnsent {
            revision: rev(3),
            state: UnsentState::Empty,
        })
    );

    // Save a newer edit at revision 4, then accept an older confirmation for revision 3.
    db.store
        .save_unsent_text(key, Some("Newer edit".to_owned()), rev(4))
        .unwrap();
    db.store
        .save_accepted_comment(
            (&cpython(), 1),
            comment(11, "<p>Older</p>"),
            (Some(rev(3)), OffsetDateTime::now_utc()),
        )
        .unwrap();
    let after_older = db
        .reader
        .read_snapshot(&cpython(), |snapshot| {
            snapshot.unsent_text(&UnsentPlace::Conversation { number: 1 })
        })
        .unwrap();
    assert_eq!(
        after_older,
        Some(SavedUnsent {
            revision: rev(4),
            state: UnsentState::Draft {
                body: "Newer edit".to_owned(),
                not_sent: false,
            },
        })
    );
    db.close();
}

#[test]
fn pending_checks_persist_and_unmatched_marks_not_sent() {
    let (path, _folder) = temp_database("unsent-pending");
    let key = UnsentKey::conversation(cpython(), 9);
    let check = PendingCommentCheck {
        key: key.clone(),
        revision: rev(5),
        subject: NodeId::new("I_9".to_owned()),
        since: OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap(),
        body: "Uncertain comment".to_owned(),
    };

    let (to_open, unsent_writer) = writer();
    let store = to_open.open(&path).unwrap();
    unsent_writer
        .save_unsent_text(key.clone(), Some("Uncertain comment".to_owned()), rev(5))
        .unwrap();
    store.save_pending_comment_check(&check).unwrap();
    store.close();

    // After restart, both pending_comment_checks and view reads see the Checking state.
    let reopened = Store::open(&path).unwrap();
    let (r_open, reader) = reader();
    let open = r_open.open(&path).unwrap();
    assert_eq!(reopened.pending_comment_checks().unwrap(), vec![check]);
    let saved = reader
        .read_snapshot(&cpython(), |snapshot| {
            snapshot.unsent_text(&UnsentPlace::Conversation { number: 9 })
        })
        .unwrap();
    assert_eq!(
        saved,
        Some(SavedUnsent {
            revision: rev(5),
            state: UnsentState::Checking {
                body: "Uncertain comment".to_owned(),
            },
        })
    );

    // Completing as unmatched clears the pending check and marks the draft as not_sent.
    reopened
        .finish_unmatched_comment_check(key.clone(), rev(5))
        .unwrap();
    assert!(reopened.pending_comment_checks().unwrap().is_empty());
    let after = reader
        .read_snapshot(&cpython(), |snapshot| {
            snapshot.unsent_text(&UnsentPlace::Conversation { number: 9 })
        })
        .unwrap();
    assert_eq!(
        after,
        Some(SavedUnsent {
            revision: rev(5),
            state: UnsentState::Draft {
                body: "Uncertain comment".to_owned(),
                not_sent: true,
            },
        })
    );

    // A subsequent edit clears not_sent.
    reopened
        .save_unsent_text(key, Some("Edited".to_owned()), rev(6))
        .unwrap();
    let edited = reader
        .read_snapshot(&cpython(), |snapshot| {
            snapshot.unsent_text(&UnsentPlace::Conversation { number: 9 })
        })
        .unwrap();
    assert_eq!(
        edited,
        Some(SavedUnsent {
            revision: rev(6),
            state: UnsentState::Draft {
                body: "Edited".to_owned(),
                not_sent: false,
            },
        })
    );

    open.close();
    reopened.close();
}

#[test]
fn unsent_writer_reports_stopped_after_store_closes() {
    let (path, _folder) = temp_database("unsent-writer-stopped");
    let (to_open, unsent_writer) = writer();
    let store = to_open.open(&path).unwrap();
    store.close();
    let problem = unsent_writer
        .save_unsent_text(
            UnsentKey::conversation(cpython(), 1),
            Some("hi".to_owned()),
            rev(1),
        )
        .unwrap_err();
    assert_eq!(problem.kind, crate::error::ErrorKind::Internal);
}
