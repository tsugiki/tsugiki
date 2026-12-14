//! Composer **Unsent text** and persisted uncertain comment checks (#394).
//!
//! Each place keeps its latest revision even after the text is cleared (`body` is `NULL`), so a delayed save
//! from an older revision can neither restore cleared text nor overwrite a newer edit.

use rusqlite::{OptionalExtension, Transaction, named_params};

use super::Connection;
use super::columns::{NodeColumn, PlaceColumn, UnixTime};
use crate::facts::unsent::{
    PendingCommentCheck, SavedUnsent, UnsentKey, UnsentPlace, UnsentRevision, UnsentState,
};
use crate::repository::RepositoryName;

pub(super) const SCHEMA: &str = "
    CREATE TABLE unsent_text (
        repository TEXT NOT NULL COLLATE NOCASE,
        place TEXT NOT NULL,
        body TEXT,
        revision INTEGER NOT NULL,
        not_sent INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (repository, place)
    );
    CREATE TABLE pending_comment_checks (
        repository TEXT NOT NULL COLLATE NOCASE,
        place TEXT NOT NULL,
        revision INTEGER NOT NULL,
        subject TEXT NOT NULL,
        since INTEGER NOT NULL,
        body TEXT NOT NULL,
        PRIMARY KEY (repository, place)
    );
";

/// Saves or clears Unsent text for `key` at `revision`. An empty string clears the text. A delayed save whose
/// revision is not newer than what is stored changes nothing.
pub(super) fn save(
    connection: &Connection,
    key: &UnsentKey,
    body: Option<&str>,
    revision: UnsentRevision,
) -> rusqlite::Result<()> {
    let body = body.filter(|text| !text.is_empty());
    let place = PlaceColumn(key.place.clone());
    connection
        .execute(
            "INSERT INTO unsent_text (repository, place, body, revision, not_sent)
             VALUES (:repository, :place, :body, :revision, 0)
             ON CONFLICT (repository, place) DO UPDATE SET
                 body = excluded.body,
                 revision = excluded.revision,
                 not_sent = 0
             WHERE excluded.revision > unsent_text.revision",
            named_params! {
                ":repository": key.repository,
                ":place": place,
                ":body": body,
                ":revision": revision,
            },
        )
        .map(drop)
}

/// Reads the saved Unsent text or active uncertain check for `place` in `repository`.
pub(super) fn read(
    connection: &Connection,
    repository: &RepositoryName,
    place: &UnsentPlace,
) -> rusqlite::Result<Option<SavedUnsent>> {
    let place = PlaceColumn(place.clone());
    let params = named_params! { ":repository": repository, ":place": place };
    let saved: Option<(Option<String>, UnsentRevision, bool)> = connection
        .query_row(
            "SELECT body, revision, not_sent FROM unsent_text
             WHERE repository = :repository AND place = :place",
            params,
            |row| Ok((row.get("body")?, row.get("revision")?, row.get("not_sent")?)),
        )
        .optional()?;
    let pending: Option<(String, UnsentRevision)> = connection
        .query_row(
            "SELECT body, revision FROM pending_comment_checks
             WHERE repository = :repository AND place = :place",
            params,
            |row| Ok((row.get("body")?, row.get("revision")?)),
        )
        .optional()?;
    if let Some((body, check_revision)) = pending {
        let revision = saved.map_or(check_revision, |(_, saved_rev, _)| {
            saved_rev.max(check_revision)
        });
        return Ok(Some(SavedUnsent {
            revision,
            state: UnsentState::Checking { body },
        }));
    }
    Ok(saved.map(|(body, revision, not_sent)| SavedUnsent {
        revision,
        state: match body {
            Some(body) => UnsentState::Draft { body, not_sent },
            None => UnsentState::Empty,
        },
    }))
}

