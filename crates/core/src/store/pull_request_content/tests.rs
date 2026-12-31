use time::OffsetDateTime;

use super::*;
use crate::facts::issue_content::{Comment, HiddenReason, IssueContent};
use crate::facts::pull_request_content::{
    Anchor, NewThreadTarget, Resolution, ReviewRef, Submission, ThreadAction, ThreadCommentId,
    ThreadState,
};
use crate::facts::pull_requests::{NodeId, PullRequestFacts, ReviewedCommit};
use crate::facts::unsent::{
    DraftId, SaveOutcome, UnsentKey, UnsentPlace, UnsentRevision, UnsentState,
};
use crate::login::Login;
use crate::repository::RepositoryName;
use crate::store::Store;
use crate::store::testing::{
    OpenStore, World, at_second, database_before, draft_comment, migrated, record_statements,
    recorded_statements, refuse_bad_viewed_file, refuse_viewed_updates, temp_database,
};
use crate::testing::{cpython, pr_facts, sha};

#[test]
fn reading_a_pull_requests_content_reads_its_issue_content_row_once() {
    let mut connection = migrated();
    let mut content = with_reviews(vec![]);
    content.earlier_reviews = 3;
    let merge = crate::facts::pull_requests::MergeObservation {
        head: content.head.clone(),
        ..Default::default()
    };
    let saved = save(
        &mut connection,
        &cpython(),
        1,
        (&content, at_second(0), &merge),
    )
    .unwrap();
    assert_eq!(saved.head, HeadKept::NoFacts);
    let recording = record_statements(&mut connection);

    let kept = read(&connection, &cpython(), 1).unwrap();

    let statements = recorded_statements(&mut connection, recording);
    assert_eq!(kept, Some(content));
    assert_eq!(
        statements
            .iter()
            .filter(|sql| sql.contains("FROM issue_content"))
            .count(),
        1,
        "{statements:?}"
    );
}

#[test]
fn a_conversation_kept_before_the_migration_has_no_numbers_until_the_next_read() {
    let (path, folder) = database_before(
        "conversation-before-ids",
        super::DATABASE_IDS,
        "INSERT INTO issue_content (repository, number, body_html, earlier_comments, opened_at)
             VALUES ('python/cpython', 1, '<p>Fixes it</p>', 0, 1);
             INSERT INTO issue_comments (repository, number, position, author, created_at, body_html)
             VALUES ('python/cpython', 1, 0, 'some-author', 2, '<p>Thanks</p>');
             INSERT INTO pr_reviews (repository, number, position, author, state, submitted_at, body_html)
             VALUES ('python/cpython', 1, 0, 'some-reviewer', 'COMMENTED', 3, '<p>Notes</p>');
             INSERT INTO review_threads (repository, number, review, position, node_id, path, words,
                                         replies, resolution, anchor)
             VALUES ('python/cpython', 1, 0, 0, 'T1', 'Lib/ast.py', 'Why?', 0, 'open', 'current');
             INSERT INTO review_thread_comments (repository, number, review, thread, position, author,
                                                 created_at, body_html)
             VALUES ('python/cpython', 1, 0, 0, 0, 'some-reviewer', 3, '<p>Why?</p>');",
    );

    let db = OpenStore::of(path, folder);
    let kept = db.reader.pull_request_content(&cpython(), 1).unwrap();
    db.close();

    let kept = kept.unwrap();
    assert_eq!(kept.conversation.comments.len(), 1);
    assert_eq!(kept.conversation.comments[0].id, None);
    assert_eq!(kept.reviews.len(), 1);
    assert_eq!(kept.reviews[0].id, None);
    let thread = &kept.reviews[0].threads[0];
    assert_eq!(thread.comments.len(), 1);
    assert_eq!(thread.comments[0].id, None);
    assert_eq!(thread.comments[0].body, "");
    assert_eq!(thread.comments[0].draft, None);
    assert_eq!(
        (thread.permissions, thread.action),
        (ThreadPermissions::default(), None),
        "a thread kept before the permissions migration reads as one the viewer may not change"
    );
}

/// A Review by `author` of the commit `commit`, `hours` after 1970.
fn review(author: &str, state: ReviewState, commit: Option<&str>, hours: i64) -> Review {
    Review {
        id: None,
        author: Some(Login::new(author)),
        state,
        commit: commit.map(sha),
        submitted_at: OffsetDateTime::UNIX_EPOCH + time::Duration::hours(hours),
        body_html: "<p>Some notes</p>".to_owned(),
        hidden: None,
        threads: vec![],
    }
}

fn with_reviews(reviews: Vec<Review>) -> PullRequestContent {
    PullRequestContent {
        conversation: IssueContent {
            id: None,
            body: String::new(),
            can_edit: false,
            body_html: "<p>Fixes the crash</p>".to_owned(),
            comments: vec![],
            earlier_comments: 0,
            events: vec![],
            earlier_events: 0,
            opened_at: Some(OffsetDateTime::UNIX_EPOCH),
        },
        reviews,
        earlier_reviews: 0,
        head: CommitSha::parse("ccccccc"),
        pending: Vec::new(),
        pending_review_id: None,
    }
}

#[test]
fn the_users_review_is_their_latest_in_any_state_and_names_the_commit_it_covered() {
    let (path, _folder) = temp_database("reviewed-commits");
    let store = Store::open(&path).unwrap();
    let none_yet = store.reviewed_commits(&cpython()).unwrap();
    store.remember_login(&Login::new("some-reviewer")).unwrap();
    // Approved at one commit, then a colleague's Review, then the user's own, dismissed since.
    let moved_on = with_reviews(vec![
        review("some-reviewer", ReviewState::Approved, Some("aaaaaaa"), 0),
        review("other-reviewer", ReviewState::Approved, Some("bbbbbbb"), 1),
        review("some-reviewer", ReviewState::Dismissed, Some("ccccccc"), 2),
    ]);
    store
        .save_pull_request_content(&cpython(), 1, (moved_on, at_second(0)))
        .unwrap();
    let only_colleagues = with_reviews(vec![review(
        "other-reviewer",
        ReviewState::Commented,
        Some("bbbbbbb"),
        0,
    )]);
    store
        .save_pull_request_content(&cpython(), 2, (only_colleagues, at_second(0)))
        .unwrap();
    // GitHub no longer has the commit of the user's latest Review, so an earlier one doesn't stand in.
    let lost = with_reviews(vec![
        review("some-reviewer", ReviewState::Commented, Some("aaaaaaa"), 0),
        review("some-reviewer", ReviewState::ChangesRequested, None, 1),
    ]);
    store
        .save_pull_request_content(&cpython(), 3, (lost, at_second(0)))
        .unwrap();

    let reviewed = store.reviewed_commits(&cpython()).unwrap();
    let elsewhere = store
        .reviewed_commits(&RepositoryName::parse("octo-org/hello").unwrap())
        .unwrap();

    assert_eq!(none_yet, []);
    assert_eq!(
        reviewed,
        [ReviewedCommit {
            number: 1,
            commit: sha("ccccccc"),
        }]
    );
    assert_eq!(elsewhere, []);
    store.close();
}

#[test]
fn a_conversation_says_when_the_commit_of_the_users_latest_review_moved() {
    let world = World::new("reviewed-moved");
    let reviewed = |commit| {
        with_reviews(vec![review(
            "octocat",
            ReviewState::Approved,
            Some(commit),
            0,
        )])
    };
    let moved = |content| {
        (world.db.store)
            .save_read_of_pull_request(&cpython(), 1, (content, at_second(0)))
            .unwrap()
            .reviewed_moved
    };

    assert!(moved(reviewed("aaaaaaa")), "the user's first Review");
    assert!(!moved(reviewed("aaaaaaa")), "the same Review read again");
    assert!(moved(reviewed("bbbbbbb")), "a Review of a newer commit");
    world.finish();
}

/// PR `number` at `commit`, as a `HeadKept` names it.
fn head_of(number: u32, commit: &str) -> PrHead {
    PrHead {
        number,
        commit: sha(commit),
        target_branch: "main".to_owned(),
    }
}

/// The head PR `number`'s facts keep, and the head its kept Conversation was read at.
fn heads(world: &World, number: u32) -> (Option<CommitSha>, Option<CommitSha>) {
    let reader = &world.db.reader;
    let held = reader.pull_request(&cpython(), number).unwrap();
    let conversation = reader.pull_request_content(&cpython(), number).unwrap();
    (
        held.and_then(|(facts, _)| facts.head),
        conversation.and_then(|read| read.head),
    )
}

#[test]
fn a_conversation_keeps_its_head_in_a_pr_with_none_or_an_older_one() {
    let world = World::new("conversation-head");
    let at = |seconds, head: Option<&str>| PullRequestFacts {
        updated_at: at_second(seconds),
        head: head.map(sha),
        ..pr_facts(2)
    };
    world.has(vec![
        PullRequestFacts {
            number: 1,
            ..at(10, None)
        },
        at(10, Some("aaaaaaa")),
        PullRequestFacts {
            number: 3,
            ..at(10, Some("aaaaaaa"))
        },
        PullRequestFacts {
            number: 5,
            ..at(10, None)
        },
    ]);
    let store = &world.db.store;
    let save = |number, content, seconds| {
        store
            .save_read_of_pull_request(&cpython(), number, (content, at_second(seconds)))
            .unwrap()
            .head
    };
    let unnamed = PullRequestContent {
        head: None,
        ..with_reviews(vec![])
    };

    assert_eq!(
        save(1, with_reviews(vec![]), 5),
        HeadKept::Moved(head_of(1, "ccccccc")),
        "a PR kept with no head takes the Conversation's, however old"
    );
    assert_eq!(
        save(2, with_reviews(vec![]), 10),
        HeadKept::Had(head_of(2, "aaaaaaa")),
        "a read as old as the list's leaves its head"
    );
    assert_eq!(
        save(3, with_reviews(vec![]), 11),
        HeadKept::Moved(head_of(3, "ccccccc"))
    );
    assert_eq!(save(5, unnamed, 11), HeadKept::Unnamed);
    assert_eq!(save(4, with_reviews(vec![]), 11), HeadKept::NoFacts);

    let kept = |number| heads(&world, number).0;
    assert_eq!(
        [kept(1), kept(2), kept(3), kept(5)],
        [
            Some(sha("ccccccc")),
            Some(sha("aaaaaaa")),
            Some(sha("ccccccc")),
            None
        ]
    );
    world.finish();
}

/// The read of a PR that saves first: its list read or its Conversation.
#[derive(Debug, Clone, Copy)]
enum First {
    List,
    Conversation,
}

/// The head PR 1's facts keep and the head its Conversation was read at, after a list read at `list_at`
/// naming `bbbbbbb` and a Conversation read at `conversation_at` naming `ccccccc` save in the order `first`
/// says. The facts held `aaaaaaa` from a list read at second 1. Also what the Conversation's save did to
/// the head.
fn after_both(
    first: First,
    (list_at, conversation_at): (i64, i64),
) -> (HeadKept, Option<CommitSha>, Option<CommitSha>) {
    let world = World::new(&format!("both-reads-{first:?}-{list_at}"));
    let at = |seconds, commit| PullRequestFacts {
        updated_at: at_second(seconds),
        head: Some(sha(commit)),
        ..pr_facts(1)
    };
    world.has(vec![at(1, "aaaaaaa")]);
    let list = || world.has(vec![at(list_at, "bbbbbbb")]);
    let conversation = || {
        (world.db.store)
            .save_read_of_pull_request(
                &cpython(),
                1,
                (with_reviews(vec![]), at_second(conversation_at)),
            )
            .unwrap()
            .head
    };
    let saved = match first {
        First::List => {
            list();
            conversation()
        }
        First::Conversation => {
            let saved = conversation();
            list();
            saved
        }
    };
    let (kept, read_at) = heads(&world, 1);
    world.finish();
    (saved, kept, read_at)
}

