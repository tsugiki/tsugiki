//! Composer **Unsent text** and persisted uncertain comment checks (#394).
//!
//! Each place keeps its latest revision even after the text is cleared (`body` is `NULL`), so a delayed save
//! from an older revision can neither restore cleared text nor overwrite a newer edit.

use rusqlite::{OptionalExtension, Row, Transaction, named_params};
use time::OffsetDateTime;

use super::Connection;
use super::columns::{CloseActionColumn, NodeColumn, PendingTargetColumn, PlaceColumn, UnixTime};
use crate::facts::pull_requests::NodeId;
use crate::facts::unsent::{
    CloseAction, PendingClosePhase, PendingCommentCheck, PendingCommentClose, PendingWriteTarget,
    PostedId, ResolvedClose, SaveOutcome, SavedCommentClose, SavedDraftUnsent, SavedPostedUnsent,
    SavedReplyUnsent, SavedThreadUnsent, SavedUnsent, UnsentKey, UnsentPlace, UnsentRevision,
    UnsentState,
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

/// Migration 50: pre-transport Sending records (sending account, submission time, optional Comment and close
/// action) and persisted follow-up close state across quit or crash (#397).
pub(super) const SENDING_RECOVERY: &str = "
    ALTER TABLE pending_comment_checks ADD COLUMN account TEXT;
    ALTER TABLE pending_comment_checks ADD COLUMN sent_at INTEGER;
    ALTER TABLE pending_comment_checks ADD COLUMN close_action TEXT;
    CREATE TABLE pending_comment_closes (
        repository TEXT NOT NULL COLLATE NOCASE,
        number INTEGER NOT NULL,
        action TEXT NOT NULL,
        sent_at INTEGER NOT NULL,
        phase TEXT NOT NULL,
        subject TEXT,
        canonical TEXT,
        error TEXT,
        resets_at INTEGER,
        PRIMARY KEY (repository, number)
    );
";

/// Migration 58: review thread and reply targets on Sending records, with existing Conversation rows NULL
/// (#732).
pub(super) const REVIEW_TARGETS: &str =
    "ALTER TABLE pending_comment_checks ADD COLUMN target TEXT;";

/// Migration 65: new-thread Unsent text whose lines changed in a newer push waits for the user to place it
/// again (#420). Existing drafts start unflagged, in the state they are in today.
pub(super) const NEEDS_PLACEMENT: &str =
    "ALTER TABLE unsent_text ADD COLUMN needs_placement INTEGER NOT NULL DEFAULT 0;";

/// The conditional insert `save` tries first: an absent place takes the save only from the empty base
/// with no check standing.
const SAVE_INSERT: &str = "INSERT INTO unsent_text
     (repository, place, body, revision, not_sent, needs_placement)
     SELECT :repository, :place, :body, :revision, 0, 0
     WHERE :based_on = 0
       AND NOT EXISTS (
           SELECT 1 FROM pending_comment_checks
           WHERE repository = :repository AND place = :place
       )
       AND NOT EXISTS (
           SELECT 1 FROM unsent_text
           WHERE repository = :repository AND place = :place
       )";

/// The conditional update `save` falls back to: from the carried base only, above the stored revision,
/// and never while a pending check stands.
const SAVE_UPDATE: &str = "UPDATE unsent_text
     SET body = :body,
         revision = :revision,
         not_sent = 0,
         needs_placement = CASE
             WHEN :body IS NULL THEN 0
             WHEN body IS NULL THEN 0
             ELSE needs_placement
         END
     WHERE repository = :repository
       AND place = :place
       AND revision = :based_on
       AND :revision > revision
       AND NOT EXISTS (
           SELECT 1 FROM pending_comment_checks
           WHERE repository = :repository AND place = :place
       )";

/// Saves or clears Unsent text for `key` at `revision`, but only from the base the writer carried.
/// The save applies when the held revision still equals `based_on`, the last revision the composer
/// had acknowledged when it wrote this edit (#1400). The held revision is the one `read` reports: an
/// absent row holds revision 0, and a pending comment check holds the greater of its revision and the
/// saved row's. Both the insert and the update test the base against it, so an absent row takes a
/// save only from base 0, and no save lands while a pending check stands: the save is refused against
/// the kept state and writes nothing. Cleared text stays cleared, a newer edit stands, and checking
/// text is never overwritten. The kept answer carries the held revision itself, so a later save can
/// be based on it. Seeding and internal saves pass the held revision they read as the base. An empty
/// string clears the text.
#[expect(
    clippy::too_many_arguments,
    reason = "key, body, revision and its base are the save itself; no fifth argument is coming"
)]
pub(super) fn save(
    connection: &Connection,
    key: &UnsentKey,
    body: Option<&str>,
    revision: UnsentRevision,
    based_on: UnsentRevision,
) -> rusqlite::Result<SaveOutcome> {
    let body = body.filter(|text| !text.is_empty());
    let place = PlaceColumn(key.place.clone());
    // An absent row holds revision 0 and an absent check holds nothing, so this insert applies only
    // from the empty base with no check standing.
    let asked = named_params! {
        ":repository": key.repository,
        ":place": place,
        ":body": body,
        ":revision": revision,
        ":based_on": based_on,
    };
    let inserted = connection.execute(SAVE_INSERT, asked)?;
    if inserted == 1 {
        return Ok(SaveOutcome::Saved);
    }
    // The update applies from the base only while no pending check stands, and only above the stored
    // revision.
    let updated = connection.execute(SAVE_UPDATE, asked)?;
    if updated == 1 {
        return Ok(SaveOutcome::Saved);
    }
    // Nothing landed: the stored revision had already moved past the base, or a pending check stands.
    // Read the kept state back. The caller adopts it; a retry against the new base would write the
    // refused text back. The fallback stands behind a race no caller here can produce; `read` reports
    // the kept revision itself.
    let kept = read(connection, &key.repository, &key.place)?.unwrap_or_else(|| SavedUnsent {
        revision: UnsentRevision::new(0),
        state: UnsentState::Empty,
    });
    Ok(SaveOutcome::Kept(kept))
}

