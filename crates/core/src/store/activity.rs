//! The store's part of New activity: Last seen, Marked unseen, the timeline GitHub reported, and when a
//! first sync began. Issues and PRs share their numbers in a Repository, so a number says which item a row is
//! about.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{OptionalExtension, Row, Transaction, named_params};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use super::Connection;
use super::action_history;
use super::columns::{Items, UnixMillis, UnixTime};
use super::failed_checks;
use super::patch_ids::{
    acknowledge_in, unacknowledge_in, unacknowledged_findings_in, verify_acknowledged_in,
};
use crate::facts::activity::{
    ActionHistoryId, Activity, ActivityFacts, ActivityKind, Archive, AuthorAction, ItemAction,
    ItemActivity, ItemKey, MutedAuthor, PutAway, ShowMuted, UndoAction,
};
use crate::facts::issues::IssueState;
use crate::facts::patch_ids::StaleFinding;
use crate::login::Login;
use crate::repository::RepositoryName;

/// A timeline's events stay after GitHub's answer stops listing them, because an answer only gives the last
/// few. `target` is empty except on a failed Bot backport. `first_syncs` starts from each Repository's last
/// sync, because nothing older is new to someone who already has it.
///
/// `noticed_at` is the time New activity goes by. It's `at`, apart from a commit that turns up on a PR
/// Tsugiki already holds: a commit's date comes from its author's machine and says nothing about when it was
/// pushed, so one made before Last seen and pushed after it would otherwise never count.
pub(super) const SCHEMA: &str = "
    CREATE TABLE last_seen (
        repository TEXT NOT NULL COLLATE NOCASE,
        number INTEGER NOT NULL,
        at INTEGER NOT NULL,
        PRIMARY KEY (repository, number)
    ) WITHOUT ROWID;
    CREATE TABLE activity (
        repository TEXT NOT NULL COLLATE NOCASE,
        number INTEGER NOT NULL,
        kind TEXT NOT NULL,
        target TEXT NOT NULL,
        who TEXT NOT NULL,
        at INTEGER NOT NULL,
        noticed_at INTEGER NOT NULL,
        PRIMARY KEY (repository, number, kind, target, who, at)
    ) WITHOUT ROWID;
    CREATE TABLE first_syncs (
        repository TEXT NOT NULL COLLATE NOCASE PRIMARY KEY,
        started_at INTEGER NOT NULL
    ) WITHOUT ROWID;
    INSERT INTO first_syncs (repository, started_at) SELECT repository, started_at FROM sync_state;
    ALTER TABLE pull_requests ADD COLUMN ci_finished_at INTEGER;
";

/// The items the user marked unseen, each with the moment of the flag, which Needs attention counts from.
/// Like Last seen, it is the user's own state, kept in Tsugiki only.
pub(super) const MARKED_UNSEEN: &str = "
    CREATE TABLE marked_unseen (
        repository TEXT NOT NULL COLLATE NOCASE,
        number INTEGER NOT NULL,
        at INTEGER NOT NULL,
        PRIMARY KEY (repository, number)
    ) WITHOUT ROWID;
";

/// The moment the user last acknowledged what stands on each item: a Review request, a Stale review, failed
/// CI on an Own PR (#865). Mark Seen moves it with Last seen, and a write to GitHub (#395) moves Last seen
/// alone. Null until the user marks the item seen, so what stood before this column still Needs attention.
pub(super) const ACKNOWLEDGED: &str = "ALTER TABLE last_seen ADD COLUMN acknowledged_at INTEGER;";

/// The items the user archived (#490), each under the key that names it, with the moment Archive marked it
/// seen up to. Like Last seen, it is the user's own state, kept in Tsugiki only.
pub(super) const ARCHIVED: &str = "
    CREATE TABLE archived (
        repository TEXT NOT NULL COLLATE NOCASE,
        kind TEXT NOT NULL,
        number INTEGER NOT NULL,
        at INTEGER NOT NULL,
        PRIMARY KEY (repository, kind, number)
    ) WITHOUT ROWID;
";

/// When the user put each archived item away, which orders the Archived view (#491), in milliseconds, so
/// two archives in one second keep their order. An item archived before this column goes by the moment
/// Archive marked it seen up to.
pub(super) const ARCHIVED_AT: &str = "
    ALTER TABLE archived ADD COLUMN archived_at INTEGER NOT NULL DEFAULT 0;
    UPDATE archived SET archived_at = at * 1000;
";

/// The items the user muted (#492), each under the key Archive keeps its items under, with the moment Mute
/// marked it seen up to: a Review request or an assignment that starts after it shows the item again.
pub(super) const MUTED: &str = "
    CREATE TABLE muted (
        repository TEXT NOT NULL COLLATE NOCASE,
        kind TEXT NOT NULL,
        number INTEGER NOT NULL,
        at INTEGER NOT NULL,
        PRIMARY KEY (repository, kind, number)
    ) WITHOUT ROWID;
";

/// The people and bots whose items the user muted in each Repository (#494), with the moment of the mute: a
/// Review request or an assignment that starts after it shows their item again. Their items count as Muted
/// from the author each holds, so no row of `muted` stands for them.
pub(super) const MUTED_AUTHORS: &str = "
    CREATE TABLE muted_authors (
        repository TEXT NOT NULL COLLATE NOCASE,
        login TEXT NOT NULL COLLATE NOCASE,
        at INTEGER NOT NULL,
        PRIMARY KEY (repository, login)
    ) WITHOUT ROWID;
";

/// The Repositories whose Inbox shows the rows Muted authors wrote (#825): "Show muted" is on for each one
/// listed, and off for the rest.
pub(super) const SHOW_MUTED: &str = "
    CREATE TABLE show_muted (
        repository TEXT NOT NULL COLLATE NOCASE PRIMARY KEY
    ) WITHOUT ROWID;
";

/// The user's Pinned issues (#488), each with whether a sync has read its whole tree since the pin, as for
/// the user's own Issues. Each pin has an id of its own, never used again, so a pin made again after an
/// unpin is another.
pub(super) const PINNED: &str = "
    CREATE TABLE pinned (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        repository TEXT NOT NULL COLLATE NOCASE,
        number INTEGER NOT NULL,
        tree_read INTEGER NOT NULL DEFAULT 0,
        UNIQUE (repository, number)
    );
";

/// The Issues and PRs a save found closed that the store held open (#820), until the sync judges whether
/// each closing archives an item. The sync judges right after the step that saved them, while the facts
/// still say what put the item in Reach, and a closing left unjudged waits for the next step that saves.
/// The closing of a Pinned issue waits for the unpin, which archives the Issue (#488).
pub(super) const CLOSINGS: &str = "
    CREATE TABLE closings (
        repository TEXT NOT NULL COLLATE NOCASE,
        number INTEGER NOT NULL,
        PRIMARY KEY (repository, number)
    ) WITHOUT ROWID;
";

/// The PRs a save stored for the first time that name an Archived Issue (#823), until the sync judges
/// whether each opened on that Issue under the Repository's Conventions, as it judges closings. And the
/// Issues a PR that opened brought back to the Inbox, which lists them while closed, until the user archives
/// or mutes them, or they open or close.
pub(super) const OPENINGS: &str = "
    CREATE TABLE openings (
        repository TEXT NOT NULL COLLATE NOCASE,
        number INTEGER NOT NULL,
        PRIMARY KEY (repository, number)
    ) WITHOUT ROWID;
    CREATE TABLE brought_back (
        repository TEXT NOT NULL COLLATE NOCASE,
        number INTEGER NOT NULL,
        PRIMARY KEY (repository, number)
    ) WITHOUT ROWID;
";

const ISSUE: &str = "issue";
const PULL_REQUEST: &str = "pull_request";

const COMMIT: &str = "commit";
const COMMENT: &str = "comment";
const REVIEW: &str = "review";
const READY_FOR_REVIEW: &str = "ready_for_review";
const BACKPORT_FAILED: &str = "backport_failed";
const REVIEW_REQUESTED: &str = "review_requested";
const ASSIGNED: &str = "assigned";
const MENTIONED: &str = "mentioned";

/// `kind` as its two columns.
fn columns_of(kind: &ActivityKind) -> (&'static str, &str) {
    match kind {
        ActivityKind::Commit => (COMMIT, ""),
        ActivityKind::Comment => (COMMENT, ""),
        ActivityKind::Review => (REVIEW, ""),
        ActivityKind::ReadyForReview => (READY_FOR_REVIEW, ""),
        ActivityKind::BackportFailed { target } => (BACKPORT_FAILED, target),
        ActivityKind::ReviewRequested => (REVIEW_REQUESTED, ""),
        ActivityKind::Assigned => (ASSIGNED, ""),
        ActivityKind::Mentioned => (MENTIONED, ""),
    }
}

