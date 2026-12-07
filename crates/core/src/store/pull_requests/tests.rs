use super::super::testing::{OpenStore, database_before, temp_database};
use super::super::*;
use crate::error::ErrorKind;
use crate::facts::labels::Label;
use crate::facts::pull_requests::{CiState, LatestReview, OffDefault, PrState, ReviewState};
use crate::repository::RepositoryName;
use crate::testing::{cpython, sha};
use std::fs;
use time::OffsetDateTime;

fn facts(number: u32) -> PullRequestFacts {
    PullRequestFacts {
        number,
        title: format!("gh-{number}: Fix it"),
        state: PrState::Open,
        is_draft: false,
        author: Some(Login::new("some-author")),
        target_branch: "main".to_owned(),
        ci: Some(CiState::Success),
        updated_at: OffsetDateTime::from_unix_timestamp(1).unwrap(),
        review_requests: vec![Login::new("Octocat")],
        latest_reviews: vec![LatestReview {
            author: Login::new("some-reviewer"),
            state: ReviewState::Approved,
        }],
        assignees: vec![Login::new("some-assignee")],
        labels: vec![Label::new("awaiting review"), Label::new("skip news")],
        closing_issues: vec![7, 8],
        merge_commit: None,
        base: Some(sha("4567abcd")),
        head: Some(sha("89abcdef")),
        mergeability: None,
        off_default: Some(OffDefault::described("Fixes #9")),
    }
}

fn at(seconds: i64, facts: PullRequestFacts) -> PullRequestFacts {
    PullRequestFacts {
        updated_at: OffsetDateTime::from_unix_timestamp(seconds).unwrap(),
        ..facts
    }
}

fn numbers(reader: &StoreReader, repository: &RepositoryName) -> Vec<u32> {
    let facts = reader.work_facts(repository).unwrap();
    facts.pull_requests.iter().map(|pr| pr.number).collect()
}

#[test]
fn what_the_writer_saves_the_reader_reads() {
    let db = OpenStore::new("pr-roundtrip");
    db.store.remember_login(&Login::new("Octocat")).unwrap();

    db.store
        .save_pull_requests(&cpython(), vec![at(1, facts(1))])
        .unwrap();
    let read = db.reader.work_facts(&cpython()).unwrap();
    db.close();

    assert_eq!(read.viewer, Some(Login::new("octocat")));
    assert_eq!(read.pull_requests, [facts(1)]);
}

#[test]
fn a_pr_with_nothing_optional_reads_back_the_same() {
    let db = OpenStore::new("pr-sparse");
    let sparse = PullRequestFacts {
        author: None,
        ci: None,
        is_draft: true,
        review_requests: vec![],
        latest_reviews: vec![],
        assignees: vec![],
        closing_issues: vec![],
        merge_commit: None,
        base: None,
        head: None,
        off_default: None,
        ..facts(2)
    };

    db.store
        .save_pull_requests(&cpython(), vec![at(1, sparse.clone())])
        .unwrap();
    let read = db.reader.work_facts(&cpython()).unwrap();
    db.close();

    assert_eq!(read.pull_requests, [sparse]);
}

#[test]
fn a_backports_facts_read_back_the_same() {
    let db = OpenStore::new("pr-backport");
    let backport = PullRequestFacts {
        off_default: Some(OffDefault {
            description: "(cherry picked from commit 0123abc)".to_owned(),
            cherry_picked_from: vec![sha("0123abc")],
            committers: vec![Some(Login::new("miss-islington")), None],
        }),
        ..facts(5)
    };
    // A merged PR's Review requests aren't read back, so this one has none.
    let origin = PullRequestFacts {
        state: PrState::Merged,
        merge_commit: Some(sha("0123abcdef")),
        base: None,
        head: None,
        off_default: None,
        review_requests: vec![],
        ..facts(6)
    };

    db.store
        .save_pull_requests(
            &cpython(),
            vec![at(2, backport.clone()), at(1, origin.clone())],
        )
        .unwrap();
    let read = db.reader.work_facts(&cpython()).unwrap();
    db.close();

    assert_eq!(read.pull_requests, [at(2, backport), at(1, origin)]);
}

#[test]
fn saving_a_backport_again_replaces_its_commits() {
    let db = OpenStore::new("pr-backport-again");
    let first = PullRequestFacts {
        off_default: Some(OffDefault {
            description: String::new(),
            cherry_picked_from: vec![sha("0123abc")],
            committers: vec![Some(Login::new("miss-islington")), None],
        }),
        ..facts(5)
    };
    let again = PullRequestFacts {
        off_default: Some(OffDefault {
            description: String::new(),
            cherry_picked_from: vec![],
            committers: vec![Some(Login::new("some-author"))],
        }),
        ..first.clone()
    };

    db.store
        .save_pull_requests(&cpython(), vec![first])
        .unwrap();
    db.store
        .save_pull_requests(&cpython(), vec![again.clone()])
        .unwrap();
    let read = db.reader.work_facts(&cpython()).unwrap();
    db.close();

    assert_eq!(read.pull_requests, [again]);
}

#[test]
fn merged_and_closed_prs_are_frozen_and_open_ones_are_not() {
    let db = OpenStore::new("pr-frozen");
    let in_state = |number, state| PullRequestFacts {
        state,
        ..facts(number)
    };
    let merged = |number| PullRequestFacts {
        merge_commit: Some(sha("0123abc")),
        base: None,
        head: None,
        ..in_state(number, PrState::Merged)
    };
    db.store
        .save_pull_requests(
            &cpython(),
            vec![
                in_state(1, PrState::Open),
                merged(2),
                in_state(3, PrState::Closed),
                // An earlier Tsugiki kept no merge commit, so this one has more to bring.
                in_state(5, PrState::Merged),
            ],
        )
        .unwrap();
    let elsewhere = RepositoryName::parse("some-maintainer/gcmon").unwrap();
    db.store
        .save_pull_requests(&elsewhere, vec![merged(4)])
        .unwrap();

    let frozen = db.store.frozen_pull_requests(&cpython()).unwrap();
    db.close();

    let mut numbers: Vec<u32> = frozen.iter().map(|pr| pr.number).collect();
    numbers.sort_unstable();
    assert_eq!(numbers, [2, 3]);
}

#[test]
fn saving_a_pr_again_replaces_what_was_known() {
    let db = OpenStore::new("pr-replace");
    db.store
        .save_pull_requests(&cpython(), vec![at(1, facts(1))])
        .unwrap();
    let changed = PullRequestFacts {
        title: "gh-1: Fix it better".to_owned(),
        review_requests: vec![],
        latest_reviews: vec![],
        assignees: vec![],
        labels: vec![Label::new("awaiting merge")],
        closing_issues: vec![],
        merge_commit: None,
        base: None,
        head: Some(sha("fedcba98")),
        off_default: None,
        ..at(2, facts(1))
    };

    db.store
        .save_pull_requests(&cpython(), vec![changed.clone()])
        .unwrap();
    let read = db.reader.work_facts(&cpython()).unwrap();
    db.close();

    assert_eq!(read.pull_requests, [changed]);
}