/// Why a new review thread's Unsent text can't move to a new place (#420): the source no longer holds the
/// revision the window flushed, the source isn't waiting for placement, or the destination is occupied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MoveRefusal {
    /// The source place holds another revision than the one the window asked to move.
    Stale,
    /// The source place holds no text waiting for placement.
    NotStranded,
    /// The destination place holds Unsent text or an uncertain check.
    Occupied,
}

/// Moves the Unsent text at `source` to `destination` when `source` still holds `revision` waiting for
/// placement and the destination is free (#420). In one transaction: check the source revision and that
/// the destination has no text or pending write, write the destination, and leave a newer cleared revision
/// at the source, so a late save from before the move can't recreate the old draft. A refusal changes
/// nothing at either place.
pub(super) fn move_new_thread(
    connection: &mut Connection,
    key: &MoveKey,
) -> rusqlite::Result<Result<UnsentRevision, MoveRefusal>> {
    let transaction = connection.transaction()?;
    let source_place = PlaceColumn(key.source.place.clone());
    let destination_place = PlaceColumn(key.destination.place.clone());
    let held: Option<(Option<String>, UnsentRevision, bool)> = transaction
        .query_row(
            "SELECT body, revision, needs_placement FROM unsent_text
             WHERE repository = :repository AND place = :place",
            named_params! { ":repository": key.repository, ":place": source_place },
            |row| {
                Ok((
                    row.get("body")?,
                    row.get("revision")?,
                    row.get("needs_placement")?,
                ))
            },
        )
        .optional()?;
    let Some((Some(body), held_revision, true)) = held else {
        return Ok(Err(match held {
            Some((_, held_revision, _)) if held_revision != key.revision => MoveRefusal::Stale,
            _ => MoveRefusal::NotStranded,
        }));
    };
    if held_revision != key.revision {
        return Ok(Err(MoveRefusal::Stale));
    }
    let Some(occupied_revision) =
        destination_revision(&transaction, &key.repository, &destination_place)?
    else {
        return Ok(Err(MoveRefusal::Occupied));
    };
    let landed = UnsentRevision::new(
        key.revision
            .get()
            .max(occupied_revision.get())
            .saturating_add(1),
    );
    write_moved(
        &transaction,
        key,
        &(source_place, destination_place, landed),
        &body,
    )?;
    transaction.commit()?;
    Ok(Ok(landed))
}

/// What `move_new_thread` moves: the Unsent text at `source` in `repository`, still at `revision`, to
/// `destination` (#420).
pub(super) struct MoveKey {
    pub(super) repository: RepositoryName,
    pub(super) source: UnsentKey,
    pub(super) destination: UnsentKey,
    pub(super) revision: UnsentRevision,
}

/// Reads the existence flag `destination_revision` asked for (#420).
fn occupied_at(row: &rusqlite::Row<'_>) -> rusqlite::Result<bool> {
    row.get(0)
}