/// Keeps each event in `items` that the store doesn't have yet.
pub(super) fn save(
    connection: &Connection,
    repository: &RepositoryName,
    items: &[ItemActivity],
) -> rusqlite::Result<()> {
    for item in items {
        for event in &item.events {
            save_event(connection, repository, item.number, event)?;
        }
    }
    Ok(())
}

pub(super) fn save_event(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
    event: &Activity,
) -> rusqlite::Result<()> {
    let (kind, target) = columns_of(&event.kind);
    connection
        .execute(
            "INSERT OR IGNORE INTO activity (repository, number, kind, target, who, at, noticed_at)
             VALUES (:repository, :number, :kind, :target, :who, :at, CASE
                 WHEN :kind = 'commit'
                     AND EXISTS (SELECT 1 FROM pull_requests
                                 WHERE repository = :repository AND number = :number)
                     AND EXISTS (SELECT 1 FROM first_syncs WHERE repository = :repository)
                 THEN :now ELSE :at END)",
            named_params! {
                ":repository": repository,
                ":number": number,
                ":kind": kind,
                ":target": target,
                ":who": event.who,
                ":at": event.at.unix_timestamp(),
                ":now": OffsetDateTime::now_utc().unix_timestamp(),
            },
        )
        .map(drop)
}

fn event_in(row: &Row<'_>) -> rusqlite::Result<Option<Activity>> {
    let UnixTime(at) = row.get("at")?;
    let kind: String = row.get("kind")?;
    let kind = match kind.as_str() {
        COMMIT => ActivityKind::Commit,
        COMMENT => ActivityKind::Comment,
        REVIEW => ActivityKind::Review,
        READY_FOR_REVIEW => ActivityKind::ReadyForReview,
        BACKPORT_FAILED => ActivityKind::BackportFailed {
            target: row.get("target")?,
        },
        REVIEW_REQUESTED => ActivityKind::ReviewRequested,
        ASSIGNED => ActivityKind::Assigned,
        MENTIONED => ActivityKind::Mentioned,
        // A later version's kind means nothing to this one, and the row stays for it.
        _ => return Ok(None),
    };
    let who: Login = row.get("who")?;
    Ok(Some(Activity { kind, who, at }))
}

#[cfg(test)]
const SELECT_EVENTS: &str = "SELECT kind, target, who, noticed_at AS at FROM activity
     WHERE repository = :repository AND number = :number ORDER BY noticed_at, kind, target, who";

/// The events kept for item `number`, each at the time New activity goes by, oldest first.
#[cfg(test)]
pub(super) fn read(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<Vec<Activity>> {
    let mut statement = connection.prepare(SELECT_EVENTS)?;
    let asked = named_params! { ":repository": repository, ":number": number };
    let rows = statement.query_map(asked, event_in)?;
    let events: Vec<Option<Activity>> = rows.collect::<rusqlite::Result<_>>()?;
    Ok(events.into_iter().flatten().collect())
}

/// Resolves `number` in `repository` to a PR if the store holds it as one, or an Issue otherwise (#1172).
fn resolve_item_key(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<ItemKey> {
    let is_pr = connection
        .query_row(
            "SELECT 1 FROM pull_requests WHERE repository = :repository AND number = :number",
            named_params! { ":repository": repository, ":number": number },
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    Ok(if is_pr {
        ItemKey::PullRequest { number }
    } else {
        ItemKey::Issue { number }
    })
}

/// Mark Seen on `seeing`'s numbers, all at once: clears their Marked unseen, and moves their Last seen and
/// the moment the user acknowledged them on to its `up_to`, if it's given. Neither moves back. It
/// acknowledges each of its findings where the store still keeps that finding (#908), and records the action
/// in Action history (#1172).
pub(super) fn mark_seen(
    connection: &mut Connection,
    repository: &RepositoryName,
    seeing: &Seeing,
    now: OffsetDateTime,
) -> rusqlite::Result<()> {
    let Seeing {
        numbers,
        up_to,
        findings,
    } = seeing;
    let transaction = connection.transaction()?;
    mark_seen_in(&transaction, repository, numbers, *up_to)?;
    acknowledge_in(&transaction, repository, findings)?;
    if let Some(&number) = numbers.first() {
        let key = resolve_item_key(&transaction, repository, number)?;
        action_history::record(
            &transaction,
            repository,
            action_history::ActionEntry::Item(ItemAction::MarkSeen, key),
            now,
        )
        .map(drop)?;
    }
    transaction.commit()
}

/// Mark Seen on `numbers`, as `mark_seen` says, in a transaction of the caller's.
fn mark_seen_in(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
    numbers: &[u32],
    up_to: Option<OffsetDateTime>,
) -> rusqlite::Result<()> {
    for number in numbers {
        let item = named_params! { ":repository": repository, ":number": number };
        transaction
            .execute(
                "DELETE FROM marked_unseen WHERE repository = :repository AND number = :number",
                item,
            )
            .map(drop)?;
        if let Some(at) = up_to {
            transaction
                .execute(
                    "INSERT INTO last_seen (repository, number, at, acknowledged_at)
                     VALUES (:repository, :number, :at, :at)
                     ON CONFLICT (repository, number) DO UPDATE SET
                         at = MAX(at, excluded.at),
                         acknowledged_at = MAX(COALESCE(acknowledged_at, excluded.at), excluded.at)",
                    named_params! {
                        ":repository": repository,
                        ":number": number,
                        ":at": at.unix_timestamp(),
                    },
                )
                .map(drop)?;
        }
    }
    Ok(())
}

/// Moves Last seen on `number` to `at` without moving it back, and clears Marked unseen, in a transaction
/// that saves an accepted write (#395). Leaves `acknowledged_at` and Stale review acknowledgements as they
/// were.
pub(super) fn seen_by_write_in(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
    number: u32,
    at: OffsetDateTime,
) -> rusqlite::Result<()> {
    transaction
        .execute(
            "DELETE FROM marked_unseen WHERE repository = :repository AND number = :number",
            named_params! { ":repository": repository, ":number": number },
        )
        .map(drop)?;
    transaction
        .execute(
            "INSERT INTO last_seen (repository, number, at)
             VALUES (:repository, :number, :at)
             ON CONFLICT (repository, number) DO UPDATE SET at = MAX(at, excluded.at)",
            named_params! {
                ":repository": repository,
                ":number": number,
                ":at": at.unix_timestamp(),
            },
        )
        .map(drop)
}

/// What Mark Unseen writes: the flag on Issue or PR `number`, and the unarchive of `archived`, the item that
/// holds it if the window draws that Archived, as a flag on a PR in an Archived Issue's tree would otherwise
/// leave the Issue archived (#491).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flagging {
    pub number: u32,
    pub archived: Option<ItemKey>,
}

impl Flagging {
    /// The flag on Issue or PR `number`, with no item drawn Archived to unarchive.
    pub fn on(number: u32) -> Self {
        Self {
            number,
            archived: None,
        }
    }
}

/// Flags `flagging`'s Issue or PR Marked unseen from `at`, and unarchives it and the item it names. Marking
/// it again starts the flag afresh.
pub(super) fn mark_unseen(
    connection: &mut Connection,
    repository: &RepositoryName,
    flagging: Flagging,
    at: OffsetDateTime,
) -> rusqlite::Result<()> {
    let Flagging { number, archived } = flagging;
    let transaction = connection.transaction()?;
    if let Some(key) = archived {
        unarchive_in(&transaction, repository, key).map(drop)?;
    }
    transaction
        .execute(
            "INSERT INTO marked_unseen (repository, number, at) VALUES (:repository, :number, :at)
             ON CONFLICT (repository, number) DO UPDATE SET at = excluded.at",
            named_params! {
                ":repository": repository,
                ":number": number,
                ":at": at.unix_timestamp(),
            },
        )
        .map(drop)?;
    transaction
        .execute(
            "DELETE FROM archived WHERE repository = :repository AND number = :number",
            named_params! { ":repository": repository, ":number": number },
        )
        .map(drop)?;
    let key = match archived {
        Some(key) if key.number() == number => key,
        _ => resolve_item_key(&transaction, repository, number)?,
    };
    action_history::record(
        &transaction,
        repository,
        action_history::ActionEntry::Item(ItemAction::MarkUnseen, key),
        at,
    )
    .map(drop)?;
    transaction.commit()
}

/// `key` as its two columns.
fn key_columns(key: ItemKey) -> (&'static str, u32) {
    match key {
        ItemKey::Issue { number } => (ISSUE, number),
        ItemKey::PullRequest { number } => (PULL_REQUEST, number),
    }
}

/// What Archive writes: the item `key` names, Mark Seen on `numbers`, the item and its tree, up to `up_to` as
/// the window drew it, and when it puts the item away. It acknowledges `findings`, the Stale reviews the
/// window drew there (#908).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archiving {
    pub key: ItemKey,
    pub numbers: Vec<u32>,
    pub up_to: Option<OffsetDateTime>,
    pub put_away: PutAway,
    pub findings: Vec<StaleFinding>,
}

/// Why Undo refused to restore a captured Archive or Mute (#1071).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UndoConflict {
    VisibilityChanged(UndoAction),
    ActivityMarksChanged,
    FindingsChanged,
}

