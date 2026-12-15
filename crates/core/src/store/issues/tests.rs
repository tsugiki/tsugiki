use super::super::testing::{OpenStore, database_before, temp_database};
use super::super::*;
use crate::conventions::Conventions;
use crate::facts::issues::IssueState;
use crate::facts::labels::Label;
use crate::login::Login;
use crate::testing::{cpython, issue_facts, pr_facts};
use time::OffsetDateTime;

fn issue(number: u32) -> IssueFacts {
    IssueFacts {
        author: Some(Login::new("some-author")),
        updated_at: OffsetDateTime::from_unix_timestamp(7).unwrap(),
        ..issue_facts(number)
    }
}

/// The Issues `saves` leave in the store, as the reader sees them for `repository`.
fn saved(
    name: &str,
    repository: &RepositoryName,
    saves: Vec<(RepositoryName, Vec<IssueFacts>)>,
) -> Vec<IssueFacts> {
    let db = OpenStore::new(name);
    for (repository, issues) in saves {
        db.store.save_issues(&repository, issues).unwrap();
    }
    let read = db.reader.work_facts(repository).unwrap();
    db.close();
    read.issues
}

#[test]
fn what_the_writer_saves_the_reader_reads_in_order() {
    let read = saved(
        "issues-roundtrip",
        &cpython(),
        vec![(cpython(), vec![issue(2), issue(1)])],
    );
    assert_eq!(read, [issue(1), issue(2)]);
}

#[test]
fn an_issue_with_no_author_reads_back_the_same() {
    let sparse = IssueFacts {
        author: None,
        ..issue(1)
    };
    let read = saved(
        "issues-sparse",
        &cpython(),
        vec![(cpython(), vec![sparse.clone()])],
    );
    assert_eq!(read, [sparse]);
}

#[test]
fn each_state_reads_back_the_same() {
    let states = [
        IssueState::Open,
        IssueState::Closed,
        IssueState::NotPlanned,
        IssueState::Duplicate,
    ];
    let issues: Vec<IssueFacts> = states
        .into_iter()
        .zip(1..)
        .map(|(state, number)| IssueFacts {
            state: Some(state),
            ..issue(number)
        })
        .collect();
    let read = saved(
        "issues-states",
        &cpython(),
        vec![(cpython(), issues.clone())],
    );
    assert_eq!(read, issues);
}

fn labelled(number: u32, names: &[&str]) -> IssueFacts {
    IssueFacts {
        labels: names.iter().map(|name| Label::new(name)).collect(),
        ..issue(number)
    }
}

#[test]
fn an_issue_keeps_its_labels_and_a_save_replaces_them() {
    let read = saved(
        "issues-labels",
        &cpython(),
        vec![
            (
                cpython(),
                vec![
                    labelled(1, &["3.14", "type-bug"]),
                    labelled(2, &["awaiting", "Docs"]),
                ],
            ),
            (cpython(), vec![labelled(1, &["3.14", "type-feature"])]),
        ],
    );
    let names = |issue: &IssueFacts| -> Vec<String> {
        issue
            .labels
            .iter()
            .map(|label| label.as_str().to_owned())
            .collect()
    };
    assert_eq!(
        read.iter().map(names).collect::<Vec<_>>(),
        [vec!["3.14", "type-feature"], vec!["awaiting", "Docs"]]
    );
}

#[test]
fn an_issue_stored_before_tsugiki_kept_labels_has_none_after_the_migration() {
    let (path, _folder) = database_before(
        "issues-before-labels",
        super::LABELS,
        "INSERT INTO issues (repository, number, title, author, updated_at, state)
         VALUES ('python/cpython', 1, 'Issue 1', 'some-author', 7, 'OPEN')",
    );

    let store = Store::open(&path).unwrap();
    let read = store.issues(&cpython()).unwrap();
    store.close();
    assert_eq!(read, [issue(1)]);
}

#[test]
fn an_issue_saved_before_tsugiki_kept_states_has_none() {
    let (path, _folder) = temp_database("issues-no-state");
    let store = Store::open(&path).unwrap();
    let closed = IssueFacts {
        state: Some(IssueState::Closed),
        ..issue(1)
    };
    store.save_issues(&cpython(), vec![closed]).unwrap();
    store.close();
    // Only SQL can leave the column empty, as the migration leaves the rows saved before it.
    let emptied = Connection::open(&path)
        .unwrap()
        .execute("UPDATE issues SET state = NULL", [])
        .unwrap();
    assert_eq!(emptied, 1);

    let store = Store::open(&path).unwrap();
    let read = store.issues(&cpython()).unwrap();
    store.close();
    let unknown = IssueFacts {
        state: None,
        ..issue(1)
    };
    assert_eq!(read, [unknown]);
}

#[test]
fn saving_an_issue_again_replaces_what_was_known() {
    let changed = IssueFacts {
        title: "A better title".to_owned(),
        author: None,
        assignees: vec![],
        updated_at: OffsetDateTime::from_unix_timestamp(8).unwrap(),
        ..issue(1)
    };
    let read = saved(
        "issues-replace",
        &cpython(),
        vec![
            (cpython(), vec![issue(1)]),
            (cpython(), vec![changed.clone()]),
        ],
    );
    assert_eq!(read, [changed]);
}

