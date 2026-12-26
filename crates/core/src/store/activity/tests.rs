use time::Duration;

use super::*;
use crate::facts::issues::{IssueFacts, IssueState};
use crate::facts::pull_requests::{PrState, PullRequestFacts};
use crate::store::migrate::MIGRATIONS;
use crate::store::testing::{
    OpenStore, archived_on_closing, database_before, pinned, pins_to_read, seeing, temp_database,
    unpin,
};
use crate::store::{ChangeCheck, Store, SyncState};
use crate::testing::{cpython, issue_facts, pr_facts};

#[test]
fn a_file_from_before_new_activity_counts_from_its_last_sync() {
    let (path, _folder) = temp_database("activity-migrates");
    let repository = cpython();
    let synced = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap() - Duration::days(1);
    crate::store::open_with(&path, MIGRATIONS.split_at(9).0)
        .unwrap()
        .close();
    // Our functions can't write a file of an older version.
    let raw = Connection::open(&path).unwrap();
    let inserted = raw
        .execute(
            "INSERT INTO sync_state
                     (repository, started_at, finished_at, refresh_under_way, small, etag)
                 VALUES (:repository, :at, :at, 0, 0, NULL)",
            named_params! { ":repository": repository, ":at": synced.unix_timestamp() },
        )
        .unwrap();
    assert_eq!(inserted, 1);
    drop(raw);

    Store::open(&path).unwrap().close();
    let reopened = Connection::open(&path).unwrap();
    let started = first_sync(&reopened, &repository).unwrap();
    drop(reopened);

    assert_eq!(started, Some(synced));
}

#[test]
fn marked_unseen_survives_a_restart_until_mark_seen_clears_it() {
    let (path, _folder) = temp_database("activity-marked-unseen");
    let repository = cpython();
    let flagged = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    let store = Store::open(&path).unwrap();
    store
        .mark_unseen(&repository, Flagging::on(7), flagged)
        .unwrap();
    store
        .mark_unseen(&repository, Flagging::on(8), flagged)
        .unwrap();
    store.close();

    let store = Store::open(&path).unwrap();
    let restarted = store
        .work_facts(&repository)
        .unwrap()
        .activity
        .marked_unseen;
    store.mark_seen(&repository, seeing(vec![7], None)).unwrap();
    let after = store.work_facts(&repository).unwrap().activity;

    store.close();
    assert_eq!(restarted, BTreeMap::from([(7, flagged), (8, flagged)]));
    assert_eq!(after.marked_unseen, BTreeMap::from([(8, flagged)]));
    assert_eq!(after.last_seen, BTreeMap::new(), "nothing new to see");
}

#[test]
fn a_last_seen_from_before_acknowledgements_acknowledges_nothing_until_mark_seen_moves_both() {
    let seen = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap() - Duration::days(2);
    let rows = format!(
        "INSERT INTO last_seen (repository, number, at) VALUES ('python/cpython', 7, {})",
        seen.unix_timestamp()
    );
    let (path, _folder) = database_before("activity-acknowledged", ACKNOWLEDGED, &rows);
    let repository = cpython();
    let store = Store::open(&path).unwrap();
    let migrated = store.work_facts(&repository).unwrap().activity;
    let later = seen + Duration::days(1);
    store
        .mark_seen(&repository, seeing(vec![7, 8], Some(later)))
        .unwrap();
    store
        .mark_seen(&repository, seeing(vec![8], Some(seen)))
        .unwrap();
    let after = store.work_facts(&repository).unwrap().activity;

    store.close();
    assert_eq!(migrated.last_seen, BTreeMap::from([(7, seen)]));
    assert_eq!(migrated.acknowledged, BTreeMap::new());
    let both = BTreeMap::from([(7, later), (8, later)]);
    assert_eq!(after.last_seen, both);
    assert_eq!(after.acknowledged, both, "neither moves back");
}

#[test]
fn an_archived_item_survives_a_restart_and_archive_marks_its_tree_seen() {
    let (path, _folder) = temp_database("activity-archived");
    let repository = cpython();
    let drawn = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap() - Duration::days(1);
    let now = drawn + Duration::hours(1);
    let store = Store::open(&path).unwrap();
    store
        .mark_unseen(&repository, Flagging::on(8), drawn)
        .unwrap();
    let issue = ItemKey::Issue { number: 7 };
    let key = issue;
    store
        .archive(
            &repository,
            Archiving {
                key,
                numbers: vec![7, 8],
                up_to: Some(drawn),
                put_away: PutAway::Now,
                findings: vec![],
            },
            now,
        )
        .unwrap();
    let standalone = ItemKey::PullRequest { number: 9 };
    let key = standalone;
    store
        .archive(
            &repository,
            Archiving {
                key,
                numbers: vec![9],
                up_to: None,
                put_away: PutAway::Now,
                findings: vec![],
            },
            now,
        )
        .unwrap();
    store.close();

    let store = Store::open(&path).unwrap();
    let restarted = store.work_facts(&repository).unwrap().activity;
    store.unarchive(&repository, standalone).unwrap();
    let after = store.work_facts(&repository).unwrap().activity;

    store.close();
    let archive = |seen_up_to| Archive {
        seen_up_to,
        archived_at: now,
    };
    assert_eq!(
        restarted.archived,
        BTreeMap::from([(issue, archive(drawn)), (standalone, archive(now))]),
        "with nothing drawn, it counts from now"
    );
    let both = BTreeMap::from([(7, drawn), (8, drawn)]);
    assert_eq!(restarted.last_seen, both);
    assert_eq!(restarted.acknowledged, both);
    assert_eq!(restarted.marked_unseen, BTreeMap::new());
    assert_eq!(after.archived, BTreeMap::from([(issue, archive(drawn))]));
    assert_eq!(after.last_seen, both, "unarchive leaves Last seen");
}

#[test]
fn archive_counts_from_the_latest_moment_its_tree_was_acknowledged_and_never_moves_back() {
    let (path, _folder) = temp_database("activity-archived-acknowledged");
    let repository = cpython();
    let drawn = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap() - Duration::days(1);
    let later = drawn + Duration::hours(1);
    let store = Store::open(&path).unwrap();
    // PR 8 also fixes another Issue, which the user marked seen up to a later sync.
    store
        .mark_seen(&repository, seeing(vec![8], Some(later)))
        .unwrap();
    let key = ItemKey::Issue { number: 7 };
    let archiving = |numbers| Archiving {
        key,
        numbers,
        up_to: Some(drawn),
        put_away: PutAway::Now,
        findings: vec![],
    };
    store
        .archive(&repository, archiving(vec![7, 8]), drawn)
        .unwrap();
    let first = store.work_facts(&repository).unwrap().activity.archived;
    // A mark that covers part of the tree, drawn before the PR's later moment.
    store
        .archive(&repository, archiving(vec![7]), drawn)
        .unwrap();
    let again = store.work_facts(&repository).unwrap().activity.archived;

    store.close();
    let archive = Archive {
        seen_up_to: later,
        archived_at: drawn,
    };
    assert_eq!(first, BTreeMap::from([(key, archive)]));
    assert_eq!(
        again, first,
        "archiving again from an older mark moves nothing back"
    );
}