impl UndoConflict {
    /// A short explanation for the user of why Undo is unavailable.
    pub fn message(self) -> &'static str {
        match self {
            Self::VisibilityChanged(UndoAction::Archive) => {
                "Can't undo: this item's archived state changed since you archived it."
            }
            Self::VisibilityChanged(UndoAction::Mute) => {
                "Can't undo: this item's muted state changed since you muted it."
            }
            Self::ActivityMarksChanged => {
                "Can't undo: seen marks on this item or its tree changed since the action."
            }
            Self::FindingsChanged => {
                "Can't undo: stale review acknowledgements changed since the action."
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LastSeenRow {
    at: i64,
    acknowledged_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ArchivedRow {
    at: i64,
    archived_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SeenSnapshot {
    number: u32,
    before_last_seen: Option<LastSeenRow>,
    after_last_seen: Option<LastSeenRow>,
    before_marked_unseen: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum HiddenSnapshot {
    Archived {
        before: Option<ArchivedRow>,
        after: ArchivedRow,
    },
    Muted {
        before: Option<i64>,
        after: i64,
    },
}

/// Local state captured in the same Store transaction as Archive or Mute so Undo can verify nothing
/// conflicted and restore the prior state in one transaction (#1071).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HideUndo {
    pub repository: RepositoryName,
    pub key: ItemKey,
    pub numbers: Vec<u32>,
    /// The Action history entry recorded by this Archive or Mute, marked Undone when Undo succeeds (#1172).
    history_id: ActionHistoryId,
    hidden: HiddenSnapshot,
    before_brought_back: bool,
    /// Number of open/close state transitions observed on `key` when captured, so Undo does not reinstate
    /// `brought_back` after a later reopen or close transition ended it (#1071).
    state_moves: i64,
    seen: Vec<SeenSnapshot>,
    acknowledged_findings: Vec<StaleFinding>,
}

impl HideUndo {
    /// Which action this entry undoes.
    pub fn action(&self) -> UndoAction {
        match self.hidden {
            HiddenSnapshot::Archived { .. } => UndoAction::Archive,
            HiddenSnapshot::Muted { .. } => UndoAction::Mute,
        }
    }

    /// Whether undoing this entry moves Reach (Mute leaves Reach; undoing it puts the tree back).
    pub fn moves_reach(&self) -> bool {
        matches!(self.hidden, HiddenSnapshot::Muted { .. })
    }
}

fn read_last_seen(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<Option<LastSeenRow>> {
    transaction
        .query_row(
            "SELECT at, acknowledged_at FROM last_seen WHERE repository = :repository AND number = :number",
            named_params! { ":repository": repository, ":number": number },
            |row| {
                Ok(LastSeenRow {
                    at: row.get("at")?,
                    acknowledged_at: row.get("acknowledged_at")?,
                })
            },
        )
        .optional()
}

fn read_marked_unseen(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<Option<i64>> {
    transaction
        .query_row(
            "SELECT at FROM marked_unseen WHERE repository = :repository AND number = :number",
            named_params! { ":repository": repository, ":number": number },
            |row| row.get("at"),
        )
        .optional()
}

fn read_archived_row(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
    key: ItemKey,
) -> rusqlite::Result<Option<ArchivedRow>> {
    let (kind, number) = key_columns(key);
    transaction
        .query_row(
            "SELECT at, archived_at FROM archived
             WHERE repository = :repository AND kind = :kind AND number = :number",
            named_params! { ":repository": repository, ":kind": kind, ":number": number },
            |row| {
                Ok(ArchivedRow {
                    at: row.get("at")?,
                    archived_at: row.get("archived_at")?,
                })
            },
        )
        .optional()
}

fn read_muted_row(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
    key: ItemKey,
) -> rusqlite::Result<Option<i64>> {
    let (kind, number) = key_columns(key);
    transaction
        .query_row(
            "SELECT at FROM muted WHERE repository = :repository AND kind = :kind AND number = :number",
            named_params! { ":repository": repository, ":kind": kind, ":number": number },
            |row| row.get("at"),
        )
        .optional()
}

/// Ensures the per-connection temp table tracking open/close transitions for Undo exists (#1071).
fn init_state_moves(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS state_moves (
             repository TEXT NOT NULL COLLATE NOCASE,
             number INTEGER NOT NULL,
             moves INTEGER NOT NULL DEFAULT 0,
             PRIMARY KEY (repository, number)
         ) WITHOUT ROWID;",
    )
}

fn record_state_move(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<()> {
    init_state_moves(connection)?;
    connection
        .execute(
            "INSERT INTO temp.state_moves (repository, number, moves)
             VALUES (:repository, :number, 1)
             ON CONFLICT (repository, number) DO UPDATE SET moves = moves + 1",
            named_params! { ":repository": repository, ":number": number },
        )
        .map(drop)
}

fn read_state_moves(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<i64> {
    init_state_moves(connection)?;
    Ok(connection
        .query_row(
            "SELECT moves FROM temp.state_moves WHERE repository = :repository AND number = :number",
            named_params! { ":repository": repository, ":number": number },
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or(0))
}

fn is_brought_back(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
    key: ItemKey,
) -> rusqlite::Result<bool> {
    let ItemKey::Issue { number } = key else {
        return Ok(false);
    };
    let found = transaction
        .query_row(
            "SELECT 1 FROM brought_back WHERE repository = :repository AND number = :number",
            named_params! { ":repository": repository, ":number": number },
            |_| Ok(()),
        )
        .optional()?;
    Ok(found.is_some())
}

struct SeenBefore {
    number: u32,
    last_seen: Option<LastSeenRow>,
    marked_unseen: Option<i64>,
}

/// Captures the pre-hide `last_seen` and `marked_unseen` rows for every unique item number in `numbers`.
fn capture_seen_before(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
    numbers: &[u32],
) -> rusqlite::Result<Vec<SeenBefore>> {
    let unique: BTreeSet<u32> = numbers.iter().copied().collect();
    let mut captured = Vec::with_capacity(unique.len());
    for number in unique {
        let last_seen = read_last_seen(transaction, repository, number)?;
        let marked_unseen = read_marked_unseen(transaction, repository, number)?;
        captured.push(SeenBefore {
            number,
            last_seen,
            marked_unseen,
        });
    }
    Ok(captured)
}

/// Finishes capturing `SeenSnapshot`s after `hide` ran in the same transaction.
fn finish_seen_snapshots(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
    before: Vec<SeenBefore>,
) -> rusqlite::Result<Vec<SeenSnapshot>> {
    let mut snapshots = Vec::with_capacity(before.len());
    for SeenBefore {
        number,
        last_seen: before_last_seen,
        marked_unseen: before_marked_unseen,
    } in before
    {
        let after_last_seen = read_last_seen(transaction, repository, number)?;
        snapshots.push(SeenSnapshot {
            number,
            before_last_seen,
            after_last_seen,
            before_marked_unseen,
        });
    }
    Ok(snapshots)
}

/// Archive on `archiving`'s item: Mark Seen on its numbers, and the item kept as archived from `up_to`, or
/// from `now` when the window drew no sync, or from a later moment one of its numbers was acknowledged at.
/// Archiving it again never moves that moment back. The item is put away `now`, or, as `put_away` says, when
/// it last was, if it was. Returns the captured local state for Undo (#1071).
#[expect(
    clippy::too_many_lines,
    reason = "capturing the state for Undo, hiding, and recording the archive are one transaction whose undo snapshot must precede the hide"
)]
pub(super) fn archive(
    connection: &mut Connection,
    repository: &RepositoryName,
    archiving: &Archiving,
    now: OffsetDateTime,
) -> rusqlite::Result<HideUndo> {
    let Archiving {
        key,
        numbers,
        up_to,
        put_away,
        findings,
    } = archiving;
    let transaction = connection.transaction()?;
    let before_archived = read_archived_row(&transaction, repository, *key)?;
    let before_brought_back = is_brought_back(&transaction, repository, *key)?;
    let state_moves = read_state_moves(&transaction, repository, key.number())?;
    let before_seen = capture_seen_before(&transaction, repository, numbers)?;
    let acknowledged_findings = unacknowledged_findings_in(&transaction, repository, findings)?;
    // A number acknowledged later than `up_to`, as by Mark Seen on another Issue its PR fixes, would
    // otherwise read as acknowledged after the archive, and so as come back.
    let at = hide(&transaction, repository, (numbers, *up_to, findings), now)?;
    let (kind, number) = key_columns(*key);
    let as_before = matches!(put_away, PutAway::AsBefore);
    transaction
        .execute(
            "INSERT INTO archived (repository, kind, number, at, archived_at)
             VALUES (:repository, :kind, :number, :at, :now)
             ON CONFLICT (repository, kind, number) DO UPDATE SET at = MAX(at, excluded.at),
                 archived_at = CASE WHEN :as_before THEN archived_at ELSE excluded.archived_at END",
            named_params! {
                ":repository": repository,
                ":kind": kind,
                ":number": number,
                ":at": at,
                ":now": UnixMillis(now),
                ":as_before": as_before,
            },
        )
        .map(drop)?;
    forget_brought_back(&transaction, repository, *key)?;
    let after_archived = read_archived_row(&transaction, repository, *key)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let seen = finish_seen_snapshots(&transaction, repository, before_seen)?;
    let (history_action, history_key) = match put_away {
        PutAway::Now => (ItemAction::Archive, *key),
        // Mark Seen on an Archived item keeps it Archived in place (#491), so history records Mark Seen.
        PutAway::AsBefore => {
            let target = match numbers.first() {
                Some(&n) if n != key.number() => resolve_item_key(&transaction, repository, n)?,
                _ => *key,
            };
            (ItemAction::MarkSeen, target)
        }
    };
    let entry = action_history::ActionEntry::Item(history_action, history_key);
    let history_id = action_history::record(&transaction, repository, entry, now)?;
    transaction.commit()?;
    Ok(HideUndo {
        repository: repository.clone(),
        key: *key,
        numbers: numbers.clone(),
        history_id,
        hidden: HiddenSnapshot::Archived {
            before: before_archived,
            after: after_archived,
        },
        before_brought_back,
        state_moves,
        seen,
        acknowledged_findings,
    })
}

/// Mark Seen on `numbers` up to `up_to`, acknowledging `findings`, as Archive and Mute do in `transaction`.
/// Returns the moment the item they hide is hidden from: `up_to`, or `now` when the window drew no sync, or
/// a later moment one of `numbers` was acknowledged at.
fn hide(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
    (numbers, up_to, findings): (&[u32], Option<OffsetDateTime>, &[StaleFinding]),
    now: OffsetDateTime,
) -> rusqlite::Result<i64> {
    mark_seen_in(transaction, repository, numbers, up_to)?;
    acknowledge_in(transaction, repository, findings)?;
    let mut at = up_to.unwrap_or(now).unix_timestamp();
    for number in numbers {
        let acknowledged: Option<i64> = transaction
            .query_row(
                "SELECT acknowledged_at FROM last_seen WHERE repository = :repository AND number = :number",
                named_params! { ":repository": repository, ":number": number },
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        at = at.max(acknowledged.unwrap_or(at));
    }
    Ok(at)
}

/// What Mute writes: the item `key` names, and Mark Seen on `numbers`, the item and its tree, up to `up_to`
/// as the window drew it. It acknowledges `findings`, the Stale reviews the window drew there (#908).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Muting {
    pub key: ItemKey,
    pub numbers: Vec<u32>,
    pub up_to: Option<OffsetDateTime>,
    pub findings: Vec<StaleFinding>,
}

/// Mute on `muting`'s item (#492): Mark Seen on its numbers, and the item kept as muted from the moment
/// `hide` gives. Muting it again never moves that moment back. Returns the captured local state for Undo
/// (#1071).
pub(super) fn mute(
    connection: &mut Connection,
    repository: &RepositoryName,
    muting: &Muting,
    now: OffsetDateTime,
) -> rusqlite::Result<HideUndo> {
    let Muting {
        key,
        numbers,
        up_to,
        findings,
    } = muting;
    let transaction = connection.transaction()?;
    let before_muted = read_muted_row(&transaction, repository, *key)?;
    let before_brought_back = is_brought_back(&transaction, repository, *key)?;
    let state_moves = read_state_moves(&transaction, repository, key.number())?;
    let before_seen = capture_seen_before(&transaction, repository, numbers)?;
    let acknowledged_findings = unacknowledged_findings_in(&transaction, repository, findings)?;
    let at = hide(&transaction, repository, (numbers, *up_to, findings), now)?;
    let (kind, number) = key_columns(*key);
    transaction.execute(
        "INSERT INTO muted (repository, kind, number, at) VALUES (:repository, :kind, :number, :at)
         ON CONFLICT (repository, kind, number) DO UPDATE SET at = MAX(at, excluded.at)",
        named_params! {
            ":repository": repository,
            ":kind": kind,
            ":number": number,
            ":at": at,
        },
    ).map(drop)?;
    forget_brought_back(&transaction, repository, *key)?;
    let after_muted = read_muted_row(&transaction, repository, *key)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let seen = finish_seen_snapshots(&transaction, repository, before_seen)?;
    let entry = action_history::ActionEntry::Item(ItemAction::Mute, *key);
    let history_id = action_history::record(&transaction, repository, entry, now)?;
    transaction.commit()?;
    Ok(HideUndo {
        repository: repository.clone(),
        key: *key,
        numbers: numbers.clone(),
        history_id,
        hidden: HiddenSnapshot::Muted {
            before: before_muted,
            after: after_muted,
        },
        before_brought_back,
        state_moves,
        seen,
        acknowledged_findings,
    })
}

/// Verifies that no conflicting local change happened since `undo` was captured (#1071).
fn verify_undo_in(
    transaction: &Transaction<'_>,
    undo: &HideUndo,
) -> rusqlite::Result<Result<(), UndoConflict>> {
    let repository = &undo.repository;
    let hidden_matches = match &undo.hidden {
        HiddenSnapshot::Archived { after, .. } => {
            read_archived_row(transaction, repository, undo.key)? == Some(*after)
        }
        HiddenSnapshot::Muted { after, .. } => {
            read_muted_row(transaction, repository, undo.key)? == Some(*after)
        }
    };
    if !hidden_matches || is_brought_back(transaction, repository, undo.key)? {
        return Ok(Err(UndoConflict::VisibilityChanged(undo.action())));
    }
    for snap in &undo.seen {
        let same_seen =
            read_last_seen(transaction, repository, snap.number)? == snap.after_last_seen;
        let still_cleared = read_marked_unseen(transaction, repository, snap.number)?.is_none();
        if !same_seen || !still_cleared {
            return Ok(Err(UndoConflict::ActivityMarksChanged));
        }
    }
    if !verify_acknowledged_in(transaction, repository, &undo.acknowledged_findings)? {
        return Ok(Err(UndoConflict::FindingsChanged));
    }
    Ok(Ok(()))
}

/// Restores `archived` or `muted` and `brought_back` to their pre-action rows (#1071).
fn restore_hidden_in(transaction: &Transaction<'_>, undo: &HideUndo) -> rusqlite::Result<()> {
    let repository = &undo.repository;
    let (kind, number) = key_columns(undo.key);
    match &undo.hidden {
        HiddenSnapshot::Archived {
            before: Some(row), ..
        } => {
            transaction
                .execute(
                    "INSERT OR REPLACE INTO archived (repository, kind, number, at, archived_at)
                     VALUES (:repository, :kind, :number, :at, :archived_at)",
                    named_params! {
                        ":repository": repository,
                        ":kind": kind,
                        ":number": number,
                        ":at": row.at,
                        ":archived_at": row.archived_at,
                    },
                )
                .map(drop)?;
        }
        HiddenSnapshot::Archived { before: None, .. } => {
            unarchive_in(transaction, repository, undo.key).map(drop)?;
        }
        HiddenSnapshot::Muted {
            before: Some(at), ..
        } => {
            transaction
                .execute(
                    "INSERT OR REPLACE INTO muted (repository, kind, number, at)
                     VALUES (:repository, :kind, :number, :at)",
                    named_params! {
                        ":repository": repository,
                        ":kind": kind,
                        ":number": number,
                        ":at": at,
                    },
                )
                .map(drop)?;
        }
        HiddenSnapshot::Muted { before: None, .. } => {
            unmute_in(transaction, repository, undo.key).map(drop)?;
        }
    }
    if undo.before_brought_back
        && let ItemKey::Issue { number } = undo.key
        && read_state_moves(transaction, repository, number)? == undo.state_moves
    {
        transaction
            .execute(
                "INSERT OR IGNORE INTO brought_back (repository, number) VALUES (:repository, :number)",
                named_params! { ":repository": repository, ":number": number },
            )
            .map(drop)?;
    }
    Ok(())
}

/// Restores `last_seen` and `marked_unseen` for each item in `seen` (#1071).
fn restore_seen_in(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
    seen: &[SeenSnapshot],
) -> rusqlite::Result<()> {
    for snap in seen {
        match snap.before_last_seen {
            Some(row) => {
                transaction
                    .execute(
                        "INSERT OR REPLACE INTO last_seen (repository, number, at, acknowledged_at)
                         VALUES (:repository, :number, :at, :acknowledged_at)",
                        named_params! {
                            ":repository": repository,
                            ":number": snap.number,
                            ":at": row.at,
                            ":acknowledged_at": row.acknowledged_at,
                        },
                    )
                    .map(drop)?;
            }
            None => {
                transaction
                    .execute(
                        "DELETE FROM last_seen WHERE repository = :repository AND number = :number",
                        named_params! { ":repository": repository, ":number": snap.number },
                    )
                    .map(drop)?;
            }
        }
        if let Some(at) = snap.before_marked_unseen {
            transaction
                .execute(
                    "INSERT OR REPLACE INTO marked_unseen (repository, number, at)
                     VALUES (:repository, :number, :at)",
                    named_params! {
                        ":repository": repository,
                        ":number": snap.number,
                        ":at": at,
                    },
                )
                .map(drop)?;
        }
    }
    Ok(())
}

/// Verifies that no conflicting local change happened since `undo` was captured, and restores the prior local
/// state and marks the original Action history entry Undone in one transaction (#1071, #1172). On conflict,
/// rolls back and leaves both the store and Action history intact.
pub(super) fn undo_hide(
    connection: &mut Connection,
    undo: &HideUndo,
    now: OffsetDateTime,
) -> rusqlite::Result<Result<(), UndoConflict>> {
    let transaction = connection.transaction()?;
    if let Err(conflict) = verify_undo_in(&transaction, undo)? {
        return Ok(Err(conflict));
    }
    restore_hidden_in(&transaction, undo)?;
    restore_seen_in(&transaction, &undo.repository, &undo.seen)?;
    unacknowledge_in(&transaction, &undo.repository, &undo.acknowledged_findings)?;
    action_history::mark_undone(&transaction, undo.history_id, now)?;
    transaction.commit()?;
    Ok(Ok(()))
}

/// Unmutes the item `key` names, and leaves its Last seen as it is. Returns how many rows were removed.
fn unmute_in(
    connection: &Connection,
    repository: &RepositoryName,
    key: ItemKey,
) -> rusqlite::Result<usize> {
    let (kind, number) = key_columns(key);
    connection.execute(
        "DELETE FROM muted WHERE repository = :repository AND kind = :kind AND number = :number",
        named_params! { ":repository": repository, ":kind": kind, ":number": number },
    )
}

/// Unmutes the item `key` names and records the action in Action history in one transaction (#1172).
pub(super) fn unmute(
    connection: &mut Connection,
    repository: &RepositoryName,
    key: ItemKey,
    now: OffsetDateTime,
) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    if unmute_in(&transaction, repository, key)? > 0 {
        action_history::record(
            &transaction,
            repository,
            action_history::ActionEntry::Item(ItemAction::Unmute, key),
            now,
        )
        .map(drop)?;
    }
    transaction.commit()
}

/// Mark Seen on `numbers` up to `up_to`, acknowledging `findings`, the Stale reviews the window drew on them
/// (#908): Mark Seen as the window drew it, or one of Mute author's marks (#494).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seeing {
    pub numbers: Vec<u32>,
    pub up_to: Option<OffsetDateTime>,
    pub findings: Vec<StaleFinding>,
}

/// What Mute author writes (#494): the author, and Mark Seen on each open item they opened, its tree
/// included, as Mute marks one item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorMuting {
    pub author: Login,
    pub marks: Vec<Seeing>,
}

/// Mute author on `muting`'s author (#494): Mark Seen on each of `marks`, and the author kept as muted from
/// `now`. Muting them again never moves that moment back.
pub(super) fn mute_author(
    connection: &mut Connection,
    repository: &RepositoryName,
    muting: &AuthorMuting,
    now: OffsetDateTime,
) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    for Seeing {
        numbers,
        up_to,
        findings,
    } in &muting.marks
    {
        mark_seen_in(&transaction, repository, numbers, *up_to)?;
        acknowledge_in(&transaction, repository, findings)?;
    }
    transaction
        .execute(
            "INSERT INTO muted_authors (repository, login, at) VALUES (:repository, :login, :at)
             ON CONFLICT (repository, login) DO UPDATE SET at = MAX(at, excluded.at)",
            named_params! {
                ":repository": repository,
                ":login": muting.author,
                ":at": now.unix_timestamp(),
            },
        )
        .map(drop)?;
    action_history::record(
        &transaction,
        repository,
        action_history::ActionEntry::Author(AuthorAction::MuteAuthor, &muting.author),
        now,
    )
    .map(drop)?;
    transaction.commit()
}

/// Unmutes `author`, leaves Last seen as it is, and records the action in Action history in one transaction
/// (#1172). An item the user muted on its own stays Muted.
pub(super) fn unmute_author(
    connection: &mut Connection,
    repository: &RepositoryName,
    author: &Login,
    now: OffsetDateTime,
) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    let deleted = transaction.execute(
        "DELETE FROM muted_authors WHERE repository = :repository AND login = :login",
        named_params! { ":repository": repository, ":login": author },
    )?;
    if deleted > 0 {
        action_history::record(
            &transaction,
            repository,
            action_history::ActionEntry::Author(AuthorAction::UnmuteAuthor, author),
            now,
        )
        .map(drop)?;
    }
    transaction.commit()
}

/// Turns `repository`'s "Show muted" to `show` (#825).
pub(super) fn switch_show_muted(
    connection: &Connection,
    repository: &RepositoryName,
    show: ShowMuted,
) -> rusqlite::Result<()> {
    let query = match show {
        ShowMuted::On => "INSERT OR IGNORE INTO show_muted (repository) VALUES (:repository)",
        ShowMuted::Off => "DELETE FROM show_muted WHERE repository = :repository",
    };
    let asked = named_params! { ":repository": repository };
    connection.execute(query, asked).map(drop)
}

/// `repository`'s "Show muted", off unless the user turned it on.
pub(super) fn show_muted(
    connection: &Connection,
    repository: &RepositoryName,
) -> rusqlite::Result<ShowMuted> {
    let query = "SELECT 1 FROM show_muted WHERE repository = :repository";
    let asked = named_params! { ":repository": repository };
    let found = connection.query_row(query, asked, |_| Ok(())).optional()?;
    Ok(found.map_or(ShowMuted::Off, |()| ShowMuted::On))
}

/// One pin of an Issue (#488). A pin made again after an unpin is another, so a sync that read the tree of
/// the first one leaves the second to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinId(i64);

/// Whether a sync has read the tree of a Pinned issue since the user pinned it (#488).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinTree {
    Read,
    /// No sync has read it since pin `PinId`, which a sync that reads it marks read.
    ToRead(PinId),
}

/// Pins Issue `number` (#488), unless the user pinned it already, or the number names a PR or no Issue, as
/// the store knows. A pin keeps the Issue on the Workbench, so it unarchives the Issue too, and it takes the
/// Issue out of the Inbox as Archive and Mute do, where a PR opening on it had brought it back (#823). A new
/// pin forgets a closing of the Issue the sync hasn't judged yet: only a closing while pinned waits for the
/// unpin.
pub(super) fn pin(
    connection: &mut Connection,
    repository: &RepositoryName,
    number: u32,
    now: OffsetDateTime,
) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    let asked = named_params! { ":repository": repository, ":number": number };
    let insert = "INSERT OR IGNORE INTO pinned (repository, number)
                  SELECT :repository, :number
                  WHERE NOT EXISTS (SELECT 1 FROM pull_requests
                                    WHERE repository = :repository AND number = :number)
                    AND NOT EXISTS (SELECT 1 FROM issueless_numbers
                                    WHERE repository = :repository AND number = :number)";
    let inserted = transaction.execute(insert, asked)?;
    if inserted > 0 {
        forget_closing(&transaction, repository, number)?;
    }
    let query = "SELECT 1 FROM pinned WHERE repository = :repository AND number = :number";
    let pinned = transaction.query_row(query, asked, |_| Ok(())).optional()?;
    if pinned.is_some() {
        let key = ItemKey::Issue { number };
        unarchive_in(&transaction, repository, key).map(drop)?;
        forget_brought_back(&transaction, repository, key)?;
        if inserted > 0 {
            action_history::record(
                &transaction,
                repository,
                action_history::ActionEntry::Item(ItemAction::Pin, key),
                now,
            )
            .map(drop)?;
        }
    }
    transaction.commit()
}