#[test]
fn the_newer_reads_head_stays_whichever_saves_first() {
    let (bbb, ccc) = (Some(sha("bbbbbbb")), Some(sha("ccccccc")));
    let moved = HeadKept::Moved(head_of(1, "ccccccc"));

    assert_eq!(
        after_both(First::List, (10, 20)),
        (moved.clone(), ccc.clone(), ccc.clone())
    );
    assert_eq!(
        after_both(First::Conversation, (10, 20)),
        (moved.clone(), ccc.clone(), ccc.clone())
    );
    // The Conversation's head names the commit its threads' lines count in, and lags the facts' until the
    // next read of it. The rules read the facts'.
    assert_eq!(
        after_both(First::List, (20, 10)),
        (
            HeadKept::Had(head_of(1, "bbbbbbb")),
            bbb.clone(),
            ccc.clone()
        )
    );
    assert_eq!(after_both(First::Conversation, (20, 10)), (moved, bbb, ccc));
}

/// A thread whose first comment says "Why?", with `resolution` and `permissions` as given.
fn thread(id: &str, resolution: Resolution, permissions: ThreadPermissions) -> ThreadLine {
    ThreadLine {
        id: ThreadId::new(id),
        path: "Lib/ast.py".to_owned(),
        opening: Opening::Words {
            words: "Why?".to_owned(),
        },
        opening_comment: None,
        replies: 0,
        resolution,
        anchor: Anchor::Current,
        action: permissions.action(resolution),
        permissions,
        subject: Subject::File,
        comments: vec![ThreadComment {
            id: None,
            comment: Comment {
                author: Some(Login::new("some-reviewer")),
                created_at: at_second(0),
                body_html: "<p>Why?</p>".to_owned(),
                hidden: None,
            },
            submission: Submission::Submitted,
            body: String::new(),
            draft: None,
            posted: None,
            words: String::new(),
        }],
        hunk: None,
        line_check: None,
    }
}

fn with_threads(threads: Vec<ThreadLine>, pending: Vec<ThreadLine>) -> PullRequestContent {
    let mut content = with_reviews(vec![Review {
        id: None,
        author: Some(Login::new("some-reviewer")),
        state: ReviewState::Commented,
        commit: Some(sha("ccccccc")),
        submitted_at: at_second(0),
        body_html: String::new(),
        hidden: None,
        threads,
    }]);
    content.pending = pending;
    content
}

#[test]
fn a_saved_thread_keeps_its_permissions_and_reads_the_action_they_allow() {
    let db = OpenStore::new("thread-permissions");
    let both = ThreadPermissions {
        can_resolve: true,
        can_unresolve: true,
    };
    let content = with_threads(vec![thread("T1", Resolution::Open, both)], vec![]);
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    let saved = &read.reviews[0].threads[0];
    assert_eq!(saved.permissions, both);
    assert_eq!(saved.action, Some(ThreadAction::Resolve));
    assert_eq!(
        db.reader
            .thread_state(&cpython(), 1, &ThreadId::new("T1"))
            .unwrap(),
        Some(ThreadState {
            id: ThreadId::new("T1"),
            resolution: Resolution::Open,
            permissions: both,
        })
    );

    let updated = ThreadState {
        id: ThreadId::new("T1"),
        resolution: Resolution::Resolved,
        permissions: ThreadPermissions {
            can_resolve: false,
            can_unresolve: true,
        },
    };
    db.store
        .save_thread_resolution((&cpython(), 1), &updated, at_second(60))
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    let thread = &read.reviews[0].threads[0];
    assert_eq!(thread.resolution, Resolution::Resolved);
    assert_eq!(thread.permissions, updated.permissions);
    assert_eq!(thread.action, Some(ThreadAction::Unresolve));
    assert_eq!(
        db.reader
            .thread_state(&cpython(), 1, &ThreadId::new("T1"))
            .unwrap(),
        Some(updated)
    );
    db.close();
}

#[test]
fn saving_a_thread_reports_a_store_write_failure() {
    let db = OpenStore::new("thread-save-failed");
    let content = with_threads(
        vec![thread("T1", Resolution::Open, ThreadPermissions::default())],
        vec![],
    );
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    crate::store::testing::refuse_thread_updates(&db.store);
    let updated = ThreadState {
        id: ThreadId::new("T1"),
        resolution: Resolution::Resolved,
        permissions: ThreadPermissions::default(),
    };
    let problem = db
        .store
        .save_thread_resolution((&cpython(), 1), &updated, at_second(60))
        .unwrap_err();
    assert_eq!(problem.kind, crate::error::ErrorKind::Internal);
    assert_eq!(problem.message, "Tsugiki can't write to its database");
    db.close();
}

#[test]
fn a_viewed_snapshot_replaces_the_last_whole_and_reads_back_by_path() {
    let db = OpenStore::new("viewed-snapshot");
    let content = with_reviews(vec![]);
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    assert_eq!(db.reader.pull_request_viewed(&cpython(), 1).unwrap(), None);
    let first = ViewedSnapshot {
        head: sha("aaaaaaa"),
        files: BTreeMap::from([
            ("Lib/ast.py".to_owned(), Viewed::Viewed),
            ("Lib/os.py".to_owned(), Viewed::Unviewed),
        ]),
    };
    db.store
        .save_pull_request_viewed(&cpython(), 1, first.clone())
        .unwrap();
    assert_eq!(
        db.reader.pull_request_viewed(&cpython(), 1).unwrap(),
        Some(first)
    );

    let second = ViewedSnapshot {
        head: sha("bbbbbbb"),
        files: BTreeMap::from([
            ("Lib/news.txt".to_owned(), Viewed::ChangedSinceViewed),
            ("Lib/os.py".to_owned(), Viewed::Viewed),
        ]),
    };
    db.store
        .save_pull_request_viewed(&cpython(), 1, second.clone())
        .unwrap();
    assert_eq!(
        db.reader.pull_request_viewed(&cpython(), 1).unwrap(),
        Some(second)
    );
    db.close();
}

#[test]
fn a_failed_viewed_snapshot_save_leaves_the_last_complete_snapshot_in_place() {
    let db = OpenStore::new("viewed-rollback");
    let content = with_reviews(vec![]);
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    let kept = ViewedSnapshot {
        head: sha("aaaaaaa"),
        files: BTreeMap::from([("Lib/ast.py".to_owned(), Viewed::Viewed)]),
    };
    db.store
        .save_pull_request_viewed(&cpython(), 1, kept.clone())
        .unwrap();
    refuse_bad_viewed_file(&db.store);
    let broken = ViewedSnapshot {
        head: sha("bbbbbbb"),
        files: BTreeMap::from([
            ("Lib/os.py".to_owned(), Viewed::Unviewed),
            ("bad.py".to_owned(), Viewed::Viewed),
        ]),
    };

    let problem = db
        .store
        .save_pull_request_viewed(&cpython(), 1, broken)
        .unwrap_err();

    assert_eq!(problem.kind, crate::error::ErrorKind::Internal);
    assert_eq!(
        db.reader.pull_request_viewed(&cpython(), 1).unwrap(),
        Some(kept),
        "the transaction rolled back the delete and partial inserts"
    );
    db.close();
}

#[test]
fn saving_a_file_viewed_changes_only_that_files_state() {
    let db = OpenStore::new("viewed-file-save");
    let content = with_reviews(vec![]);
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    let snapshot = ViewedSnapshot {
        head: sha("aaaaaaa"),
        files: BTreeMap::from([
            ("Lib/ast.py".to_owned(), Viewed::Unviewed),
            ("Lib/os.py".to_owned(), Viewed::Viewed),
        ]),
    };
    db.store
        .save_pull_request_viewed(&cpython(), 1, snapshot)
        .unwrap();
    db.store.owe_read_ahead(&cpython(), vec![1]).unwrap();

    db.store
        .save_file_viewed(
            (&cpython(), 1),
            (&sha("aaaaaaa"), "Lib/ast.py", Viewed::Viewed),
        )
        .unwrap();

    assert!(db.store.read_ahead_owed(&cpython()).unwrap().is_empty());

    assert_eq!(
        db.reader
            .pull_request_viewed(&cpython(), 1)
            .unwrap()
            .unwrap()
            .files,
        BTreeMap::from([
            ("Lib/ast.py".to_owned(), Viewed::Viewed),
            ("Lib/os.py".to_owned(), Viewed::Viewed),
        ])
    );
    let stale = db
        .store
        .save_file_viewed(
            (&cpython(), 1),
            (&sha("bbbbbbb"), "Lib/ast.py", Viewed::Unviewed),
        )
        .unwrap_err();
    assert_eq!(stale.kind, crate::error::ErrorKind::Conflict);
    db.close();
}

#[test]
fn saving_a_file_viewed_reports_a_store_write_failure() {
    let db = OpenStore::new("viewed-file-save-fails");
    let content = with_reviews(vec![]);
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    let snapshot = ViewedSnapshot {
        head: sha("aaaaaaa"),
        files: BTreeMap::from([("Lib/ast.py".to_owned(), Viewed::Unviewed)]),
    };
    db.store
        .save_pull_request_viewed(&cpython(), 1, snapshot)
        .unwrap();
    refuse_viewed_updates(&db.store);

    let problem = db
        .store
        .save_file_viewed(
            (&cpython(), 1),
            (&sha("aaaaaaa"), "Lib/ast.py", Viewed::Viewed),
        )
        .unwrap_err();

    assert_eq!(problem.kind, crate::error::ErrorKind::Internal);
    assert_eq!(problem.message, "Tsugiki can't write to its database");
    db.close();
}

#[test]
fn pending_review_reports_a_saved_draft_comment() {
    let db = OpenStore::new("pending-review-flag");
    let mut pending = thread("T1", Resolution::Open, ThreadPermissions::default());
    pending.comments[0].submission = Submission::Pending;
    let content = with_threads(
        vec![thread("T2", Resolution::Open, ThreadPermissions::default())],
        vec![pending],
    );
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();

    assert!(db.reader.pending_review(&cpython(), 1).unwrap());
    assert!(!db.reader.pending_review(&cpython(), 2).unwrap());
    db.close();
}

#[test]
fn a_pending_thread_can_be_resolved_without_viewer_can_resolve() {
    let db = OpenStore::new("thread-pending-action");
    let none = ThreadPermissions::default();
    let content = with_threads(vec![], vec![thread("T1", Resolution::Open, none)]);
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert_eq!(read.pending[0].action, Some(ThreadAction::Resolve));
    db.close();
}