#[test]
fn archive_puts_the_item_away_now_and_mark_seen_on_an_archived_item_keeps_when() {
    let (path, _folder) = temp_database("activity-archived-at");
    let repository = cpython();
    let first = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap() - Duration::days(1);
    let (second, third) = (first + Duration::hours(1), first + Duration::hours(2));
    let store = Store::open(&path).unwrap();
    let archive = |number, put_away, now| {
        let archiving = Archiving {
            key: ItemKey::Issue { number },
            numbers: vec![number],
            up_to: Some(first),
            put_away,
            findings: vec![],
        };
        store.archive(&repository, archiving, now).unwrap();
        let archived = store.work_facts(&repository).unwrap().activity.archived;
        archived[&ItemKey::Issue { number }].archived_at
    };

    let kept = (
        archive(7, PutAway::Now, first),
        archive(7, PutAway::AsBefore, second),
    );
    let moved = archive(7, PutAway::Now, third);
    let fresh = archive(8, PutAway::AsBefore, second);

    store.close();
    assert_eq!(
        kept,
        (first, first),
        "Mark Seen on it keeps when it was put away"
    );
    assert_eq!(moved, third, "archiving it again puts it away now");
    assert_eq!(
        fresh, second,
        "an item with no archive to keep is put away now"
    );
}

#[test]
fn a_file_from_before_archived_at_puts_each_item_away_at_its_mark() {
    let drawn = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap() - Duration::days(1);
    let rows = format!(
        "INSERT INTO archived (repository, kind, number, at) VALUES ('python/cpython', 'issue', 7, {})",
        drawn.unix_timestamp()
    );
    let (path, _folder) = database_before("activity-archived-at-migrates", ARCHIVED_AT, &rows);
    let repository = cpython();

    let store = Store::open(&path).unwrap();
    let archived = store.work_facts(&repository).unwrap().activity.archived;

    store.close();
    let archive = Archive {
        seen_up_to: drawn,
        archived_at: drawn,
    };
    assert_eq!(
        archived,
        BTreeMap::from([(ItemKey::Issue { number: 7 }, archive)])
    );
}

#[test]
fn mark_unseen_unarchives_the_item() {
    let (path, _folder) = temp_database("activity-unseen-unarchives");
    let repository = cpython();
    let now = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    let store = Store::open(&path).unwrap();
    let key = ItemKey::Issue { number: 7 };
    store
        .archive(
            &repository,
            Archiving {
                key,
                numbers: vec![7],
                up_to: Some(now),
                put_away: PutAway::Now,
                findings: vec![],
            },
            now,
        )
        .unwrap();
    store
        .mark_unseen(&repository, Flagging::on(7), now)
        .unwrap();
    let after = store.work_facts(&repository).unwrap().activity;

    store.close();
    assert_eq!(after.archived, BTreeMap::new());
    assert_eq!(after.marked_unseen, BTreeMap::from([(7, now)]));
}

/// Issue 1 and PR 2, each in `state`, as of `updated_at`.
fn issue_and_pr(
    (issue, pr): (IssueState, PrState),
    updated_at: OffsetDateTime,
) -> (IssueFacts, PullRequestFacts) {
    let issue = IssueFacts {
        state: Some(issue),
        updated_at,
        ..issue_facts(1)
    };
    let pull_request = PullRequestFacts {
        state: pr,
        updated_at,
        ..pr_facts(2)
    };
    (issue, pull_request)
}

/// Saves `issue` and `pull_request` into `store`.
fn save_both(store: &Store, (issue, pull_request): (IssueFacts, PullRequestFacts)) {
    store.save_issues(&cpython(), vec![issue]).unwrap();
    (store.save_pull_requests(&cpython(), vec![pull_request])).unwrap();
}

#[test]
fn a_save_that_closes_an_open_item_keeps_its_closing_until_the_sync_judges_it() {
    let (path, _folder) = temp_database("activity-closings");
    let repository = cpython();
    let now = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    let store = Store::open(&path).unwrap();
    // PR 3 comes closed, and was never open in the store.
    let closed = PullRequestFacts {
        state: PrState::Closed,
        ..pr_facts(3)
    };
    store.save_pull_requests(&repository, vec![closed]).unwrap();
    save_both(&store, issue_and_pr((IssueState::Open, PrState::Open), now));
    save_both(
        &store,
        issue_and_pr((IssueState::Closed, PrState::Merged), now),
    );
    let closings = store.closings(&repository).unwrap();
    let judged = Judged {
        archived: vec![ItemKey::Issue { number: 1 }],
        closings: BTreeSet::from([1, 2]),
    };
    store.archive_closed(&repository, judged, now).unwrap();
    let after = (store.work_facts(&repository).unwrap().activity).archived;
    let judged = store.closings(&repository).unwrap();

    store.close();
    assert_eq!(closings, BTreeSet::from([1, 2]));
    let archive = Archive {
        seen_up_to: now,
        archived_at: now,
    };
    assert_eq!(
        after,
        BTreeMap::from([(ItemKey::Issue { number: 1 }, archive)])
    );
    assert_eq!(judged, BTreeSet::new());
}

#[test]
fn an_older_read_closes_nothing() {
    let (path, _folder) = temp_database("activity-closings-older");
    let repository = cpython();
    let now = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    let store = Store::open(&path).unwrap();
    let (_, open) = issue_and_pr((IssueState::Open, PrState::Open), now);
    let (_, older) = issue_and_pr(
        (IssueState::Open, PrState::Merged),
        now - Duration::hours(1),
    );

    store.save_pull_requests(&repository, vec![open]).unwrap();
    store.save_pull_requests(&repository, vec![older]).unwrap();
    let closings = store.closings(&repository).unwrap();

    store.close();
    assert_eq!(closings, BTreeSet::new());
}