/// Unpins Issue `number` (#488). The sync leaves the closing of a Pinned issue for its unpin (#820), so a
/// closing the store keeps is one the pin held back, and the pin had kept the Issue on the Workbench: the
/// unpin archives the Issue, put away `now`, and forgets the closing, with no judgment of Reach. An Issue
/// that opened again since stays as it is.
pub(super) fn unpin(
    connection: &mut Connection,
    repository: &RepositoryName,
    number: u32,
    now: OffsetDateTime,
) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    let deleted = delete_pin(&transaction, repository, number)?;
    if deleted > 0 {
        let key = ItemKey::Issue { number };
        if is_closed_issue(&transaction, repository, number)? {
            let judged = Judged {
                archived: vec![key],
                closings: BTreeSet::from([number]),
            };
            archive_closed_in(&transaction, repository, &judged, now)?;
        }
        action_history::record(
            &transaction,
            repository,
            action_history::ActionEntry::Item(ItemAction::Unpin, key),
            now,
        )
        .map(drop)?;
    }
    transaction.commit()
}

/// Whether the store holds Issue `number` closed.
fn is_closed_issue(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<bool> {
    let query = "SELECT 1 FROM issues
                 WHERE repository = :repository AND number = :number
                   AND state IS NOT NULL AND state <> :open";
    let asked =
        named_params! { ":repository": repository, ":number": number, ":open": IssueState::Open };
    let found = connection.query_row(query, asked, |_| Ok(())).optional()?;
    Ok(found.is_some())
}

/// Deletes the pin of Issue `number`, and says how many rows went: one if the user had pinned it.
fn delete_pin(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<usize> {
    connection.execute(
        "DELETE FROM pinned WHERE repository = :repository AND number = :number",
        named_params! { ":repository": repository, ":number": number },
    )
}

/// Drops the pins of `numbers`, which a fetch found name no Issue of `repository` (#488).
pub(super) fn drop_pins(
    connection: &mut Connection,
    repository: &RepositoryName,
    numbers: &[u32],
) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    drop_pins_in(&transaction, repository, numbers)?;
    transaction.commit()
}

/// Drops the pins of `numbers` inside a transaction that saves more.
pub(super) fn drop_pins_in(
    connection: &Connection,
    repository: &RepositoryName,
    numbers: &[u32],
) -> rusqlite::Result<()> {
    for number in numbers {
        delete_pin(connection, repository, *number).map(drop)?;
    }
    Ok(())
}

/// The Pinned issues of `items` (#488).
fn pinned_of(
    connection: &Connection,
    repository: &RepositoryName,
    items: Items<'_>,
) -> rusqlite::Result<BTreeSet<u32>> {
    let condition = items.condition("number");
    let query = format!("SELECT number FROM pinned WHERE repository = :repository {condition}");
    let mut statement = connection.prepare(&query)?;
    let asked = items.with(vec![(":repository", repository)]);
    let rows = statement.query_map(asked.as_slice(), |row| row.get("number"))?;
    rows.collect()
}

/// The Pinned issues of `items` whose closing waits for their unpin (#488).
fn held_closings(
    connection: &Connection,
    repository: &RepositoryName,
    items: Items<'_>,
) -> rusqlite::Result<BTreeSet<u32>> {
    let condition = items.condition("number");
    let query = format!(
        "SELECT number FROM closings
         WHERE repository = :repository
           AND EXISTS (SELECT 1 FROM pinned
                       WHERE pinned.repository = closings.repository AND pinned.number = closings.number)
           {condition}"
    );
    let mut statement = connection.prepare(&query)?;
    let asked = items.with(vec![(":repository", repository)]);
    let rows = statement.query_map(asked.as_slice(), |row| row.get("number"))?;
    rows.collect()
}

/// The Pinned issues of `repository` (#488), each with whether a sync has read its tree since the pin.
pub(super) fn pins(
    connection: &Connection,
    repository: &RepositoryName,
) -> rusqlite::Result<BTreeMap<u32, PinTree>> {
    let query = "SELECT number, id, tree_read FROM pinned WHERE repository = :repository";
    let mut statement = connection.prepare(query)?;
    let asked = named_params! { ":repository": repository };
    let rows = statement.query_map(asked, pin_in)?;
    rows.collect()
}

/// The Issue's number and its pin's tree in a row of `pinned`.
fn pin_in(row: &Row<'_>) -> rusqlite::Result<(u32, PinTree)> {
    let tree = if row.get("tree_read")? {
        PinTree::Read
    } else {
        PinTree::ToRead(PinId(row.get("id")?))
    };
    Ok((row.get("number")?, tree))
}

/// Keeps that a sync read the trees of the Issues `read` pins (#488). A pin the user has since dropped, or
/// made again, keeps its own state.
pub(super) fn read_pin_trees(
    connection: &mut Connection,
    repository: &RepositoryName,
    read: &BTreeMap<u32, PinId>,
) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    let sql = "UPDATE pinned SET tree_read = 1
               WHERE repository = :repository AND number = :number AND id = :id";
    for (number, PinId(id)) in read {
        let asked = named_params! { ":repository": repository, ":number": number, ":id": id };
        transaction.execute(sql, asked).map(drop)?;
    }
    transaction.commit()
}

