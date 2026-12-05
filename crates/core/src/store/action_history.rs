//! Persistent history of the user's successful local triage actions per Repository (#1172). Entries are
//! recorded inside the same Store transaction that saves the action, and Undo (#1071) marks the original
//! entry Undone inside the transaction that restores its state.

use rusqlite::{OptionalExtension, Row, Transaction, named_params};
use time::OffsetDateTime;

use super::Connection;
use super::columns::UnixMillis;
use crate::facts::activity::{
    ActionHistory, ActionHistoryEntry, ActionHistoryId, ActionHistoryPage, AuthorAction,
    ItemAction, ItemKey, RecordedAction,
};
use crate::login::Login;
use crate::repository::RepositoryName;

/// Recorded local triage actions, newest first by `id` (#1172). `at` and `undone_at` are Unix milliseconds.
pub(super) const SCHEMA: &str = "
    CREATE TABLE action_history (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        repository TEXT NOT NULL COLLATE NOCASE,
        action TEXT NOT NULL,
        target_kind TEXT NOT NULL,
        item_number INTEGER,
        author TEXT,
        at INTEGER NOT NULL,
        undone_at INTEGER
    );
    CREATE INDEX action_history_by_repository ON action_history (repository, id DESC);
";

/// Entries read per Action history page.
pub(super) const PAGE_SIZE: usize = 50;

const TARGET_ISSUE: &str = "issue";
const TARGET_PULL_REQUEST: &str = "pull_request";
const TARGET_AUTHOR: &str = "author";

const fn item_action_text(action: ItemAction) -> &'static str {
    match action {
        ItemAction::Archive => "archive",
        ItemAction::Unarchive => "unarchive",
        ItemAction::Mute => "mute",
        ItemAction::Unmute => "unmute",
        ItemAction::MarkSeen => "mark_seen",
        ItemAction::MarkUnseen => "mark_unseen",
        ItemAction::Pin => "pin",
        ItemAction::Unpin => "unpin",
    }
}

fn parse_item_action(text: &str) -> Option<ItemAction> {
    match text {
        "archive" => Some(ItemAction::Archive),
        "unarchive" => Some(ItemAction::Unarchive),
        "mute" => Some(ItemAction::Mute),
        "unmute" => Some(ItemAction::Unmute),
        "mark_seen" => Some(ItemAction::MarkSeen),
        "mark_unseen" => Some(ItemAction::MarkUnseen),
        "pin" => Some(ItemAction::Pin),
        "unpin" => Some(ItemAction::Unpin),
        _ => None,
    }
}

const fn author_action_text(action: AuthorAction) -> &'static str {
    match action {
        AuthorAction::MuteAuthor => "mute_author",
        AuthorAction::UnmuteAuthor => "unmute_author",
    }
}

fn parse_author_action(text: &str) -> Option<AuthorAction> {
    match text {
        "mute_author" => Some(AuthorAction::MuteAuthor),
        "unmute_author" => Some(AuthorAction::UnmuteAuthor),
        _ => None,
    }
}

/// Action and target written to `action_history` (#1172).
pub(super) enum ActionEntry<'a> {
    Item(ItemAction, ItemKey),
    Author(AuthorAction, &'a Login),
}

/// Records a local triage action in `transaction`, returning its row ID.
pub(super) fn record(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
    entry: ActionEntry<'_>,
    at: OffsetDateTime,
) -> rusqlite::Result<ActionHistoryId> {
    let (action, target_kind, item_number, author) = match entry {
        ActionEntry::Item(action, ItemKey::Issue { number }) => {
            (item_action_text(action), TARGET_ISSUE, Some(number), None)
        }
        ActionEntry::Item(action, ItemKey::PullRequest { number }) => (
            item_action_text(action),
            TARGET_PULL_REQUEST,
            Some(number),
            None,
        ),
        ActionEntry::Author(action, author) => (
            author_action_text(action),
            TARGET_AUTHOR,
            None,
            Some(author),
        ),
    };
    transaction
        .execute(
            "INSERT INTO action_history (repository, action, target_kind, item_number, author, at)
             VALUES (:repository, :action, :target_kind, :item_number, :author, :at)",
            named_params! {
                ":repository": repository,
                ":action": action,
                ":target_kind": target_kind,
                ":item_number": item_number,
                ":author": author,
                ":at": UnixMillis(at),
            },
        )
        .map(drop)?;
    Ok(ActionHistoryId::new(transaction.last_insert_rowid()))
}

/// Marks the original Action history entry `id` Undone in `transaction` while keeping its position (#1172).
pub(super) fn mark_undone(
    transaction: &Transaction<'_>,
    id: ActionHistoryId,
    at: OffsetDateTime,
) -> rusqlite::Result<()> {
    transaction
        .execute(
            "UPDATE action_history SET undone_at = :at WHERE id = :id",
            named_params! {
                ":id": id,
                ":at": UnixMillis(at),
            },
        )
        .map(drop)
}

const SELECT_HISTORY: &str = "
    SELECT
        action_history.id,
        action_history.action,
        action_history.target_kind,
        action_history.item_number,
        action_history.author,
        action_history.at,
        action_history.undone_at,
        COALESCE(issues.title, pull_requests.title) AS title
    FROM action_history
    LEFT JOIN issues
        ON issues.repository = action_history.repository
        AND action_history.target_kind = 'issue'
        AND issues.number = action_history.item_number
    LEFT JOIN pull_requests
        ON pull_requests.repository = action_history.repository
        AND action_history.target_kind = 'pull_request'
        AND pull_requests.number = action_history.item_number
";