#[test]
fn an_item_that_reopens_leaves_archived_and_its_closing_goes() {
    let (path, _folder) = temp_database("activity-reopens");
    let repository = cpython();
    let now = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    let store = Store::open(&path).unwrap();
    save_both(
        &store,
        issue_and_pr((IssueState::Closed, PrState::Closed), now),
    );
    let keys = [
        ItemKey::Issue { number: 1 },
        ItemKey::PullRequest { number: 2 },
    ];
    archived_on_closing(&store, &keys, now);
    // A closing of Issue 1 the sync never judged.
    save_both(
        &store,
        issue_and_pr((IssueState::Open, PrState::Closed), now),
    );
    save_both(
        &store,
        issue_and_pr((IssueState::Closed, PrState::Closed), now),
    );

    save_both(&store, issue_and_pr((IssueState::Open, PrState::Open), now));
    let after = (store.work_facts(&repository).unwrap().activity).archived;
    let closings = store.closings(&repository).unwrap();

    store.close();
    assert_eq!(after, BTreeMap::new());
    assert_eq!(closings, BTreeSet::new());
}

#[test]
fn mark_unseen_on_a_pr_unarchives_the_archived_item_that_holds_it() {
    let (path, _folder) = temp_database("activity-unseen-unarchives-holder");
    let repository = cpython();
    let now = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    let store = Store::open(&path).unwrap();
    let key = ItemKey::Issue { number: 7 };
    let archiving = Archiving {
        key,
        numbers: vec![7, 8],
        up_to: Some(now),
        put_away: PutAway::Now,
        findings: vec![],
    };
    store.archive(&repository, archiving, now).unwrap();
    let flagging = Flagging {
        number: 8,
        archived: Some(key),
    };

    store.mark_unseen(&repository, flagging, now).unwrap();
    let after = store.work_facts(&repository).unwrap().activity;

    store.close();
    assert_eq!(after.archived, BTreeMap::new());
    assert_eq!(after.marked_unseen, BTreeMap::from([(8, now)]));
}

#[test]
fn a_kind_from_a_later_version_is_left_alone() {
    let (path, _folder) = temp_database("activity-later-kind");
    let repository = cpython();
    let store = Store::open(&path).unwrap();
    // This version has no way to write a kind it doesn't know.
    let raw = Connection::open(&path).unwrap();
    let inserted = raw
        .execute(
            "INSERT INTO activity (repository, number, kind, target, who, at, noticed_at)
                 VALUES (:repository, 1, 'later', '', 'some-author', 0, 0)",
            named_params! { ":repository": repository },
        )
        .unwrap();
    assert_eq!(inserted, 1);
    let author = Login::new("some-author");
    let listed = listed_events(&raw, &repository, (None, Some(&author)), Items::All).unwrap();
    drop(raw);

    let read = store.activity(&repository, 1).unwrap();

    store.close();
    assert_eq!(read, []);
    assert_eq!(listed, BTreeMap::new());
}

#[test]
fn an_archived_kind_from_a_later_version_is_left_alone() {
    let (path, _folder) = temp_database("activity-later-archived");
    let repository = cpython();
    Store::open(&path).unwrap().close();
    // This version has no way to write a kind it doesn't know.
    let raw = Connection::open(&path).unwrap();
    let inserted = raw
        .execute(
            "INSERT INTO archived (repository, kind, number, at)
                 VALUES (:repository, 'dependency_updates', 0, 0)",
            named_params! { ":repository": repository },
        )
        .unwrap();
    assert_eq!(inserted, 1);
    let read = archived(&raw, &repository, Items::All).unwrap();
    drop(raw);

    assert_eq!(read, BTreeMap::new());
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_muted_item_survives_a_restart_and_mute_marks_its_tree_seen() {
    let (path, _folder) = temp_database("activity-muted");
    let repository = cpython();
    let drawn = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap() - Duration::days(1);
    let later = drawn + Duration::hours(1);
    let now = drawn + Duration::hours(2);
    let store = Store::open(&path).unwrap();
    store
        .mark_unseen(&repository, Flagging::on(7), drawn)
        .unwrap();
    // PR 8 also fixes another Issue, which the user marked seen up to a later sync.
    store
        .mark_seen(&repository, seeing(vec![8], Some(later)))
        .unwrap();
    let issue = ItemKey::Issue { number: 7 };
    let (key, numbers, up_to) = (issue, vec![7, 8], Some(drawn));
    store
        .mute(
            &repository,
            Muting {
                key,
                numbers,
                up_to,
                findings: vec![],
            },
            now,
        )
        .unwrap();
    let standalone = ItemKey::PullRequest { number: 9 };
    let (key, numbers, up_to) = (standalone, vec![9], None);
    store
        .mute(
            &repository,
            Muting {
                key,
                numbers,
                up_to,
                findings: vec![],
            },
            now,
        )
        .unwrap();
    store.close();

    let store = Store::open(&path).unwrap();
    let restarted = store.work_facts(&repository).unwrap().activity;
    store.unmute(&repository, standalone).unwrap();
    let after = store.work_facts(&repository).unwrap().activity;

    store.close();
    assert_eq!(
        restarted.muted,
        BTreeMap::from([(issue, later), (standalone, now)]),
        "from the latest moment its tree was acknowledged, and with nothing drawn, from now"
    );
    assert_eq!(
        restarted.last_seen,
        BTreeMap::from([(7, drawn), (8, later)])
    );
    assert_eq!(restarted.marked_unseen, BTreeMap::new());
    assert_eq!(after.muted, BTreeMap::from([(issue, later)]));
    assert_eq!(
        after.last_seen, restarted.last_seen,
        "unmute leaves Last seen"
    );
}

#[test]
fn a_muted_author_survives_a_restart_and_mute_author_marks_their_items_seen() {
    let (path, _folder) = temp_database("activity-muted-author");
    let repository = cpython();
    let drawn = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap() - Duration::days(1);
    let now = drawn + Duration::hours(2);
    let later = now + Duration::hours(1);
    let store = Store::open(&path).unwrap();
    store
        .mark_unseen(&repository, Flagging::on(7), drawn)
        .unwrap();
    let issue = seeing(vec![7, 8], Some(drawn));
    let standalone = seeing(vec![9], None);
    let author = Login::new("some-author");
    let muting = AuthorMuting {
        author: author.clone(),
        marks: vec![issue, standalone],
    };
    store.mute_author(&repository, muting.clone(), now).unwrap();
    store.mute_author(&repository, muting, drawn).unwrap();
    let other = Login::new("another-author");
    let marks = Vec::new();
    let muting = AuthorMuting {
        author: other.clone(),
        marks,
    };
    store.mute_author(&repository, muting, later).unwrap();
    store.close();

    let store = Store::open(&path).unwrap();
    let restarted = store.work_facts(&repository).unwrap().activity;
    // Logins ignore case, as GitHub's do.
    store
        .unmute_author(&repository, &Login::new("Another-Author"))
        .unwrap();
    let after = store.work_facts(&repository).unwrap().activity;
    let elsewhere = RepositoryName::parse("python/mypy").unwrap();
    let in_another = store.work_facts(&elsewhere).unwrap().activity;

    store.close();
    let muted = |login: &Login, at| MutedAuthor {
        login: login.clone(),
        at,
    };
    assert_eq!(
        restarted.muted_authors,
        [muted(&other, later), muted(&author, now)],
        "a second mute never moves the moment back"
    );
    assert_eq!(
        restarted.last_seen,
        BTreeMap::from([(7, drawn), (8, drawn)])
    );
    assert_eq!(restarted.marked_unseen, BTreeMap::new());
    assert_eq!(restarted.muted, BTreeMap::new(), "no Mute on each item");
    assert_eq!(after.muted_authors, [muted(&author, now)]);
    assert_eq!(in_another.muted_authors, []);
}

#[test]
fn show_muted_starts_off_and_keeps_its_value_per_repository_through_a_restart() {
    let (path, folder) = temp_database("activity-show-muted");
    let repository = cpython();
    let elsewhere = RepositoryName::parse("python/mypy").unwrap();
    let store = Store::open(&path).unwrap();
    store.switch_show_muted(&repository, ShowMuted::On).unwrap();
    store.switch_show_muted(&repository, ShowMuted::On).unwrap();
    store.switch_show_muted(&elsewhere, ShowMuted::On).unwrap();
    store.switch_show_muted(&elsewhere, ShowMuted::Off).unwrap();
    store.close();

    let db = OpenStore::of(path, folder);
    let show_muted = |name: &RepositoryName| {
        #[expect(
            clippy::redundant_closure_for_method_calls,
            reason = "`read_snapshot` wants a closure over any snapshot lifetime, which the method path is not"
        )]
        let read = db
            .reader
            .read_snapshot(name, |snapshot| snapshot.show_muted());
        read.unwrap()
    };
    // Repository names ignore case, as GitHub's do.
    let shown = show_muted(&RepositoryName::parse("Python/CPython").unwrap());
    let switched_off = show_muted(&elsewhere);
    let never = show_muted(&RepositoryName::parse("python/typeshed").unwrap());
    db.close();

    assert_eq!(shown, ShowMuted::On);
    assert_eq!(switched_off, ShowMuted::Off);
    assert_eq!(never, ShowMuted::Off);
}