#[test]
fn a_list_read_older_than_the_row_leaves_it_as_it_is() {
    let db = OpenStore::new("pr-older-read");
    let newer = at(20, facts(1));
    db.store
        .save_pull_requests(&cpython(), vec![newer.clone()])
        .unwrap();
    let older = PullRequestFacts {
        title: "gh-1: Fix it badly".to_owned(),
        ci: Some(CiState::Failure),
        labels: vec![],
        head: Some(sha("01234567")),
        ..at(10, facts(1))
    };

    db.store
        .save_pull_requests(&cpython(), vec![older])
        .unwrap();
    let read = db.store.pull_requests(&cpython()).unwrap();
    db.close();

    assert_eq!(read, [newer]);
}

#[test]
fn a_read_as_old_as_the_row_replaces_its_facts_and_leaves_its_head() {
    let db = OpenStore::new("pr-tied-read");
    let kept = at(20, facts(1));
    db.store
        .save_pull_requests(&cpython(), vec![kept.clone()])
        .unwrap();
    // A probe reads CI while `updatedAt` stays.
    let tied = PullRequestFacts {
        ci: Some(CiState::Failure),
        head: Some(sha("01234567")),
        ..kept.clone()
    };

    db.store.save_pull_requests(&cpython(), vec![tied]).unwrap();
    let read = db.store.pull_requests(&cpython()).unwrap();
    db.close();

    let probed = PullRequestFacts {
        ci: Some(CiState::Failure),
        ..kept
    };
    assert_eq!(read, [probed]);
}

#[test]
fn a_head_kept_before_the_migration_counts_from_the_prs_update() {
    let (path, _folder) = database_before(
        "pr-before-head-at",
        super::HEAD_AT,
        "INSERT INTO pull_requests (repository, number, title, state, is_draft, author, target_branch, ci,
                                    updated_at, head)
         VALUES ('python/cpython', 1, 'gh-1: Fix it', 'OPEN', 0, 'some-author', 'main', NULL, 20,
                 '89abcdef')",
    );
    let store = Store::open(&path).unwrap();
    let read_at = |seconds| PullRequestFacts {
        head: Some(sha("01234567")),
        ..at(seconds, facts(1))
    };
    let head = || store.pull_requests(&cpython()).unwrap()[0].head.clone();

    store
        .save_pull_requests(&cpython(), vec![read_at(20)])
        .unwrap();
    let tied = head();
    store
        .save_pull_requests(&cpython(), vec![read_at(21)])
        .unwrap();
    let later = head();
    store.close();

    assert_eq!(tied, Some(sha("89abcdef")));
    assert_eq!(later, Some(sha("01234567")));
}

#[test]
fn a_pr_stored_before_tsugiki_kept_labels_has_none_after_the_migration() {
    let (path, _folder) = database_before(
        "pr-before-labels",
        super::LABELS,
        "INSERT INTO pull_requests (repository, number, title, state, is_draft, author, target_branch, ci,
                                    updated_at)
         VALUES ('python/cpython', 1, 'gh-1: Fix it', 'OPEN', 0, 'some-author', 'main', NULL, 1)",
    );

    let store = Store::open(&path).unwrap();
    let read = store.pull_requests(&cpython()).unwrap();
    store.close();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].labels, []);
}

#[test]
fn every_pr_is_read_whatever_its_state_and_the_latest_update_comes_first() {
    let db = OpenStore::new("pr-order");
    let merged = PullRequestFacts {
        state: PrState::Merged,
        ..facts(3)
    };
    db.store
        .save_pull_requests(
            &cpython(),
            vec![
                at(10, facts(1)),
                at(30, facts(2)),
                at(99, merged),
                at(20, facts(4)),
            ],
        )
        .unwrap();

    let found = numbers(&db.reader, &cpython());
    db.close();

    assert_eq!(found, [3, 2, 4, 1]);
}

#[test]
fn repositories_keep_apart_and_their_names_ignore_case() {
    let db = OpenStore::new("pr-repositories");
    let peps = RepositoryName::parse("python/peps").unwrap();
    let shouting = RepositoryName::parse("Python/CPython").unwrap();
    db.store
        .save_pull_requests(&cpython(), vec![at(1, facts(1))])
        .unwrap();
    db.store
        .save_pull_requests(&peps, vec![at(1, facts(2))])
        .unwrap();

    let found = numbers(&db.reader, &shouting);
    db.close();

    assert_eq!(found, [1]);
}

#[test]
fn a_merged_or_closed_pr_keeps_its_review_requests_and_a_read_skips_them() {
    let db = OpenStore::new("pr-requests");
    let in_state = |number, state| PullRequestFacts {
        state,
        ..facts(number)
    };
    db.store
        .save_pull_requests(
            &cpython(),
            vec![
                in_state(1, PrState::Open),
                in_state(2, PrState::Merged),
                in_state(3, PrState::Closed),
            ],
        )
        .unwrap();

    let read = db.reader.work_facts(&cpython()).unwrap();
    let stored = count(&db.store, "SELECT count(*) AS found FROM review_requests");
    db.close();

    let requests: Vec<(u32, usize)> = read
        .pull_requests
        .iter()
        .map(|pr| (pr.number, pr.review_requests.len()))
        .collect();
    assert_eq!(requests, [(3, 0), (2, 0), (1, 1)]);
    assert_eq!(stored, 3);
    // The rest of a merged or closed PR still reads back, for the Issue view and for attention.
    assert!(
        read.pull_requests
            .iter()
            .all(|pr| pr.latest_reviews.len() == 1)
    );
    assert!(read.pull_requests.iter().all(|pr| pr.assignees.len() == 1));
}

/// The rows of a query that counts them as `found`, on the writer's connection.
fn count(store: &Store, query: &'static str) -> u32 {
    store
        .call(move |connection| connection.query_row(query, [], |row| row.get("found")))
        .unwrap()
        .unwrap()
}

#[test]
fn a_saved_pr_holds_the_same_text_in_the_same_columns() {
    let db = OpenStore::new("pr-columns");

    db.store
        .save_pull_requests(&cpython(), vec![at(7, facts(1))])
        .unwrap();
    let found = [
            count(
                &db.store,
                "SELECT count(*) AS found FROM pull_requests
                 WHERE repository = 'python/cpython' COLLATE BINARY AND number = 1
                   AND title = 'gh-1: Fix it' AND state = 'OPEN' AND is_draft = 0
                   AND author = 'some-author' AND target_branch = 'main' AND ci = 'SUCCESS'
                   AND updated_at = 7 AND off_default_description = 'Fixes #9'",
            ),
            count(
                &db.store,
                "SELECT count(*) AS found FROM review_requests
                 WHERE repository = 'python/cpython' COLLATE BINARY AND number = 1
                   AND login = 'Octocat' COLLATE BINARY",
            ),
            count(
                &db.store,
                "SELECT count(*) AS found FROM latest_reviews
                 WHERE repository = 'python/cpython' COLLATE BINARY AND number = 1
                   AND login = 'some-reviewer' COLLATE BINARY AND state = 'APPROVED'",
            ),
            count(
                &db.store,
                "SELECT count(*) AS found FROM assignees
                 WHERE repository = 'python/cpython' COLLATE BINARY AND number = 1
                   AND login = 'some-assignee' COLLATE BINARY",
            ),
            count(
                &db.store,
                "SELECT count(*) AS found FROM closing_references
                 WHERE repository = 'python/cpython' COLLATE BINARY AND number = 1 AND issue IN (7, 8)",
            ),
        ];
    db.close();

    assert_eq!(found, [1, 1, 1, 1, 2]);
}