/// The Muted authors of `repository`, by login.
fn muted_authors(
    connection: &Connection,
    repository: &RepositoryName,
) -> rusqlite::Result<Vec<MutedAuthor>> {
    let query = "SELECT login, at FROM muted_authors WHERE repository = :repository ORDER BY login";
    let mut statement = connection.prepare(query)?;
    let asked = named_params! { ":repository": repository };
    let rows = statement.query_map(asked, muted_author_in)?;
    rows.collect()
}

/// The Muted author in a row of `muted_authors`.
fn muted_author_in(row: &Row<'_>) -> rusqlite::Result<MutedAuthor> {
    let UnixTime(at) = row.get("at")?;
    Ok(MutedAuthor {
        login: row.get("login")?,
        at,
    })
}

/// What a save did to whether an Issue or a PR is open, which Archive follows (#820).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StateMove {
    /// The store held it open, and the save closed or merged it.
    Closed,
    /// The store held it closed or merged, and the save opened it again.
    Reopened,
    /// It stayed open or closed, or the store held no state of it.
    Stayed,
}

impl StateMove {
    /// The move from `was_open`, what the store held, to `is_open`, what the save says. `None` is a state
    /// the store doesn't know.
    pub(super) fn of(was_open: Option<bool>, is_open: Option<bool>) -> Self {
        match (was_open, is_open) {
            (Some(true), Some(false)) => Self::Closed,
            (Some(false), Some(true)) => Self::Reopened,
            _ => Self::Stayed,
        }
    }
}