#[test]
fn a_muted_kind_from_a_later_version_is_left_alone() {
    let (path, _folder) = temp_database("activity-later-muted");
    let repository = cpython();
    Store::open(&path).unwrap().close();
    // This version has no way to write a kind it doesn't know.
    let raw = Connection::open(&path).unwrap();
    let inserted = raw
        .execute(
            "INSERT INTO muted (repository, kind, number, at)
                 VALUES (:repository, 'dependency_updates', 0, 0)",
            named_params! { ":repository": repository },
        )
        .unwrap();
    assert_eq!(inserted, 1);
    let read = muted(&raw, &repository, Items::All).unwrap();
    drop(raw);

    assert_eq!(read, BTreeMap::new());
}

/// Closed Issues `numbers`, Archived as they closed `now`.
fn archived_closed(store: &Store, numbers: &[u32], now: OffsetDateTime) {
    let closed = |number| IssueFacts {
        state: Some(IssueState::Closed),
        ..issue_facts(number)
    };
    let issues = numbers.iter().copied().map(closed).collect();
    store.save_issues(&cpython(), issues).unwrap();
    let keys: Vec<ItemKey> = (numbers.iter())
        .map(|number| ItemKey::Issue { number: *number })
        .collect();
    archived_on_closing(store, &keys, now);
}

/// Open PR `number` with `title`, as of `updated_at`.
fn titled(number: u32, title: &str, updated_at: OffsetDateTime) -> PullRequestFacts {
    PullRequestFacts {
        title: title.to_owned(),
        updated_at,
        ..pr_facts(number)
    }
}

#[test]
fn a_changed_pr_saved_for_the_first_time_is_an_opening_when_it_names_an_archived_issue() {
    let (path, _folder) = temp_database("activity-openings");
    let repository = cpython();
    let now = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    let store = Store::open(&path).unwrap();
    let held = titled(12, "gh-1: Fix it", now - Duration::hours(1));
    store.save_pull_requests(&repository, vec![held]).unwrap();
    archived_closed(&store, &[1], now);
    store
        .save_issues(&repository, vec![issue_facts(2)])
        .unwrap();

    let changed = vec![
        titled(10, "gh-2: Fix that", now),
        titled(11, "gh-1: Follow up", now),
        titled(12, "gh-1: Fix it", now),
    ];
    let saved = (changed, Vec::new());
    (store.save_changed_pull_requests(&repository, saved, Vec::new())).unwrap();
    let loaded = titled(13, "gh-1: Fix it long ago", now - Duration::days(900));
    store.save_pull_requests(&repository, vec![loaded]).unwrap();
    let openings = store.openings(&repository).unwrap();

    store.close();
    // Issue 2 isn't Archived, and the store held PR 12 before. PR 13 came with an Issue's tree, or with
    // an older batch.
    assert_eq!(openings, BTreeSet::from([11]));
}

#[test]
fn a_fetched_pr_is_an_opening_only_when_the_next_refresh_would_find_it_changed() {
    let (path, _folder) = temp_database("activity-unstored-openings");
    let repository = cpython();
    let now = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    let store = Store::open(&path).unwrap();
    archived_closed(&store, &[1], now);
    let fetch = |pr: PullRequestFacts| {
        let quiet = ItemActivity {
            number: pr.number,
            events: Vec::new(),
        };
        store
            .save_unstored_pull_request(&repository, (pr, quiet))
            .unwrap();
    };
    fetch(titled(10, "gh-1: Fix it before any sync", now));
    let synced = SyncState {
        started_at: now - Duration::hours(1),
        finished_at: now - Duration::hours(1),
        check: ChangeCheck::Skipped,
        refresh_under_way: false,
    };
    store.save_sync_state(&repository, synced).unwrap();

    fetch(titled(
        11,
        "gh-1: Fix it long ago",
        now - Duration::days(900),
    ));
    fetch(titled(12, "gh-1: Follow up", now));
    let lagging = now - Duration::hours(1) - Duration::minutes(1);
    fetch(titled(13, "gh-1: Fix it as the sync started", lagging));
    let openings = store.openings(&repository).unwrap();

    store.close();
    // PR 13 changed within the minutes the next refresh asks about again, as GitHub's search can lag. PR 11
    // is older than the last sync, and PR 10 came before any.
    assert_eq!(openings, BTreeSet::from([12, 13]));
}