#[test]
fn a_row_an_earlier_tsugiki_wrote_reads_back() {
    let db = OpenStore::new("pr-earlier");
    db.store
            .call(|connection| {
                connection.execute_batch(
                    "INSERT INTO pull_requests
                         (repository, number, title, state, is_draft, author, target_branch, ci, updated_at)
                     VALUES ('python/cpython', 1, 'gh-1: Fix it', 'OPEN', 0, 'some-author', 'main', 'SUCCESS',
                             7);
                     INSERT INTO review_requests VALUES ('python/cpython', 1, 'Octocat');
                     INSERT INTO latest_reviews VALUES ('python/cpython', 1, 'some-reviewer', 'APPROVED');
                     INSERT INTO assignees VALUES ('python/cpython', 1, 'some-assignee');",
                )
            })
            .unwrap()
            .unwrap();

    let read = db.reader.work_facts(&cpython()).unwrap();
    db.close();

    let earlier = PullRequestFacts {
        labels: vec![],
        closing_issues: vec![],
        merge_commit: None,
        base: None,
        head: None,
        off_default: None,
        ..at(7, facts(1))
    };
    assert_eq!(read.pull_requests, [earlier]);
}

#[test]
fn logins_keep_githubs_casing_and_the_database_ignores_case() {
    let db = OpenStore::new("pr-casing");
    db.store.remember_login(&Login::new("OctoCat")).unwrap();
    let twice = PullRequestFacts {
        review_requests: vec![Login::new("Some-Reviewer"), Login::new("some-reviewer")],
        ..facts(1)
    };

    db.store
        .save_pull_requests(&cpython(), vec![at(1, twice)])
        .unwrap();
    let read = db.reader.work_facts(&cpython()).unwrap();
    let viewer = db.store.last_login().unwrap().unwrap();
    db.close();

    let requested: Vec<_> = read
        .pull_requests
        .iter()
        .flat_map(|pr| &pr.review_requests)
        .map(Login::as_str)
        .collect();
    assert_eq!(requested, ["Some-Reviewer"]);
    assert_eq!(viewer.as_str(), "OctoCat");
}

#[test]
fn a_reader_doesnt_wait_for_a_write_in_progress() {
    let db = OpenStore::new("pr-no-wait");
    db.store
        .save_pull_requests(&cpython(), vec![at(1, facts(1))])
        .unwrap();
    let (started, writing) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let job: Job = Box::new(move |connection| {
        let transaction = connection.transaction().unwrap();
        let unfinished = PullRequestFacts {
            title: "unfinished".to_owned(),
            ..facts(1)
        };
        let none = BTreeMap::new();
        let saving = (std::slice::from_ref(&unfinished), &none, FirstSave::Loaded);
        super::save_in(&transaction, &cpython(), saving, &[]).unwrap();
        started.send(()).unwrap();
        released.recv().unwrap();
        transaction.commit().unwrap();
    });
    db.store.jobs.send(job).unwrap();
    writing.recv().unwrap();

    let read = db.reader.work_facts(&cpython());
    release.send(()).unwrap();
    db.close();

    assert_eq!(read.unwrap().pull_requests, [facts(1)]);
}

#[test]
fn a_reader_cant_write() {
    let db = OpenStore::new("pr-read-only");

    let written = db
        .reader
        .call(|connection| write_last_login(connection, &Login::new("octocat")))
        .unwrap();
    db.close();

    assert!(written.is_err());
}

#[test]
fn a_question_asked_before_the_database_opens_waits_for_it() {
    let (path, _folder) = temp_database("pr-early");
    let (to_open, reader) = reader();
    let name = cpython();
    let asked = thread::spawn(move || reader.work_facts(&name));

    let store = Store::open(&path).unwrap();
    let open = to_open.open(&path).unwrap();
    let read = asked.join().unwrap();
    open.close();
    store.close();

    assert_eq!(read.unwrap().pull_requests, []);
}

#[test]
fn a_database_that_never_opens_is_an_answer_too() {
    let (to_open, reader) = reader();

    drop(to_open);

    let refused = reader.work_facts(&cpython()).unwrap_err();
    assert_eq!(refused, Error::new(ErrorKind::Internal, STOPPED));
}

#[test]
fn a_reader_with_no_file_to_read_says_so() {
    let (path, _folder) = temp_database("pr-no-file");
    let (to_open, _reader) = reader();

    let refused = to_open.open(&path).err().unwrap();

    assert_eq!(refused, Error::new(ErrorKind::Internal, CANT_OPEN));
}

#[test]
fn closing_both_connections_leaves_only_the_database() {
    let db = OpenStore::new("pr-close");
    db.store
        .save_pull_requests(&cpython(), vec![at(1, facts(1))])
        .unwrap();

    db.open.close();
    let refused = db.reader.work_facts(&cpython()).unwrap_err();
    db.store.close();
    let mut left: Vec<_> = fs::read_dir(db.path.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    left.sort();

    assert_eq!(refused, Error::new(ErrorKind::Internal, STOPPED));
    assert_eq!(left, ["tsugiki.db", "tsugiki.db.lock"]);
}

#[test]
fn a_row_tsugiki_cant_understand_is_a_read_error() {
    let db = OpenStore::new("pr-bad-row");
    db.store
        .save_pull_requests(&cpython(), vec![at(1, facts(1))])
        .unwrap();
    db.store
        .call(|connection| {
            (connection.execute("UPDATE pull_requests SET ci = 'SOMETHING NEW'", [])).map(drop)
        })
        .unwrap()
        .unwrap();

    let refused = db.reader.work_facts(&cpython()).unwrap_err();
    db.close();

    assert_eq!(refused, Error::new(ErrorKind::Internal, CANT_READ));
}

#[test]
fn a_save_that_fails_says_so_and_keeps_nothing_of_the_batch() {
    let db = OpenStore::new("pr-bad-save");
    db.store
        .call(|connection| {
            connection.execute_batch(
                "CREATE TRIGGER refuse BEFORE INSERT ON assignees
                     WHEN NEW.number = 2
                     BEGIN SELECT RAISE(ABORT, 'refused'); END;",
            )
        })
        .unwrap()
        .unwrap();

    let refused = db
        .store
        .save_pull_requests(&cpython(), vec![at(1, facts(1)), at(1, facts(2))])
        .unwrap_err();
    let found = numbers(&db.reader, &cpython());
    db.close();

    assert_eq!(refused, Error::new(ErrorKind::Internal, CANT_WRITE));
    assert_eq!(found, [0_u32; 0]);
}

#[test]
fn a_pr_from_before_the_mergeability_migration_starts_unknown() {
    let (path, folder) = database_before(
        "pr-before-mergeability",
        super::MERGEABILITY,
        "INSERT INTO pull_requests
             (repository, number, title, state, is_draft, target_branch, updated_at, base, head)
         VALUES ('python/cpython', 1, 'Old PR', 'OPEN', 0, 'main', 10, '1111111', '2222222');",
    );

    let db = OpenStore::of(path, folder);
    let kept = db.reader.work_facts(&cpython()).unwrap().pull_requests;
    db.close();

    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].mergeability, None);
    assert!(!kept[0].has_merge_conflicts());
}