/// The revision `place` in `repository` holds, or `None` when the place is occupied by Unsent text or an
/// uncertain check (#420). A cleared tombstone still reports its revision, so the moved text lands above
/// it instead of under it.
fn destination_revision(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
    place: &PlaceColumn,
) -> rusqlite::Result<Option<UnsentRevision>> {
    let mut asked = transaction.prepare(
        "SELECT EXISTS (
             SELECT 1 FROM unsent_text
             WHERE repository = :repository AND place = :place AND body IS NOT NULL
        ) OR EXISTS (
             SELECT 1 FROM pending_comment_checks
             WHERE repository = :repository AND place = :place
        )",
    )?;
    let params = named_params! { ":repository": repository, ":place": place };
    let occupied: bool = asked.query_row(params, occupied_at)?;
    if occupied {
        return Ok(None);
    }
    let held: Option<UnsentRevision> = transaction
        .query_row(
            "SELECT revision FROM unsent_text WHERE repository = :repository AND place = :place",
            named_params! { ":repository": repository, ":place": place },
            |row| row.get(0),
        )
        .optional()?;
    Ok(Some(held.unwrap_or_else(|| UnsentRevision::new(0))))
}

/// Writes the moved text at the destination and the cleared tombstone at the source (#420).
fn write_moved(
    transaction: &Transaction<'_>,
    key: &MoveKey,
    places: &(PlaceColumn, PlaceColumn, UnsentRevision),
    body: &str,
) -> rusqlite::Result<()> {
    let (source_place, destination_place, destination_revision) = places;
    let written = transaction.execute(
        "INSERT INTO unsent_text (repository, place, body, revision, not_sent, needs_placement)
         VALUES (:repository, :place, :body, :revision, 0, 0)
         ON CONFLICT (repository, place) DO UPDATE SET
             body = excluded.body,
             revision = excluded.revision,
             not_sent = 0,
             needs_placement = 0
         WHERE excluded.revision >= unsent_text.revision
           AND unsent_text.body IS NULL",
        named_params! {
            ":repository": key.repository,
            ":place": destination_place,
            ":body": body,
            ":revision": destination_revision,
        },
    )?;
    debug_assert_eq!(written, 1, "the moved text must land at its destination");
    transaction
        .execute(
            "UPDATE unsent_text
             SET body = NULL, revision = revision + 1, not_sent = 0, needs_placement = 0
             WHERE repository = :repository AND place = :place AND revision = :revision",
            named_params! {
                ":repository": key.repository,
                ":place": source_place,
                ":revision": key.revision,
            },
        )
        .map(drop)
}

/// Marks the Unsent text at `place` in `repository` as waiting for placement (#420), when it still holds
/// `revision`. A changed line refuses; an uncheckable one doesn't reach here. Only a new review thread
/// with saved text can wait for placement, so any other place, and a cleared tombstone, stays unflagged.
pub(super) fn mark_needs_placement(
    connection: &Connection,
    key: &UnsentKey,
    revision: UnsentRevision,
) -> rusqlite::Result<()> {
    if !matches!(key.place, UnsentPlace::NewThread { .. }) {
        return Ok(());
    }
    let (repository, place) = (&key.repository, &key.place);
    connection
        .execute(
            "UPDATE unsent_text
             SET needs_placement = 1
             WHERE repository = :repository
               AND place = :place
               AND revision = :revision
               AND body IS NOT NULL",
            named_params! {
                ":repository": repository,
                ":place": PlaceColumn(place.clone()),
                ":revision": revision,
            },
        )
        .map(drop)
}

/// The saved row for `place` in `repository`: its body (`None` for an Empty tombstone) and revision.
pub(super) fn saved_row(
    connection: &Connection,
    repository: &RepositoryName,
    place: &UnsentPlace,
) -> rusqlite::Result<Option<(Option<String>, UnsentRevision)>> {
    connection
        .query_row(
            "SELECT body, revision FROM unsent_text
             WHERE repository = :repository AND place = :place",
            named_params! { ":repository": repository, ":place": PlaceColumn(place.clone()) },
            |row| Ok((row.get("body")?, row.get("revision")?)),
        )
        .optional()
}

/// Whether a pending comment check stands for `place` in `repository` (#1400).
pub(super) fn has_pending_check(
    connection: &Connection,
    repository: &RepositoryName,
    place: &UnsentPlace,
) -> rusqlite::Result<bool> {
    connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM pending_comment_checks
             WHERE repository = :repository AND place = :place)",
        named_params! { ":repository": repository, ":place": PlaceColumn(place.clone()) },
        |row| row.get(0),
    )
}