/// Keeps what `moved` did to the Issue or PR `key` names. A closing waits for the sync to judge it. An item
/// that opens again leaves Archived, however it came there, and a closing of it still unjudged goes. Either
/// move ends what a PR that opened did to an Issue (#823): the Inbox lists it as its state says.
pub(super) fn follow_state(
    connection: &Connection,
    repository: &RepositoryName,
    key: ItemKey,
    moved: StateMove,
) -> rusqlite::Result<()> {
    match moved {
        StateMove::Closed => {
            record_state_move(connection, repository, key.number())?;
            forget_brought_back(connection, repository, key)?;
            connection
                .execute(
                    "INSERT OR IGNORE INTO closings (repository, number) VALUES (:repository, :number)",
                    named_params! { ":repository": repository, ":number": key.number() },
                )
                .map(drop)
        }
        StateMove::Reopened => {
            record_state_move(connection, repository, key.number())?;
            forget_brought_back(connection, repository, key)?;
            forget_closing(connection, repository, key.number())?;
            unarchive_in(connection, repository, key).map(drop)
        }
        StateMove::Stayed => Ok(()),
    }
}

/// Keeps PR `number`, which a save stored for the first time, as an opening the sync judges (#823), if it
/// names an Archived Issue under any Conventions. Call it once the PR's links are kept.
pub(super) fn note_opening(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<()> {
    connection
        .execute(
            "INSERT OR IGNORE INTO openings (repository, number)
             SELECT pr_fixes.repository, pr_fixes.number FROM pr_fixes JOIN archived
                 ON archived.repository = pr_fixes.repository AND archived.kind = :issue
                     AND archived.number = pr_fixes.issue
             WHERE pr_fixes.repository = :repository AND pr_fixes.number = :number",
            named_params! { ":repository": repository, ":number": number, ":issue": ISSUE },
        )
        .map(drop)
}

/// The PRs of `repository` that opened on an Archived Issue, as a save saw them, whose opening the sync
/// hasn't judged yet.
pub(super) fn openings(
    connection: &Connection,
    repository: &RepositoryName,
) -> rusqlite::Result<BTreeSet<u32>> {
    numbers_in(connection, NumberTable::Openings, repository)
}

/// The Issues of `repository` a PR that opened brought back to the Inbox, closed or not.
pub(super) fn brought_back(
    connection: &Connection,
    repository: &RepositoryName,
) -> rusqlite::Result<BTreeSet<u32>> {
    numbers_in(connection, NumberTable::BroughtBack, repository)
}

/// A table that keeps a number of each Issue or PR it holds, and nothing beside.
#[derive(Debug, Clone, Copy)]
enum NumberTable {
    Openings,
    BroughtBack,
}

impl NumberTable {
    fn name(self) -> &'static str {
        match self {
            Self::Openings => "openings",
            Self::BroughtBack => "brought_back",
        }
    }
}