#[test]
fn mergeability_caches_confirmed_results_across_offline_reopen_and_ignores_missing_and_pending() {
    use crate::facts::pull_requests::{MergeObservation, Mergeability, Mergeable, MergeableState};
    use crate::github::refresh::PrProbe;

    let (path, _folder) = temp_database("pr-mergeability-cache");
    let h1 = sha("1111111111111111111111111111111111111111");
    let b1 = sha("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    let probe = |merge: MergeObservation| PrProbe {
        number: 1,
        updated_at: Some(OffsetDateTime::from_unix_timestamp(10).unwrap()),
        ci: Some(CiState::Success),
        review_requests: vec![Login::new("Octocat")],
        latest_reviews: vec![LatestReview {
            author: Login::new("some-reviewer"),
            state: ReviewState::Approved,
        }],
        merge,
    };

    let store = Store::open(&path).unwrap();
    let initial = PullRequestFacts {
        head: Some(h1.clone()),
        base: Some(b1.clone()),
        mergeability: None,
        ..at(10, facts(1))
    };
    store.save_pull_requests(&cpython(), vec![initial]).unwrap();

    // First UNKNOWN report keeps no warning.
    let touched = store
        .save_probed_pull_requests(
            &cpython(),
            vec![probe(MergeObservation {
                head: Some(h1.clone()),
                base: Some(b1.clone()),
                mergeable: Some(MergeableState::Unknown),
                ..MergeObservation::default()
            })],
            vec![],
        )
        .unwrap();
    assert_eq!(touched, Vec::<u32>::new());

    // Confirmed CONFLICTING for (h1, b1) is cached.
    let touched = store
        .save_probed_pull_requests(
            &cpython(),
            vec![probe(MergeObservation {
                head: Some(h1.clone()),
                base: Some(b1.clone()),
                mergeable: Some(MergeableState::Conflicting),
                ..MergeObservation::default()
            })],
            vec![],
        )
        .unwrap();
    assert_eq!(touched, vec![1]);

    // Pending UNKNOWN for the same pair keeps the confirmed warning.
    let touched = store
        .save_probed_pull_requests(
            &cpython(),
            vec![probe(MergeObservation {
                head: Some(h1.clone()),
                base: Some(b1.clone()),
                mergeable: Some(MergeableState::Unknown),
                ..MergeObservation::default()
            })],
            vec![],
        )
        .unwrap();
    assert_eq!(touched, Vec::<u32>::new());

    // Missing fields (both omitted, or only head without base) leave confirmed result alone.
    assert_eq!(
        store
            .save_probed_pull_requests(&cpython(), vec![probe(MergeObservation::default())], vec![])
            .unwrap(),
        Vec::<u32>::new()
    );
    assert_eq!(
        store
            .save_probed_pull_requests(
                &cpython(),
                vec![probe(MergeObservation {
                    head: Some(h1.clone()),
                    base: None,
                    mergeable: Some(MergeableState::Mergeable),
                    ..MergeObservation::default()
                })],
                vec![],
            )
            .unwrap(),
        Vec::<u32>::new()
    );
    store.close();

    // Reopening Offline shows the cached conflict for (h1, b1).
    let reopened = OpenStore::of(path, _folder);
    let pr = reopened
        .reader
        .work_facts(&cpython())
        .unwrap()
        .pull_requests
        .remove(0);
    assert_eq!(
        pr.mergeability,
        Some(Mergeability {
            state: Mergeable::Conflicting,
            head: h1.clone(),
            base: b1.clone(),
        })
    );
    assert!(pr.has_merge_conflicts());

    // Closing or merging hides the warning even when cached mergeability was Conflicting.
    let closed = PullRequestFacts {
        state: PrState::Closed,
        ..pr
    };
    reopened
        .store
        .save_pull_requests(&cpython(), vec![at(11, closed)])
        .unwrap();
    let read_closed = reopened
        .reader
        .work_facts(&cpython())
        .unwrap()
        .pull_requests
        .remove(0);
    assert!(!read_closed.has_merge_conflicts());

    // Saving a confirmed MERGEABLE PR persists its clean state as well.
    let mergeable_pr = PullRequestFacts {
        head: Some(h1.clone()),
        base: Some(b1.clone()),
        mergeability: Some(Mergeability {
            state: Mergeable::Mergeable,
            head: h1.clone(),
            base: b1.clone(),
        }),
        ..at(12, facts(2))
    };
    reopened
        .store
        .save_pull_requests(&cpython(), vec![mergeable_pr])
        .unwrap();
    let kept_two = reopened
        .reader
        .work_facts(&cpython())
        .unwrap()
        .pull_requests
        .into_iter()
        .find(|pr| pr.number == 2)
        .unwrap();
    assert_eq!(
        kept_two.mergeability,
        Some(Mergeability {
            state: Mergeable::Mergeable,
            head: h1,
            base: b1,
        })
    );
    assert!(!kept_two.has_merge_conflicts());
    reopened.close();
}

fn merge_probe(
    at: OffsetDateTime,
    head: &CommitSha,
    base: &CommitSha,
    state: crate::facts::pull_requests::MergeableState,
) -> crate::github::refresh::PrProbe {
    use crate::facts::pull_requests::MergeObservation;
    use crate::github::refresh::PrProbe;

    PrProbe {
        number: 1,
        updated_at: Some(at),
        ci: Some(CiState::Success),
        review_requests: vec![Login::new("Octocat")],
        latest_reviews: vec![LatestReview {
            author: Login::new("some-reviewer"),
            state: ReviewState::Approved,
        }],
        merge: MergeObservation {
            head: Some(head.clone()),
            base: Some(base.clone()),
            mergeable: Some(state),
            ..MergeObservation::default()
        },
    }
}

