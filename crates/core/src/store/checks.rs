//! The detailed checks of a PR's current head, which its Conversation read keeps for the PR header
//! (#1256). A read replaces the last, and a head move deletes them.

use rusqlite::{OptionalExtension, named_params};

use super::Connection;
use super::columns::ChecksColumn;
use crate::facts::CommitSha;
use crate::facts::checks::PrChecks;
use crate::facts::pull_requests::CiState;
use crate::repository::RepositoryName;

pub(super) const SCHEMA: &str = "
    CREATE TABLE pr_checks (
        repository TEXT NOT NULL COLLATE NOCASE,
        number INTEGER NOT NULL,
        head_sha TEXT NOT NULL,
        state TEXT,
        headline TEXT NOT NULL,
        parents INTEGER NOT NULL,
        checks TEXT NOT NULL,
        PRIMARY KEY (repository, number)
    ) WITHOUT ROWID;
";

/// Replaces the checks kept for PR `number` with `checks`, in one transaction. Leaves them as they are
/// when the PR's facts keep another head.
pub(super) fn save(
    connection: &mut Connection,
    repository: &RepositoryName,
    number: u32,
    checks: &PrChecks,
) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    let kept: Option<Option<CommitSha>> = transaction
        .query_row(
            "SELECT head FROM pull_requests WHERE repository = :repository AND number = :number",
            named_params! { ":repository": repository, ":number": number },
            |row| row.get("head"),
        )
        .optional()?;
    if matches!(kept, Some(Some(head)) if head != checks.head) {
        return Ok(());
    }
    transaction
        .execute(
            "INSERT INTO pr_checks (repository, number, head_sha, state, headline, parents, checks)
         VALUES (:repository, :number, :head_sha, :state, :headline, :parents, :checks)
         ON CONFLICT (repository, number) DO UPDATE SET
             head_sha = excluded.head_sha,
             state = excluded.state,
             headline = excluded.headline,
             parents = excluded.parents,
             checks = excluded.checks",
            named_params! {
                ":repository": repository,
                ":number": number,
                ":head_sha": checks.head,
                ":state": checks.state,
                ":headline": checks.headline,
                ":parents": checks.parents,
                ":checks": ChecksColumn(checks.checks.clone()),
            },
        )
        .map(drop)?;
    transaction.commit()
}

/// Forgets PR `number`'s checks, which a failed read leaves unknown.
pub(super) fn forget(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<()> {
    connection
        .execute(
            "DELETE FROM pr_checks WHERE repository = :repository AND number = :number",
            named_params! { ":repository": repository, ":number": number },
        )
        .map(drop)
}

/// PR `number`'s checks, once Tsugiki has read them for its current head.
pub(super) fn read(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<Option<PrChecks>> {
    connection
        .query_row(
            "SELECT head_sha, state, headline, parents, checks FROM pr_checks
             WHERE repository = :repository AND number = :number",
            named_params! { ":repository": repository, ":number": number },
            |row| {
                let ChecksColumn(checks) = row.get("checks")?;
                Ok(PrChecks {
                    head: row.get("head_sha")?,
                    state: row.get::<_, Option<CiState>>("state")?,
                    headline: row.get("headline")?,
                    parents: row.get("parents")?,
                    checks,
                })
            },
        )
        .optional()
}

/// Deletes checks whose PR's head has moved on, which a list refresh can do before a Conversation read.
pub(super) fn drop_stale(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<()> {
    connection
        .execute(
            "DELETE FROM pr_checks
             WHERE repository = :repository AND number = :number
               AND EXISTS (SELECT 1 FROM pull_requests AS pr
                           WHERE pr.repository = pr_checks.repository
                             AND pr.number = pr_checks.number
                             AND pr.head IS NOT pr_checks.head_sha)",
            named_params! { ":repository": repository, ":number": number },
        )
        .map(drop)
}

#[cfg(test)]
mod tests;