/// The numbers `table` holds of `repository`.
fn numbers_in(
    connection: &Connection,
    table: NumberTable,
    repository: &RepositoryName,
) -> rusqlite::Result<BTreeSet<u32>> {
    let query = format!(
        "SELECT number FROM {} WHERE repository = :repository",
        table.name()
    );
    let mut statement = connection.prepare(&query)?;
    let asked = named_params! { ":repository": repository };
    let rows = statement.query_map(asked, |row| row.get("number"))?;
    rows.collect()
}

/// Forgets that a PR that opened brought back the item `key` names, if it is an Issue that one did.
fn forget_brought_back(
    connection: &Connection,
    repository: &RepositoryName,
    key: ItemKey,
) -> rusqlite::Result<()> {
    let ItemKey::Issue { number } = key else {
        return Ok(());
    };
    connection
        .execute(
            "DELETE FROM brought_back WHERE repository = :repository AND number = :number",
            named_params! { ":repository": repository, ":number": number },
        )
        .map(drop)
}

/// What the sync judged of the PRs a save saw open on Archived Issues (#823): the Issues they opened on
/// under the Repository's Conventions, which come back to the Inbox, and the openings it judged, which the
/// store forgets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub issues: Vec<u32>,
    pub openings: BTreeSet<u32>,
}

/// Unarchives the Issues `opened` names, as Unarchive does, keeps them as brought back to the Inbox, and
/// forgets the openings it judged, all at once. The sync judged from an earlier read, so an Issue the user
/// unarchived or muted since stays as they left it, and so does one whose author they muted since (#494).
/// `muted_authors.login` stands on the left of the join, so its NOCASE compares the logins.
pub(super) fn bring_back(
    connection: &mut Connection,
    repository: &RepositoryName,
    opened: &Opened,
) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    for number in &opened.issues {
        let kept = transaction.execute(
            "INSERT OR IGNORE INTO brought_back (repository, number)
             SELECT repository, number FROM archived
             WHERE repository = :repository AND kind = :issue AND number = :number
                 AND NOT EXISTS (SELECT 1 FROM muted
                     WHERE repository = :repository AND kind = :issue AND number = :number)
                 AND NOT EXISTS (SELECT 1 FROM muted_authors JOIN issues
                     ON issues.repository = muted_authors.repository
                         AND muted_authors.login = issues.author
                     WHERE muted_authors.repository = :repository AND issues.number = :number)",
            named_params! { ":repository": repository, ":number": number, ":issue": ISSUE },
        )?;
        if kept > 0 {
            unarchive_in(&transaction, repository, ItemKey::Issue { number: *number }).map(drop)?;
        }
    }
    for number in &opened.openings {
        transaction
            .execute(
                "DELETE FROM openings WHERE repository = :repository AND number = :number",
                named_params! { ":repository": repository, ":number": number },
            )
            .map(drop)?;
    }
    transaction.commit()
}

/// Forgets the closing of Issue or PR `number`, if the store keeps one.
fn forget_closing(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<()> {
    connection
        .execute(
            "DELETE FROM closings WHERE repository = :repository AND number = :number",
            named_params! { ":repository": repository, ":number": number },
        )
        .map(drop)
}

/// The Issues and PRs of `repository` whose closing the sync hasn't judged yet, but for a Pinned issue's,
/// which waits for its unpin (#488).
pub(super) fn closings(
    connection: &Connection,
    repository: &RepositoryName,
) -> rusqlite::Result<BTreeSet<u32>> {
    let query = "SELECT number FROM closings
                 WHERE repository = :repository
                   AND NOT EXISTS (SELECT 1 FROM pinned
                                   WHERE pinned.repository = closings.repository
                                     AND pinned.number = closings.number)";
    let mut statement = connection.prepare(query)?;
    let asked = named_params! { ":repository": repository };
    let rows = statement.query_map(asked, |row| row.get("number"))?;
    rows.collect()
}

/// What the sync judged of the closings the store saw (#820): the items their closing archives, and the
/// closings it judged, which the store forgets. A Pinned issue's closing stays for its unpin (#488).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Judged {
    pub archived: Vec<ItemKey>,
    pub closings: BTreeSet<u32>,
}

/// Archives the items `judged` names, put away `now`, and forgets the closings it judged, all at once. It
/// marks nothing seen, so what needed attention at the closing still does, and keeps the item back. An item
/// the user archived before keeps the moment they marked it seen up to, and moves to the top of the
/// Archived view. It archives an item only while the store keeps its closing, and it leaves a Pinned
/// issue and its closing for the unpin (#488), as the store may have moved on since the sync read the facts
/// it judged by.
pub(super) fn archive_closed(
    connection: &mut Connection,
    repository: &RepositoryName,
    judged: &Judged,
    now: OffsetDateTime,
) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    archive_closed_in(&transaction, repository, judged, now)?;
    transaction.commit()
}

/// Archives what `judged` says, as `archive_closed` does, inside a transaction that saves more.
fn archive_closed_in(
    transaction: &Connection,
    repository: &RepositoryName,
    judged: &Judged,
    now: OffsetDateTime,
) -> rusqlite::Result<()> {
    for key in &judged.archived {
        let (kind, number) = key_columns(*key);
        transaction.execute(
            "INSERT INTO archived (repository, kind, number, at, archived_at)
             SELECT :repository, :kind, :number, :at, :now
             WHERE EXISTS (SELECT 1 FROM closings WHERE repository = :repository AND number = :number)
               AND NOT EXISTS (SELECT 1 FROM pinned WHERE repository = :repository AND number = :number)
             ON CONFLICT (repository, kind, number) DO UPDATE SET archived_at = excluded.archived_at",
            named_params! {
                ":repository": repository,
                ":kind": kind,
                ":number": number,
                ":at": now.unix_timestamp(),
                ":now": UnixMillis(now),
            },
        ).map(drop)?;
    }
    for number in &judged.closings {
        transaction
            .execute(
                "DELETE FROM closings WHERE repository = :repository AND number = :number
                   AND NOT EXISTS (SELECT 1 FROM pinned WHERE repository = :repository AND number = :number)",
                named_params! { ":repository": repository, ":number": number },
            )
            .map(drop)?;
    }
    Ok(())
}

