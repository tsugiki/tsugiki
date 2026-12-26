use std::collections::BTreeSet;

use rusqlite::named_params;

use super::*;
use crate::facts::activity::{ItemKey, PutAway, UndoAction};
use crate::store::activity::{
    self, Archiving, AuthorMuting, Flagging, Judged, Muting, Opened, Seeing,
};
use crate::store::testing::{at_second, migrated, temp_database};
use crate::store::{Store, reader};
use crate::testing::{cpython, gcmon, issue_facts, pr_facts};

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn records_all_local_triage_actions_newest_first_with_titles_and_authors() {
    let mut connection = migrated();
    let repo = cpython();
    let other = gcmon();
    let mut issue = issue_facts(10);
    issue.title = "Fix parser crash".to_owned();
    let mut pr = pr_facts(20);
    pr.title = "gh-10: Fix parser crash".to_owned();
    crate::store::issues::save(&mut connection, &repo, &[issue], &[]).unwrap();
    crate::store::pull_requests::save(&mut connection, &repo, &[pr], &[]).unwrap();

    let issue_key = ItemKey::Issue { number: 10 };
    let pr_key = ItemKey::PullRequest { number: 20 };
    let author = Login::new("noisy-bot");

    drop(
        activity::archive(
            &mut connection,
            &repo,
            &Archiving {
                key: issue_key,
                numbers: vec![10, 20],
                up_to: Some(at_second(100)),
                put_away: PutAway::Now,
                findings: vec![],
            },
            at_second(101),
        )
        .unwrap(),
    );
    drop(
        activity::archive(
            &mut connection,
            &repo,
            &Archiving {
                key: issue_key,
                numbers: vec![20],
                up_to: Some(at_second(102)),
                put_away: PutAway::AsBefore,
                findings: vec![],
            },
            at_second(102),
        )
        .unwrap(),
    );
    drop(
        activity::archive(
            &mut connection,
            &repo,
            &Archiving {
                key: issue_key,
                numbers: vec![10, 20],
                up_to: Some(at_second(102)),
                put_away: PutAway::AsBefore,
                findings: vec![],
            },
            at_second(103),
        )
        .unwrap(),
    );
    activity::unarchive(&mut connection, &repo, issue_key, at_second(104)).unwrap();
    // Duplicate unarchive on an item no longer archived records nothing.
    activity::unarchive(&mut connection, &repo, issue_key, at_second(105)).unwrap();
    drop(
        activity::mute(
            &mut connection,
            &repo,
            &Muting {
                key: pr_key,
                numbers: vec![20],
                up_to: Some(at_second(106)),
                findings: vec![],
            },
            at_second(106),
        )
        .unwrap(),
    );
    activity::unmute(&mut connection, &repo, pr_key, at_second(107)).unwrap();
    // Duplicate unmute records nothing.
    activity::unmute(&mut connection, &repo, pr_key, at_second(108)).unwrap();
    activity::mute_author(
        &mut connection,
        &repo,
        &AuthorMuting {
            author: author.clone(),
            marks: vec![],
        },
        at_second(109),
    )
    .unwrap();
    activity::unmute_author(&mut connection, &repo, &author, at_second(110)).unwrap();
    // Duplicate unmute author records nothing.
    activity::unmute_author(&mut connection, &repo, &author, at_second(111)).unwrap();
    activity::mark_seen(
        &mut connection,
        &repo,
        &Seeing {
            numbers: vec![20],
            up_to: Some(at_second(112)),
            findings: vec![],
        },
        at_second(112),
    )
    .unwrap();
    // Empty mark_seen records nothing.
    activity::mark_seen(
        &mut connection,
        &repo,
        &Seeing {
            numbers: vec![],
            up_to: None,
            findings: vec![],
        },
        at_second(113),
    )
    .unwrap();
    activity::mark_unseen(
        &mut connection,
        &repo,
        Flagging {
            number: 10,
            archived: Some(issue_key),
        },
        at_second(114),
    )
    .unwrap();
    activity::mark_unseen(&mut connection, &repo, Flagging::on(99), at_second(115)).unwrap();
    activity::pin(&mut connection, &repo, 10, at_second(116)).unwrap();
    // Pinning an already-pinned Issue or a PR records nothing.
    activity::pin(&mut connection, &repo, 10, at_second(117)).unwrap();
    activity::pin(&mut connection, &repo, 20, at_second(118)).unwrap();
    activity::unpin(&mut connection, &repo, 10, at_second(119)).unwrap();
    // Unpinning an unpinned Issue records nothing.
    activity::unpin(&mut connection, &repo, 10, at_second(120)).unwrap();

    // Another Repository's action stays out of `repo`'s history.
    activity::pin(&mut connection, &other, 1, at_second(121)).unwrap();

    // Sync-driven archive_closed and bring_back do not record user triage history.
    activity::archive_closed(
        &mut connection,
        &repo,
        &Judged {
            archived: vec![issue_key],
            closings: BTreeSet::from([10]),
        },
        at_second(122),
    )
    .unwrap();
    activity::bring_back(
        &mut connection,
        &repo,
        &Opened {
            issues: vec![10],
            openings: BTreeSet::new(),
        },
    )
    .unwrap();

    let history = read(&connection, &repo, ActionHistoryPage::Latest).unwrap();
    assert_eq!(history.older, None);
    let summary: Vec<(RecordedAction, OffsetDateTime, bool)> = history
        .entries
        .into_iter()
        .map(|entry| (entry.action, entry.at, entry.undone))
        .collect();
    assert_eq!(
        summary,
        vec![
            (
                RecordedAction::Item {
                    action: ItemAction::Unpin,
                    key: issue_key,
                    title: Some("Fix parser crash".to_owned()),
                },
                at_second(119),
                false,
            ),
            (
                RecordedAction::Item {
                    action: ItemAction::Pin,
                    key: issue_key,
                    title: Some("Fix parser crash".to_owned()),
                },
                at_second(116),
                false,
            ),
            (
                RecordedAction::Item {
                    action: ItemAction::MarkUnseen,
                    key: ItemKey::Issue { number: 99 },
                    title: None,
                },
                at_second(115),
                false,
            ),
            (
                RecordedAction::Item {
                    action: ItemAction::MarkUnseen,
                    key: issue_key,
                    title: Some("Fix parser crash".to_owned()),
                },
                at_second(114),
                false,
            ),
            (
                RecordedAction::Item {
                    action: ItemAction::MarkSeen,
                    key: pr_key,
                    title: Some("gh-10: Fix parser crash".to_owned()),
                },
                at_second(112),
                false,
            ),
            (
                RecordedAction::Author {
                    action: AuthorAction::UnmuteAuthor,
                    author: author.clone(),
                },
                at_second(110),
                false,
            ),
            (
                RecordedAction::Author {
                    action: AuthorAction::MuteAuthor,
                    author,
                },
                at_second(109),
                false,
            ),
            (
                RecordedAction::Item {
                    action: ItemAction::Unmute,
                    key: pr_key,
                    title: Some("gh-10: Fix parser crash".to_owned()),
                },
                at_second(107),
                false,
            ),
            (
                RecordedAction::Item {
                    action: ItemAction::Mute,
                    key: pr_key,
                    title: Some("gh-10: Fix parser crash".to_owned()),
                },
                at_second(106),
                false,
            ),
            (
                RecordedAction::Item {
                    action: ItemAction::Unarchive,
                    key: issue_key,
                    title: Some("Fix parser crash".to_owned()),
                },
                at_second(104),
                false,
            ),
            (
                RecordedAction::Item {
                    action: ItemAction::MarkSeen,
                    key: issue_key,
                    title: Some("Fix parser crash".to_owned()),
                },
                at_second(103),
                false,
            ),
            (
                RecordedAction::Item {
                    action: ItemAction::MarkSeen,
                    key: pr_key,
                    title: Some("gh-10: Fix parser crash".to_owned()),
                },
                at_second(102),
                false,
            ),
            (
                RecordedAction::Item {
                    action: ItemAction::Archive,
                    key: issue_key,
                    title: Some("Fix parser crash".to_owned()),
                },
                at_second(101),
                false,
            ),
        ]
    );
}