#[test]
fn repositories_keep_apart_and_their_names_ignore_case() {
    let peps = RepositoryName::parse("python/peps").unwrap();
    let shouting = RepositoryName::parse("Python/CPython").unwrap();
    let read = saved(
        "issues-repositories",
        &shouting,
        vec![(cpython(), vec![issue(1)]), (peps, vec![issue(2)])],
    );
    assert_eq!(read, [issue(1)]);
}

#[test]
fn a_save_that_fails_says_so() {
    let refused = Store::stopped()
        .save_issues(&cpython(), vec![issue(1)])
        .unwrap_err();
    assert_eq!(refused.kind, ErrorKind::Internal);
}

#[test]
fn a_time_tsugiki_cant_understand_is_a_read_error() {
    let (path, _folder) = temp_database("issues-bad-time");
    let store = Store::open(&path).unwrap();
    let (to_open, reader) = reader();
    let open = to_open.open(&path).unwrap();
    store.save_issues(&cpython(), vec![issue(1)]).unwrap();
    store
        .call(|connection| {
            (connection.execute("UPDATE issues SET updated_at = 9223372036854775807", [])).map(drop)
        })
        .unwrap()
        .unwrap();

    let refused = reader.work_facts(&cpython()).unwrap_err();
    open.close();
    store.close();

    assert_eq!(refused, Error::new(ErrorKind::Internal, CANT_READ));
}

#[test]
fn a_named_number_lacks_until_the_store_holds_it_as_an_issue_a_pr_or_one_with_no_issue() {
    let db = OpenStore::new("issues-lacking");
    let naming = PullRequestFacts {
        closing_issues: vec![1, 2, 3, 4, 5],
        ..pr_facts(9)
    };
    db.store
        .save_pull_requests(&cpython(), vec![naming, pr_facts(2)])
        .unwrap();
    db.store.save_issues(&cpython(), vec![issue(1)]).unwrap();
    let before = db
        .store
        .named_issues_lacking(&cpython(), Conventions::Cpython)
        .unwrap();

    let found = (vec![issue(3)], Vec::new());
    db.store
        .save_issues_and_issueless(&cpython(), found, vec![4])
        .unwrap();

    let after = db
        .store
        .named_issues_lacking(&cpython(), Conventions::Cpython)
        .unwrap();
    let issues: Vec<u32> = (db.reader.work_facts(&cpython()).unwrap().issues.iter())
        .map(|issue| issue.number)
        .collect();
    db.close();
    assert_eq!(before, BTreeSet::from([3, 4, 5]));
    assert_eq!(after, BTreeSet::from([5]));
    assert_eq!(issues, [1, 3]);
}

#[test]
fn a_number_only_another_conventions_reads_in_a_title_isnt_lacking() {
    let db = OpenStore::new("issues-lacking-conventions");
    let titled = PullRequestFacts {
        title: "gh-12: Fix it".to_owned(),
        closing_issues: vec![7],
        ..pr_facts(9)
    };
    db.store
        .save_pull_requests(&cpython(), vec![titled])
        .unwrap();

    let under_github = db
        .store
        .named_issues_lacking(&cpython(), Conventions::Github)
        .unwrap();
    let under_cpython = db
        .store
        .named_issues_lacking(&cpython(), Conventions::Cpython)
        .unwrap();
    db.close();
    assert_eq!(under_github, BTreeSet::from([7]));
    assert_eq!(under_cpython, BTreeSet::from([7, 12]));
}

#[test]
fn created_at_survives_reload_and_existing_rows_without_it_remain_readable() {
    let created = OffsetDateTime::from_unix_timestamp(100).unwrap();
    let updated = OffsetDateTime::from_unix_timestamp(200).unwrap();
    let (path, _folder) = database_before(
        "issues-created-at",
        super::CREATED_AT,
        "INSERT INTO issues (repository, number, title, author, updated_at, state)
         VALUES ('python/cpython', 1, 'Issue 1', 'some-author', 7, 'OPEN')",
    );

    let store = Store::open(&path).unwrap();
    let migrated = store.issues(&cpython()).unwrap();
    assert_eq!(migrated, [issue(1)]);
    assert_eq!(migrated[0].created_at, None);

    let fresh = IssueFacts {
        created_at: Some(created),
        updated_at: updated,
        ..issue(2)
    };
    let backfilled = IssueFacts {
        created_at: Some(created),
        updated_at: updated,
        ..issue(1)
    };
    store
        .save_issues(&cpython(), vec![backfilled.clone(), fresh.clone()])
        .unwrap();
    // A later save without creation time keeps the stored creation time.
    let without_created = IssueFacts {
        created_at: None,
        ..fresh.clone()
    };
    store
        .save_issues(&cpython(), vec![without_created])
        .unwrap();
    store.close();

    let reopened = Store::open(&path).unwrap();
    let reloaded = reopened.issues(&cpython()).unwrap();
    reopened.close();
    assert_eq!(reloaded, [backfilled, fresh]);
}
