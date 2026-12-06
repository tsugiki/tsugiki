//! Persistent history of the user's successful local triage actions per Repository (#1172). Entries are
//! recorded inside the same Store transaction that saves the action, and Undo (#1071) marks the original
//! entry Undone inside the transaction that restores its state.

use std::collections::BTreeSet;

use rusqlite::{Row, Transaction, named_params};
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

/// Maximum row IDs sent in one `json_each` batch when refreshing affected Action history rows (#1172).
const UPDATE_BATCH_SIZE: usize = 200;

const TARGET_ISSUE: &str = "issue";
const TARGET_PULL_REQUEST: &str = "pull_request";
const TARGET_AUTHOR: &str = "author";

/// Declares one authoritative spelling table for encoding and forward-compatible decoding (#1172).
macro_rules! action_codec {
    ($enum:ident, $encode:ident, $decode:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        const fn $encode(action: $enum) -> &'static str {
            match action {
                $($enum::$variant => $text),+
            }
        }

        fn $decode(text: &str) -> Option<$enum> {
            match text {
                $($text => Some($enum::$variant),)+
                _ => None,
            }
        }
    };
}

action_codec!(ItemAction, item_action_text, parse_item_action {
    Archive => "archive",
    Unarchive => "unarchive",
    Mute => "mute",
    Unmute => "unmute",
    MarkSeen => "mark_seen",
    MarkUnseen => "mark_unseen",
    Pin => "pin",
    Unpin => "unpin",
});

action_codec!(AuthorAction, author_action_text, parse_author_action {
    MuteAuthor => "mute_author",
    UnmuteAuthor => "unmute_author",
});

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
            let params = named_params! { ":repository": repository, ":limit": limit };
            let rows = statement.query_map(params, entry_in)?;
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
            let params =
                named_params! { ":repository": repository, ":after": after, ":limit": limit };
            let rows = statement.query_map(params, entry_in)?;
            finish_paged(rows, page_size)
        }
        ActionHistoryPage::Updates { after, ids } => {
            read_updates(connection, repository, after, &ids)
        }
    }
}

fn read_updates(
    connection: &Connection,
    repository: &RepositoryName,
    after: ActionHistoryId,
    ids: &[ActionHistoryId],
) -> rusqlite::Result<ActionHistory> {
    let newer_sql = format!(
        "{SELECT_HISTORY}
         WHERE action_history.repository = :repository AND action_history.id > :after
         ORDER BY action_history.id DESC"
    );
    let mut statement = connection.prepare(&newer_sql)?;
    let params = named_params! { ":repository": repository, ":after": after };
    let rows = statement.query_map(params, entry_in)?;
    let mut entries = collect_entries(rows)?;
    let requested: Vec<i64> = ids
        .iter()
        .copied()
        .filter(|&id| id <= after)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .rev()
        .map(ActionHistoryId::get)
        .collect();
    if !requested.is_empty() {
        let updated = read_ids_in_batches(connection, repository, &requested, UPDATE_BATCH_SIZE)?;
        entries.extend(updated);
    }
    Ok(ActionHistory {
        entries,
        older: None,
    })
}

/// Reads the requested `ids` (already unique and descending) in bounded `json_each` batches (#1172).
fn read_ids_in_batches(
    connection: &Connection,
    repository: &RepositoryName,
    ids: &[i64],
    batch_size: usize,
) -> rusqlite::Result<Vec<ActionHistoryEntry>> {
    let by_ids_sql = format!(
        "{SELECT_HISTORY}
         WHERE action_history.repository = :repository
           AND action_history.id IN (SELECT value FROM json_each(:ids))
         ORDER BY action_history.id DESC"
    );
    let mut statement = connection.prepare(&by_ids_sql)?;
    let mut entries = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(batch_size) {
        let joined: Vec<String> = chunk.iter().map(i64::to_string).collect();
        let json = format!("[{}]", joined.join(","));
        let params = named_params! { ":repository": repository, ":ids": json };
        let rows = statement.query_map(params, entry_in)?;
        entries.extend(collect_entries(rows)?);
    }
    Ok(entries)
}

fn collect_entries<I>(rows: I) -> rusqlite::Result<Vec<ActionHistoryEntry>>
where
    I: Iterator<Item = rusqlite::Result<(ActionHistoryId, Option<ActionHistoryEntry>)>>,
{
    let parsed: Vec<(ActionHistoryId, Option<ActionHistoryEntry>)> =
        rows.collect::<rusqlite::Result<_>>()?;
    Ok(parsed.into_iter().filter_map(|(_, entry)| entry).collect())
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