#[test]
fn undo_marks_the_original_entry_undone_in_place_and_refused_undo_leaves_it_alone() {
    let mut connection = migrated();
    let repo = cpython();
    let issue_key = ItemKey::Issue { number: 1 };
    let pr_key = ItemKey::PullRequest { number: 2 };

    let archived = activity::archive(
        &mut connection,
        &repo,
        &Archiving {
            key: issue_key,
            numbers: vec![1],
            up_to: Some(at_second(10)),
            put_away: PutAway::Now,
            findings: vec![],
        },
        at_second(10),
    )
    .unwrap();
    let muted = activity::mute(
        &mut connection,
        &repo,
        &Muting {
            key: pr_key,
            numbers: vec![2],
            up_to: Some(at_second(20)),
            findings: vec![],
        },
        at_second(20),
    )
    .unwrap();
    activity::pin(&mut connection, &repo, 3, at_second(30)).unwrap();

    // Undo the Archive: marks entry #1 undone while preserving its original position at the bottom.
    assert_eq!(
        activity::undo_hide(&mut connection, &archived, at_second(40)).unwrap(),
        Ok(())
    );

    // Cause a conflict on the Mute (unmute it first), then try to Undo: conflict leaves Mute not undone.
    activity::unmute(&mut connection, &repo, pr_key, at_second(50)).unwrap();
    let refused = activity::undo_hide(&mut connection, &muted, at_second(60)).unwrap();
    assert_eq!(
        refused,
        Err(activity::UndoConflict::VisibilityChanged(UndoAction::Mute))
    );

    let history = read(&connection, &repo, ActionHistoryPage::Latest).unwrap();
    let item = |action, key| RecordedAction::Item {
        action,
        key,
        title: None,
    };
    assert_eq!(
        crate::testing::history_actions(history),
        vec![
            (item(ItemAction::Unmute, pr_key), false),
            (item(ItemAction::Pin, ItemKey::Issue { number: 3 }), false),
            (item(ItemAction::Mute, pr_key), false),
            (item(ItemAction::Archive, issue_key), true),
        ]
    );
}