#[test]
fn a_pr_that_opens_leaves_a_muted_authors_archived_issue_archived() {
    let (path, _folder) = temp_database("activity-brought-back-muted-author");
    let repository = cpython();
    let now = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    let store = Store::open(&path).unwrap();
    archived_closed(&store, &[1, 2], now);
    let theirs = IssueFacts {
        author: Some(Login::new("Some-Author")),
        state: Some(IssueState::Closed),
        ..issue_facts(1)
    };
    store.save_issues(&repository, vec![theirs]).unwrap();
    let opened = Opened {
        issues: vec![1, 2],
        openings: BTreeSet::new(),
    };
    // The user muted the author of Issue 1 after the sync read what it judged.
    let muting = AuthorMuting {
        author: Login::new("some-author"),
        marks: Vec::new(),
    };
    store.mute_author(&repository, muting, now).unwrap();

    store.bring_back(&repository, opened).unwrap();

    let archived = (store.work_facts(&repository).unwrap().activity).archived;
    store.close();
    assert_eq!(
        archived.into_keys().collect::<Vec<_>>(),
        [ItemKey::Issue { number: 1 }]
    );
}

#[test]
fn an_issue_a_pr_brought_back_stays_back_until_archive_mute_or_a_state_move() {
    let (path, _folder) = temp_database("activity-brought-back");
    let repository = cpython();
    let now = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    let store = Store::open(&path).unwrap();
    archived_closed(&store, &[1, 2, 3, 4, 5, 6], now);
    store
        .save_pull_requests(&repository, vec![titled(11, "gh-1, gh-2: Follow up", now)])
        .unwrap();
    let opened = Opened {
        issues: vec![1, 2, 3, 4, 5, 6],
        openings: BTreeSet::from([11]),
    };
    // The user muted Issue 5 and unarchived Issue 6 after the sync read what it judged.
    let muting = Muting {
        key: ItemKey::Issue { number: 5 },
        numbers: vec![5],
        up_to: Some(now),
        findings: vec![],
    };
    store.mute(&repository, muting, now).unwrap();
    (store.unarchive(&repository, ItemKey::Issue { number: 6 })).unwrap();
    let read_back = |store: &Store| {
        let repository = cpython();
        let read = store.call(move |connection| brought_back(connection, &repository));
        read.unwrap().unwrap()
    };

    store.bring_back(&repository, opened).unwrap();
    let back = read_back(&store);
    let archived = (store.work_facts(&repository).unwrap().activity).archived;
    let openings = store.openings(&repository).unwrap();
    let archiving = Archiving {
        key: ItemKey::Issue { number: 1 },
        numbers: vec![1],
        up_to: Some(now),
        put_away: PutAway::Now,
        findings: vec![],
    };
    store.archive(&repository, archiving, now).unwrap();
    let muting = Muting {
        key: ItemKey::Issue { number: 2 },
        numbers: vec![2],
        up_to: Some(now),
        findings: vec![],
    };
    store.mute(&repository, muting, now).unwrap();
    let reopened = IssueFacts {
        state: Some(IssueState::Open),
        updated_at: now,
        ..issue_facts(3)
    };
    store.save_issues(&repository, vec![reopened]).unwrap();
    let after = read_back(&store);

    store.close();
    assert_eq!(back, BTreeSet::from([1, 2, 3, 4]));
    let muted_stays = ItemKey::Issue { number: 5 };
    assert_eq!(archived.into_keys().collect::<Vec<_>>(), [muted_stays]);
    assert_eq!(openings, BTreeSet::new());
    assert_eq!(after, BTreeSet::from([4]));
}

#[test]
fn an_open_issue_a_pr_brought_back_leaves_the_mark_when_it_closes() {
    let (path, _folder) = temp_database("activity-brought-back-closes");
    let repository = cpython();
    let now = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    let store = Store::open(&path).unwrap();
    store
        .save_issues(&repository, vec![issue_facts(1)])
        .unwrap();
    archived_on_closing(&store, &[ItemKey::Issue { number: 1 }], now);
    let opened = Opened {
        issues: vec![1],
        openings: BTreeSet::new(),
    };
    store.bring_back(&repository, opened).unwrap();
    let closed = IssueFacts {
        state: Some(IssueState::Closed),
        updated_at: now,
        ..issue_facts(1)
    };

    store.save_issues(&repository, vec![closed]).unwrap();
    let read = store.call(move |connection| brought_back(connection, &cpython()));

    store.close();
    // The closing archives the Issue or leaves it out of the Inbox, as for any Issue that closes.
    assert_eq!(read.unwrap().unwrap(), BTreeSet::new());
}

#[test]
fn a_pin_survives_a_restart_per_repository_until_unpinned() {
    let (path, _folder) = temp_database("activity-pinned");
    let repository = cpython();
    let elsewhere = RepositoryName::parse("python/mypy").unwrap();
    let store = Store::open(&path).unwrap();
    store.pin(&repository, 7).unwrap();
    store.pin(&repository, 7).unwrap();
    store.pin(&repository, 8).unwrap();
    store.pin(&elsewhere, 9).unwrap();
    store.close();

    let store = Store::open(&path).unwrap();
    // Repository names ignore case, as GitHub's do.
    let restarted = pinned(&store, &RepositoryName::parse("Python/CPython").unwrap());
    let in_facts = store.work_facts(&repository).unwrap().activity.pinned;
    unpin(&store, &repository, 8);
    let after = pinned(&store, &repository);
    let in_another = pinned(&store, &elsewhere);

    store.close();
    assert_eq!(restarted, BTreeSet::from([7, 8]));
    assert_eq!(in_facts, BTreeSet::from([7, 8]));
    assert_eq!(after, BTreeSet::from([7]));
    assert_eq!(in_another, BTreeSet::from([9]));
}

#[test]
fn a_pin_waits_for_a_sync_to_read_its_tree_and_a_pin_made_again_waits_anew() {
    let (path, _folder) = temp_database("activity-pin-trees");
    let repository = cpython();
    let store = Store::open(&path).unwrap();
    store.pin(&repository, 7).unwrap();
    store.pin(&repository, 8).unwrap();
    let taken = pins_to_read(&store, &repository);
    // The user pins Issue 8 again while the sync reads the trees it took.
    unpin(&store, &repository, 8);
    store.pin(&repository, 8).unwrap();

    store.read_pin_trees(&repository, taken.clone()).unwrap();
    let left = pins_to_read(&store, &repository);

    store.close();
    assert_eq!(taken.keys().copied().collect::<Vec<_>>(), [7, 8]);
    assert_eq!(left.keys().copied().collect::<Vec<_>>(), [8]);
    assert_ne!(left.get(&8), taken.get(&8));
}