/// The key that `kind` and `number` name, unless `kind` is a later version's, such as Dependency updates,
/// which means nothing to this one.
fn key_of(kind: &str, number: u32) -> Option<ItemKey> {
    match kind {
        ISSUE => Some(ItemKey::Issue { number }),
        PULL_REQUEST => Some(ItemKey::PullRequest { number }),
        _ => None,
    }
}

/// The muted items of `items`, each with the moment Mute marked it seen up to.
fn muted(
    connection: &Connection,
    repository: &RepositoryName,
    items: Items<'_>,
) -> rusqlite::Result<BTreeMap<ItemKey, OffsetDateTime>> {
    let condition = items.condition("number");
    let query =
        format!("SELECT kind, number, at FROM muted WHERE repository = :repository {condition}");
    let mut statement = connection.prepare(&query)?;
    let asked = items.with(vec![(":repository", repository)]);
    let mut rows = statement.query(asked.as_slice())?;
    let mut found = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let kind: String = row.get("kind")?;
        let Some(key) = key_of(&kind, row.get("number")?) else {
            continue;
        };
        let UnixTime(at) = row.get("at")?;
        found.extend([(key, at)]);
    }
    Ok(found)
}

/// Unarchives the item `key` names, and leaves its Last seen as it is. Returns how many rows were removed.
fn unarchive_in(
    connection: &Connection,
    repository: &RepositoryName,
    key: ItemKey,
) -> rusqlite::Result<usize> {
    let (kind, number) = key_columns(key);
    connection.execute(
        "DELETE FROM archived WHERE repository = :repository AND kind = :kind AND number = :number",
        named_params! { ":repository": repository, ":kind": kind, ":number": number },
    )
}

/// Unarchives the item `key` names and records the action in Action history in one transaction (#1172).
pub(super) fn unarchive(
    connection: &mut Connection,
    repository: &RepositoryName,
    key: ItemKey,
    now: OffsetDateTime,
) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    if unarchive_in(&transaction, repository, key)? > 0 {
        action_history::record(
            &transaction,
            repository,
            action_history::ActionEntry::Item(ItemAction::Unarchive, key),
            now,
        )
        .map(drop)?;
    }
    transaction.commit()
}

/// The archived items of `items`.
fn archived(
    connection: &Connection,
    repository: &RepositoryName,
    items: Items<'_>,
) -> rusqlite::Result<BTreeMap<ItemKey, Archive>> {
    let condition = items.condition("number");
    let query = format!(
        "SELECT kind, number, at, archived_at FROM archived WHERE repository = :repository {condition}"
    );
    let mut statement = connection.prepare(&query)?;
    let asked = items.with(vec![(":repository", repository)]);
    let mut rows = statement.query(asked.as_slice())?;
    let mut found = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let kind: String = row.get("kind")?;
        let Some(key) = key_of(&kind, row.get("number")?) else {
            continue;
        };
        let UnixTime(seen_up_to) = row.get("at")?;
        let UnixMillis(archived_at) = row.get("archived_at")?;
        let archive = Archive {
            seen_up_to,
            archived_at,
        };
        found.extend([(key, archive)]);
    }
    Ok(found)
}

/// Remembers when this Repository's first sync began, once.
pub(super) fn remember_first_sync(
    connection: &Connection,
    repository: &RepositoryName,
    started_at: OffsetDateTime,
) -> rusqlite::Result<()> {
    connection
        .execute(
            "INSERT OR IGNORE INTO first_syncs (repository, started_at)
             VALUES (:repository, :started_at)",
            named_params! { ":repository": repository, ":started_at": started_at.unix_timestamp() },
        )
        .map(drop)
}

fn moment_in(row: &Row<'_>) -> rusqlite::Result<(u32, OffsetDateTime)> {
    let UnixTime(at) = row.get("at")?;
    Ok((row.get("number")?, at))
}

/// The moment in each row of `query`, which selects `number` and `at`, by number.
fn moments(
    connection: &Connection,
    query: &str,
    repository: &RepositoryName,
    items: Items<'_>,
) -> rusqlite::Result<BTreeMap<u32, OffsetDateTime>> {
    let mut statement = connection.prepare(query)?;
    let asked = items.with(vec![(":repository", repository)]);
    let rows = statement.query_map(asked.as_slice(), moment_in)?;
    rows.collect()
}

/// The events of `items` that `viewer` reads, given when the first sync began. An assignment of `viewer`
/// counts while it stands, which the assignee tables hold, and not through its event, which outlives it.
fn listed_events(
    connection: &Connection,
    repository: &RepositoryName,
    (first_sync, viewer): (Option<OffsetDateTime>, Option<&Login>),
    items: Items<'_>,
) -> rusqlite::Result<BTreeMap<u32, Vec<Activity>>> {
    let condition = items.condition("number");
    let query = format!(
        "SELECT number, kind, target, who, noticed_at AS at FROM activity
         WHERE repository = :repository {condition}
             AND (who = :viewer OR (noticed_at > :first_sync AND number IN (
                 SELECT number FROM pull_requests WHERE repository = :repository AND author = :viewer
                 UNION SELECT number FROM issues WHERE repository = :repository AND author = :viewer
                 UNION SELECT number FROM latest_reviews WHERE repository = :repository AND login = :viewer
                 UNION SELECT number FROM assignees WHERE repository = :repository AND login = :viewer
                 UNION SELECT number FROM issue_assignees WHERE repository = :repository AND login = :viewer
                 UNION SELECT number FROM activity WHERE repository = :repository AND who = :viewer
                     AND kind <> '{ASSIGNED}'
             )))
         ORDER BY noticed_at, kind, target, who"
    );
    let mut statement = connection.prepare(&query)?;
    let first_sync = first_sync.map(OffsetDateTime::unix_timestamp);
    let asked = items.with(vec![
        (":repository", repository),
        (":first_sync", &first_sync),
        (":viewer", &viewer),
    ]);
    let mut rows = statement.query(asked.as_slice())?;
    let mut found: BTreeMap<u32, Vec<Activity>> = BTreeMap::new();
    while let Some(row) = rows.next()? {
        if let Some(event) = event_in(row)? {
            found.entry(row.get("number")?).or_default().push(event);
        }
    }
    Ok(found)
}

fn first_sync(
    connection: &Connection,
    repository: &RepositoryName,
) -> rusqlite::Result<Option<OffsetDateTime>> {
    connection
        .query_row(
            "SELECT started_at FROM first_syncs WHERE repository = :repository",
            named_params! { ":repository": repository },
            |row| row.get("started_at").map(|UnixTime(at)| at),
        )
        .optional()
}

/// `repository`'s activity, as `viewer` reads it.
pub(super) fn read_facts(
    connection: &Connection,
    repository: &RepositoryName,
    viewer: Option<&Login>,
) -> rusqlite::Result<ActivityFacts> {
    read_facts_of(connection, repository, viewer, Items::All)
}

/// The activity of `items` of `repository`, as `viewer` reads it.
pub(super) fn read_facts_of(
    connection: &Connection,
    repository: &RepositoryName,
    viewer: Option<&Login>,
    items: Items<'_>,
) -> rusqlite::Result<ActivityFacts> {
    let first_sync = first_sync(connection, repository)?;
    let condition = items.condition("number");
    let last_seen =
        format!("SELECT number, at FROM last_seen WHERE repository = :repository {condition}");
    let acknowledged = format!(
        "SELECT number, acknowledged_at AS at FROM last_seen
         WHERE repository = :repository AND acknowledged_at IS NOT NULL {condition}"
    );
    let marked_unseen =
        format!("SELECT number, at FROM marked_unseen WHERE repository = :repository {condition}");
    let ci_finished = format!(
        "SELECT number, ci_finished_at AS at FROM pull_requests
         WHERE repository = :repository AND ci_finished_at IS NOT NULL {condition}"
    );
    Ok(ActivityFacts {
        first_sync,
        last_seen: moments(connection, &last_seen, repository, items)?,
        acknowledged: moments(connection, &acknowledged, repository, items)?,
        marked_unseen: moments(connection, &marked_unseen, repository, items)?,
        archived: archived(connection, repository, items)?,
        muted: muted(connection, repository, items)?,
        muted_authors: muted_authors(connection, repository)?,
        pinned: pinned_of(connection, repository, items)?,
        held_closings: held_closings(connection, repository, items)?,
        events: listed_events(connection, repository, (first_sync, viewer), items)?,
        ci_finished: moments(connection, &ci_finished, repository, items)?,
        failed_checks: failed_checks::read(connection, repository, items)?,
    })
}

#[cfg(test)]
mod tests;
