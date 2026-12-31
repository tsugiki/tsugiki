use super::file::{Contents, contents};
use super::testing::{
    V1, V2, backups, has_table, migrated, record_statements, recorded_statements, temp_database,
    user_version,
};
use super::*;
use crate::facts::CommitSha;
use crate::facts::activity::ItemActivity;
use crate::facts::filters::FilterProblem;
use crate::facts::issue_content::{Comment, IssueContent};
use crate::facts::issues::IssueState;
use crate::facts::pull_request_content::{
    Anchor, DiffHunk, Opening, PullRequestContent, Resolution, Review, ReviewId, Side, Subject,
    Submission, ThreadAction, ThreadComment, ThreadCommentId, ThreadId, ThreadLine,
    ThreadPermissions,
};
use crate::facts::pull_requests::{
    CiState, LatestReview, NodeId, OffDefault, PrState, PullRequestFacts, ReviewState,
};
use crate::testing::{cpython, empty_conversation, issue_facts, pr_facts, sha_of};
use time::OffsetDateTime;

#[test]
fn a_new_database_gets_the_whole_schema_and_no_backup() {
    let (path, folder) = temp_database("new");
    Store::open(&path).unwrap().close();

    let latest = MIGRATIONS.last().unwrap().version;
    assert_eq!(user_version(&path), latest);
    assert!(has_table(&path, "viewer"));
    assert_eq!(backups(&folder), [""; 0]);
}

#[test]
fn a_store_waits_a_moment_for_a_lock_that_is_letting_go() {
    let (path, _folder) = temp_database("letting-go");
    let first = open_with(&path, &[V1]).unwrap();
    let closing = thread::spawn(move || {
        thread::sleep(Duration::from_millis(200));
        first.close();
    });
    let started = Instant::now();

    let second = open_with(&path, &[V1]);

    let waited = started.elapsed();
    closing.join().unwrap();
    second.unwrap().close();
    assert!(waited >= Duration::from_millis(100), "{waited:?}");
}

#[test]
fn a_second_store_on_the_same_file_is_refused_and_leaves_it_alone() {
    let (path, folder) = temp_database("held");
    let first = open_with(&path, &[V1]).unwrap();

    let problem = open_with(&path, &[V1, V2]).err().unwrap();

    first.close();
    assert_eq!(problem.message, IN_USE);
    assert_eq!(user_version(&path), 1);
    assert_eq!(backups(&folder), [""; 0]);
    open_with(&path, &[V1, V2]).unwrap().close();
    assert_eq!(
        user_version(&path),
        2,
        "closing the first store lets go of the file"
    );
}

#[test]
fn the_folder_is_created_when_it_is_missing() {
    let (_, folder) = temp_database("missing-folder");
    let path = folder.join("below").join("tsugiki.db");
    Store::open(&path).unwrap().close();
    assert!(path.exists());
}

#[test]
fn the_database_runs_in_wal_mode() {
    let (path, _folder) = temp_database("wal");
    Store::open(&path).unwrap().close();

    let mode: String = Connection::open(&path)
        .unwrap()
        .pragma_query_value(None, "journal_mode", |row| row.get("journal_mode"))
        .unwrap();
    assert_eq!(mode, "wal");
}

#[test]
fn nobody_is_remembered_at_first() {
    let (path, _folder) = temp_database("first");
    let store = Store::open(&path).unwrap();
    assert_eq!(store.last_login().unwrap(), None);
    store.close();
}

#[test]
fn the_login_survives_a_restart_and_the_newest_one_wins() {
    let (path, _folder) = temp_database("restart");
    let store = Store::open(&path).unwrap();
    store.remember_login(&Login::new("octocat")).unwrap();
    store.remember_login(&Login::new("hubot")).unwrap();
    store.close();

    let store = Store::open(&path).unwrap();
    assert_eq!(store.last_login().unwrap(), Some(Login::new("hubot")));
    store.close();
}