/// Clears saved Unsent text and any pending read-back for `place` in `transaction` when their stored revision
/// matches `revision`, bumping the tombstone revision so stale reads do not restore the sent text.
pub(super) fn clear_accepted(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
    place: &UnsentPlace,
    revision: UnsentRevision,
) -> rusqlite::Result<()> {
    let place = PlaceColumn(place.clone());
    let params = named_params! {
        ":repository": repository,
        ":place": place,
        ":revision": revision,
    };
    transaction
        .execute(
            "UPDATE unsent_text
             SET body = NULL, revision = revision + 1, not_sent = 0
             WHERE repository = :repository AND place = :place AND revision = :revision",
            params,
        )
        .map(drop)?;
    transaction
        .execute(
            "DELETE FROM pending_comment_checks
             WHERE repository = :repository AND place = :place AND revision = :revision",
            params,
        )
        .map(drop)?;
    Ok(())
}

/// Persists a comment read-back check whose send outcome was uncertain, so a restart restores the locked
/// composer and resumes the check once reads are possible.
pub(super) fn save_pending_check(
    connection: &mut Connection,
    check: &PendingCommentCheck,
) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    let place = PlaceColumn(check.key.place.clone());
    transaction
        .execute(
            "INSERT INTO pending_comment_checks (repository, place, revision, subject, since, body)
             VALUES (:repository, :place, :revision, :subject, :since, :body)
             ON CONFLICT (repository, place) DO UPDATE SET
                 revision = excluded.revision,
                 subject = excluded.subject,
                 since = excluded.since,
                 body = excluded.body",
            named_params! {
                ":repository": check.key.repository,
                ":place": place,
                ":revision": check.revision,
                ":subject": NodeColumn(check.subject.clone()),
                ":since": check.since.unix_timestamp(),
                ":body": check.body,
            },
        )
        .map(drop)?;
    transaction
        .execute(
            "INSERT INTO unsent_text (repository, place, body, revision, not_sent)
             VALUES (:repository, :place, :body, :revision, 0)
             ON CONFLICT (repository, place) DO UPDATE SET
                 body = CASE
                     WHEN excluded.revision > unsent_text.revision THEN excluded.body
                     ELSE unsent_text.body
                 END,
                 revision = MAX(unsent_text.revision, excluded.revision),
                 not_sent = CASE
                     WHEN excluded.revision >= unsent_text.revision THEN 0
                     ELSE unsent_text.not_sent
                 END",
            named_params! {
                ":repository": check.key.repository,
                ":place": place,
                ":body": check.body,
                ":revision": check.revision,
            },
        )
        .map(drop)?;
    transaction.commit()
}

const PENDING_CHECKS_SQL: &str = "SELECT repository, place, revision, subject, since, body
    FROM pending_comment_checks
    ORDER BY rowid";

/// Persisted pending comment read-backs in the Store, oldest first.
pub(super) fn pending_checks(
    connection: &Connection,
) -> rusqlite::Result<Vec<PendingCommentCheck>> {
    let mut statement = connection.prepare(PENDING_CHECKS_SQL)?;
    let rows = statement.query_map([], pending_check_in)?;
    rows.collect()
}

fn pending_check_in(row: &rusqlite::Row<'_>) -> rusqlite::Result<PendingCommentCheck> {
    let PlaceColumn(place) = row.get("place")?;
    let NodeColumn(subject) = row.get("subject")?;
    let UnixTime(since) = row.get("since")?;
    Ok(PendingCommentCheck {
        key: UnsentKey {
            repository: row.get("repository")?,
            place,
        },
        revision: row.get("revision")?,
        subject,
        since,
        body: row.get("body")?,
    })
}

/// Completes a pending comment check that found no matching comment on GitHub: deletes the check and marks
/// the matching Unsent text revision as not sent while keeping the text.
pub(super) fn finish_unmatched_check(
    connection: &mut Connection,
    key: &UnsentKey,
    revision: UnsentRevision,
) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    let place = PlaceColumn(key.place.clone());
    let params = named_params! {
        ":repository": key.repository,
        ":place": place,
        ":revision": revision,
    };
    transaction
        .execute(
            "DELETE FROM pending_comment_checks
             WHERE repository = :repository AND place = :place AND revision = :revision",
            params,
        )
        .map(drop)?;
    transaction
        .execute(
            "UPDATE unsent_text
             SET not_sent = 1
             WHERE repository = :repository
               AND place = :place
               AND revision = :revision
               AND body IS NOT NULL",
            params,
        )
        .map(drop)?;
    transaction.commit()
}

#[cfg(test)]
mod tests;