fn entry_in(row: &Row<'_>) -> rusqlite::Result<(ActionHistoryId, Option<ActionHistoryEntry>)> {
    let id: ActionHistoryId = row.get("id")?;
    let action_text: String = row.get("action")?;
    let target_kind: String = row.get("target_kind")?;
    let UnixMillis(at) = row.get("at")?;
    let undone_at: Option<i64> = row.get("undone_at")?;
    let action = match target_kind.as_str() {
        TARGET_ISSUE | TARGET_PULL_REQUEST => {
            let Some(action) = parse_item_action(&action_text) else {
                return Ok((id, None));
            };
            let Some(number): Option<u32> = row.get("item_number")? else {
                return Ok((id, None));
            };
            let key = if target_kind == TARGET_ISSUE {
                ItemKey::Issue { number }
            } else {
                ItemKey::PullRequest { number }
            };
            let title: Option<String> = row.get("title")?;
            RecordedAction::Item { action, key, title }
        }
        TARGET_AUTHOR => {
            let Some(action) = parse_author_action(&action_text) else {
                return Ok((id, None));
            };
            let Some(author): Option<Login> = row.get("author")? else {
                return Ok((id, None));
            };
            RecordedAction::Author { action, author }
        }
        // A later version's target kind means nothing to this one, and the row stays for it.
        _ => return Ok((id, None)),
    };
    Ok((
        id,
        Some(ActionHistoryEntry {
            id,
            action,
            at,
            undone: undone_at.is_some(),
        }),
    ))
}

fn has_older(
    connection: &Connection,
    repository: &RepositoryName,
    before: ActionHistoryId,
) -> rusqlite::Result<bool> {
    let found = connection
        .query_row(
            "SELECT 1 FROM action_history
             WHERE repository = :repository AND id < :before
             LIMIT 1",
            named_params! { ":repository": repository, ":before": before },
            |_| Ok(()),
        )
        .optional()?;
    Ok(found.is_some())
}

/// Reads `page` of `repository`'s Action history, newest first, with titles joined from `issues` and
/// `pull_requests` where available (#1172).
pub(super) fn read(
    connection: &Connection,
    repository: &RepositoryName,
    page: ActionHistoryPage,
) -> rusqlite::Result<ActionHistory> {
    read_with_limit(connection, repository, page, PAGE_SIZE)
}

pub(super) fn read_with_limit(
    connection: &Connection,
    repository: &RepositoryName,
    page: ActionHistoryPage,
    page_size: usize,
) -> rusqlite::Result<ActionHistory> {
    let limit = i64::try_from(page_size.saturating_add(1)).unwrap_or(i64::MAX);
    match page {
        ActionHistoryPage::Latest => {
            let sql = format!(
                "{SELECT_HISTORY}
                 WHERE action_history.repository = :repository
                 ORDER BY action_history.id DESC
                 LIMIT :limit"
            );
            let mut statement = connection.prepare(&sql)?;
            let rows = statement.query_map(
                named_params! { ":repository": repository, ":limit": limit },
                entry_in,
            )?;
            finish_paged(rows, page_size)
        }
        ActionHistoryPage::Older { after } => {
            let sql = format!(
                "{SELECT_HISTORY}
                 WHERE action_history.repository = :repository AND action_history.id < :after
                 ORDER BY action_history.id DESC
                 LIMIT :limit"
            );
            let mut statement = connection.prepare(&sql)?;
            let rows = statement.query_map(
                named_params! { ":repository": repository, ":after": after, ":limit": limit },
                entry_in,
            )?;
            finish_paged(rows, page_size)
        }
        ActionHistoryPage::Through { until } => {
            let sql = format!(
                "{SELECT_HISTORY}
                 WHERE action_history.repository = :repository AND action_history.id >= :until
                 ORDER BY action_history.id DESC"
            );
            let mut statement = connection.prepare(&sql)?;
            let rows = statement.query_map(
                named_params! { ":repository": repository, ":until": until },
                entry_in,
            )?;
            let parsed: Vec<(ActionHistoryId, Option<ActionHistoryEntry>)> =
                rows.collect::<rusqlite::Result<_>>()?;
            let tail = parsed.last().map_or(until, |(id, _)| *id);
            let entries: Vec<ActionHistoryEntry> =
                parsed.into_iter().filter_map(|(_, entry)| entry).collect();
            let older = has_older(connection, repository, tail)?.then_some(tail);
            Ok(ActionHistory { entries, older })
        }
        ActionHistoryPage::All => {
            let sql = format!(
                "{SELECT_HISTORY}
                 WHERE action_history.repository = :repository
                 ORDER BY action_history.id DESC"
            );
            let mut statement = connection.prepare(&sql)?;
            let rows =
                statement.query_map(named_params! { ":repository": repository }, entry_in)?;
            let parsed: Vec<(ActionHistoryId, Option<ActionHistoryEntry>)> =
                rows.collect::<rusqlite::Result<_>>()?;
            let entries: Vec<ActionHistoryEntry> =
                parsed.into_iter().filter_map(|(_, entry)| entry).collect();
            Ok(ActionHistory {
                entries,
                older: None,
            })
        }
    }
}

fn finish_paged<I>(rows: I, page_size: usize) -> rusqlite::Result<ActionHistory>
where
    I: Iterator<Item = rusqlite::Result<(ActionHistoryId, Option<ActionHistoryEntry>)>>,
{
    let raw: Vec<(ActionHistoryId, Option<ActionHistoryEntry>)> =
        rows.collect::<rusqlite::Result<_>>()?;
    let has_more = raw.len() > page_size;
    let older = if has_more {
        raw.iter().take(page_size).next_back().map(|(id, _)| *id)
    } else {
        None
    };
    let entries: Vec<ActionHistoryEntry> = raw
        .into_iter()
        .take(page_size)
        .filter_map(|(_, entry)| entry)
        .collect();
    Ok(ActionHistory { entries, older })
}

#[cfg(test)]
mod tests;