#[test]
fn saving_a_thread_advances_last_seen_and_clears_marked_unseen_only_when_held() {
    let db = OpenStore::new("thread-last-seen");
    let content = with_threads(
        vec![thread("T1", Resolution::Open, ThreadPermissions::default())],
        vec![],
    );
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    db.store
        .mark_seen(
            &cpython(),
            crate::store::Seeing {
                numbers: vec![1],
                up_to: Some(at_second(10)),
                findings: vec![],
            },
        )
        .unwrap();
    db.store
        .mark_unseen(&cpython(), crate::store::Flagging::on(1), at_second(20))
        .unwrap();
    let updated = ThreadState {
        id: ThreadId::new("T1"),
        resolution: Resolution::Resolved,
        permissions: ThreadPermissions {
            can_resolve: false,
            can_unresolve: true,
        },
    };
    db.store
        .save_thread_resolution((&cpython(), 1), &updated, at_second(60))
        .unwrap();

    let activity = db.reader.work_facts(&cpython()).unwrap().activity;
    assert_eq!(
        (
            activity.last_seen.get(&1),
            activity.marked_unseen.contains_key(&1)
        ),
        (Some(&at_second(60)), false)
    );

    let missing = db
        .store
        .save_thread_resolution(
            (&cpython(), 1),
            &ThreadState {
                id: ThreadId::new("T2"),
                ..updated
            },
            at_second(90),
        )
        .unwrap_err();
    assert_eq!(missing.kind, crate::error::ErrorKind::Conflict);
    let activity = db.reader.work_facts(&cpython()).unwrap().activity;
    assert_eq!(activity.last_seen.get(&1), Some(&at_second(60)));
    db.close();
}

fn new_thread_target() -> NewThreadTarget {
    NewThreadTarget::Line {
        path: "Lib/ast.py".to_owned(),
        side: Side::Right,
        line: 12,
        start: None,
        head: sha("ddddddd"),
    }
}

fn returned_comment(id: u64, submission: Submission, words: &str) -> ThreadComment {
    ThreadComment {
        id: Some(ThreadCommentId::new(id)),
        comment: Comment {
            author: Some(Login::new("octocat")),
            created_at: at_second(60),
            body_html: format!("<p>{words}</p>"),
            hidden: None,
        },
        submission,
        body: words.to_owned(),
        draft: None,
        posted: None,
        words: words.to_owned(),
    }
}

fn returned_thread(id: &str, submission: Submission) -> ThreadLine {
    let subject = Subject::Line {
        side: Side::Right,
        line: Some(12),
        original: Some(12),
        start: None,
    };
    ThreadLine {
        id: ThreadId::new(id),
        path: "Lib/ast.py".to_owned(),
        opening: Opening::Words {
            words: "A note".to_owned(),
        },
        opening_comment: Some(returned_comment(91, submission, "A note")),
        replies: 0,
        resolution: Resolution::Open,
        anchor: Anchor::Current,
        action: None,
        permissions: ThreadPermissions::default(),
        subject,
        comments: vec![returned_comment(91, submission, "A note")],
        hunk: None,
        line_check: None,
    }
}

fn accepted_new_thread(id: &str, state: ReviewState) -> AcceptedReviewWrite {
    AcceptedReviewWrite::NewThread {
        thread: returned_thread(id, Submission::Pending),
        review: ReviewRef {
            id: NodeId::new("PRR_2".to_owned()),
            state,
        },
        head: sha("ddddddd"),
    }
}

fn accepted_reply(
    thread: &str,
    id: u64,
    submission: Submission,
    review_state: ReviewState,
) -> AcceptedReviewWrite {
    AcceptedReviewWrite::Reply {
        thread: ThreadId::new(thread),
        comment: returned_comment(id, submission, "Thanks"),
        review: ReviewRef {
            id: NodeId::new("PRR_3".to_owned()),
            state: review_state,
        },
        head: sha("ddddddd"),
    }
}

fn rev(n: i64) -> UnsentRevision {
    UnsentRevision::new(n)
}