#[test]
fn a_pin_on_a_number_the_store_knows_names_no_issue_does_nothing_and_saving_one_issueless_drops_its_pin()
 {
    let (path, _folder) = temp_database("activity-pin-refused");
    let repository = cpython();
    let store = Store::open(&path).unwrap();
    store
        .save_pull_requests(&repository, vec![pr_facts(11)])
        .unwrap();
    store
        .save_issues_and_issueless(&repository, (vec![], vec![]), vec![12])
        .unwrap();
    store.pin(&repository, 13).unwrap();

    store.pin(&repository, 11).unwrap();
    store.pin(&repository, 12).unwrap();
    let refused = pinned(&store, &repository);
    store
        .save_issues_and_issueless(&repository, (vec![], vec![]), vec![13])
        .unwrap();
    let dropped = pinned(&store, &repository);

    store.close();
    assert_eq!(refused, BTreeSet::from([13]));
    assert_eq!(dropped, BTreeSet::new());
}

/// Issue `number` of CPython as a save finds it closed.
fn closed_issue(number: u32) -> IssueFacts {
    IssueFacts {
        state: Some(IssueState::Closed),
        ..issue_facts(number)
    }
}

/// The Archived items of CPython.
fn archived_keys(store: &Store) -> Vec<ItemKey> {
    let archived = store.work_facts(&cpython()).unwrap().activity.archived;
    archived.into_keys().collect()
}

#[test]
fn an_unpin_archives_a_closed_issue_whose_closing_its_pin_held_back() {
    let (path, _folder) = temp_database("activity-unpin-closed");
    let repository = cpython();
    let now = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    let store = Store::open(&path).unwrap();
    let issues = vec![
        issue_facts(1),
        issue_facts(2),
        issue_facts(3),
        issue_facts(4),
    ];
    store.save_issues(&repository, issues).unwrap();
    store
        .save_issues(&repository, vec![closed_issue(5)])
        .unwrap();
    for number in [1, 2, 3, 5] {
        store.pin(&repository, number).unwrap();
    }
    store
        .save_issues(&repository, vec![closed_issue(1), closed_issue(4)])
        .unwrap();
    // The sync leaves a Pinned issue's closing for the unpin.
    let to_judge = store.closings(&repository).unwrap();

    for number in [1, 2, 3, 5] {
        store.unpin(&repository, number, now).unwrap();
    }
    let archived = archived_keys(&store);
    let closings = store.closings(&repository).unwrap();

    store.close();
    // Issues 2 and 3 stayed open, Tsugiki first saw Issue 5 closed, and nobody pinned Issue 4.
    assert_eq!(to_judge, BTreeSet::from([4]));
    assert_eq!(archived, [ItemKey::Issue { number: 1 }]);
    assert_eq!(closings, BTreeSet::from([4]));
}

#[test]
fn a_pin_made_while_the_sync_judges_a_closing_keeps_the_issue_out_of_archived_until_the_unpin() {
    let (path, _folder) = temp_database("activity-pin-while-judging");
    let repository = cpython();
    let now = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    let store = Store::open(&path).unwrap();
    store
        .save_issues(&repository, vec![issue_facts(1)])
        .unwrap();
    store
        .save_issues(&repository, vec![closed_issue(1)])
        .unwrap();
    // The sync judged the closing by facts it read before the pin.
    let judged = Judged {
        archived: vec![ItemKey::Issue { number: 1 }],
        closings: BTreeSet::from([1]),
    };
    store.pin(&repository, 1).unwrap();
    // A pin made again keeps the closing kept during the first.
    store
        .save_issues(&repository, vec![issue_facts(1)])
        .unwrap();
    store
        .save_issues(&repository, vec![closed_issue(1)])
        .unwrap();
    store.pin(&repository, 1).unwrap();

    store.archive_closed(&repository, judged, now).unwrap();
    let pinned_through = archived_keys(&store);
    store.unpin(&repository, 1, now).unwrap();
    let unpinned = archived_keys(&store);

    store.close();
    assert_eq!(pinned_through, []);
    assert_eq!(unpinned, [ItemKey::Issue { number: 1 }]);
}

#[test]
fn the_sync_archives_nothing_whose_closing_an_unpin_used() {
    let (path, _folder) = temp_database("activity-unpin-used");
    let repository = cpython();
    let now = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    let store = Store::open(&path).unwrap();
    store
        .save_issues(&repository, vec![issue_facts(1)])
        .unwrap();
    store.pin(&repository, 1).unwrap();
    store
        .save_issues(&repository, vec![closed_issue(1)])
        .unwrap();
    // The sync judged the closing by facts it read after the unpin dropped the pin.
    let judged = Judged {
        archived: vec![ItemKey::Issue { number: 1 }],
        closings: BTreeSet::from([1]),
    };
    store.unpin(&repository, 1, now).unwrap();
    store
        .unarchive(&repository, ItemKey::Issue { number: 1 })
        .unwrap();

    store.archive_closed(&repository, judged, now).unwrap();
    let archived = archived_keys(&store);

    store.close();
    assert_eq!(archived, []);
}

#[test]
fn a_pin_forgets_a_closing_the_sync_hasnt_judged_so_the_unpin_leaves_the_issue_as_it_is() {
    let (path, _folder) = temp_database("activity-pin-forgets-closing");
    let repository = cpython();
    let now = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    let store = Store::open(&path).unwrap();
    store
        .save_issues(&repository, vec![issue_facts(1)])
        .unwrap();
    store
        .save_issues(&repository, vec![closed_issue(1)])
        .unwrap();
    let before = store.closings(&repository).unwrap();

    store.pin(&repository, 1).unwrap();
    store.unpin(&repository, 1, now).unwrap();
    let archived = archived_keys(&store);
    let after = store.closings(&repository).unwrap();

    store.close();
    assert_eq!(before, BTreeSet::from([1]));
    assert_eq!(archived, []);
    assert_eq!(after, BTreeSet::new());
}