/// Reads the saved Unsent text or active uncertain check for `place` in `repository`.
pub(super) fn read(
    connection: &Connection,
    repository: &RepositoryName,
    place: &UnsentPlace,
) -> rusqlite::Result<Option<SavedUnsent>> {
    // Only a new review thread can wait for placement (#420), so only it reads its flag back.
    let stranded = matches!(place, UnsentPlace::NewThread { .. });
    let place = PlaceColumn(place.clone());
    let params = named_params! { ":repository": repository, ":place": place };
    let saved: Option<(Option<String>, UnsentRevision, bool, bool)> = connection
        .query_row(
            "SELECT body, revision, not_sent, needs_placement FROM unsent_text
             WHERE repository = :repository AND place = :place",
            params,
            |row| {
                Ok((
                    row.get("body")?,
                    row.get("revision")?,
                    row.get("not_sent")?,
                    row.get("needs_placement")?,
                ))
            },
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
        let revision = saved.map_or(check_revision, |(_, saved_rev, _, _)| {
            saved_rev.max(check_revision)
        });
        return Ok(Some(SavedUnsent {
            revision,
            state: UnsentState::Checking { body },
        }));
    }
    // No Unsent text carries no placement flag, and no place but a new review thread carries one.
    Ok(
        saved.map(|(body, revision, not_sent, needs_placement)| SavedUnsent {
            revision,
            state: match body {
                Some(body) if stranded && needs_placement => {
                    UnsentState::Stranded { body, not_sent }
                }
                Some(body) => UnsentState::Draft { body, not_sent },
                None => UnsentState::Empty,
            },
        }),
    )
}