#[test]
fn a_migration_reaches_the_file_while_the_store_is_still_open() {
    let (path, _folder) = temp_database("checkpoint");
    open_with(&path, &[V1]).unwrap().close();

    // A crash or a force-kill skips closing the store, so what the header says can't wait for `close`.
    let store = open_with(&path, &[V1, V2]).unwrap();
    assert_eq!(contents(&path), Contents::Database { version: 2 });

    store.close();
}

#[test]
fn a_new_database_reaches_the_file_while_the_store_is_still_open() {
    let (path, _folder) = temp_database("checkpoint-new");
    let store = open_with(&path, &[V1]).unwrap();
    assert_eq!(contents(&path), Contents::Database { version: 1 });
    store.close();
}

#[test]
fn a_folder_that_cant_be_created_is_an_error() {
    let (_, folder) = temp_database("blocked-folder");
    fs::write(folder.join("a-file"), "").unwrap();
    let path = folder.join("a-file").join("tsugiki.db");

    let problem = Store::open(&path).err().unwrap();

    assert_eq!(problem.kind, ErrorKind::Internal);
}

#[test]
fn a_panic_on_the_database_thread_comes_back_as_an_error() {
    let store = Store::open(Path::new(":memory:")).unwrap();

    let panicked = store.call(|_| panic!("a panic on the database thread"));
    let after = store.last_login();
    store.close();

    let stopped = Error::new(ErrorKind::Internal, STOPPED);
    assert_eq!(panicked.unwrap_err(), stopped);
    assert_eq!(after.unwrap_err(), stopped);
}

/// Tables that stay a few rows long, so reading all of them is fine. Any other table counts as large,
/// so a new one is checked until someone says otherwise. `json_each` reads the list of numbers a query was
/// handed, such as a page of the Inbox, and no table of the store.
const SMALL_TABLES: [&str; 2] = ["viewer", "json_each"];

/// The tables that `sql` reads end to end, other than `SMALL_TABLES`.
fn full_scans(connection: &Connection, sql: &str) -> Vec<String> {
    let mut plan = connection
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .unwrap();
    let mut rows = plan.raw_query();
    let mut scans = Vec::new();
    while let Some(row) = rows.next().unwrap() {
        let detail: String = row.get("detail").unwrap();
        // The store's only virtual table is `json_each`, whose scan reads the numbers a query lists.
        let table = (detail.strip_prefix("SCAN "))
            .filter(|_| !detail.contains("VIRTUAL TABLE"))
            .and_then(|rest| rest.split(' ').next());
        if let Some(table) = table.filter(|table| !SMALL_TABLES.contains(table)) {
            scans.push(table.to_owned());
        }
    }
    scans
}