fn draft_of(db: &OpenStore, key: &UnsentKey) -> Option<UnsentState> {
    let place = key.place.clone();
    db.reader
        .read_snapshot(&key.repository, move |snapshot| {
            snapshot.unsent_text(&place)
        })
        .unwrap()
        .map(|saved| saved.state)
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn an_accepted_new_thread_clears_its_revision_and_advances_last_seen() {
    let db = OpenStore::new("accepted-new-thread");
    let submitted = with_threads(
        vec![thread("T1", Resolution::Open, ThreadPermissions::default())],
        vec![],
    );
    db.store
        .save_pull_request_content(&cpython(), 1, (submitted, at_second(0)))
        .unwrap();
    db.store
        .mark_seen(
            &cpython(),
            crate::store::Seeing {
                numbers: vec![1],
                up_to: Some(at_second(10)),
                findings: vec![],
            },
        )
        .unwrap();
    db.store
        .mark_unseen(&cpython(), crate::store::Flagging::on(1), at_second(20))
        .unwrap();
    let key = UnsentKey::new_thread(cpython(), 1, new_thread_target());
    let place = key.place.clone();
    drop(
        db.store
            .save_unsent_text(key.clone(), Some("A note".to_owned()), rev(1), rev(0))
            .unwrap(),
    );

    db.store
        .save_accepted_review_write(
            (&cpython(), 1),
            accepted_new_thread("T2", ReviewState::Pending),
            (&place, rev(1), at_second(60)),
        )
        .map(|_| ())
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert_eq!(read.head, Some(sha("ddddddd")));
    assert_eq!(read.reviews.len(), 1);
    assert_eq!(read.reviews[0].threads[0].id, ThreadId::new("T1"));
    assert_eq!(read.pending.len(), 1);
    let thread = &read.pending[0];
    assert_eq!(thread.id, ThreadId::new("T2"));
    assert_eq!(
        thread.subject,
        Subject::Line {
            side: Side::Right,
            line: Some(12),
            original: Some(12),
            start: None,
        }
    );
    assert_eq!(thread.action, Some(ThreadAction::Resolve));
    assert_eq!(thread.comments[0].submission, Submission::Pending);
    let after = db
        .reader
        .read_snapshot(&cpython(), move |snapshot| snapshot.unsent_text(&place))
        .unwrap()
        .unwrap();
    assert_eq!(after.revision, UnsentRevision::new(2));
    assert_eq!(after.state, UnsentState::Empty);
    let activity = db.reader.work_facts(&cpython()).unwrap().activity;
    assert_eq!(
        (
            activity.last_seen.get(&1),
            activity.marked_unseen.contains_key(&1)
        ),
        (Some(&at_second(60)), false)
    );
    db.close();
}

#[test]
fn an_accepted_write_preserves_newer_text_and_a_later_last_seen() {
    let db = OpenStore::new("accepted-review-preserves-newer");
    let content = with_threads(
        vec![thread("T1", Resolution::Open, ThreadPermissions::default())],
        vec![],
    );
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    db.store
        .mark_seen(
            &cpython(),
            crate::store::Seeing {
                numbers: vec![1],
                up_to: Some(at_second(120)),
                findings: vec![],
            },
        )
        .unwrap();
    let key = UnsentKey::new_thread(cpython(), 1, new_thread_target());
    let place = key.place.clone();
    drop(
        db.store
            .save_unsent_text(key.clone(), Some("older".to_owned()), rev(1), rev(0))
            .unwrap(),
    );
    drop(
        db.store
            .save_unsent_text(key.clone(), Some("newer".to_owned()), rev(2), rev(1))
            .unwrap(),
    );

    db.store
        .save_accepted_review_write(
            (&cpython(), 1),
            accepted_new_thread("T2", ReviewState::Pending),
            (&place, rev(1), at_second(60)),
        )
        .map(|_| ())
        .unwrap();

    assert_eq!(
        draft_of(&db, &key),
        Some(UnsentState::Draft {
            body: "newer".to_owned(),
            not_sent: false,
        })
    );
    let activity = db.reader.work_facts(&cpython()).unwrap().activity;
    assert_eq!(activity.last_seen.get(&1), Some(&at_second(120)));
    db.close();
}

#[test]
fn an_accepted_new_thread_joins_the_pending_review_and_replaces_a_reread_copy() {
    let db = OpenStore::new("accepted-new-thread-joins-pending");
    let in_progress = with_threads(
        vec![],
        vec![thread("P1", Resolution::Open, ThreadPermissions::default())],
    );
    db.store
        .save_pull_request_content(&cpython(), 1, (in_progress, at_second(0)))
        .unwrap();
    let place = UnsentPlace::NewThread {
        number: 1,
        target: new_thread_target(),
    };

    for _ in 0..2 {
        db.store
            .save_accepted_review_write(
                (&cpython(), 1),
                accepted_new_thread("T2", ReviewState::Pending),
                (&place, rev(1), at_second(60)),
            )
            .map(|_| ())
            .unwrap();
    }

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    let ids: Vec<_> = read
        .pending
        .iter()
        .map(|thread| thread.id.clone())
        .collect();
    assert_eq!(ids, [ThreadId::new("P1"), ThreadId::new("T2")]);
    assert_eq!(
        read.pending_review_id
            .as_ref()
            .map(crate::facts::pull_requests::NodeId::as_str),
        Some("PRR_2"),
        "an accepted Pending thread keeps the review's ID until the next read"
    );
    assert_eq!(read.pending[1].comments[0].words, "A note");
    db.close();
}

#[test]
fn a_reply_uses_the_returned_state_even_when_a_pending_review_is_cached() {
    let db = OpenStore::new("accepted-reply-returned-state");
    let cached = with_threads(
        vec![thread("T1", Resolution::Open, ThreadPermissions::default())],
        vec![thread("P1", Resolution::Open, ThreadPermissions::default())],
    );
    db.store
        .save_pull_request_content(&cpython(), 1, (cached, at_second(0)))
        .unwrap();
    let place = UnsentPlace::Reply {
        number: 1,
        thread: ThreadId::new("T1"),
    };

    db.store
        .save_accepted_review_write(
            (&cpython(), 1),
            accepted_reply("T1", 92, Submission::Submitted, ReviewState::Commented),
            (&place, rev(1), at_second(60)),
        )
        .map(|_| ())
        .unwrap();
    db.store
        .save_accepted_review_write(
            (&cpython(), 1),
            accepted_reply("T1", 92, Submission::Submitted, ReviewState::Commented),
            (&place, rev(1), at_second(60)),
        )
        .map(|_| ())
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert_eq!(read.head, Some(sha("ddddddd")));
    assert_eq!(
        read.pending.len(),
        1,
        "the reply is not added to the cached pending review"
    );
    let thread = &read.reviews[0].threads[0];
    assert_eq!(thread.comments.len(), 2);
    assert_eq!(thread.comments[1].id, Some(ThreadCommentId::new(92)));
    assert_eq!(thread.comments[1].submission, Submission::Submitted);
    assert_eq!(
        thread.replies, 1,
        "a reread of the same comment counts once"
    );
    db.close();
}

#[test]
fn a_pending_reply_adds_a_draft_without_counting_a_reply() {
    let db = OpenStore::new("accepted-reply-pending");
    let content = with_threads(
        vec![thread("T1", Resolution::Open, ThreadPermissions::default())],
        vec![],
    );
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    let place = UnsentPlace::Reply {
        number: 1,
        thread: ThreadId::new("T1"),
    };

    db.store
        .save_accepted_review_write(
            (&cpython(), 1),
            accepted_reply("T1", 93, Submission::Pending, ReviewState::Pending),
            (&place, rev(1), at_second(60)),
        )
        .map(|_| ())
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    let thread = &read.reviews[0].threads[0];
    assert_eq!(thread.comments.len(), 2);
    assert_eq!(thread.comments[1].submission, Submission::Pending);
    assert_eq!(thread.replies, 0);
    assert_eq!(
        read.pending_review_id
            .as_ref()
            .map(crate::facts::pull_requests::NodeId::as_str),
        Some("PRR_3")
    );
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_submitted_reply_moves_a_cached_pending_thread_into_its_submitted_review() {
    let db = OpenStore::new("accepted-reply-submits-pending-thread");
    let mut pending = thread("P1", Resolution::Open, ThreadPermissions::default());
    pending.comments[0].submission = Submission::Pending;
    pending.comments.push(ThreadComment {
        id: Some(ThreadCommentId::new(91)),
        comment: Comment {
            author: Some(Login::new("some-reviewer")),
            created_at: at_second(1),
            body_html: "<p>A draft reply</p>".to_owned(),
            hidden: None,
        },
        submission: Submission::Pending,
        body: "A draft reply".to_owned(),
        draft: None,
        posted: None,
        words: String::new(),
    });
    pending.action = Some(ThreadAction::Resolve);
    let mut content = with_reviews(vec![]);
    content.pending.push(pending);
    content.pending_review_id = Some(NodeId::new("PRR_3".to_owned()));
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    let place = UnsentPlace::Reply {
        number: 1,
        thread: ThreadId::new("P1"),
    };

    db.store
        .save_accepted_review_write(
            (&cpython(), 1),
            accepted_reply("P1", 92, Submission::Submitted, ReviewState::Commented),
            (&place, rev(1), at_second(60)),
        )
        .map(|_| ())
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert_eq!(read.pending.len(), 0);
    assert!(read.pending_review_id.is_none());
    assert_eq!(read.reviews.len(), 1);
    assert_eq!(read.reviews[0].state, ReviewState::Commented);
    assert_eq!(read.reviews[0].commit, Some(sha("ddddddd")));
    assert_eq!(
        read.reviews[0].submitted_at,
        at_second(60),
        "the Review is dated when its reply submitted it, not when its first comment was drafted"
    );
    let thread = &read.reviews[0].threads[0];
    assert_eq!(thread.id, ThreadId::new("P1"));
    assert_eq!(
        thread
            .comments
            .iter()
            .map(|comment| comment.submission)
            .collect::<Vec<_>>(),
        [Submission::Submitted; 3]
    );
    assert_eq!(thread.replies, 2);
    assert_eq!(thread.action, thread.permissions.action(Resolution::Open));
    db.close();
}

#[test]
fn a_reread_of_a_pending_reply_counts_it_submitted_once() {
    let db = OpenStore::new("accepted-reply-reread-submitted");
    let content = with_threads(
        vec![thread("T1", Resolution::Open, ThreadPermissions::default())],
        vec![],
    );
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    let place = UnsentPlace::Reply {
        number: 1,
        thread: ThreadId::new("T1"),
    };

    db.store
        .save_accepted_review_write(
            (&cpython(), 1),
            accepted_reply("T1", 93, Submission::Pending, ReviewState::Pending),
            (&place, rev(1), at_second(60)),
        )
        .map(|_| ())
        .unwrap();
    assert_eq!(
        db.reader
            .pull_request_content(&cpython(), 1)
            .unwrap()
            .unwrap()
            .reviews[0]
            .threads[0]
            .replies,
        0
    );
    db.store
        .save_accepted_review_write(
            (&cpython(), 1),
            accepted_reply("T1", 93, Submission::Submitted, ReviewState::Commented),
            (&place, rev(1), at_second(70)),
        )
        .map(|_| ())
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    let thread = &read.reviews[0].threads[0];
    assert_eq!(thread.comments.len(), 2);
    assert_eq!(thread.comments[1].submission, Submission::Submitted);
    assert_eq!(thread.replies, 1);
    db.close();
}

#[test]
fn a_submitted_reply_to_a_full_thread_still_counts_it() {
    let db = OpenStore::new("accepted-reply-full-thread");
    let mut full = thread("T1", Resolution::Open, ThreadPermissions::default());
    for id in 1_i64..100 {
        full.comments.push(ThreadComment {
            id: Some(ThreadCommentId::new(1000 + u64::try_from(id).unwrap())),
            comment: Comment {
                author: Some(Login::new("some-reviewer")),
                created_at: at_second(id),
                body_html: "<p>A reply</p>".to_owned(),
                hidden: None,
            },
            submission: Submission::Submitted,
            body: "A reply".to_owned(),
            draft: None,
            posted: None,
            words: String::new(),
        });
    }
    full.replies = 99;
    let content = with_threads(vec![full], vec![]);
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    let place = UnsentPlace::Reply {
        number: 1,
        thread: ThreadId::new("T1"),
    };

    db.store
        .save_accepted_review_write(
            (&cpython(), 1),
            accepted_reply("T1", 94, Submission::Submitted, ReviewState::Commented),
            (&place, rev(1), at_second(60)),
        )
        .map(|_| ())
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    let thread = &read.reviews[0].threads[0];
    assert_eq!(thread.comments.len(), 100);
    assert_eq!(thread.replies, 100);
    db.close();
}

#[test]
fn an_accepted_review_write_keeps_its_head_in_the_pr_facts() {
    let world = World::new("accepted-review-head");
    world.has(vec![PullRequestFacts {
        number: 1,
        updated_at: at_second(10),
        head: Some(sha("bbbbbbb")),
        ..pr_facts(1)
    }]);
    let mut content = with_reviews(vec![]);
    content.head = Some(sha("bbbbbbb"));
    world
        .db
        .store
        .save_pull_request_content(&cpython(), 1, (content, at_second(10)))
        .unwrap();
    let key = UnsentKey::new_thread(cpython(), 1, new_thread_target());
    let place = key.place.clone();

    let saved = world
        .db
        .store
        .save_accepted_review_write(
            (&cpython(), 1),
            accepted_new_thread("T2", ReviewState::Pending),
            (&place, rev(1), at_second(60)),
        )
        .unwrap();

    assert_eq!(saved.head, HeadKept::Moved(head_of(1, "ddddddd")));
    assert!(!saved.reviewed_moved);
    assert_eq!(
        heads(&world, 1),
        (Some(sha("ddddddd")), Some(sha("ddddddd")))
    );
    world.finish();
}

fn accepted_submitted_new_thread(id: &str, state: ReviewState) -> AcceptedReviewWrite {
    AcceptedReviewWrite::NewThread {
        thread: returned_thread(id, Submission::Submitted),
        review: ReviewRef {
            id: NodeId::new("PRR_2".to_owned()),
            state,
        },
        head: sha("ddddddd"),
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn an_accepted_submitted_new_thread_replaces_a_reread_copy_or_adds_its_thread() {
    let db = OpenStore::new("accepted-submitted-new-thread");
    let existing = with_threads(
        vec![thread("T2", Resolution::Open, ThreadPermissions::default())],
        vec![
            thread("P1", Resolution::Open, ThreadPermissions::default()),
            thread("T2", Resolution::Open, ThreadPermissions::default()),
        ],
    );
    db.store
        .save_pull_request_content(&cpython(), 1, (existing, at_second(0)))
        .unwrap();
    let place = UnsentPlace::NewThread {
        number: 1,
        target: new_thread_target(),
    };

    db.store
        .save_accepted_review_write(
            (&cpython(), 1),
            accepted_submitted_new_thread("T2", ReviewState::Commented),
            (&place, rev(1), at_second(60)),
        )
        .map(|_| ())
        .unwrap();
    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert_eq!(read.reviews.len(), 1);
    assert_eq!(read.reviews[0].threads.len(), 1);
    assert_eq!(
        read.reviews[0].threads[0].comments[0].id,
        Some(ThreadCommentId::new(91))
    );
    let pending: Vec<_> = read
        .pending
        .iter()
        .map(|thread| thread.id.clone())
        .collect();
    assert_eq!(pending, [ThreadId::new("P1")]);
    db.close();

    let db = OpenStore::new("accepted-submitted-new-thread-added");
    let empty = with_reviews(vec![]);
    db.store
        .save_pull_request_content(&cpython(), 1, (empty, at_second(0)))
        .unwrap();
    db.store
        .save_accepted_review_write(
            (&cpython(), 1),
            accepted_submitted_new_thread("T3", ReviewState::ChangesRequested),
            (&place, rev(1), at_second(60)),
        )
        .map(|_| ())
        .unwrap();
    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert_eq!(read.reviews.len(), 1);
    assert_eq!(read.reviews[0].state, ReviewState::ChangesRequested);
    assert_eq!(read.reviews[0].threads[0].id, ThreadId::new("T3"));
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn an_accepted_submitted_edit_folds_the_comment_in_place_and_clears_its_revision() {
    let db = OpenStore::new("accepted-submitted-edit");
    let mut opening = returned_comment(91, Submission::Submitted, "Old text");
    opening.posted = Some(crate::facts::unsent::PostedId::new("PRRC_91"));
    let mut seeded = thread("T1", Resolution::Open, ThreadPermissions::default());
    seeded.comments = vec![opening.clone()];
    seeded.opening = Opening::Words {
        words: "Old text".to_owned(),
    };
    seeded.opening_comment = Some(opening);
    let content = with_threads(vec![seeded], vec![]);
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    let place = UnsentPlace::SubmittedEdit {
        comment: crate::facts::unsent::PostedId::new("PRRC_91"),
    };
    drop(
        db.store
            .save_unsent_text(
                UnsentKey {
                    repository: cpython(),
                    place: place.clone(),
                },
                Some("New text".to_owned()),
                rev(1),
                rev(0),
            )
            .unwrap(),
    );

    let mut edited = returned_comment(91, Submission::Submitted, "New text");
    edited.posted = Some(crate::facts::unsent::PostedId::new("PRRC_91"));
    db.store
        .save_accepted_review_write(
            (&cpython(), 1),
            AcceptedReviewWrite::SubmittedEdit { comment: edited },
            (&place, rev(1), at_second(60)),
        )
        .map(|_| ())
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    let kept = &read.reviews[0].threads[0];
    assert_eq!(kept.comments[0].body, "New text");
    assert_eq!(kept.comments[0].comment.body_html, "<p>New text</p>");
    assert_eq!(
        kept.opening,
        Opening::Words {
            words: "New text".to_owned()
        }
    );
    assert_eq!(
        kept.opening_comment.as_ref().map(|comment| &comment.body),
        Some(&"New text".to_owned())
    );
    let text = db
        .reader
        .read_snapshot(&cpython(), {
            let place = place.clone();
            move |snapshot| snapshot.unsent_text(&place)
        })
        .unwrap()
        .unwrap();
    assert_eq!(text.revision, rev(2));
    assert_eq!(text.state, crate::facts::unsent::UnsentState::Empty);
    let facts = db.reader.work_facts(&cpython()).unwrap().activity;
    assert_eq!(facts.last_seen.get(&1), Some(&at_second(60)));

    let mut gone = returned_comment(92, Submission::Submitted, "Gone text");
    gone.posted = Some(crate::facts::unsent::PostedId::new("PRRC_gone"));
    let problem = db
        .store
        .save_accepted_review_write(
            (&cpython(), 1),
            AcceptedReviewWrite::SubmittedEdit { comment: gone },
            (
                &UnsentPlace::SubmittedEdit {
                    comment: crate::facts::unsent::PostedId::new("PRRC_gone"),
                },
                rev(1),
                at_second(60),
            ),
        )
        .unwrap_err();
    assert_eq!(problem.kind, crate::error::ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "Tsugiki no longer holds this review thread. Reopen the PR to read it again."
    );
    db.close();
}

#[test]
fn an_accepted_submitted_edit_that_github_hid_folds_the_opening_comment() {
    use crate::facts::issue_content::HiddenReason;

    let db = OpenStore::new("accepted-submitted-edit-hidden");
    let mut opening = returned_comment(91, Submission::Submitted, "Old text");
    opening.posted = Some(crate::facts::unsent::PostedId::new("PRRC_91"));
    let mut seeded = thread("T1", Resolution::Open, ThreadPermissions::default());
    seeded.comments = vec![opening.clone()];
    seeded.opening = Opening::Words {
        words: "Old text".to_owned(),
    };
    seeded.opening_comment = Some(opening);
    let content = with_threads(vec![seeded], vec![]);
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    let place = UnsentPlace::SubmittedEdit {
        comment: crate::facts::unsent::PostedId::new("PRRC_91"),
    };

    let mut edited = returned_comment(91, Submission::Submitted, "New text");
    edited.posted = Some(crate::facts::unsent::PostedId::new("PRRC_91"));
    edited.comment.hidden = Some(HiddenReason::Spam);
    db.store
        .save_accepted_review_write(
            (&cpython(), 1),
            AcceptedReviewWrite::SubmittedEdit { comment: edited },
            (&place, rev(1), at_second(60)),
        )
        .map(|_| ())
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    let kept = &read.reviews[0].threads[0];
    assert_eq!(kept.comments[0].body, "New text");
    assert_eq!(
        kept.opening,
        Opening::Hidden {
            reason: HiddenReason::Spam
        }
    );
    assert_eq!(
        kept.opening_comment.as_ref().map(|comment| &comment.body),
        Some(&"New text".to_owned())
    );
    db.close();
}

#[test]
fn an_accepted_submitted_edit_of_a_reply_leaves_the_thread_opening_alone() {
    let db = OpenStore::new("accepted-submitted-edit-reply");
    let mut opening = returned_comment(91, Submission::Submitted, "Old text");
    opening.posted = Some(crate::facts::unsent::PostedId::new("PRRC_91"));
    let mut reply = returned_comment(92, Submission::Submitted, "Old reply");
    reply.posted = Some(crate::facts::unsent::PostedId::new("PRRC_92"));
    let mut seeded = thread("T1", Resolution::Open, ThreadPermissions::default());
    seeded.comments = vec![opening.clone(), reply];
    seeded.opening = Opening::Words {
        words: "Old text".to_owned(),
    };
    seeded.opening_comment = Some(opening);
    let content = with_threads(vec![seeded], vec![]);
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();

    let mut edited = returned_comment(92, Submission::Submitted, "New reply");
    edited.posted = Some(crate::facts::unsent::PostedId::new("PRRC_92"));
    let place = UnsentPlace::SubmittedEdit {
        comment: crate::facts::unsent::PostedId::new("PRRC_92"),
    };
    db.store
        .save_accepted_review_write(
            (&cpython(), 1),
            AcceptedReviewWrite::SubmittedEdit { comment: edited },
            (&place, rev(1), at_second(60)),
        )
        .map(|_| ())
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    let kept = &read.reviews[0].threads[0];
    assert_eq!(kept.comments[1].body, "New reply");
    assert_eq!(
        kept.opening,
        Opening::Words {
            words: "Old text".to_owned()
        }
    );
    assert_eq!(
        kept.opening_comment.as_ref().map(|comment| &comment.body),
        Some(&"Old text".to_owned())
    );
    db.close();
}

#[test]
fn a_reply_to_a_thread_with_no_comments_yet_becomes_its_opening_comment() {
    let db = OpenStore::new("accepted-reply-empty-thread");
    let mut empty = thread("T1", Resolution::Open, ThreadPermissions::default());
    empty.comments = vec![];
    empty.opening_comment = None;
    let content = with_threads(vec![empty], vec![]);
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    let place = UnsentPlace::Reply {
        number: 1,
        thread: ThreadId::new("T1"),
    };

    db.store
        .save_accepted_review_write(
            (&cpython(), 1),
            accepted_reply("T1", 94, Submission::Submitted, ReviewState::Commented),
            (&place, rev(1), at_second(60)),
        )
        .map(|_| ())
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    let kept = &read.reviews[0].threads[0];
    assert_eq!(kept.comments.len(), 1);
    assert_eq!(kept.comments[0].body, "Thanks");
    assert_eq!(
        kept.opening_comment.as_ref().map(|comment| &comment.body),
        Some(&"Thanks".to_owned())
    );
    db.close();
}

#[test]
fn a_pending_reply_to_a_pending_thread_keeps_it_in_the_pending_review() {
    let db = OpenStore::new("accepted-pending-reply-to-pending");
    let mut content = with_reviews(vec![]);
    content
        .pending
        .push(thread("P1", Resolution::Open, ThreadPermissions::default()));
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    let place = UnsentPlace::Reply {
        number: 1,
        thread: ThreadId::new("P1"),
    };

    db.store
        .save_accepted_review_write(
            (&cpython(), 1),
            accepted_reply("P1", 93, Submission::Pending, ReviewState::Pending),
            (&place, rev(1), at_second(60)),
        )
        .map(|_| ())
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert_eq!(read.reviews.len(), 0);
    assert_eq!(read.pending.len(), 1);
    assert_eq!(read.pending[0].comments.len(), 2);
    assert_eq!(read.pending[0].comments[1].submission, Submission::Pending);
    assert_eq!(read.pending[0].replies, 0);
    db.close();
}

#[test]
fn a_reread_reply_can_take_back_its_count_or_replace_the_opening_comment() {
    let db = OpenStore::new("accepted-reply-reread-branches");
    let mut existing = thread("T1", Resolution::Open, ThreadPermissions::default());
    existing.comments[0].id = Some(ThreadCommentId::new(10));
    existing
        .comments
        .push(returned_comment(93, Submission::Submitted, "Thanks"));
    existing.replies = 1;
    let content = with_threads(vec![existing], vec![]);
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    let place = UnsentPlace::Reply {
        number: 1,
        thread: ThreadId::new("T1"),
    };

    db.store
        .save_accepted_review_write(
            (&cpython(), 1),
            accepted_reply("T1", 93, Submission::Pending, ReviewState::Pending),
            (&place, rev(1), at_second(60)),
        )
        .map(|_| ())
        .unwrap();
    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert_eq!(read.reviews[0].threads[0].replies, 0);
    assert_eq!(
        read.reviews[0].threads[0].comments[1].submission,
        Submission::Pending
    );

    db.store
        .save_accepted_review_write(
            (&cpython(), 1),
            accepted_reply("T1", 10, Submission::Submitted, ReviewState::Commented),
            (&place, rev(1), at_second(70)),
        )
        .map(|_| ())
        .unwrap();
    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    let thread = &read.reviews[0].threads[0];
    assert_eq!(thread.comments.len(), 2);
    assert_eq!(thread.comments[0].comment.body_html, "<p>Thanks</p>");
    assert_eq!(thread.replies, 0);
    db.close();
}

#[test]
fn an_accepted_review_write_without_the_pr_or_thread_refuses() {
    let db = OpenStore::new("accepted-review-missing");
    let place = UnsentPlace::Reply {
        number: 1,
        thread: ThreadId::new("T1"),
    };
    let no_content = db
        .store
        .save_accepted_review_write(
            (&cpython(), 1),
            accepted_reply("T1", 94, Submission::Pending, ReviewState::Pending),
            (&place, rev(1), at_second(60)),
        )
        .unwrap_err();
    assert_eq!(no_content.kind, crate::error::ErrorKind::Conflict);

    let content = with_threads(
        vec![],
        vec![thread("P1", Resolution::Open, ThreadPermissions::default())],
    );
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    let no_thread = db
        .store
        .save_accepted_review_write(
            (&cpython(), 1),
            accepted_reply("T1", 94, Submission::Pending, ReviewState::Pending),
            (&place, rev(1), at_second(60)),
        )
        .unwrap_err();
    assert_eq!(no_thread.kind, crate::error::ErrorKind::Conflict);
    assert_eq!(
        no_thread.message,
        "Tsugiki no longer holds this review thread. Reopen the PR to read it again."
    );
    let no_thread = db
        .store
        .save_accepted_review_write(
            (&cpython(), 1),
            accepted_reply("T1", 94, Submission::Submitted, ReviewState::Commented),
            (&place, rev(1), at_second(60)),
        )
        .unwrap_err();
    assert_eq!(no_thread.kind, crate::error::ErrorKind::Conflict);
    db.close();
}

#[test]
fn a_reread_of_pending_threads_keeps_their_line_checks() {
    let db = OpenStore::new("line-check-kept");
    let mut pending = returned_thread("PRRT_1", Submission::Pending);
    pending.line_check = Some(DraftLineCheck::CheckItsLine);
    db.store
        .save_pull_request_content(
            &cpython(),
            1,
            (with_threads(vec![], vec![pending]), at_second(0)),
        )
        .unwrap();
    let reread = returned_thread("PRRT_1", Submission::Pending);
    db.store
        .save_pull_request_content(
            &cpython(),
            1,
            (with_threads(vec![], vec![reread]), at_second(1)),
        )
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();

    assert_eq!(
        read.pending[0].line_check,
        Some(DraftLineCheck::CheckItsLine)
    );
    db.close();
}

#[test]
fn a_pending_line_check_is_replaced_once() {
    let db = OpenStore::new("line-check-pending");
    let mut pending = returned_thread("PRRT_1", Submission::Pending);
    pending.line_check = Some(DraftLineCheck::Pending);
    db.store
        .save_pull_request_content(
            &cpython(),
            1,
            (with_threads(vec![], vec![pending]), at_second(0)),
        )
        .unwrap();
    let handle = db.store.handle();
    let thread = ThreadId::new("PRRT_1");

    assert!(
        handle
            .set_review_line_check((&cpython(), 1), &thread, Some(DraftLineCheck::CheckItsLine),)
            .unwrap()
    );
    assert!(
        !handle
            .set_review_line_check((&cpython(), 1), &thread, None)
            .unwrap()
    );
    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();

    assert_eq!(
        read.pending[0].line_check,
        Some(DraftLineCheck::CheckItsLine)
    );
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_submitted_review_save_moves_pending_threads_clears_the_summary_and_advances_last_seen() {
    use crate::facts::activity::ItemActivity;
    use crate::facts::pull_request_content::SubmittedReview;
    use crate::facts::pull_requests::{LatestReview, ReviewDecision};

    let db = OpenStore::new("submitted-save");
    let pending = returned_thread("PRRT_1", Submission::Pending);
    let mut content = with_threads(vec![], vec![pending]);
    content.pending_review_id = Some(NodeId::new("PRR_pending".to_owned()));
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    db.store
        .mark_seen(
            &cpython(),
            crate::store::Seeing {
                numbers: vec![1],
                up_to: Some(at_second(10)),
                findings: vec![],
            },
        )
        .unwrap();
    db.store
        .mark_unseen(&cpython(), crate::store::Flagging::on(1), at_second(20))
        .unwrap();
    let key = UnsentKey {
        repository: cpython(),
        place: UnsentPlace::SubmitSummary { number: 1 },
    };
    drop(
        db.store
            .save_unsent_text(key.clone(), Some("Summary".to_owned()), rev(1), rev(0))
            .unwrap(),
    );
    let mut facts = pr_facts(1);
    facts.latest_reviews = vec![LatestReview {
        author: Login::new("some-reviewer"),
        state: ReviewState::Approved,
    }];
    facts.review_decision = Some(ReviewDecision::Approved);
    facts.updated_at = at_second(30);
    let submitted = SubmittedReview {
        id: NodeId::new("PRR_pending".to_owned()),
        database_id: None,
        submitted_at: at_second(25),
        author: Some(Login::new("octocat")),
        state: ReviewState::Approved,
        facts,
        activity: ItemActivity {
            number: 1,
            events: vec![],
        },
    };

    let _saved = db
        .store
        .save_submitted_review(
            (&cpython(), 1),
            submitted,
            (&key.place, Some(rev(1)), at_second(40)),
        )
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert!(read.pending.is_empty(), "the pending threads are submitted");
    assert!(read.pending_review_id.is_none());
    let submitted = read
        .reviews
        .iter()
        .find(|review| review.state == ReviewState::Approved)
        .expect("the submitted Review");
    assert_eq!(submitted.threads.len(), 1);
    assert_eq!(submitted.threads[0].id, ThreadId::new("PRRT_1"));
    assert_eq!(
        submitted.threads[0].comments[0].submission,
        Submission::Submitted
    );
    assert!(
        db.reader
            .pending_review_id(&cpython(), 1)
            .unwrap()
            .is_none()
    );
    let saved = db
        .reader
        .pull_request(&cpython(), 1)
        .unwrap()
        .expect("the PR's facts are stored")
        .0;
    assert_eq!(saved.review_requests.len(), 0);
    assert_eq!(saved.review_decision, Some(ReviewDecision::Approved));
    assert_eq!(
        draft_of(&db, &key),
        Some(UnsentState::Empty),
        "the submitted summary revision clears"
    );
    db.close();
}

#[test]
fn a_content_before_the_pending_review_id_migration_has_none_until_the_next_read() {
    let (path, folder) = database_before(
        "pending-review-id-before",
        super::super::issue_content::PENDING_REVIEW_ID,
        "INSERT INTO issue_content (repository, number, body_html, earlier_comments, opened_at)
             VALUES ('python/cpython', 1, '<p>Fixes it</p>', 0, 1);
             INSERT INTO pr_reviews (repository, number, position, state, submitted_at, body_html)
             VALUES ('python/cpython', 1, 0, 'PENDING', 0, '');",
    );
    let db = OpenStore::of(path, folder);
    let read = db.reader.pull_request_content(&cpython(), 1).unwrap();
    assert_eq!(
        read.expect("the seeded content").pending_review_id,
        None,
        "a read kept from before has no Pending review ID"
    );
    assert!(
        db.reader
            .pending_review_id(&cpython(), 1)
            .unwrap()
            .is_none()
    );
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn an_unresolved_review_start_lasts_until_a_review_is_saved_or_cleared() {
    let db = OpenStore::new("pending-review-start-unknown");
    let mut content = with_reviews(vec![]);
    db.store
        .save_pull_request_content(&cpython(), 1, (content.clone(), at_second(0)))
        .unwrap();
    assert!(
        !db.reader
            .pending_review_start_unknown(&cpython(), 1)
            .unwrap()
    );

    db.store
        .mark_pending_review_start_unknown((&cpython(), 1))
        .unwrap();
    assert!(
        db.reader
            .pending_review_start_unknown(&cpython(), 1)
            .unwrap()
    );
    // A read that finds no Pending review leaves the unresolved start for the next reply to check.
    db.store
        .save_pull_request_content(&cpython(), 1, (content.clone(), at_second(1)))
        .unwrap();
    assert!(
        db.reader
            .pending_review_start_unknown(&cpython(), 1)
            .unwrap()
    );

    // Saving a Pending review ID resolves the start.
    db.store
        .save_pending_review_id((&cpython(), 1), &NodeId::new("PRR_1".to_owned()))
        .unwrap();
    assert!(
        !db.reader
            .pending_review_start_unknown(&cpython(), 1)
            .unwrap()
    );

    // Clearing the marker forgets the start.
    db.store
        .mark_pending_review_start_unknown((&cpython(), 1))
        .unwrap();
    db.store
        .clear_pending_review_start_unknown((&cpython(), 1))
        .unwrap();
    assert!(
        !db.reader
            .pending_review_start_unknown(&cpython(), 1)
            .unwrap()
    );

    // A read that finds a Pending review resolves the start, and clearing that review forgets it too.
    db.store
        .mark_pending_review_start_unknown((&cpython(), 1))
        .unwrap();
    content.pending_review_id = Some(NodeId::new("PRR_2".to_owned()));
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(2)))
        .unwrap();
    assert!(
        !db.reader
            .pending_review_start_unknown(&cpython(), 1)
            .unwrap()
    );
    db.store
        .mark_pending_review_start_unknown((&cpython(), 1))
        .unwrap();
    assert!(
        db.store
            .clear_pending_review_id((&cpython(), 1), &NodeId::new("PRR_2".to_owned()))
            .unwrap()
    );
    assert!(
        !db.reader
            .pending_review_start_unknown(&cpython(), 1)
            .unwrap()
    );
    assert!(
        !db.reader
            .pending_review_start_unknown(&cpython(), 99)
            .unwrap()
    );
    db.close();
}

#[test]
fn a_submitted_save_without_the_conversation_refuses() {
    use crate::facts::activity::ItemActivity;
    use crate::facts::pull_request_content::SubmittedReview;

    let db = OpenStore::new("submitted-no-content");
    let submitted = SubmittedReview {
        id: NodeId::new("PRR_1".to_owned()),
        database_id: None,
        submitted_at: at_second(25),
        author: Some(Login::new("octocat")),
        state: ReviewState::Approved,
        facts: pr_facts(1),
        activity: ItemActivity {
            number: 1,
            events: vec![],
        },
    };

    let problem = db
        .store
        .save_submitted_review(
            (&cpython(), 1),
            submitted,
            (
                &UnsentPlace::SubmitSummary { number: 1 },
                Some(rev(1)),
                at_second(0),
            ),
        )
        .unwrap_err();

    assert_eq!(problem.kind, crate::error::ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "Tsugiki no longer holds this PR's Conversation. Open the PR again to read it."
    );
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_submitted_save_older_than_the_held_facts_commits_nothing() {
    use crate::facts::activity::ItemActivity;
    use crate::facts::pull_request_content::SubmittedReview;

    let db = OpenStore::new("submitted-stale-facts");
    let pending = returned_thread("PRRT_1", Submission::Pending);
    let mut content = with_threads(vec![], vec![pending]);
    content.pending_review_id = Some(NodeId::new("PRR_pending".to_owned()));
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    // A newer synced read holds this PR's facts, past the answer a lagging Submit would save.
    let key = UnsentKey {
        repository: cpython(),
        place: UnsentPlace::SubmitSummary { number: 1 },
    };
    drop(
        db.store
            .save_unsent_text(key.clone(), Some("Summary".to_owned()), rev(1), rev(0))
            .unwrap(),
    );
    let mut held = pr_facts(1);
    held.updated_at = at_second(50);
    db.store.save_pull_requests(&cpython(), vec![held]).unwrap();
    let mut facts = pr_facts(1);
    facts.updated_at = at_second(30);
    let submitted = SubmittedReview {
        id: NodeId::new("PRR_pending".to_owned()),
        database_id: None,
        submitted_at: at_second(25),
        author: Some(Login::new("octocat")),
        state: ReviewState::Approved,
        facts,
        activity: ItemActivity {
            number: 1,
            events: vec![],
        },
    };

    let problem = db
        .store
        .save_submitted_review(
            (&cpython(), 1),
            submitted,
            (&key.place, Some(rev(1)), at_second(60)),
        )
        .unwrap_err();

    assert_eq!(problem.kind, crate::error::ErrorKind::Conflict);
    // Nothing committed: the threads stay pending under the Pending review, and the summary keeps
    // its revision, so the Sending record settles it once reads catch up.
    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some("PRR_pending")
    );
    assert_eq!(read.pending.len(), 1, "the pending threads stay pending");
    assert_eq!(
        read.pending[0].comments[0].submission,
        Submission::Pending,
        "no comment is marked submitted"
    );
    assert_eq!(
        draft_of(&db, &key),
        Some(UnsentState::Draft {
            body: "Summary".to_owned(),
            not_sent: false,
        })
    );
    db.close();
}

#[test]
fn a_submitted_save_with_pending_threads_and_no_head_places_them_without_a_commit() {
    use crate::facts::activity::ItemActivity;
    use crate::facts::pull_request_content::SubmittedReview;

    let db = OpenStore::new("submitted-no-head");
    let pending = returned_thread("PRRT_1", Submission::Pending);
    let mut content = with_threads(vec![], vec![pending]);
    content.head = None;
    content.pending_review_id = Some(NodeId::new("PRR_pending".to_owned()));
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    let mut facts = pr_facts(1);
    facts.head = None;
    facts.updated_at = at_second(10);
    let submitted = SubmittedReview {
        id: NodeId::new("PRR_pending".to_owned()),
        database_id: None,
        submitted_at: at_second(25),
        author: Some(Login::new("octocat")),
        state: ReviewState::Approved,
        facts,
        activity: ItemActivity {
            number: 1,
            events: vec![],
        },
    };

    let _saved = db
        .store
        .save_submitted_review(
            (&cpython(), 1),
            submitted,
            (
                &UnsentPlace::SubmitSummary { number: 1 },
                None,
                at_second(20),
            ),
        )
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert!(read.pending.is_empty(), "the pending threads are submitted");
    let placed = read
        .reviews
        .iter()
        .find(|review| review.state == ReviewState::Approved)
        .expect("the submitted Review");
    assert_eq!(placed.threads.len(), 1);
    assert_eq!(placed.threads[0].id, ThreadId::new("PRRT_1"));
    assert_eq!(
        placed.commit, None,
        "a Conversation naming no head keeps none"
    );
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_submitted_save_with_no_pending_threads_and_no_head_keeps_none() {
    use crate::facts::activity::ItemActivity;
    use crate::facts::pull_request_content::SubmittedReview;

    let db = OpenStore::new("submitted-empty");
    let mut content = with_threads(vec![], vec![]);
    content.head = None;
    content.pending_review_id = Some(NodeId::new("PRR_pending".to_owned()));
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    let mut facts = pr_facts(1);
    facts.head = None;
    facts.updated_at = at_second(10);
    let submitted = SubmittedReview {
        id: NodeId::new("PRR_pending".to_owned()),
        database_id: None,
        submitted_at: at_second(25),
        author: Some(Login::new("octocat")),
        state: ReviewState::Commented,
        facts,
        activity: ItemActivity {
            number: 1,
            events: vec![],
        },
    };

    let _saved = db
        .store
        .save_submitted_review(
            (&cpython(), 1),
            submitted,
            (
                &UnsentPlace::SubmitSummary { number: 1 },
                None,
                at_second(20),
            ),
        )
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert_eq!(read.pending.len(), 0);
    assert!(read.pending_review_id.is_none());
    assert_eq!(
        read.reviews.len(),
        2,
        "the submitted Review stands beside the seeded one, with no commit and no threads"
    );
    db.close();

    // With a head named, the placement still runs and starts nothing.
    let db = OpenStore::new("submitted-empty-headed");
    let mut content = with_threads(vec![], vec![]);
    content.pending_review_id = Some(NodeId::new("PRR_pending".to_owned()));
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    let mut facts = pr_facts(1);
    facts.head = Some(sha("ccccccc"));
    facts.updated_at = at_second(10);
    let submitted = SubmittedReview {
        id: NodeId::new("PRR_pending".to_owned()),
        database_id: None,
        submitted_at: at_second(25),
        author: Some(Login::new("octocat")),
        state: ReviewState::Commented,
        facts,
        activity: ItemActivity {
            number: 1,
            events: vec![],
        },
    };
    let _saved = db
        .store
        .save_submitted_review(
            (&cpython(), 1),
            submitted,
            (
                &UnsentPlace::SubmitSummary { number: 1 },
                None,
                at_second(20),
            ),
        )
        .unwrap();
    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.reviews.len(),
        2,
        "the submitted Review stands beside the seeded one"
    );
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_submitted_save_with_no_pending_threads_places_the_submitted_review() {
    use crate::facts::activity::ItemActivity;
    use crate::facts::pull_request_content::SubmittedReview;

    // A bare Submit starts no thread of its own, and the Review still stands with the head it
    // covered (#402): the reviewed commit comes from it, so it must not wait for the queued read.
    let db = OpenStore::new("submitted-bare");
    db.store.remember_login(&Login::new("octocat")).unwrap();
    // The viewer's Pending review holds only a reply on a thread another Review started. The
    // placed Review stands under the author GitHub confirmed for the Submit, never under whoever
    // wrote the thread's first comment: the reviewed commit comes from it.
    let mut existing = returned_thread("PRRT_1", Submission::Submitted);
    existing
        .comments
        .push(returned_comment(92, Submission::Pending, "A reply"));
    let mut content = with_threads(vec![existing], vec![]);
    content.pending_review_id = Some(NodeId::new("PRR_pending".to_owned()));
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    let mut facts = pr_facts(1);
    facts.updated_at = at_second(10);
    let submitted = SubmittedReview {
        id: NodeId::new("PRR_pending".to_owned()),
        database_id: Some(crate::facts::pull_request_content::ReviewId::new(77)),
        submitted_at: at_second(25),
        author: Some(Login::new("octocat")),
        state: ReviewState::Approved,
        facts,
        activity: ItemActivity {
            number: 1,
            events: vec![],
        },
    };

    let _saved = db
        .store
        .save_submitted_review(
            (&cpython(), 1),
            submitted,
            (
                &UnsentPlace::SubmitSummary { number: 1 },
                None,
                at_second(20),
            ),
        )
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert!(read.pending_review_id.is_none());
    assert_eq!(read.reviews.len(), 2, "the submitted Review stands");
    let placed = read
        .reviews
        .iter()
        .find(|review| review.state == ReviewState::Approved)
        .expect("the submitted Review");
    assert_eq!(
        placed.author,
        Some(Login::new("octocat")),
        "the placed Review stands under the confirmed author, not a colleague's"
    );
    assert_eq!(placed.commit, Some(sha("ccccccc")));
    assert_eq!(placed.threads.len(), 0);
    assert_eq!(
        db.store.reviewed_commits(&cpython()).unwrap(),
        vec![ReviewedCommit {
            number: 1,
            commit: sha("ccccccc"),
        }],
        "the reviewed commit comes from the placed Review"
    );
    db.close();
}

#[test]
fn a_submitted_save_marks_pending_replies_on_existing_threads_submitted() {
    use crate::facts::activity::ItemActivity;
    use crate::facts::pull_request_content::SubmittedReview;

    // A reply in the Pending review on a thread another Review started is saved under that Review,
    // with its submission Pending (#402). The Submit goes out with it, so the save marks it
    // submitted where it stands.
    let db = OpenStore::new("submitted-pending-reply");
    let mut existing = returned_thread("PRRT_1", Submission::Submitted);
    existing
        .comments
        .push(returned_comment(92, Submission::Pending, "A reply"));
    let mut content = with_threads(vec![existing], vec![]);
    content.pending_review_id = Some(NodeId::new("PRR_pending".to_owned()));
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    let mut facts = pr_facts(1);
    facts.updated_at = at_second(10);
    let submitted = SubmittedReview {
        id: NodeId::new("PRR_pending".to_owned()),
        database_id: None,
        submitted_at: at_second(25),
        author: Some(Login::new("octocat")),
        state: ReviewState::Commented,
        facts,
        activity: ItemActivity {
            number: 1,
            events: vec![],
        },
    };

    let _saved = db
        .store
        .save_submitted_review(
            (&cpython(), 1),
            submitted,
            (
                &UnsentPlace::SubmitSummary { number: 1 },
                None,
                at_second(20),
            ),
        )
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    let held = read
        .reviews
        .iter()
        .flat_map(|review| &review.threads)
        .find(|thread| thread.id == ThreadId::new("PRRT_1"))
        .expect("the existing thread");
    assert_eq!(
        held.comments[1].submission,
        Submission::Submitted,
        "the pending reply went out with the Submit"
    );
    assert_eq!(
        held.replies, 1,
        "the revealed reply counts once among the thread's replies"
    );
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_submitted_save_for_a_review_the_store_no_longer_holds_keeps_the_replacements_drafts() {
    use crate::facts::activity::ItemActivity;
    use crate::facts::pull_request_content::SubmittedReview;

    // Recovery confirms review A by ID after a refresh already cached a replacement Pending
    // review B with its own drafts (#402). A's save must not mark B's comments submitted, nor
    // clear B's ID: those drafts are still unpublished, and the queued read settles them.
    let db = OpenStore::new("submitted-replaced");
    let draft = returned_thread("PRRT_draft", Submission::Pending);
    let mut existing = returned_thread("PRRT_1", Submission::Submitted);
    existing
        .comments
        .push(returned_comment(92, Submission::Pending, "A reply"));
    let mut content = with_threads(vec![existing], vec![draft]);
    content.pending_review_id = Some(NodeId::new("PRR_replacement".to_owned()));
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    let mut facts = pr_facts(1);
    facts.updated_at = at_second(10);
    let submitted = SubmittedReview {
        id: NodeId::new("PRR_pending".to_owned()),
        database_id: None,
        submitted_at: at_second(25),
        author: Some(Login::new("octocat")),
        state: ReviewState::Approved,
        facts,
        activity: ItemActivity {
            number: 1,
            events: vec![],
        },
    };

    let _saved = db
        .store
        .save_submitted_review(
            (&cpython(), 1),
            submitted,
            (
                &UnsentPlace::SubmitSummary { number: 1 },
                None,
                at_second(20),
            ),
        )
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some("PRR_replacement"),
        "the replacement Pending review's ID stands"
    );
    assert_eq!(
        read.pending.len(),
        1,
        "the replacement's draft thread stays pending"
    );
    assert_eq!(
        read.pending[0].comments[0].submission,
        Submission::Pending,
        "no draft of the replacement is marked submitted"
    );
    let held = read
        .reviews
        .iter()
        .flat_map(|review| &review.threads)
        .find(|thread| thread.id == ThreadId::new("PRRT_1"))
        .expect("the existing thread");
    assert_eq!(
        held.comments[1].submission,
        Submission::Pending,
        "the replacement's pending reply stays pending too"
    );
    let placed = read
        .reviews
        .iter()
        .find(|review| review.state == ReviewState::Approved)
        .expect("the submitted Review");
    assert_eq!(
        placed.author,
        Some(Login::new("octocat")),
        "the placed Review stands under the confirmed author"
    );
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_discarded_save_clears_its_drafts_and_advances_last_seen() {
    let db = OpenStore::new("discarded-save");
    let draft = returned_thread("PRRT_draft", Submission::Pending);
    let mut existing = returned_thread("PRRT_1", Submission::Submitted);
    existing
        .comments
        .push(returned_comment(92, Submission::Pending, "A reply"));
    let mut content = with_threads(vec![existing], vec![draft]);
    content.pending_review_id = Some(NodeId::new("PRR_pending".to_owned()));
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();
    db.store
        .mark_seen(
            &cpython(),
            crate::store::Seeing {
                numbers: vec![1],
                up_to: Some(at_second(10)),
                findings: vec![],
            },
        )
        .unwrap();
    db.store
        .mark_unseen(&cpython(), crate::store::Flagging::on(1), at_second(20))
        .unwrap();

    db.store
        .save_discarded_review(
            (&cpython(), 1),
            &NodeId::new("PRR_pending".to_owned()),
            at_second(40),
        )
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert!(read.pending.is_empty(), "the pending draft thread left");
    assert!(read.pending_review_id.is_none(), "the review ID cleared");
    let held = read
        .reviews
        .iter()
        .flat_map(|review| &review.threads)
        .find(|thread| thread.id == ThreadId::new("PRRT_1"))
        .expect("the existing thread");
    assert_eq!(
        held.comments
            .iter()
            .map(|comment| comment.submission)
            .collect::<Vec<_>>(),
        [Submission::Submitted],
        "the pending reply left"
    );
    let activity = db.reader.work_facts(&cpython()).unwrap().activity;
    assert_eq!(
        (
            activity.last_seen.get(&1),
            activity.marked_unseen.contains_key(&1)
        ),
        (Some(&at_second(40)), false)
    );
    db.close();
}

#[test]
fn a_discarded_save_without_the_conversation_is_a_conflict() {
    let db = OpenStore::new("discarded-no-content");

    let problem = db
        .store
        .save_discarded_review(
            (&cpython(), 1),
            &NodeId::new("PRR_pending".to_owned()),
            at_second(40),
        )
        .unwrap_err();

    assert_eq!(problem.kind, crate::error::ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "Tsugiki no longer holds this PR's Conversation. Open the PR again to read it."
    );
    db.close();
}

#[test]
fn a_discarded_save_for_a_review_the_store_no_longer_holds_keeps_the_replacements_drafts() {
    let db = OpenStore::new("discarded-replaced");
    let draft = returned_thread("PRRT_replacement", Submission::Pending);
    let mut existing = returned_thread("PRRT_1", Submission::Submitted);
    existing.comments.push(returned_comment(
        92,
        Submission::Pending,
        "A replacement reply",
    ));
    let mut content = with_threads(vec![existing], vec![draft]);
    content.pending_review_id = Some(NodeId::new("PRR_replacement".to_owned()));
    db.store
        .save_pull_request_content(&cpython(), 1, (content, at_second(0)))
        .unwrap();

    db.store
        .save_discarded_review(
            (&cpython(), 1),
            &NodeId::new("PRR_earlier".to_owned()),
            at_second(40),
        )
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some("PRR_replacement"),
        "the replacement Pending review stays open"
    );
    assert_eq!(read.pending.len(), 1);
    assert_eq!(read.pending[0].comments[0].submission, Submission::Pending);
    let held = read
        .reviews
        .iter()
        .flat_map(|review| &review.threads)
        .find(|thread| thread.id == ThreadId::new("PRRT_1"))
        .expect("the existing thread");
    assert_eq!(
        held.comments[1].submission,
        Submission::Pending,
        "the replacement's pending reply stays pending"
    );
    let activity = db.reader.work_facts(&cpython()).unwrap().activity;
    assert_eq!(activity.last_seen.get(&1), Some(&at_second(40)));
    db.close();
}

#[test]
fn deleting_a_draft_while_holding_a_replacement_review_keeps_the_other_drafts() {
    let db = OpenStore::new("deleted-replaced");
    let repository = cpython();
    let mut pending = returned_thread("PRRT_replacement", Submission::Pending);
    let mut existing = returned_thread("PRRT_existing", Submission::Submitted);
    pending.comments = vec![draft_comment(
        "replacement",
        "A replacement draft",
        Submission::Pending,
    )];
    existing.comments.push(draft_comment(
        "deleted",
        "A deleted reply",
        Submission::Pending,
    ));
    let review = NodeId::new("PRR_replacement".to_owned());
    let mut content = with_threads(vec![existing], vec![pending]);
    content.pending_review_id = Some(review.clone());
    db.store
        .save_pull_request_content(&repository, 1, (content, at_second(0)))
        .unwrap();

    db.store
        .save_deleted_draft(
            (&repository, 1),
            (
                DraftId::new("deleted"),
                Some(NodeId::new("PRR_earlier".to_owned())),
            ),
            at_second(40),
        )
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&repository, 1)
        .unwrap()
        .unwrap();
    assert_eq!(read.pending_review_id, Some(review));
    assert_eq!(
        read.pending[0].comments[0].draft,
        Some(DraftId::new("replacement"))
    );
    assert_eq!(read.reviews[0].threads[0].comments.len(), 1);
    db.close();
}

#[test]
fn a_confirmed_deletion_without_cached_content_still_marks_the_pr_seen() {
    let db = OpenStore::new("deleted-no-content");
    let repository = cpython();
    let seen_at = at_second(40);
    db.store
        .save_deleted_draft((&repository, 1), (DraftId::new("deleted"), None), seen_at)
        .unwrap();
    assert!(
        db.reader
            .pull_request_content(&repository, 1)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        db.reader
            .work_facts(&repository)
            .unwrap()
            .activity
            .last_seen
            .get(&1),
        Some(&seen_at)
    );
    db.close();
}

/// GitHub's accepted edit of draft `draft` to raw body `body`, in Pending review `PRR_2`.
fn accepted_edit(draft: &str, body: &str) -> AcceptedReviewWrite {
    AcceptedReviewWrite::Edit {
        comment: draft_comment(draft, body, Submission::Pending),
        review: ReviewRef {
            id: NodeId::new("PRR_2".to_owned()),
            state: ReviewState::Pending,
        },
    }
}

#[test]
#[expect(
    clippy::cognitive_complexity,
    reason = "one test checks both the pending draft and the pending reply an edit replaces"
)]
#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
fn a_draft_edit_replaces_the_kept_comment_and_clears_only_its_revision() {
    let db = OpenStore::new("accepted-edit-draft");
    let mut pending = thread("P_draft", Resolution::Open, ThreadPermissions::default());
    pending.opening = Opening::Words {
        words: "Old words".to_owned(),
    };
    pending.comments = vec![draft_comment("PRRC_1", "Old body", Submission::Pending)];
    let mut reply_thread = thread("T1", Resolution::Open, ThreadPermissions::default());
    reply_thread.comments[0].body = "Submitted body".to_owned();
    reply_thread
        .comments
        .push(draft_comment("PRRC_2", "Old reply", Submission::Pending));
    let mut content = with_threads(vec![reply_thread], vec![pending]);
    content.pending_review_id = Some(NodeId::new("PRR_2".to_owned()));
    db.store
        .save_pull_request_content(&cpython(), 1, (content.clone(), at_second(0)))
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert_eq!(read.pending[0].comments[0].body, "Old body");
    assert_eq!(
        read.pending[0].comments[0].draft,
        Some(DraftId::new("PRRC_1"))
    );
    assert_eq!(read.reviews[0].threads[0].comments[1].body, "Old reply");
    assert_eq!(
        read.reviews[0].threads[0].comments[0].body,
        "Submitted body"
    );
    assert_eq!(
        read.reviews[0].threads[0].comments[0].draft, None,
        "a submitted comment has no draft ID"
    );

    let place = UnsentPlace::DraftEdit {
        draft: DraftId::new("PRRC_1"),
    };
    let key = UnsentKey {
        repository: cpython(),
        place: place.clone(),
    };
    assert_eq!(
        db.store
            .save_unsent_text(
                key.clone(),
                Some("Old body edited".to_owned()),
                rev(2),
                rev(0),
            )
            .unwrap(),
        SaveOutcome::Saved
    );
    let saved = db
        .store
        .save_accepted_review_write(
            (&cpython(), 1),
            accepted_edit("PRRC_1", "New body"),
            (&place, rev(2), at_second(60)),
        )
        .unwrap();
    assert_eq!(saved.head, HeadKept::Unnamed, "an edit names no head");
    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert_eq!(read.pending[0].comments[0].body, "New body");
    assert_eq!(read.pending[0].comments[0].words, "New body");
    assert_eq!(
        read.pending[0].opening,
        Opening::Words {
            words: "New body".to_owned(),
        }
    );
    assert_eq!(
        read.pending_review_id.as_ref().map(NodeId::as_str),
        Some("PRR_2")
    );
    assert_eq!(draft_of(&db, &key), Some(UnsentState::Empty));
    assert_eq!(
        db.reader
            .work_facts(&cpython())
            .unwrap()
            .activity
            .last_seen
            .get(&1),
        Some(&at_second(60))
    );

    let reply_place = UnsentPlace::DraftEdit {
        draft: DraftId::new("PRRC_2"),
    };
    db.store
        .save_accepted_review_write(
            (&cpython(), 1),
            accepted_edit("PRRC_2", "New reply"),
            (&reply_place, rev(1), at_second(70)),
        )
        .map(|_| ())
        .unwrap();
    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    let held = &read.reviews[0].threads[0];
    assert_eq!(held.comments[1].body, "New reply");
    assert_eq!(held.comments[1].draft, Some(DraftId::new("PRRC_2")));
    assert_eq!(
        held.opening,
        Opening::Words {
            words: "Why?".to_owned(),
        },
        "editing a later comment keeps the thread's opening"
    );
    db.close();
}

#[test]
fn a_draft_edit_keeps_a_newer_unsent_revision_and_an_opening_hidden_reason() {
    let db = OpenStore::new("accepted-edit-newer");
    let mut pending = thread("P_draft", Resolution::Open, ThreadPermissions::default());
    pending.comments = vec![draft_comment("PRRC_1", "Old body", Submission::Pending)];
    db.store
        .save_pull_request_content(
            &cpython(),
            1,
            (with_threads(vec![], vec![pending]), at_second(0)),
        )
        .unwrap();
    let place = UnsentPlace::DraftEdit {
        draft: DraftId::new("PRRC_1"),
    };
    let key = UnsentKey {
        repository: cpython(),
        place: place.clone(),
    };
    assert_eq!(
        db.store
            .save_unsent_text(key.clone(), Some("Newer edit".to_owned()), rev(3), rev(0))
            .unwrap(),
        SaveOutcome::Saved
    );
    let mut comment = draft_comment("PRRC_1", "Accepted body", Submission::Pending);
    comment.comment.hidden = Some(HiddenReason::Spam);
    let accepted = AcceptedReviewWrite::Edit {
        comment,
        review: ReviewRef {
            id: NodeId::new("PRR_2".to_owned()),
            state: ReviewState::Pending,
        },
    };

    db.store
        .save_accepted_review_write((&cpython(), 1), accepted, (&place, rev(2), at_second(60)))
        .map(|_| ())
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.pending[0].opening,
        Opening::Hidden {
            reason: HiddenReason::Spam,
        }
    );
    assert_eq!(
        draft_of(&db, &key),
        Some(UnsentState::Draft {
            body: "Newer edit".to_owned(),
            not_sent: false,
        }),
        "the accepted revision clears only its own text"
    );
    db.close();
}

#[test]
fn an_accepted_edit_of_a_draft_the_store_no_longer_holds_is_refused() {
    let db = OpenStore::new("accepted-edit-missing");
    db.store
        .save_pull_request_content(&cpython(), 1, (with_threads(vec![], vec![]), at_second(0)))
        .unwrap();
    let place = UnsentPlace::DraftEdit {
        draft: DraftId::new("PRRC_missing"),
    };
    let problem = db
        .store
        .save_accepted_review_write(
            (&cpython(), 1),
            accepted_edit("PRRC_missing", "New body"),
            (&place, rev(1), at_second(60)),
        )
        .unwrap_err();
    assert_eq!(problem.kind, crate::error::ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "Tsugiki no longer holds this draft comment. Reopen the PR to read it again."
    );
    db.close();
}

/// A Comment now Review's facts and thread, as its answer gives them (#419): the facts name no
/// head, so the held content's head stands.
fn accepted_commented(id: &str) -> AcceptedReviewWrite {
    let mut facts = pr_facts(1);
    facts.head = None;
    AcceptedReviewWrite::Commented {
        thread: returned_thread(id, Submission::Submitted),
        submitted: Box::new(SubmittedReview {
            id: NodeId::new("PRR_now".to_owned()),
            database_id: Some(crate::facts::pull_request_content::ReviewId::new(9)),
            submitted_at: at_second(50),
            author: Some(Login::new("octocat")),
            state: ReviewState::Commented,
            facts,
            activity: crate::facts::activity::ItemActivity {
                number: 1,
                events: vec![],
            },
        }),
    }
}

#[test]
fn an_accepted_comment_now_replaces_its_synthetic_thread_and_clears_the_pending_id() {
    let db = OpenStore::new("accepted-comment-now");
    // The held content already carries the same synthetic thread, in a submitted Review and in
    // the Pending review's drafts, and names the Comment now Review as its Pending review: the
    // save must drop the copies, place the thread under its Review once, and clear the ID.
    let synthetic = ThreadId::from_comment(ThreadCommentId::new(91));
    let mut held = with_threads(
        vec![returned_thread("comment:91", Submission::Submitted)],
        vec![returned_thread("comment:91", Submission::Pending)],
    );
    held.pending_review_id = Some(NodeId::new("PRR_now".to_owned()));
    db.store
        .save_pull_request_content(&cpython(), 1, (held, at_second(0)))
        .unwrap();
    let key = UnsentKey::new_thread(cpython(), 1, new_thread_target());
    let place = key.place.clone();
    drop(
        db.store
            .save_unsent_text(key.clone(), Some("A note".to_owned()), rev(1), rev(0))
            .unwrap(),
    );

    let accepted = accepted_commented("comment:91");
    let AcceptedReviewWrite::Commented {
        thread: held_thread,
        ..
    } = &accepted
    else {
        panic!("a Comment now write");
    };
    let thread_id = held_thread.id.clone();
    assert_eq!(thread_id, synthetic);
    db.store
        .save_accepted_review_write((&cpython(), 1), accepted, (&place, rev(1), at_second(60)))
        .map(|_| ())
        .unwrap();

    let read = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert_eq!(read.head, Some(sha("ccccccc")), "the held head stands");
    assert!(read.pending.is_empty(), "the synthetic draft is gone");
    assert!(read.pending_review_id.is_none());
    let placed = read
        .reviews
        .iter()
        .flat_map(|review| &review.threads)
        .filter(|thread| thread.id == synthetic)
        .count();
    assert_eq!(placed, 1, "the thread stands once, under its Review");
    assert_eq!(draft_of(&db, &key), Some(UnsentState::Empty));
    db.close();
}

#[test]
fn a_comment_now_save_older_than_the_held_facts_commits_nothing() {
    let db = OpenStore::new("accepted-comment-now-stale");
    db.store
        .save_pull_request_content(&cpython(), 1, (with_threads(vec![], vec![]), at_second(0)))
        .unwrap();
    let mut newer = pr_facts(1);
    newer.updated_at = at_second(100);
    db.store
        .save_pull_requests(&cpython(), vec![newer])
        .unwrap();
    let key = UnsentKey::new_thread(cpython(), 1, new_thread_target());
    let place = key.place.clone();
    drop(
        db.store
            .save_unsent_text(key.clone(), Some("A note".to_owned()), rev(1), rev(0))
            .unwrap(),
    );

    let mut accepted = accepted_commented("comment:91");
    if let AcceptedReviewWrite::Commented { submitted, .. } = &mut accepted {
        submitted.facts.updated_at = at_second(50);
    }
    let problem = db
        .store
        .save_accepted_review_write((&cpython(), 1), accepted, (&place, rev(1), at_second(60)))
        .unwrap_err();

    assert_eq!(problem.kind, crate::error::ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "Tsugiki has a newer read of this PR than its Comment now answer. Open the PR again, \
         and send once it has settled."
    );
    assert_eq!(
        draft_of(&db, &key),
        Some(UnsentState::Draft {
            body: "A note".to_owned(),
            not_sent: false,
        }),
        "nothing commits, so the text stands"
    );
    db.close();
}