/// Reads the saved Unsent text or active uncertain check for each new review thread target of PR `number`
/// (#404).
pub(super) fn read_new_threads(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<Vec<SavedThreadUnsent>> {
    let mut targets = Vec::new();
    for table in ["unsent_text", "pending_comment_checks"] {
        let sql = format!(
            "SELECT place FROM {table}
             WHERE repository = :repository
               AND CASE WHEN json_valid(place)
                        THEN json_extract(place, '$.kind') = 'new_thread'
                         AND json_extract(place, '$.number') = :number
                        ELSE 0 END
             ORDER BY rowid"
        );
        let mut statement = connection.prepare(&sql)?;
        let asked = named_params! { ":repository": repository, ":number": number };
        let rows = statement.query_map(asked, place_in)?;
        for row in rows {
            let PlaceColumn(place) = row?;
            if let UnsentPlace::NewThread { target, .. } = place
                && !targets.contains(&target)
            {
                targets.push(target);
            }
        }
    }
    let mut saved = Vec::new();
    for target in targets {
        let place = UnsentPlace::NewThread {
            number,
            target: target.clone(),
        };
        if let Some(entry) = read(connection, repository, &place)? {
            saved.push(SavedThreadUnsent {
                target,
                saved: entry,
            });
        }
    }
    Ok(saved)
}

/// Reads the saved Unsent text or active uncertain check for each review thread of PR `number` that a
/// reply composer holds (#409).
pub(super) fn read_replies(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<Vec<SavedReplyUnsent>> {
    let mut threads = Vec::new();
    for table in ["unsent_text", "pending_comment_checks"] {
        let sql = format!(
            "SELECT place FROM {table}
             WHERE repository = :repository
               AND CASE WHEN json_valid(place)
                        THEN json_extract(place, '$.kind') = 'reply'
                         AND json_extract(place, '$.number') = :number
                        ELSE 0 END
             ORDER BY rowid"
        );
        let mut statement = connection.prepare(&sql)?;
        let asked = named_params! { ":repository": repository, ":number": number };
        let rows = statement.query_map(asked, place_in)?;
        for row in rows {
            let PlaceColumn(place) = row?;
            if let UnsentPlace::Reply { thread, .. } = place
                && !threads.contains(&thread)
            {
                threads.push(thread);
            }
        }
    }
    let mut saved = Vec::new();
    for thread in threads {
        let place = UnsentPlace::Reply {
            number,
            thread: thread.clone(),
        };
        if let Some(entry) = read(connection, repository, &place)? {
            saved.push(SavedReplyUnsent {
                thread,
                saved: entry,
            });
        }
    }
    Ok(saved)
}

/// Reads the saved Unsent text or active uncertain check for each edit of a draft comment that PR
/// `number` keeps (#417).
pub(super) fn read_edits(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<Vec<SavedDraftUnsent>> {
    let mut drafts = Vec::new();
    for table in ["unsent_text", "pending_comment_checks"] {
        let sql = format!(
            "SELECT place FROM {table} u
             WHERE u.repository = :repository
               AND CASE WHEN json_valid(u.place)
                        THEN json_extract(u.place, '$.kind') = 'draft_edit'
                         AND EXISTS (
                             SELECT 1 FROM review_thread_comments c
                             WHERE c.repository = :repository AND c.number = :number
                               AND c.node_id = json_extract(u.place, '$.draft')
                         )
                        ELSE 0 END
             ORDER BY u.rowid"
        );
        let mut statement = connection.prepare(&sql)?;
        let asked = named_params! { ":repository": repository, ":number": number };
        let rows = statement.query_map(asked, place_in)?;
        for row in rows {
            let PlaceColumn(place) = row?;
            if let UnsentPlace::DraftEdit { draft } = place
                && !drafts.contains(&draft)
            {
                drafts.push(draft);
            }
        }
    }
    let mut saved = Vec::new();
    for draft in drafts {
        let place = UnsentPlace::DraftEdit {
            draft: draft.clone(),
        };
        if let Some(entry) = read(connection, repository, &place)? {
            saved.push(SavedDraftUnsent {
                draft,
                saved: entry,
            });
        }
    }
    Ok(saved)
}

/// Reads the saved Unsent text or active uncertain check for each edit of a posted Conversation comment
/// that item `number` keeps (#1327).
pub(super) fn read_posted_edits(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<Vec<SavedPostedUnsent>> {
    read_posted_kind(
        PostedKind {
            connection,
            repository,
            number,
            kind: "posted_edit",
            kept: "SELECT 1 FROM issue_comments c
             WHERE c.repository = :repository AND c.number = :number
               AND c.node_id = json_extract(u.place, '$.comment')",
        },
        |place, comments| {
            if let UnsentPlace::PostedEdit { comment } = place
                && !comments.contains(comment)
            {
                comments.push(comment.clone());
            }
        },
        |comment| UnsentPlace::PostedEdit { comment },
    )
}

/// Reads the saved Unsent text or active uncertain check for each edit of a submitted review comment
/// that PR `number` keeps (#1327).
pub(super) fn read_submitted_edits(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<Vec<SavedPostedUnsent>> {
    read_posted_kind(
        PostedKind {
            connection,
            repository,
            number,
            kind: "submitted_edit",
            kept: "SELECT 1 FROM review_thread_comments c
             WHERE c.repository = :repository AND c.number = :number
               AND c.posted_id = json_extract(u.place, '$.comment')",
        },
        |place, comments| {
            if let UnsentPlace::SubmittedEdit { comment } = place
                && !comments.contains(comment)
            {
                comments.push(comment.clone());
            }
        },
        |comment| UnsentPlace::SubmittedEdit { comment },
    )
}

/// The store inputs for one posted-edit place kind: `kind` names the place in JSON, and `kept` finds
/// the comment the place edits beside the item.
struct PostedKind<'kind> {
    connection: &'kind Connection,
    repository: &'kind RepositoryName,
    number: u32,
    kind: &'kind str,
    kept: &'kind str,
}

/// The saved entries for one posted-edit place kind.
fn read_posted_kind(
    asked: PostedKind<'_>,
    collect: impl Fn(&UnsentPlace, &mut Vec<PostedId>),
    place_of: impl Fn(PostedId) -> UnsentPlace,
) -> rusqlite::Result<Vec<SavedPostedUnsent>> {
    let PostedKind {
        connection,
        repository,
        number,
        kind,
        kept,
    } = asked;
    let mut comments: Vec<PostedId> = Vec::new();
    for table in ["unsent_text", "pending_comment_checks"] {
        let sql = format!(
            "SELECT place FROM {table} u
             WHERE u.repository = :repository
               AND CASE WHEN json_valid(u.place)
                        THEN json_extract(u.place, '$.kind') = :kind
                         AND EXISTS ({kept})
                        ELSE 0 END
             ORDER BY u.rowid"
        );
        let mut statement = connection.prepare(&sql)?;
        let asked = named_params! { ":repository": repository, ":number": number, ":kind": kind };
        let rows = statement.query_map(asked, place_in)?;
        for row in rows {
            let PlaceColumn(place) = row?;
            collect(&place, &mut comments);
        }
    }
    let mut saved = Vec::new();
    for comment in comments {
        let place = place_of(comment.clone());
        if let Some(entry) = read(connection, repository, &place)? {
            saved.push(SavedPostedUnsent {
                comment,
                saved: entry,
            });
        }
    }
    Ok(saved)
}

/// A `place` column's saved composer place.
fn place_in(row: &Row<'_>) -> rusqlite::Result<PlaceColumn> {
    row.get("place")
}

/// The saved Unsent text and uncertain checks for editing item `number`'s title and description, in
/// either order (#1328). Each is its own place, so each reads back through its place.
pub(super) fn read_item_edits(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<Vec<(UnsentPlace, SavedUnsent)>> {
    let mut saved = Vec::new();
    for place in [
        UnsentPlace::ItemTitle { number },
        UnsentPlace::ItemBody { number },
    ] {
        if let Some(entry) = read(connection, repository, &place)? {
            saved.push((place, entry));
        }
    }
    Ok(saved)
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
             SET body = NULL, revision = revision + 1, not_sent = 0, needs_placement = 0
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

/// Commits a comment Sending / read-back record before transport (or on uncertain outcome), so a quit or
/// crash restores the locked composer and recovers the outcome once reads are possible (#394, #397).
pub(super) fn save_pending_check(
    connection: &mut Connection,
    check: &PendingCommentCheck,
) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    let place = PlaceColumn(check.key.place.clone());
    let close_action = check.close.clone().map(CloseActionColumn);
    let target = PendingTargetColumn(check.target.clone());
    transaction
        .execute(
            "INSERT INTO pending_comment_checks
                 (repository, place, revision, subject, account, since, sent_at, body, close_action, target)
             VALUES
                 (:repository, :place, :revision, :subject, :account, :since, :sent_at, :body, :close_action, :target)
             ON CONFLICT (repository, place) DO UPDATE SET
                 revision = excluded.revision,
                 subject = excluded.subject,
                 account = excluded.account,
                 since = excluded.since,
                 sent_at = excluded.sent_at,
                 body = excluded.body,
                 close_action = excluded.close_action,
                 target = excluded.target",
            named_params! {
                ":repository": check.key.repository,
                ":place": place,
                ":revision": check.revision,
                ":subject": NodeColumn(check.subject.clone()),
                ":account": check.account,
                ":since": check.since.unix_timestamp(),
                ":sent_at": check.sent_at.unix_timestamp(),
                ":body": check.body,
                ":close_action": close_action,
                ":target": target,
            },
        )
        .map(drop)?;
    if matches!(check.target, PendingWriteTarget::DraftDelete { .. }) {
        return transaction.commit();
    }
    save_check_text(&transaction, check, &place)?;
    transaction.commit()
}

/// Keeps the check's text as the place's Unsent text, at the newest revision (#394, #420).
fn save_check_text(
    transaction: &Transaction<'_>,
    check: &PendingCommentCheck,
    place: &PlaceColumn,
) -> rusqlite::Result<()> {
    transaction
        .execute(
            "INSERT INTO unsent_text (repository, place, body, revision, not_sent, needs_placement)
             VALUES (:repository, :place, :body, :revision, 0, 0)
             ON CONFLICT (repository, place) DO UPDATE SET
                 body = CASE
                     WHEN excluded.revision > unsent_text.revision THEN excluded.body
                     ELSE unsent_text.body
                 END,
                 revision = MAX(unsent_text.revision, excluded.revision),
                 not_sent = CASE
                     WHEN excluded.revision >= unsent_text.revision THEN 0
                     ELSE unsent_text.not_sent
                 END,
                 needs_placement = CASE
                     WHEN excluded.revision > unsent_text.revision THEN 0
                     WHEN unsent_text.body IS NULL THEN 0
                     ELSE unsent_text.needs_placement
                 END",
            named_params! {
                ":repository": check.key.repository,
                ":place": place,
                ":body": check.body,
                ":revision": check.revision,
            },
        )
        .map(drop)
}

/// Clears a Sending record after a known refusal while keeping the Unsent text intact (#397).
pub(super) fn clear_sending(
    connection: &Connection,
    key: &UnsentKey,
    revision: UnsentRevision,
) -> rusqlite::Result<()> {
    let place = PlaceColumn(key.place.clone());
    connection
        .execute(
            "DELETE FROM pending_comment_checks
             WHERE repository = :repository AND place = :place AND revision = :revision",
            named_params! {
                ":repository": key.repository,
                ":place": place,
                ":revision": revision,
            },
        )
        .map(drop)
}

const PENDING_CHECKS_SQL: &str =
    "SELECT repository, place, revision, subject, account, since, sent_at, body, close_action, target
     FROM pending_comment_checks
     ORDER BY rowid";

/// Persisted Sending and pending comment read-back records in the Store, oldest first.
pub(super) fn pending_checks(
    connection: &Connection,
) -> rusqlite::Result<Vec<PendingCommentCheck>> {
    let mut statement = connection.prepare(PENDING_CHECKS_SQL)?;
    let rows = statement.query_map([], pending_check_in)?;
    rows.collect()
}

fn pending_check_in(row: &Row<'_>) -> rusqlite::Result<PendingCommentCheck> {
    let PlaceColumn(place) = row.get("place")?;
    let NodeColumn(subject) = row.get("subject")?;
    let UnixTime(since) = row.get("since")?;
    let sent_at = row
        .get::<_, Option<UnixTime>>("sent_at")?
        .map_or(since, |UnixTime(at)| at);
    let close = row
        .get::<_, Option<CloseActionColumn>>("close_action")?
        .map(|CloseActionColumn(action)| action);
    let PendingTargetColumn(target) = row.get("target")?;
    Ok(PendingCommentCheck {
        key: UnsentKey {
            repository: row.get("repository")?,
            place,
        },
        revision: row.get("revision")?,
        subject,
        account: row.get("account")?,
        since,
        sent_at,
        body: row.get("body")?,
        close,
        target,
    })
}

/// Completes a pending item edit check that found no matching title and body on GitHub: deletes the check
/// and marks both submitted Unsent revisions as not sent while keeping their text (#1328).
#[expect(
    clippy::too_many_arguments,
    reason = "one unmatched edit's two places with their revisions: splitting it would scatter one completion"
)]
pub(super) fn finish_unmatched_item_edit(
    connection: &mut Connection,
    repository: &RepositoryName,
    title_place: &UnsentPlace,
    title_revision: UnsentRevision,
    body_place: &UnsentPlace,
    body_revision: UnsentRevision,
) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    for (place, revision) in [(title_place, title_revision), (body_place, body_revision)] {
        let place = PlaceColumn(place.clone());
        let params = named_params! {
            ":repository": repository,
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
    }
    transaction.commit()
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

const PHASE_READY: &str = "ready";
const PHASE_CHECKING: &str = "checking";
const PHASE_FAILED: &str = "failed";

/// Persists a confirmed Comment and close follow-up close state inside `transaction` (#397).
pub(super) fn save_comment_close_in(
    transaction: &Transaction<'_>,
    close: &PendingCommentClose,
) -> rusqlite::Result<()> {
    let (phase, subject, canonical, error, resets_at) = match &close.phase {
        PendingClosePhase::Ready => (PHASE_READY, None, None, None, None),
        PendingClosePhase::Checking { subject, target } => {
            let canonical = match target {
                ResolvedClose::Duplicate { canonical } => Some(NodeColumn(canonical.clone())),
                ResolvedClose::Completed
                | ResolvedClose::NotPlanned
                | ResolvedClose::PullRequest => None,
            };
            (
                PHASE_CHECKING,
                Some(NodeColumn(subject.clone())),
                canonical,
                None,
                None,
            )
        }
        PendingClosePhase::Failed { message, resets_at } => (
            PHASE_FAILED,
            None,
            None,
            Some(message.as_str()),
            resets_at.map(OffsetDateTime::unix_timestamp),
        ),
    };
    transaction
        .execute(
            "INSERT INTO pending_comment_closes
                 (repository, number, action, sent_at, phase, subject, canonical, error, resets_at)
             VALUES
                 (:repository, :number, :action, :sent_at, :phase, :subject, :canonical, :error, :resets_at)
             ON CONFLICT (repository, number) DO UPDATE SET
                 action = excluded.action,
                 sent_at = excluded.sent_at,
                 phase = excluded.phase,
                 subject = excluded.subject,
                 canonical = excluded.canonical,
                 error = excluded.error,
                 resets_at = excluded.resets_at",
            named_params! {
                ":repository": close.repository,
                ":number": close.number,
                ":action": CloseActionColumn(close.action.clone()),
                ":sent_at": close.sent_at.unix_timestamp(),
                ":phase": phase,
                ":subject": subject,
                ":canonical": canonical,
                ":error": error,
                ":resets_at": resets_at,
            },
        )
        .map(drop)
}

/// Persists a confirmed Comment and close follow-up close state (#397).
pub(super) fn save_comment_close(
    connection: &mut Connection,
    close: &PendingCommentClose,
) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    save_comment_close_in(&transaction, close)?;
    transaction.commit()
}

/// Deletes any persisted follow-up close row for `number` in `repository` inside `transaction` (#397).
pub(super) fn clear_comment_close_in(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<()> {
    transaction
        .execute(
            "DELETE FROM pending_comment_closes
             WHERE repository = :repository AND number = :number",
            named_params! { ":repository": repository, ":number": number },
        )
        .map(drop)
}

const COMMENT_CLOSE_COLUMNS: &str =
    "repository, number, action, sent_at, phase, subject, canonical, error, resets_at";

/// Reads the persisted follow-up close row for `number` in `repository`, if any (#397).
pub(super) fn pending_comment_close(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<Option<PendingCommentClose>> {
    let sql = format!(
        "SELECT {COMMENT_CLOSE_COLUMNS}
         FROM pending_comment_closes
         WHERE repository = :repository AND number = :number"
    );
    connection
        .query_row(
            &sql,
            named_params! { ":repository": repository, ":number": number },
            pending_comment_close_in,
        )
        .optional()
}

/// Reads the view-model summary of any persisted follow-up close for `number` in `repository` (#397).
pub(super) fn read_comment_close(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<Option<SavedCommentClose>> {
    let Some(pending) = pending_comment_close(connection, repository, number)? else {
        return Ok(None);
    };
    Ok(Some(match pending.phase {
        PendingClosePhase::Ready => SavedCommentClose::Closing,
        PendingClosePhase::Checking { .. } => SavedCommentClose::Checking,
        PendingClosePhase::Failed { message, resets_at } => SavedCommentClose::Failed {
            action: pending.action,
            message,
            resets_at,
        },
    }))
}

/// Reads all persisted follow-up close rows, oldest first, so startup recovery resumes `ready` and
/// `checking` rows and ignores `failed` ones until the user clicks Retry close (#397).
pub(super) fn pending_comment_closes(
    connection: &Connection,
) -> rusqlite::Result<Vec<PendingCommentClose>> {
    let sql = format!(
        "SELECT {COMMENT_CLOSE_COLUMNS}
         FROM pending_comment_closes
         ORDER BY rowid"
    );
    let mut statement = connection.prepare(&sql)?;
    let rows = statement.query_map([], pending_comment_close_in)?;
    rows.collect()
}

fn pending_comment_close_in(row: &Row<'_>) -> rusqlite::Result<PendingCommentClose> {
    let CloseActionColumn(action) = row.get("action")?;
    let UnixTime(sent_at) = row.get("sent_at")?;
    let phase_name: String = row.get("phase")?;
    let phase = match phase_name.as_str() {
        PHASE_READY => PendingClosePhase::Ready,
        PHASE_CHECKING => {
            let NodeColumn(subject) = row.get("subject")?;
            let canonical = row
                .get::<_, Option<NodeColumn>>("canonical")?
                .map(|NodeColumn(id)| id);
            let target = resolved_close(&action, canonical)?;
            PendingClosePhase::Checking { subject, target }
        }
        PHASE_FAILED => {
            let message: String = row.get("error")?;
            let resets_at = row
                .get::<_, Option<UnixTime>>("resets_at")?
                .map(|UnixTime(at)| at);
            PendingClosePhase::Failed { message, resets_at }
        }
        _ => {
            return Err(rusqlite::Error::InvalidColumnType(
                4,
                "phase".to_owned(),
                rusqlite::types::Type::Text,
            ));
        }
    };
    Ok(PendingCommentClose {
        repository: row.get("repository")?,
        number: row.get("number")?,
        action,
        sent_at,
        phase,
    })
}

fn resolved_close(
    action: &CloseAction,
    canonical: Option<NodeId>,
) -> rusqlite::Result<ResolvedClose> {
    match action {
        CloseAction::Completed => Ok(ResolvedClose::Completed),
        CloseAction::NotPlanned => Ok(ResolvedClose::NotPlanned),
        CloseAction::PullRequest => Ok(ResolvedClose::PullRequest),
        CloseAction::Duplicate { .. } => canonical
            .map(|canonical| ResolvedClose::Duplicate { canonical })
            .ok_or_else(|| {
                rusqlite::Error::InvalidColumnType(
                    6,
                    "canonical".to_owned(),
                    rusqlite::types::Type::Null,
                )
            }),
    }
}

#[cfg(test)]
mod tests;