/// Runs all Action history page queries so the query-plan check sees every SQL path (#1172).
fn read_action_history_pages(
    connection: &Connection,
    repository: &RepositoryName,
    history_id: crate::facts::activity::ActionHistoryId,
) {
    assert_eq!(
        action_history::read(connection, repository, ActionHistoryPage::Latest)
            .unwrap()
            .entries
            .len(),
        1
    );
    assert_eq!(
        action_history::read(
            connection,
            repository,
            ActionHistoryPage::Older { after: history_id },
        )
        .unwrap()
        .entries
        .len(),
        0
    );
    assert_eq!(
        action_history::read(
            connection,
            repository,
            ActionHistoryPage::Updates {
                after: history_id,
                ids: vec![history_id],
            },
        )
        .unwrap()
        .entries
        .len(),
        1
    );
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
/// Each statement the reads a screen waits on run, as SQLite traces them. One row in each table makes a
/// query inside a loop over rows run too. A query behind a condition these rows don't meet stays unseen.
fn view_statements(connection: &mut Connection) -> Vec<String> {
    let cpython = crate::testing::cpython();
    let viewer = Login::new("octocat");
    let saved_at = OffsetDateTime::UNIX_EPOCH;
    let pull_request = PullRequestFacts {
        totals: None,
        number: 1,
        title: "gh-1: Fix it".to_owned(),
        state: PrState::Open,
        is_draft: false,
        author: Some(Login::new("some-author")),
        target_branch: "main".to_owned(),
        ci: Some(CiState::Success),
        updated_at: saved_at,
        review_requests: vec![viewer.clone()],
        latest_reviews: vec![LatestReview {
            author: Login::new("some-reviewer"),
            state: ReviewState::Approved,
        }],
        assignees: vec![Login::new("some-assignee")],
        labels: vec![],
        closing_issues: vec![7],
        merge_commit: CommitSha::parse("0123abc"),
        base: None,
        head: CommitSha::parse("4567def"),
        mergeability: None,
        review_decision: None,
        off_default: Some(OffDefault {
            description: String::new(),
            cherry_picked_from: CommitSha::parse("0123abc").into_iter().collect(),
            committers: vec![Some(viewer.clone())],
        }),
    };
    let issue = IssueFacts {
        number: 1,
        title: "It broke".to_owned(),
        author: Some(Login::new("some-author")),
        assignees: vec![],
        labels: vec![],
        created_at: None,
        updated_at: saved_at,
        state: Some(IssueState::Open),
    };
    write_last_login(connection, &viewer).unwrap();
    pull_requests::save(connection, &cpython, &[pull_request], &[]).unwrap();
    issues::save(connection, &cpython, &[issue], &[]).unwrap();
    let query: FilterQuery = "is:open".to_owned().try_into().unwrap();
    let results = FilterResults {
        numbers: [1].into(),
        problem: Some(FilterProblem::Refused("It was cut off".to_owned())),
    };
    filters::save(connection, &cpython, &query, &results).unwrap();
    // With nothing kept, the read would stop before it asks for the comments.
    let content = IssueContent {
        id: None,
        body: String::new(),
        can_edit: false,
        body_html: "<p>It crashes</p>".to_owned(),
        comments: Vec::new(),
        earlier_comments: 0,
        events: Vec::new(),
        earlier_events: 0,
        opened_at: Some(saved_at),
    };
    let review = Review {
        id: Some(ReviewId::new(5_481_796_336)),
        author: Some(Login::new("some-reviewer")),
        state: ReviewState::Approved,
        commit: CommitSha::parse("0123abc"),
        submitted_at: saved_at,
        body_html: String::new(),
        hidden: None,
        threads: vec![ThreadLine {
            id: ThreadId::new("T1"),
            path: "Lib/ast.py".to_owned(),
            opening: Opening::Words {
                words: "Why?".to_owned(),
            },
            opening_comment: Some(ThreadComment {
                id: Some(ThreadCommentId::new(4_224_108_382)),
                comment: Comment {
                    author: None,
                    created_at: saved_at,
                    body_html: "<p>Why?</p>".to_owned(),
                    hidden: None,
                },
                submission: Submission::Submitted,
                body: String::new(),
                draft: None,
                posted: None,
                words: String::new(),
            }),
            replies: 0,
            resolution: Resolution::Open,
            anchor: Anchor::Current,
            action: None,
            permissions: ThreadPermissions::default(),
            subject: Subject::File,
            comments: vec![ThreadComment {
                id: Some(ThreadCommentId::new(4_224_108_382)),
                comment: Comment {
                    author: None,
                    created_at: saved_at,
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
        }],
    };
    // The user's draft, on a line, with the code it was written against.
    let drafted = ThreadLine {
        id: ThreadId::new("T2"),
        path: "Lib/ast.py".to_owned(),
        opening: Opening::Words {
            words: "A draft".to_owned(),
        },
        opening_comment: Some(ThreadComment {
            id: None,
            comment: Comment {
                author: Some(Login::new("the-user")),
                created_at: saved_at,
                body_html: "<p>A draft</p>".to_owned(),
                hidden: None,
            },
            submission: Submission::Pending,
            body: "A draft".to_owned(),
            draft: None,
            posted: None,
            words: String::new(),
        }),
        replies: 0,
        resolution: Resolution::Open,
        anchor: Anchor::Current,
        action: Some(ThreadAction::Resolve),
        permissions: ThreadPermissions::default(),
        subject: Subject::Line {
            side: Side::Right,
            line: Some(2),
            original: Some(2),
            start: None,
        },
        comments: vec![ThreadComment {
            id: None,
            comment: Comment {
                author: Some(Login::new("the-user")),
                created_at: saved_at,
                body_html: "<p>A draft</p>".to_owned(),
                hidden: None,
            },
            submission: Submission::Pending,
            body: "A draft".to_owned(),
            draft: None,
            posted: None,
            words: String::new(),
        }],
        hunk: DiffHunk::parse("@@ -1,2 +1,2 @@\n x\n+y"),
        line_check: None,
    };
    // The user's own Review, whose commit and the head the Stale review check compares.
    let mine = Review {
        id: None,
        author: Some(viewer.clone()),
        state: ReviewState::Commented,
        commit: CommitSha::parse("0123abc"),
        submitted_at: saved_at,
        body_html: "<p>Looks good</p>".to_owned(),
        hidden: None,
        threads: vec![],
    };
    let reviewed = PullRequestContent {
        conversation: content.clone(),
        reviews: vec![review, mine],
        earlier_reviews: 0,
        head: CommitSha::parse("0123abc"),
        pending: vec![drafted],
        pending_review_id: None,
    };
    let updated_at = OffsetDateTime::UNIX_EPOCH;
    let merge = crate::facts::pull_requests::MergeObservation {
        head: reviewed.head.clone(),
        ..Default::default()
    };
    let saved =
        pull_request_content::save(connection, &cpython, 1, (&reviewed, updated_at, &merge))
            .unwrap();
    // The list read the PR as late as the Conversation, so the head stays the list's.
    let head = crate::facts::pull_requests::PrHead {
        number: 1,
        commit: CommitSha::parse("4567def").unwrap(),
        target_branch: "main".to_owned(),
    };
    let kept = pull_request_content::ConversationSaved {
        head: pull_request_content::HeadKept::Had(head),
        reviewed_moved: true,
    };
    assert_eq!(saved, kept);
    let patched = ["0123abc", "4567def"].map(|commit| crate::facts::patch_ids::CommitPatches {
        of: crate::facts::patch_ids::PatchesOf {
            commit: CommitSha::parse(commit).unwrap(),
            target_branch: "main".to_owned(),
        },
        files: vec![crate::facts::patch_ids::FilePatch {
            path: "Lib/ast.py".to_owned(),
            verbatim: crate::facts::patch_ids::PatchId::parse(&"a".repeat(40)).unwrap(),
            loose: crate::facts::patch_ids::PatchId::parse(&"b".repeat(40)).unwrap(),
            generated: false,
        }],
    });
    patch_ids::save(connection, &cpython, &patched).unwrap();
    let history_id = {
        let tx = connection.transaction().unwrap();
        let id = action_history::record(
            &tx,
            &cpython,
            action_history::ActionEntry::Item(
                crate::facts::activity::ItemAction::Archive,
                ItemKey::Issue { number: 1 },
            ),
            saved_at,
        )
        .unwrap();
        tx.commit().unwrap();
        id
    };
    drop(
        unsent::save(
            connection,
            &UnsentKey::conversation(cpython.clone(), 1),
            Some("Unsent draft"),
            UnsentRevision::new(1),
            UnsentRevision::new(0),
        )
        .unwrap(),
    );
    unsent::save_pending_check(
        connection,
        &PendingCommentCheck {
            key: UnsentKey::conversation(cpython.clone(), 1),
            revision: UnsentRevision::new(1),
            subject: NodeId::new("I_1".to_owned()),
            account: Some(viewer.clone()),
            since: saved_at,
            sent_at: saved_at,
            body: "Unsent draft".to_owned(),
            close: None,
            target: crate::facts::unsent::PendingWriteTarget::Conversation,
        },
    )
    .unwrap();
    unsent::save_comment_close(
        connection,
        &crate::facts::unsent::PendingCommentClose {
            repository: cpython.clone(),
            number: 1,
            action: crate::facts::unsent::CloseAction::Completed,
            sent_at: saved_at,
            phase: crate::facts::unsent::PendingClosePhase::Ready,
        },
    )
    .unwrap();
    let recording = record_statements(connection);
    let read = read_work_facts(connection, &cpython).unwrap();
    assert_eq!(read.pull_requests.len(), 1);
    assert_eq!(read_titled(connection, &cpython).unwrap().len(), 2);
    read_action_history_pages(connection, &cpython, history_id);
    let snapshot = Snapshot {
        transaction: connection.transaction().unwrap(),
        repository: cpython.clone(),
    };
    let one = BTreeSet::from([1]);
    let conventions = crate::conventions::Conventions::Cpython;
    let linked = snapshot.pr_links(&one, conventions).unwrap();
    let fixing = snapshot.prs_fixing(&one, conventions).unwrap();
    // The PR's cherry-pick line names the commit it became, so it names itself.
    let naming = snapshot.prs_naming_origins(&one, conventions).unwrap();
    let open = snapshot.pull_requests_numbered(&one).unwrap();
    let named = snapshot.issue_places_numbered(&one).unwrap();
    let numbered = snapshot.issues_numbered(&one).unwrap();
    let since = Updates::Since(saved_at);
    let before = Updates::Before {
        before: saved_at + time::Duration::SECOND,
        at_least: 1,
    };
    let issues_since = snapshot.open_issue_places(since).unwrap();
    let issues_before = snapshot.open_issue_places(before).unwrap();
    let prs_since = snapshot.pull_requests_updated(since).unwrap();
    let prs_before = snapshot.pull_requests_updated(before).unwrap();
    drop(snapshot.activity_of(Some(&viewer), &one).unwrap());
    let reviews = snapshot.reviews_of(&open).unwrap();
    assert_eq!(snapshot.issue_content(1).unwrap(), Some(content));
    assert_eq!(snapshot.pull_request_content(1).unwrap(), Some(reviewed));
    assert!(
        snapshot
            .unsent_text(&UnsentPlace::Conversation { number: 1 })
            .unwrap()
            .is_some()
    );
    assert!(snapshot.pending_comment_close(1).unwrap().is_some());
    assert_eq!(snapshot.filter_results().unwrap().len(), 1);
    assert_eq!(snapshot.work_facts().unwrap().pull_requests.len(), 1);
    drop(snapshot);
    let found = [linked.len(), fixing.len(), naming.len(), open.len()];
    let updated = [prs_since.len(), prs_before.len()];
    let issues_found = [
        named.len(),
        numbered.len(),
        issues_since.len(),
        issues_before.len(),
    ];
    assert_eq!((found, updated, issues_found), ([1; 4], [1; 2], [1; 4]));
    assert!(reviews.reviewed.contains_key(&1), "{reviews:?}");
    recorded_statements(connection, recording)
}

#[test]
fn no_view_query_scans_a_large_table() {
    let mut connection = migrated();
    for sql in view_statements(&mut connection) {
        assert_eq!(full_scans(&connection, &sql), [""; 0], "{sql}");
    }
}

#[test]
fn the_plan_check_sees_each_table_a_view_reads() {
    let statements = view_statements(&mut migrated());
    let reads = |table: &str| {
        let from = format!("FROM {table}");
        statements.iter().any(|sql| sql.contains(&from))
    };
    let tables = [
        "viewer",
        "pull_requests",
        "review_requests",
        "latest_reviews",
        "assignees",
        "pull_request_labels",
        "closing_references",
        "cherry_picks",
        "committers",
        "issues",
        "issue_assignees",
        "issue_labels",
        "filter_matches",
        "filter_problems",
        "pr_reviews",
        "review_threads",
        "review_thread_comments",
        "marked_unseen",
        "patched_commits",
        "file_patch_ids",
        "pr_fixes",
        "pr_origins",
        "action_history",
    ];
    assert_eq!(tables.map(reads), [true; 23]);
}

#[test]
fn a_row_for_an_item_the_store_doesnt_hold_is_refused() {
    // Tsugiki's own saves write an item before its rows, so only SQL can write one without the other.
    let connection = migrated();
    let orphans = [
            "INSERT INTO review_requests VALUES ('python/cpython', 1, 'someone')",
            "INSERT INTO latest_reviews VALUES ('python/cpython', 1, 'someone', 'APPROVED')",
            "INSERT INTO assignees VALUES ('python/cpython', 1, 'someone')",
            "INSERT INTO closing_references VALUES ('python/cpython', 1, 7)",
            "INSERT INTO cherry_picks VALUES ('python/cpython', 1, '0123abc')",
            "INSERT INTO pr_fixes VALUES ('python/cpython', 1, 7, 'every')",
            "INSERT INTO pr_origins VALUES ('python/cpython', 1, 'cherry_pick', 9)",
            "INSERT INTO committers VALUES ('python/cpython', 1, 0, 'someone')",
            "INSERT INTO issue_assignees VALUES ('python/cpython', 7, 'someone')",
            "INSERT INTO issue_labels VALUES ('python/cpython', 7, 'type-bug')",
            "INSERT INTO pull_request_labels VALUES ('python/cpython', 1, 'skip news')",
            "INSERT INTO issue_comments VALUES ('python/cpython', 7, 0, 'someone', 0, '<p>Hi</p>', NULL, 1, NULL, '')",
            "INSERT INTO pr_reviews VALUES ('python/cpython', 1, 0, 'someone', 'APPROVED', NULL, 0, '', NULL, 1)",
            "INSERT INTO review_threads VALUES ('python/cpython', 1, 0, 0, 'T1', 'a.py', 1, 'RIGHT', 1, 'Hm', NULL, 0,
                                                'open', 'current', NULL, 0, 0, NULL, NULL, NULL)",
            "INSERT INTO review_thread_comments VALUES ('python/cpython', 1, 0, 0, 0, 'someone', 0, '<p>Hm</p>', NULL,
                                                        'submitted', 1, 'Hm', NULL, '', NULL)",
        ];
    let refused = orphans.map(|sql| {
        let refusal = connection.execute(sql, []).err();
        refusal.and_then(|error| error.sqlite_error().map(|failure| failure.extended_code))
    });
    assert_eq!(
        refused,
        [Some(rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY); 15]
    );
}

#[test]
fn a_store_with_nothing_to_migrate_enforces_foreign_keys() {
    let (path, _folder) = temp_database("keys-enforced");
    open_with(&path, &[V1]).unwrap().close();

    let store = open_with(&path, &[V1]).unwrap();
    let enforced: bool = store
        .call(|connection| {
            connection.pragma_query_value(None, "foreign_keys", |row| row.get("foreign_keys"))
        })
        .unwrap()
        .unwrap();
    store.close();
    assert!(enforced);
}

#[test]
fn the_plan_check_finds_a_full_scan_of_a_large_table() {
    let connection = Connection::open_in_memory().unwrap();
    connection
        .execute_batch(
            "CREATE TABLE issues (id INTEGER PRIMARY KEY, title TEXT, author TEXT);
                 CREATE INDEX issues_by_author ON issues (author);
                 CREATE TABLE viewer (id INTEGER PRIMARY KEY, login TEXT);",
        )
        .unwrap();

    let no_index = "SELECT title FROM issues WHERE title = :title";
    let whole_index = "SELECT author FROM issues";
    assert_eq!(full_scans(&connection, no_index), ["issues"]);
    assert_eq!(full_scans(&connection, whole_index), ["issues"]);

    let by_key = "SELECT title FROM issues WHERE id = :id";
    let by_index = "SELECT title FROM issues WHERE author = :author";
    let small = "SELECT login FROM viewer";
    assert_eq!(full_scans(&connection, by_key), [""; 0]);
    assert_eq!(full_scans(&connection, by_index), [""; 0]);
    assert_eq!(full_scans(&connection, small), [""; 0]);
}

#[test]
fn a_placeholder_fill_saves_both_kinds_and_skips_the_numbers_the_store_holds() {
    let (path, _folder) = temp_database("placeholder-fill");
    let store = Store::open(&path).unwrap();
    let repository = cpython();
    store
        .save_issues(&repository, vec![issue_facts(7)])
        .unwrap();

    assert_eq!(
        store.numbers_lacking(&repository, &[7, 8, 9]).unwrap(),
        [8, 9],
        "the store holds 7, so a fill asks GitHub for the rest alone"
    );

    let issue = issue_facts(8);
    let issue_activity = ItemActivity {
        number: 8,
        events: vec![],
    };
    let pull_request = pr_facts(9);
    let pull_request_activity = ItemActivity {
        number: 9,
        events: vec![],
    };
    store
        .save_fetched_items(
            &repository,
            (vec![issue], vec![issue_activity]),
            vec![(pull_request, pull_request_activity)],
        )
        .unwrap();

    assert_eq!(
        store
            .numbers_lacking(&repository, &[7, 8, 9])
            .unwrap()
            .len(),
        0
    );
    let facts = store.work_facts(&repository).unwrap();
    assert!(facts.issues.iter().any(|issue| issue.number == 8));
    assert!(facts.pull_requests.iter().any(|pr| pr.number == 9));
    store.close();
}

#[test]
fn a_placeholder_pr_updated_since_the_last_sync_may_have_opened() {
    let (path, _folder) = temp_database("placeholder-opened");
    let store = Store::open(&path).unwrap();
    let repository = cpython();
    let now = OffsetDateTime::now_utc();
    store
        .save_sync_state(
            &repository,
            SyncState {
                started_at: now - time::Duration::hours(1),
                finished_at: now - time::Duration::hours(1),
                check: ChangeCheck::Skipped,
                refresh_under_way: false,
            },
        )
        .unwrap();
    let mut facts = pr_facts(9);
    facts.updated_at = now;

    store
        .save_fetched_items(
            &repository,
            (vec![], vec![]),
            vec![(
                facts,
                ItemActivity {
                    number: 9,
                    events: vec![],
                },
            )],
        )
        .unwrap();

    assert!(
        store
            .work_facts(&repository)
            .unwrap()
            .pull_requests
            .iter()
            .any(|pr| pr.number == 9)
    );
    store.close();
}

#[test]
fn pull_request_head_falls_back_to_its_conversation_head() {
    let (path, _folder) = temp_database("head-fallback");
    let (to_open, reader) = reader();
    let store = Store::open(&path).unwrap();
    let open = to_open.open(&path).unwrap();
    let repository = cpython();
    let content = PullRequestContent {
        conversation: IssueContent {
            id: Some(NodeId::new("PR_8".to_owned())),
            ..empty_conversation()
        },
        reviews: Vec::new(),
        earlier_reviews: 0,
        head: Some(sha_of('a')),
        pending: Vec::new(),
        pending_review_id: None,
    };
    store
        .save_pull_request_content(&repository, 8, (content, OffsetDateTime::UNIX_EPOCH))
        .unwrap();
    let facts = PullRequestFacts {
        head: None,
        target_branch: "main".to_owned(),
        ..pr_facts(8)
    };
    store.save_pull_requests(&repository, vec![facts]).unwrap();

    let stored = reader.pull_request_head(&repository, 8).unwrap().unwrap();

    assert_eq!(stored.head, Some(sha_of('a')));
    assert_eq!(stored.target_branch.as_deref(), Some("main"));
    open.close();
    store.close();
}

#[test]
fn a_store_handle_reports_a_closed_store() {
    let (path, _folder) = temp_database("handle-closed");
    let store = Store::open(&path).unwrap();
    let handle = store.handle();
    store.close();

    let problem = handle
        .set_review_line_check((&cpython(), 8), &ThreadId::new("PRRT_1"), None)
        .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Internal);
}