#[test]
fn pages_older_entries_and_rereads_through_a_cursor_across_restarts() {
    let (path, _folder) = temp_database("action-history-restart");
    let repo = cpython();
    let store = Store::open(&path).unwrap();
    for number in 1..=5 {
        store.pin(&repo, number).unwrap();
    }
    store.close();

    // Reopen across a restart and read via StoreReader.
    let store = Store::open(&path).unwrap();
    let (to_open, store_reader) = reader();
    let open_reader = to_open.open(&path).unwrap();

    let all = store_reader
        .action_history(&repo, ActionHistoryPage::Latest)
        .unwrap();
    assert_eq!(all.older, None);
    assert_eq!(all.entries.len(), 5);
    assert_eq!(
        all.entries
            .iter()
            .map(|e| match &e.action {
                RecordedAction::Item { key, .. } => key.number(),
                RecordedAction::Author { .. } => 0,
            })
            .collect::<Vec<_>>(),
        vec![5, 4, 3, 2, 1]
    );

    open_reader.close();
    store.close();
}

#[test]
fn paginates_latest_and_older_with_a_limit() {
    let mut connection = migrated();
    let repo = cpython();
    for number in 1..=5 {
        activity::pin(&mut connection, &repo, number, at_second(i64::from(number))).unwrap();
    }

    let first = read_with_limit(&connection, &repo, ActionHistoryPage::Latest, 2).unwrap();
    assert_eq!(first.entries.len(), 2);
    let cursor1 = first.older.unwrap();
    assert_eq!(cursor1, first.entries[1].id);

    let second = read_with_limit(
        &connection,
        &repo,
        ActionHistoryPage::Older { after: cursor1 },
        2,
    )
    .unwrap();
    assert_eq!(second.entries.len(), 2);
    let cursor2 = second.older.unwrap();
    assert_eq!(cursor2, second.entries[1].id);

    let third = read_with_limit(
        &connection,
        &repo,
        ActionHistoryPage::Older { after: cursor2 },
        2,
    )
    .unwrap();
    assert_eq!(third.entries.len(), 1);
    assert_eq!(third.older, None);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn reads_bounded_updates_for_newer_and_affected_entries() {
    let mut connection = migrated();
    let repo = cpython();
    let other = gcmon();
    let mut issue1 = issue_facts(1);
    issue1.title = "Old title".to_owned();
    crate::store::issues::save(&mut connection, &repo, &[issue1], &[]).unwrap();

    let archived = activity::archive(
        &mut connection,
        &repo,
        &Archiving {
            key: ItemKey::Issue { number: 1 },
            numbers: vec![1],
            up_to: Some(at_second(1)),
            put_away: PutAway::Now,
            findings: vec![],
        },
        at_second(1),
    )
    .unwrap();
    activity::pin(&mut connection, &repo, 2, at_second(2)).unwrap();
    activity::pin(&mut connection, &repo, 3, at_second(3)).unwrap();
    activity::pin(&mut connection, &other, 99, at_second(4)).unwrap();
    let other_id = read(&connection, &other, ActionHistoryPage::Latest)
        .unwrap()
        .entries[0]
        .id;

    let initial = read(&connection, &repo, ActionHistoryPage::Latest).unwrap();
    let newest = initial.entries[0].id;
    let middle = initial.entries[1].id;
    let oldest = initial.entries[2].id;

    // Unrelated updates return no rows when nothing newer exists and no loaded IDs were affected.
    let quiet = read(
        &connection,
        &repo,
        ActionHistoryPage::Updates {
            after: newest,
            ids: vec![],
        },
    )
    .unwrap();
    assert_eq!(quiet.entries.len(), 0);
    assert_eq!(quiet.older, None);

    // A new action, an Undo on an older row, and a title update return only the delta rows, deduplicated
    // and ordered newest first even when requested IDs are unsorted or repeated.
    activity::pin(&mut connection, &repo, 6, at_second(5)).unwrap();
    assert_eq!(
        activity::undo_hide(&mut connection, &archived, at_second(6)).unwrap(),
        Ok(())
    );
    let mut renamed = issue_facts(1);
    renamed.title = "New title".to_owned();
    crate::store::issues::save(&mut connection, &repo, &[renamed], &[]).unwrap();

    let new_pin_id = read_with_limit(&connection, &repo, ActionHistoryPage::Latest, 1)
        .unwrap()
        .entries[0]
        .id;
    let delta = read(
        &connection,
        &repo,
        ActionHistoryPage::Updates {
            after: newest,
            ids: vec![
                oldest,
                middle,
                oldest,
                new_pin_id,
                other_id,
                ActionHistoryId::new(999_999),
            ],
        },
    )
    .unwrap();
    assert_eq!(delta.older, None);
    assert_eq!(
        crate::testing::history_actions(delta),
        vec![
            (
                RecordedAction::Item {
                    action: ItemAction::Pin,
                    key: ItemKey::Issue { number: 6 },
                    title: None,
                },
                false,
            ),
            (
                RecordedAction::Item {
                    action: ItemAction::Pin,
                    key: ItemKey::Issue { number: 2 },
                    title: None,
                },
                false,
            ),
            (
                RecordedAction::Item {
                    action: ItemAction::Archive,
                    key: ItemKey::Issue { number: 1 },
                    title: Some("New title".to_owned()),
                },
                true,
            ),
        ]
    );

    // Multi-batch ID lookups preserve descending order across batch boundaries.
    let all_ids: Vec<i64> = [new_pin_id, newest, middle, oldest]
        .into_iter()
        .map(ActionHistoryId::get)
        .collect();
    let batched = read_ids_in_batches(&connection, &repo, &all_ids, 2).unwrap();
    let batched_ids: Vec<i64> = batched.into_iter().map(|entry| entry.id.get()).collect();
    assert_eq!(batched_ids, all_ids);
}

#[test]
fn skips_rows_from_future_versions_with_unknown_kinds_or_missing_targets() {
    let mut connection = migrated();
    let repo = cpython();
    activity::pin(&mut connection, &repo, 1, at_second(10)).unwrap();
    for (action, target_kind, item_number, author) in [
        ("future_action", "issue", Some(2_u32), None),
        ("pin", "issue", None, None),
        ("future_author_action", "author", None, Some("octocat")),
        ("mute_author", "author", None, None),
        ("archive", "future_target", None, None),
    ] {
        assert_eq!(
            connection
                .execute(
                    "INSERT INTO action_history (repository, action, target_kind, item_number, author, at)
                     VALUES (:repository, :action, :target_kind, :item_number, :author, :at)",
                    named_params! {
                        ":repository": repo,
                        ":action": action,
                        ":target_kind": target_kind,
                        ":item_number": item_number,
                        ":author": author,
                        ":at": UnixMillis(at_second(20)),
                    },
                )
                .unwrap(),
            1
        );
    }

    let history = read(&connection, &repo, ActionHistoryPage::Latest).unwrap();
    assert_eq!(history.entries.len(), 1);
    assert_eq!(
        history.entries[0].action,
        RecordedAction::Item {
            action: ItemAction::Pin,
            key: ItemKey::Issue { number: 1 },
            title: None,
        }
    );
}