#[test]
fn a_pin_unarchives_its_issue_and_takes_it_out_of_the_inbox_a_pr_brought_it_back_to() {
    let (path, _folder) = temp_database("activity-pin-unarchives");
    let repository = cpython();
    let now = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    let store = Store::open(&path).unwrap();
    archived_closed(&store, &[1, 2, 3], now);
    store
        .save_pull_requests(&repository, vec![titled(11, "gh-1, gh-2: Follow up", now)])
        .unwrap();
    let opened = Opened {
        issues: vec![1, 2],
        openings: BTreeSet::from([11]),
    };
    store.bring_back(&repository, opened).unwrap();

    store.pin(&repository, 2).unwrap();
    store.pin(&repository, 3).unwrap();
    let read = store.call(move |connection| brought_back(connection, &cpython()));
    let archived = (store.work_facts(&repository).unwrap().activity).archived;

    store.close();
    assert_eq!(read.unwrap().unwrap(), BTreeSet::from([1]));
    assert_eq!(archived, BTreeMap::new());
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn undo_archive_restores_visibility_marks_brought_back_and_findings_preserving_new_activity() {
    use crate::facts::CommitSha;
    use crate::facts::patch_ids::{Findings, Found, StaleFinding};

    let (path, _folder) = temp_database("activity-undo-archive");
    let repository = cpython();
    let t100 = OffsetDateTime::from_unix_timestamp(100).unwrap();
    let t150 = OffsetDateTime::from_unix_timestamp(150).unwrap();
    let t200 = OffsetDateTime::from_unix_timestamp(200).unwrap();
    let t250 = OffsetDateTime::from_unix_timestamp(250).unwrap();
    let store = Store::open(&path).unwrap();

    // Set up prior state: Issue #1 seen at t100, marked unseen at t150, brought back via Store::bring_back;
    // PR #2 has a stale finding.
    archived_closed(&store, &[1], t100);
    store
        .save_pull_requests(&repository, vec![titled(11, "gh-1: Follow up", t100)])
        .unwrap();
    store
        .bring_back(
            &repository,
            Opened {
                issues: vec![1],
                openings: BTreeSet::from([11]),
            },
        )
        .unwrap();
    store
        .mark_seen(
            &repository,
            Seeing {
                numbers: vec![1],
                up_to: Some(t100),
                findings: vec![],
            },
        )
        .unwrap();
    store
        .mark_unseen(&repository, Flagging::on(1), t150)
        .unwrap();
    let reviewed = CommitSha::parse("1111111111111111111111111111111111111111").unwrap();
    let head = CommitSha::parse("2222222222222222222222222222222222222222").unwrap();
    store
        .save_findings(
            &repository,
            Findings {
                found: vec![Found {
                    number: 2,
                    reviewed: reviewed.clone(),
                    head: head.clone(),
                }],
                ended: vec![],
            },
            t100,
        )
        .unwrap();
    let finding = StaleFinding {
        number: 2,
        reviewed,
        head,
        found_at: t100,
    };

    let undo = store
        .archive_with_undo(
            &repository,
            Archiving {
                key: ItemKey::Issue { number: 1 },
                numbers: vec![1, 2],
                up_to: Some(t200),
                put_away: PutAway::Now,
                findings: vec![finding],
            },
            t200,
        )
        .unwrap();

    // A sync brings new activity after the Archive.
    let new_comment = Activity {
        kind: ActivityKind::Comment,
        who: Login::parse("alice").unwrap(),
        at: t250,
    };
    store
        .call({
            let repository = repository.clone();
            let event = new_comment.clone();
            move |connection| {
                save(
                    connection,
                    &repository,
                    &[ItemActivity {
                        number: 1,
                        events: vec![event],
                    }],
                )
            }
        })
        .unwrap()
        .unwrap();

    assert_eq!(store.undo_hide(undo).unwrap(), Ok(()));

    let facts = store.work_facts(&repository).unwrap();
    assert!(
        !facts
            .activity
            .archived
            .contains_key(&ItemKey::Issue { number: 1 })
    );
    assert_eq!(facts.activity.last_seen.get(&1), Some(&t100));
    assert_eq!(facts.activity.last_seen.get(&2), None);
    assert_eq!(facts.activity.marked_unseen.get(&1), Some(&t150));
    assert_eq!(
        store
            .call({
                let repository = repository.clone();
                move |connection| brought_back(connection, &repository)
            })
            .unwrap()
            .unwrap(),
        BTreeSet::from([1])
    );
    let acknowledged: Option<String> = store
        .call({
            let repository = repository.clone();
            move |connection| {
                connection.query_row(
                    "SELECT acknowledged_head FROM stale_reviews WHERE repository = :repository AND number = 2",
                    named_params! { ":repository": repository },
                    |row| row.get(0),
                )
            }
        })
        .unwrap()
        .unwrap();
    assert_eq!(acknowledged, None);
    let events = store
        .call({
            let repository = repository.clone();
            move |connection| read(connection, &repository, 1)
        })
        .unwrap()
        .unwrap();
    assert_eq!(events, vec![new_comment]);
    store.close();
}

#[test]
fn undo_mute_restores_unmuted_and_prior_muted_state() {
    let (path, _folder) = temp_database("activity-undo-mute");
    let repository = cpython();
    let t100 = OffsetDateTime::from_unix_timestamp(100).unwrap();
    let t200 = OffsetDateTime::from_unix_timestamp(200).unwrap();
    let store = Store::open(&path).unwrap();

    let key = ItemKey::PullRequest { number: 5 };
    let first = store
        .mute_with_undo(
            &repository,
            Muting {
                key,
                numbers: vec![5],
                up_to: Some(t100),
                findings: vec![],
            },
            t100,
        )
        .unwrap();
    let second = store
        .mute_with_undo(
            &repository,
            Muting {
                key,
                numbers: vec![5],
                up_to: Some(t200),
                findings: vec![],
            },
            t200,
        )
        .unwrap();

    assert_eq!(store.undo_hide(second).unwrap(), Ok(()));
    assert_eq!(
        store
            .work_facts(&repository)
            .unwrap()
            .activity
            .muted
            .get(&key),
        Some(&t100)
    );

    assert_eq!(store.undo_hide(first).unwrap(), Ok(()));
    assert_eq!(
        store
            .work_facts(&repository)
            .unwrap()
            .activity
            .muted
            .get(&key),
        None
    );
    store.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn undo_refuses_on_conflicting_local_change_and_leaves_newer_state_intact() {
    let (path, _folder) = temp_database("activity-undo-conflict");
    let repository = cpython();
    let t100 = OffsetDateTime::from_unix_timestamp(100).unwrap();
    let t200 = OffsetDateTime::from_unix_timestamp(200).unwrap();
    let t300 = OffsetDateTime::from_unix_timestamp(300).unwrap();
    let store = Store::open(&path).unwrap();

    // Conflict on visibility: item unarchived after Archive.
    let key = ItemKey::Issue { number: 1 };
    let undo_vis = store
        .archive_with_undo(
            &repository,
            Archiving {
                key,
                numbers: vec![1, 2],
                up_to: Some(t100),
                put_away: PutAway::Now,
                findings: vec![],
            },
            t100,
        )
        .unwrap();
    store.unarchive(&repository, key).unwrap();
    assert_eq!(
        store.undo_hide(undo_vis).unwrap(),
        Err(UndoConflict::VisibilityChanged(UndoAction::Archive))
    );
    assert_eq!(
        store
            .work_facts(&repository)
            .unwrap()
            .activity
            .last_seen
            .get(&1),
        Some(&t100)
    );

    // Conflict on activity marks: PR #2 in the tree gets marked seen at a later time.
    let undo_seen = store
        .archive_with_undo(
            &repository,
            Archiving {
                key,
                numbers: vec![1, 2],
                up_to: Some(t200),
                put_away: PutAway::Now,
                findings: vec![],
            },
            t200,
        )
        .unwrap();
    store
        .mark_seen(
            &repository,
            Seeing {
                numbers: vec![2],
                up_to: Some(t300),
                findings: vec![],
            },
        )
        .unwrap();
    assert_eq!(
        store.undo_hide(undo_seen).unwrap(),
        Err(UndoConflict::ActivityMarksChanged)
    );
    // Newer state stays intact: Issue #1 stays archived and PR #2 keeps t300.
    let facts = store.work_facts(&repository).unwrap();
    assert!(facts.activity.archived.contains_key(&key));
    assert_eq!(facts.activity.last_seen.get(&2), Some(&t300));
    store.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn undo_restores_prior_archive_and_refuses_findings_conflict() {
    use crate::facts::CommitSha;
    use crate::facts::patch_ids::{Findings, Found, StaleFinding};

    let (path, _folder) = temp_database("activity-undo-findings-conflict");
    let repository = cpython();
    let key = ItemKey::Issue { number: 1 };
    let t100 = OffsetDateTime::from_unix_timestamp(100).unwrap();
    let t200 = OffsetDateTime::from_unix_timestamp(200).unwrap();
    let t300 = OffsetDateTime::from_unix_timestamp(300).unwrap();
    let store = Store::open(&path).unwrap();

    // Re-archiving an already-archived item restores its previous archived row on Undo.
    store
        .archive(
            &repository,
            Archiving {
                key,
                numbers: vec![1, 2],
                up_to: Some(t200),
                put_away: PutAway::Now,
                findings: vec![],
            },
            t200,
        )
        .unwrap();
    let before_rearchive = store
        .work_facts(&repository)
        .unwrap()
        .activity
        .archived
        .get(&key)
        .copied();
    let undo_rearchive = store
        .archive_with_undo(
            &repository,
            Archiving {
                key,
                numbers: vec![1, 2],
                up_to: Some(t300),
                put_away: PutAway::Now,
                findings: vec![],
            },
            t300,
        )
        .unwrap();
    assert_eq!(store.undo_hide(undo_rearchive).unwrap(), Ok(()));
    assert_eq!(
        store
            .work_facts(&repository)
            .unwrap()
            .activity
            .archived
            .get(&key)
            .copied(),
        before_rearchive
    );

    // FindingsChanged conflict + deduplication / non-matching finding coverage in patch_ids.
    let reviewed = CommitSha::parse("1111111111111111111111111111111111111111").unwrap();
    let head = CommitSha::parse("2222222222222222222222222222222222222222").unwrap();
    store
        .save_findings(
            &repository,
            Findings {
                found: vec![Found {
                    number: 2,
                    reviewed: reviewed.clone(),
                    head: head.clone(),
                }],
                ended: vec![],
            },
            t100,
        )
        .unwrap();
    let finding = StaleFinding {
        number: 2,
        reviewed: reviewed.clone(),
        head: head.clone(),
        found_at: t100,
    };
    let missing_finding = StaleFinding {
        number: 99,
        reviewed,
        head,
        found_at: t100,
    };
    let undo_finding = store
        .archive_with_undo(
            &repository,
            Archiving {
                key,
                numbers: vec![1, 2],
                up_to: Some(t300),
                put_away: PutAway::Now,
                findings: vec![finding.clone(), finding, missing_finding],
            },
            t300,
        )
        .unwrap();
    store
        .call({
            let repository = repository.clone();
            move |connection| {
                connection
                    .execute(
                        "UPDATE stale_reviews SET acknowledged_head = NULL
                         WHERE repository = :repository AND number = 2",
                        named_params! { ":repository": repository },
                    )
                    .map(drop)
            }
        })
        .unwrap()
        .unwrap();
    assert_eq!(
        store.undo_hide(undo_finding).unwrap(),
        Err(UndoConflict::FindingsChanged)
    );

    // Every conflict variant has a clear explanation.
    assert!(
        UndoConflict::VisibilityChanged(UndoAction::Archive)
            .message()
            .contains("archived")
    );
    assert!(
        UndoConflict::VisibilityChanged(UndoAction::Mute)
            .message()
            .contains("muted")
    );
    assert!(
        UndoConflict::ActivityMarksChanged
            .message()
            .contains("seen")
    );
    assert!(UndoConflict::FindingsChanged.message().contains("stale"));
    store.close();
}

#[test]
fn undo_mute_does_not_reinstate_brought_back_after_issue_reopens_and_closes_while_muted() {
    let (path, _folder) = temp_database("activity-undo-mute-state-moves");
    let repository = cpython();
    let t100 = OffsetDateTime::from_unix_timestamp(100).unwrap();
    let t200 = OffsetDateTime::from_unix_timestamp(200).unwrap();
    let store = Store::open(&path).unwrap();

    // Closed Issue #1 was brought back to the Inbox via Store::bring_back, then muted.
    archived_closed(&store, &[1], t100);
    store
        .save_pull_requests(&repository, vec![titled(11, "gh-1: Follow up", t100)])
        .unwrap();
    store
        .bring_back(
            &repository,
            Opened {
                issues: vec![1],
                openings: BTreeSet::from([11]),
            },
        )
        .unwrap();
    let undo = store
        .mute_with_undo(
            &repository,
            Muting {
                key: ItemKey::Issue { number: 1 },
                numbers: vec![1],
                up_to: Some(t100),
                findings: vec![],
            },
            t200,
        )
        .unwrap();

    // While muted, a sync sees the Issue reopen and close again.
    store
        .save_issues(&repository, vec![issue_facts(1)])
        .unwrap();
    store
        .save_issues(&repository, vec![closed_issue(1)])
        .unwrap();

    // Undo still unmutes Issue #1, but preserves the effect of the reopen/close transitions:
    // brought_back is not reinstated.
    assert_eq!(store.undo_hide(undo).unwrap(), Ok(()));
    assert!(
        !store
            .work_facts(&repository)
            .unwrap()
            .activity
            .muted
            .contains_key(&ItemKey::Issue { number: 1 })
    );
    let read = store
        .call({
            let repository = repository.clone();
            move |connection| brought_back(connection, &repository)
        })
        .unwrap()
        .unwrap();
    assert_eq!(read, BTreeSet::new());
    store.close();
}