#[test]
fn fixed_updated_at_target_move_clears_conflicts_and_rejects_late_old_pair() {
    use crate::facts::pull_requests::{Mergeability, Mergeable, MergeableState};

    let db = OpenStore::new("pr-mergeability-target-move");
    let h1 = sha("1111111111111111111111111111111111111111");
    let b1 = sha("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    let b2 = sha("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
    let fixed_at = OffsetDateTime::from_unix_timestamp(10).unwrap();
    let read_pr = || {
        db.reader
            .work_facts(&cpython())
            .unwrap()
            .pull_requests
            .remove(0)
    };

    let initial = PullRequestFacts {
        head: Some(h1.clone()),
        base: Some(b1.clone()),
        mergeability: Some(Mergeability {
            state: Mergeable::Conflicting,
            head: h1.clone(),
            base: b1.clone(),
        }),
        ..at(10, facts(1))
    };
    db.store
        .save_pull_requests(&cpython(), vec![initial])
        .unwrap();
    assert!(read_pr().has_merge_conflicts());

    // Target-only move (b1 -> b2) with fixed updatedAt and UNKNOWN clears the old warning.
    let touched = db
        .store
        .save_probed_pull_requests(
            &cpython(),
            vec![merge_probe(fixed_at, &h1, &b2, MergeableState::Unknown)],
            vec![],
        )
        .unwrap();
    assert_eq!(touched, vec![1]);
    let after_target = read_pr();
    assert_eq!(after_target.base, Some(b2.clone()));
    assert_eq!(after_target.mergeability, None);

    // Late response for superseded pair (h1, b1) cannot restore old warning or old base.
    assert_eq!(
        db.store
            .save_probed_pull_requests(
                &cpython(),
                vec![merge_probe(fixed_at, &h1, &b1, MergeableState::Conflicting)],
                vec![],
            )
            .unwrap(),
        Vec::<u32>::new()
    );
    assert_eq!(read_pr().base, Some(b2.clone()));
    assert_eq!(read_pr().mergeability, None);

    // Confirmed CONFLICTING then MERGEABLE for (h1, b2) adds and clears the warning.
    assert_eq!(
        db.store
            .save_probed_pull_requests(
                &cpython(),
                vec![merge_probe(fixed_at, &h1, &b2, MergeableState::Conflicting)],
                vec![],
            )
            .unwrap(),
        vec![1]
    );
    assert!(read_pr().has_merge_conflicts());
    assert_eq!(
        db.store
            .save_probed_pull_requests(
                &cpython(),
                vec![merge_probe(fixed_at, &h1, &b2, MergeableState::Mergeable)],
                vec![],
            )
            .unwrap(),
        vec![1]
    );
    assert!(!read_pr().has_merge_conflicts());
    db.close();
}

#[test]
fn fixed_updated_at_head_move_clears_conflicts_and_allows_newer_revert() {
    use crate::facts::pull_requests::{Mergeability, Mergeable, MergeableState};

    let db = OpenStore::new("pr-mergeability-head-move");
    let h1 = sha("1111111111111111111111111111111111111111");
    let h2 = sha("2222222222222222222222222222222222222222");
    let b1 = sha("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    let fixed_at = OffsetDateTime::from_unix_timestamp(10).unwrap();
    let read_pr = || {
        db.reader
            .work_facts(&cpython())
            .unwrap()
            .pull_requests
            .remove(0)
    };

    let initial = PullRequestFacts {
        head: Some(h1.clone()),
        base: Some(b1.clone()),
        mergeability: Some(Mergeability {
            state: Mergeable::Conflicting,
            head: h1.clone(),
            base: b1.clone(),
        }),
        ..at(10, facts(1))
    };
    db.store
        .save_pull_requests(&cpython(), vec![initial])
        .unwrap();

    // Head change (h1 -> h2) with fixed updatedAt and UNKNOWN supersedes (h1, b1).
    assert_eq!(
        db.store
            .save_probed_pull_requests(
                &cpython(),
                vec![merge_probe(fixed_at, &h2, &b1, MergeableState::Unknown)],
                vec![],
            )
            .unwrap(),
        vec![1]
    );
    assert_eq!(read_pr().mergeability, None);

    // Late response for (h1, b1) CONFLICTING cannot put the old warning back.
    assert_eq!(
        db.store
            .save_probed_pull_requests(
                &cpython(),
                vec![merge_probe(fixed_at, &h1, &b1, MergeableState::Conflicting)],
                vec![],
            )
            .unwrap(),
        Vec::<u32>::new()
    );
    assert!(!read_pr().has_merge_conflicts());

    // Confirmed CONFLICTING for (h2, b1) adds the warning.
    assert_eq!(
        db.store
            .save_probed_pull_requests(
                &cpython(),
                vec![merge_probe(fixed_at, &h2, &b1, MergeableState::Conflicting)],
                vec![],
            )
            .unwrap(),
        vec![1]
    );
    assert!(read_pr().has_merge_conflicts());

    // A newer updatedAt reverting to an older commit pair is accepted.
    let newer_at = OffsetDateTime::from_unix_timestamp(20).unwrap();
    assert_eq!(
        db.store
            .save_probed_pull_requests(
                &cpython(),
                vec![merge_probe(newer_at, &h1, &b1, MergeableState::Mergeable)],
                vec![],
            )
            .unwrap(),
        vec![1]
    );
    assert_eq!(
        read_pr().mergeability,
        Some(Mergeability {
            state: Mergeable::Mergeable,
            head: h1,
            base: b1,
        })
    );
    db.close();
}

#[test]
fn save_probed_pull_requests_handles_empty_missing_lagging_and_read_ahead_rules() {
    use crate::facts::pull_requests::{MergeObservation, MergeableState};
    use crate::github::refresh::PrProbe;

    let db = OpenStore::new("pr-probe-rules");
    let h1 = sha("1111111111111111111111111111111111111111");
    let b1 = sha("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    let initial = PullRequestFacts {
        head: Some(h1.clone()),
        base: Some(b1.clone()),
        mergeability: None,
        ..at(10, facts(1))
    };
    db.store
        .save_pull_requests(&cpython(), vec![initial])
        .unwrap();

    // Empty probe batch touches nothing.
    assert_eq!(
        db.store
            .save_probed_pull_requests(&cpython(), vec![], vec![])
            .unwrap(),
        Vec::<u32>::new()
    );

    // Unknown PR number and lagging updated_at are skipped without error.
    let missing = PrProbe {
        number: 99,
        updated_at: Some(OffsetDateTime::from_unix_timestamp(10).unwrap()),
        ci: None,
        review_requests: vec![],
        latest_reviews: vec![],
        merge: MergeObservation::default(),
    };
    let lagging = PrProbe {
        number: 1,
        updated_at: Some(OffsetDateTime::from_unix_timestamp(5).unwrap()),
        ci: Some(CiState::Failure),
        review_requests: vec![],
        latest_reviews: vec![],
        merge: MergeObservation {
            head: Some(h1.clone()),
            base: Some(b1.clone()),
            mergeable: Some(MergeableState::Conflicting),
            ..MergeObservation::default()
        },
    };
    assert_eq!(
        db.store
            .save_probed_pull_requests(&cpython(), vec![missing, lagging], vec![])
            .unwrap(),
        Vec::<u32>::new()
    );

    // Probe changing only mergeability touches PR 1 without owing Conversation read-ahead.
    let merge_only = PrProbe {
        number: 1,
        updated_at: Some(OffsetDateTime::from_unix_timestamp(10).unwrap()),
        ci: Some(CiState::Success),
        review_requests: vec![Login::new("Octocat")],
        latest_reviews: vec![LatestReview {
            author: Login::new("some-reviewer"),
            state: ReviewState::Approved,
        }],
        merge: MergeObservation {
            head: Some(h1),
            base: Some(b1),
            mergeable: Some(MergeableState::Conflicting),
            ..MergeObservation::default()
        },
    };
    assert_eq!(
        db.store
            .save_probed_pull_requests(&cpython(), vec![merge_only.clone()], vec![])
            .unwrap(),
        vec![1]
    );
    assert!(db.store.read_ahead_owed(&cpython()).unwrap().is_empty());

    // Probe changing CI owes Conversation read-ahead.
    let ci_changed = PrProbe {
        ci: Some(CiState::Failure),
        ..merge_only
    };
    assert_eq!(
        db.store
            .save_probed_pull_requests(&cpython(), vec![ci_changed], vec![])
            .unwrap(),
        vec![1]
    );
    assert!(db.store.read_ahead_owed(&cpython()).unwrap().contains(&1));

    // Direct call to keep_mergeability on an unstored PR or an older observation returns false.
    let obs = MergeObservation {
        head: Some(sha("3333333333333333333333333333333333333333")),
        base: Some(sha("cccccccccccccccccccccccccccccccccccccccc")),
        mergeable: None,
        ..MergeObservation::default()
    };
    let unstored = db
        .store
        .call(move |connection| {
            let missing_row = super::keep_mergeability(
                connection,
                &cpython(),
                777,
                super::MergeUpdate {
                    observed_at: Some(OffsetDateTime::from_unix_timestamp(10).unwrap()),
                    merge: &obs,
                    previous_updated_at: None,
                },
            )?;
            let older_obs = super::keep_mergeability(
                connection,
                &cpython(),
                1,
                super::MergeUpdate {
                    observed_at: Some(OffsetDateTime::from_unix_timestamp(5).unwrap()),
                    merge: &obs,
                    previous_updated_at: None,
                },
            )?;
            Ok::<_, rusqlite::Error>((missing_row, older_obs))
        })
        .unwrap()
        .unwrap();
    assert_eq!(unstored, (false, false));
    db.close();
}

#[test]
fn partial_response_leaves_confirmed_conflicts_and_current_pair_untouched() {
    use crate::facts::pull_requests::{MergeObservation, Mergeability, Mergeable, MergeableState};
    use crate::github::refresh::PrProbe;

    let db = OpenStore::new("pr-mergeability-partial");
    let h1 = sha("1111111111111111111111111111111111111111");
    let h2 = sha("2222222222222222222222222222222222222222");
    let b1 = sha("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    let b2 = sha("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
    let fixed_at = OffsetDateTime::from_unix_timestamp(10).unwrap();
    let probe_with = |merge: MergeObservation| PrProbe {
        number: 1,
        updated_at: Some(fixed_at),
        ci: Some(CiState::Success),
        review_requests: vec![Login::new("Octocat")],
        latest_reviews: vec![LatestReview {
            author: Login::new("some-reviewer"),
            state: ReviewState::Approved,
        }],
        merge,
    };
    let read_pr = || {
        db.reader
            .work_facts(&cpython())
            .unwrap()
            .pull_requests
            .remove(0)
    };

    let initial = PullRequestFacts {
        head: Some(h2.clone()),
        base: Some(b2.clone()),
        mergeability: Some(Mergeability {
            state: Mergeable::Conflicting,
            head: h2.clone(),
            base: b2.clone(),
        }),
        ..at(10, facts(1))
    };
    db.store
        .save_pull_requests(&cpython(), vec![initial])
        .unwrap();

    // Delayed partial responses with only old base or only old head must not erase or supersede (h2, b2).
    assert_eq!(
        db.store
            .save_probed_pull_requests(
                &cpython(),
                vec![
                    probe_with(MergeObservation {
                        head: None,
                        base: Some(b1),
                        mergeable: None,
                        ..MergeObservation::default()
                    }),
                    probe_with(MergeObservation {
                        head: Some(h1),
                        base: None,
                        mergeable: None,
                        ..MergeObservation::default()
                    }),
                ],
                vec![],
            )
            .unwrap(),
        Vec::<u32>::new()
    );
    let kept = read_pr();
    assert_eq!(kept.base, Some(b2.clone()));
    assert!(kept.has_merge_conflicts());

    // Subsequent complete response for (h2, b2) still applies at the same updatedAt.
    assert_eq!(
        db.store
            .save_probed_pull_requests(
                &cpython(),
                vec![merge_probe(fixed_at, &h2, &b2, MergeableState::Mergeable)],
                vec![],
            )
            .unwrap(),
        vec![1]
    );
    assert!(!read_pr().has_merge_conflicts());
    db.close();
}

fn probe_with_resets(
    at: OffsetDateTime,
    (head, base): (&CommitSha, &CommitSha),
    state: crate::facts::pull_requests::MergeableState,
    resets: crate::facts::pull_requests::RefResets,
) -> crate::github::refresh::PrProbe {
    let mut probe = merge_probe(at, head, base, state);
    probe.merge.resets = resets;
    probe
}

fn base_resets(
    reset: crate::facts::pull_requests::RefReset,
) -> crate::facts::pull_requests::RefResets {
    crate::facts::pull_requests::RefResets {
        head: None,
        base: Some(reset),
    }
}

fn head_resets(
    reset: crate::facts::pull_requests::RefReset,
) -> crate::facts::pull_requests::RefResets {
    crate::facts::pull_requests::RefResets {
        head: Some(reset),
        base: None,
    }
}

fn conflicting_pr_at(seconds: i64, head: &CommitSha, base: &CommitSha) -> PullRequestFacts {
    use crate::facts::pull_requests::{Mergeability, Mergeable};

    PullRequestFacts {
        head: Some(head.clone()),
        base: Some(base.clone()),
        mergeability: Some(Mergeability {
            state: Mergeable::Conflicting,
            head: head.clone(),
            base: base.clone(),
        }),
        ..at(seconds, facts(1))
    }
}

fn pr_content_with_head(
    head: Option<CommitSha>,
) -> crate::facts::pull_request_content::PullRequestContent {
    crate::facts::pull_request_content::PullRequestContent {
        conversation: crate::facts::issue_content::IssueContent {
            id: None,
            body_html: String::new(),
            comments: vec![],
            earlier_comments: 0,
            events: vec![],
            earlier_events: 0,
            opened_at: None,
        },
        head,
        reviews: vec![],
        pending: vec![],
        earlier_reviews: 0,
    }
}

#[test]
fn superseded_pair_stays_blocked_until_base_force_push_proves_transition_from_current_base() {
    use crate::facts::pull_requests::{MergeableState, RefReset, RefResets};

    let db = OpenStore::new("pr-mergeability-target-reset");
    let h1 = sha("1111111111111111111111111111111111111111");
    let b0 = sha("9999999999999999999999999999999999999999");
    let b1 = sha("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    let b2 = sha("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
    let b3 = sha("cccccccccccccccccccccccccccccccccccccccc");
    let fixed_at = OffsetDateTime::from_unix_timestamp(10).unwrap();
    let t15 = OffsetDateTime::from_unix_timestamp(15).unwrap();
    let t20 = OffsetDateTime::from_unix_timestamp(20).unwrap();
    let read_pr = || {
        db.reader
            .work_facts(&cpython())
            .unwrap()
            .pull_requests
            .remove(0)
    };

    db.store
        .save_pull_requests(&cpython(), vec![conflicting_pr_at(10, &h1, &b1)])
        .unwrap();

    // Target moves b1 -> b2, superseding (h1, b1).
    let moved = probe_with_resets(
        fixed_at,
        (&h1, &b2),
        MergeableState::Unknown,
        RefResets::default(),
    );
    assert_eq!(
        db.store
            .save_probed_pull_requests(&cpython(), vec![moved], vec![])
            .unwrap(),
        vec![1]
    );

    // Lagging replies for (h1, b1) stay blocked even when carrying an unseen earlier force-push
    // (b0 -> b1 at t15 > updatedAt) or a force-push targeting another commit (b2 -> b3).
    let stale_probes = vec![
        probe_with_resets(
            fixed_at,
            (&h1, &b1),
            MergeableState::Conflicting,
            RefResets::default(),
        ),
        probe_with_resets(
            fixed_at,
            (&h1, &b1),
            MergeableState::Conflicting,
            base_resets(RefReset {
                before: b0,
                after: b1.clone(),
                at: t15,
            }),
        ),
        probe_with_resets(
            fixed_at,
            (&h1, &b1),
            MergeableState::Conflicting,
            base_resets(RefReset {
                before: b2.clone(),
                after: b3,
                at: t20,
            }),
        ),
    ];
    assert_eq!(
        db.store
            .save_probed_pull_requests(&cpython(), stale_probes, vec![])
            .unwrap(),
        Vec::<u32>::new()
    );
    assert_eq!(read_pr().base, Some(b2.clone()));
    assert_eq!(read_pr().mergeability, None);

    // Genuine target reset b2 -> b1 with matching BaseRefForcePushedEvent recovers on the first read.
    let reset_probe = probe_with_resets(
        fixed_at,
        (&h1, &b1),
        MergeableState::Conflicting,
        base_resets(RefReset {
            before: b2,
            after: b1.clone(),
            at: t20,
        }),
    );
    assert_eq!(
        db.store
            .save_probed_pull_requests(&cpython(), vec![reset_probe], vec![])
            .unwrap(),
        vec![1]
    );
    let recovered = read_pr();
    assert_eq!(recovered.base, Some(b1));
    assert!(recovered.has_merge_conflicts());
    db.close();
}

#[test]
fn base_force_push_rejects_older_resets_and_requires_strictly_newer_reset_after_next_move() {
    use crate::facts::pull_requests::{MergeableState, RefReset};

    let db = OpenStore::new("pr-mergeability-second-reset");
    let h1 = sha("1111111111111111111111111111111111111111");
    let b1 = sha("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    let b2 = sha("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
    let b3 = sha("cccccccccccccccccccccccccccccccccccccccc");
    let fixed_at = OffsetDateTime::from_unix_timestamp(10).unwrap();
    let t15 = OffsetDateTime::from_unix_timestamp(15).unwrap();
    let t20 = OffsetDateTime::from_unix_timestamp(20).unwrap();
    let t30 = OffsetDateTime::from_unix_timestamp(30).unwrap();
    let read_pr = || {
        db.reader
            .work_facts(&cpython())
            .unwrap()
            .pull_requests
            .remove(0)
    };

    let reset_t20 = RefReset {
        before: b2.clone(),
        after: b1.clone(),
        at: t20,
    };
    let seeded_resets = BTreeMap::from([(1, base_resets(reset_t20.clone()))]);
    db.store
        .save_fetched_pull_requests_with_resets(
            &cpython(),
            (vec![conflicting_pr_at(10, &h1, &b1)], vec![], seeded_resets),
        )
        .unwrap();

    // Lagging reply carrying an older reset timestamp is rejected.
    let older_reset = probe_with_resets(
        fixed_at,
        (&h1, &b2),
        MergeableState::Mergeable,
        base_resets(RefReset {
            before: b1.clone(),
            after: b2.clone(),
            at: t15,
        }),
    );
    assert_eq!(
        db.store
            .save_probed_pull_requests(&cpython(), vec![older_reset], vec![])
            .unwrap(),
        Vec::<u32>::new()
    );
    assert!(read_pr().has_merge_conflicts());

    // Target moves b1 -> b3 while carrying t20; a stale replay of (h1, b1) with t20 stays blocked.
    let move_to_b3 = probe_with_resets(
        fixed_at,
        (&h1, &b3),
        MergeableState::Mergeable,
        base_resets(reset_t20),
    );
    let replay_b1 = probe_with_resets(
        fixed_at,
        (&h1, &b1),
        MergeableState::Conflicting,
        base_resets(RefReset {
            before: b3.clone(),
            after: b1.clone(),
            at: t20,
        }),
    );
    assert_eq!(
        db.store
            .save_probed_pull_requests(&cpython(), vec![move_to_b3, replay_b1], vec![])
            .unwrap(),
        vec![1]
    );
    assert_eq!(read_pr().base, Some(b3.clone()));

    // A newer force-push at t30 (> t20) confirms a second target reset b3 -> b1.
    let second_reset = probe_with_resets(
        fixed_at,
        (&h1, &b1),
        MergeableState::Conflicting,
        base_resets(RefReset {
            before: b3,
            after: b1.clone(),
            at: t30,
        }),
    );
    assert_eq!(
        db.store
            .save_probed_pull_requests(&cpython(), vec![second_reset], vec![])
            .unwrap(),
        vec![1]
    );
    let after_second = read_pr();
    assert_eq!(after_second.base, Some(b1));
    assert!(after_second.has_merge_conflicts());
    db.close();
}

#[test]
fn head_force_push_confirms_head_reset_with_fixed_updated_at() {
    use crate::facts::pull_requests::{MergeableState, RefReset, RefResets};

    let db = OpenStore::new("pr-mergeability-head-reset");
    let h0 = sha("0000000000000000000000000000000000000000");
    let h1 = sha("1111111111111111111111111111111111111111");
    let h2 = sha("2222222222222222222222222222222222222222");
    let b1 = sha("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    let fixed_at = OffsetDateTime::from_unix_timestamp(10).unwrap();
    let t15 = OffsetDateTime::from_unix_timestamp(15).unwrap();
    let t20 = OffsetDateTime::from_unix_timestamp(20).unwrap();
    let read_pr = || {
        db.reader
            .work_facts(&cpython())
            .unwrap()
            .pull_requests
            .remove(0)
    };

    db.store
        .save_pull_requests(&cpython(), vec![conflicting_pr_at(10, &h1, &b1)])
        .unwrap();

    // Head moves h1 -> h2 with fixed updatedAt, superseding (h1, b1).
    let moved = probe_with_resets(
        fixed_at,
        (&h2, &b1),
        MergeableState::Mergeable,
        RefResets::default(),
    );
    assert_eq!(
        db.store
            .save_probed_pull_requests(&cpython(), vec![moved], vec![])
            .unwrap(),
        vec![1]
    );
    assert!(!read_pr().has_merge_conflicts());

    // Lagging reply for (h1, b1) with an earlier h0 -> h1 force-push is rejected.
    let stale_head = probe_with_resets(
        fixed_at,
        (&h1, &b1),
        MergeableState::Conflicting,
        head_resets(RefReset {
            before: h0,
            after: h1.clone(),
            at: t15,
        }),
    );
    assert_eq!(
        db.store
            .save_probed_pull_requests(&cpython(), vec![stale_head], vec![])
            .unwrap(),
        Vec::<u32>::new()
    );
    assert!(!read_pr().has_merge_conflicts());

    // Genuine head reset h2 -> h1 with HeadRefForcePushedEvent recovers at fixed updatedAt.
    let reset_head = probe_with_resets(
        fixed_at,
        (&h1, &b1),
        MergeableState::Conflicting,
        head_resets(RefReset {
            before: h2.clone(),
            after: h1.clone(),
            at: t20,
        }),
    );
    assert_eq!(
        db.store
            .save_probed_pull_requests(&cpython(), vec![reset_head], vec![])
            .unwrap(),
        vec![1]
    );
    assert!(read_pr().has_merge_conflicts());

    // Lagging reply with an older head force-push timestamp is rejected.
    let older_head_reset = probe_with_resets(
        fixed_at,
        (&h2, &b1),
        MergeableState::Mergeable,
        head_resets(RefReset {
            before: h1,
            after: h2.clone(),
            at: t15,
        }),
    );
    assert_eq!(
        db.store
            .save_probed_pull_requests(&cpython(), vec![older_head_reset], vec![])
            .unwrap(),
        Vec::<u32>::new()
    );
    assert!(read_pr().has_merge_conflicts());
    db.close();
}

#[test]
fn partial_read_does_not_consume_target_reset_evidence_before_complete_read() {
    use crate::facts::pull_requests::{MergeObservation, MergeableState, RefReset, RefResets};

    let db = OpenStore::new("pr-mergeability-partial-reset");
    let h1 = sha("1111111111111111111111111111111111111111");
    let b1 = sha("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    let b2 = sha("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
    let t10 = OffsetDateTime::from_unix_timestamp(10).unwrap();
    let t25 = OffsetDateTime::from_unix_timestamp(25).unwrap();
    let t30 = OffsetDateTime::from_unix_timestamp(30).unwrap();
    let read_pr = || {
        db.reader
            .work_facts(&cpython())
            .unwrap()
            .pull_requests
            .remove(0)
    };

    db.store
        .save_pull_requests(&cpython(), vec![conflicting_pr_at(10, &h1, &b1)])
        .unwrap();
    // Move Target b1 -> b2, superseding (h1, b1).
    let moved = probe_with_resets(
        t10,
        (&h1, &b2),
        MergeableState::Mergeable,
        RefResets::default(),
    );
    assert_eq!(
        db.store
            .save_probed_pull_requests(&cpython(), vec![moved], vec![])
            .unwrap(),
        vec![1]
    );

    // Partial read at t30 carries the b2 -> b1 reset event while omitting baseRefOid; it advances
    // mergeable_at without consuming the unapplied base reset.
    let reset = RefReset {
        before: b2,
        after: b1.clone(),
        at: t25,
    };
    let partial = MergeObservation {
        head: Some(h1.clone()),
        base: None,
        mergeable: None,
        resets: base_resets(reset.clone()),
    };
    drop(
        db.store
            .save_pull_request_read(
                &cpython(),
                1,
                (pr_content_with_head(Some(h1.clone())), t30, partial),
            )
            .unwrap(),
    );

    // Complete read at the same t30 restores (h1, b1) using the unconsumed reset evidence.
    let complete = probe_with_resets(
        t30,
        (&h1, &b1),
        MergeableState::Conflicting,
        base_resets(reset),
    );
    assert_eq!(
        db.store
            .save_probed_pull_requests(&cpython(), vec![complete], vec![])
            .unwrap(),
        vec![1]
    );
    let restored = read_pr();
    assert_eq!(restored.base, Some(b1));
    assert!(restored.has_merge_conflicts());
    db.close();
}

#[test]
fn newer_partial_read_confirming_head_advances_freshness_against_delayed_complete_reads() {
    use crate::facts::pull_requests::{MergeObservation, MergeableState};

    let db = OpenStore::new("pr-mergeability-partial-freshness");
    let h1 = sha("1111111111111111111111111111111111111111");
    let h2 = sha("2222222222222222222222222222222222222222");
    let b1 = sha("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    let t15 = OffsetDateTime::from_unix_timestamp(15).unwrap();
    let t20 = OffsetDateTime::from_unix_timestamp(20).unwrap();
    let t30 = OffsetDateTime::from_unix_timestamp(30).unwrap();
    let read_pr = || {
        db.reader
            .work_facts(&cpython())
            .unwrap()
            .pull_requests
            .remove(0)
    };

    db.store
        .save_pull_requests(&cpython(), vec![conflicting_pr_at(10, &h1, &b1)])
        .unwrap();

    // Newer partial read omitting both commits leaves cached warning and freshness alone.
    drop(
        db.store
            .save_pull_request_read(
                &cpython(),
                1,
                (pr_content_with_head(None), t15, MergeObservation::default()),
            )
            .unwrap(),
    );
    assert!(read_pr().has_merge_conflicts());

    // Newer partial read at t30 confirming known head h1 (base missing) retains the warning
    // AND advances mergeability freshness so a delayed complete read at t20 for h2 is rejected.
    let same_head_merge = MergeObservation {
        head: Some(h1.clone()),
        base: None,
        mergeable: Some(MergeableState::Mergeable),
        ..MergeObservation::default()
    };
    drop(
        db.store
            .save_pull_request_read(
                &cpython(),
                1,
                (pr_content_with_head(Some(h1)), t30, same_head_merge),
            )
            .unwrap(),
    );
    assert!(read_pr().has_merge_conflicts());
    assert_eq!(
        db.store
            .save_probed_pull_requests(
                &cpython(),
                vec![merge_probe(t20, &h2, &b1, MergeableState::Mergeable)],
                vec![],
            )
            .unwrap(),
        Vec::<u32>::new()
    );
    assert!(read_pr().has_merge_conflicts());
    db.close();
}

#[test]
fn newer_partial_read_moving_head_or_base_invalidates_cached_warning_without_caching_partial() {
    use crate::facts::pull_requests::{MergeObservation, MergeableState};

    let db = OpenStore::new("pr-mergeability-partial-move");
    let h1 = sha("1111111111111111111111111111111111111111");
    let h2 = sha("2222222222222222222222222222222222222222");
    let b1 = sha("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    let b2 = sha("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
    let t40 = OffsetDateTime::from_unix_timestamp(40).unwrap();
    let t50 = OffsetDateTime::from_unix_timestamp(50).unwrap();
    let read_pr = |number: u32| {
        db.reader
            .work_facts(&cpython())
            .unwrap()
            .pull_requests
            .into_iter()
            .find(|pr| pr.number == number)
            .unwrap()
    };

    let headless = PullRequestFacts {
        head: None,
        base: Some(b1.clone()),
        ..at(10, facts(2))
    };
    db.store
        .save_pull_requests(&cpython(), vec![conflicting_pr_at(10, &h1, &b1), headless])
        .unwrap();

    // Newer partial read on a PR without a stored head updates mergeable_head without superseding.
    let first_head = MergeObservation {
        head: Some(h1.clone()),
        base: None,
        mergeable: None,
        ..MergeObservation::default()
    };
    drop(
        db.store
            .save_pull_request_read(
                &cpython(),
                2,
                (pr_content_with_head(Some(h1)), t40, first_head),
            )
            .unwrap(),
    );
    assert_eq!(read_pr(2).mergeability, None);

    // Newer PR content read moving head (h1 -> h2) with missing base invalidates the old warning
    // without caching a new result.
    let moved_head_merge = MergeObservation {
        head: Some(h2.clone()),
        base: None,
        mergeable: Some(MergeableState::Conflicting),
        ..MergeObservation::default()
    };
    drop(
        db.store
            .save_pull_request_read(
                &cpython(),
                1,
                (
                    pr_content_with_head(Some(h2.clone())),
                    t40,
                    moved_head_merge,
                ),
            )
            .unwrap(),
    );
    let after_head = read_pr(1);
    assert_eq!(after_head.head, Some(h2.clone()));
    assert_eq!(after_head.mergeability, None);
    assert!(!after_head.has_merge_conflicts());

    // Reconfirm CONFLICTING on (h2, b1), then verify a newer partial read moving base (b1 -> b2)
    // with missing head also clears the cached warning and updates base.
    assert_eq!(
        db.store
            .save_probed_pull_requests(
                &cpython(),
                vec![merge_probe(t40, &h2, &b1, MergeableState::Conflicting)],
                vec![],
            )
            .unwrap(),
        vec![1]
    );
    assert!(read_pr(1).has_merge_conflicts());

    let b2_c = b2.clone();
    let base_invalidated = db
        .store
        .call(move |connection| {
            let merge = MergeObservation {
                head: None,
                base: Some(b2_c),
                mergeable: Some(MergeableState::Conflicting),
                ..MergeObservation::default()
            };
            super::keep_mergeability(
                connection,
                &cpython(),
                1,
                super::MergeUpdate {
                    observed_at: Some(t50),
                    merge: &merge,
                    previous_updated_at: None,
                },
            )
        })
        .unwrap()
        .unwrap();
    assert!(base_invalidated);
    let after_base = read_pr(1);
    assert_eq!(after_base.base, Some(b2));
    assert_eq!(after_base.mergeability, None);
    assert!(!after_base.has_merge_conflicts());
    db.close();
}
