//! The Issue view's last read of an Issue, so it opens at once, and with GitHub down (ADR 0015). Each read
//! replaces the last. These rows hold long HTML, so unlike the other tables they keep a rowid: SQLite advises
//! against `WITHOUT ROWID` for large rows.

use rusqlite::{OptionalExtension, Row, Transaction, named_params};
use time::OffsetDateTime;

use super::Connection;
use super::activity;
use super::columns::{EventColumn, Items, NodeColumn, PostedColumn, UnixTime};
use super::pr_links;
use super::pull_requests;
use super::unsent;
use crate::facts::CommitSha;
use crate::facts::activity::{Activity, ActivityKind};
use crate::facts::issue_content::{Comment, IssueComment, IssueContent, IssueEvent};
use crate::facts::pull_requests::NodeId;
use crate::facts::unsent::{
    CloseAction, PendingClosePhase, PendingCommentClose, PostedId, UnsentPlace, UnsentRevision,
};
use crate::repository::RepositoryName;

pub(super) const SCHEMA: &str = "
    CREATE TABLE issue_content (
        repository TEXT NOT NULL COLLATE NOCASE,
        number INTEGER NOT NULL,
        body_html TEXT NOT NULL,
        earlier_comments INTEGER NOT NULL,
        PRIMARY KEY (repository, number)
    );
    CREATE TABLE issue_comments (
        repository TEXT NOT NULL COLLATE NOCASE,
        number INTEGER NOT NULL,
        position INTEGER NOT NULL,
        author TEXT,
        created_at INTEGER NOT NULL,
        body_html TEXT NOT NULL,
        PRIMARY KEY (repository, number, position),
        FOREIGN KEY (repository, number) REFERENCES issue_content (repository, number)
    );
";

/// Adds the time each Issue and PR was opened. A read kept from before this step lacks it until the next
/// read (#595).
pub(super) const OPENED: &str = "ALTER TABLE issue_content ADD COLUMN opened_at INTEGER;";

/// Adds GitHub's ID of each Issue and PR, which a write names it by. A read kept from before this step lacks
/// it until the next read (#914).
pub(super) const NODE_IDS: &str = "ALTER TABLE issue_content ADD COLUMN node_id TEXT;";

/// Adds GitHub's node ID and raw Markdown of each Conversation comment, which an edit names it by and opens
/// (#1327). A comment read before this step has neither until the next read.
pub(super) const POSTED_COMMENT: &str = "
    ALTER TABLE issue_comments ADD COLUMN node_id TEXT;
    ALTER TABLE issue_comments ADD COLUMN body TEXT NOT NULL DEFAULT '';
";

/// Adds the description's raw Markdown and whether GitHub lets the user edit the item, which an edit of an
/// item's title or body opens and the view gates on (#1328). A read kept from before this step has an empty
/// body and no edit until the next read.
pub(super) const ITEM_EDIT: &str = "
    ALTER TABLE issue_content ADD COLUMN body TEXT NOT NULL DEFAULT '';
    ALTER TABLE issue_content ADD COLUMN can_edit INTEGER NOT NULL DEFAULT 0;
";

/// Adds GitHub's ID of the user's Pending review on each PR, which Submit names (#402). A read kept from
/// before this step lacks it until the next read.
pub(super) const PENDING_REVIEW_ID: &str =
    "ALTER TABLE issue_content ADD COLUMN pending_review_id TEXT;";

/// Adds whether a review start on each PR had an unknown outcome, so a retry checks GitHub for the Pending
/// review before starting another (#409). A row kept from before this step has no unresolved start.
pub(super) const PENDING_REVIEW_START_UNKNOWN: &str =
    "ALTER TABLE issue_content ADD COLUMN pending_review_start_unknown INTEGER NOT NULL DEFAULT 0;";

/// Adds the events the Issue view shows and the count of older ones GitHub holds (#1067). A read kept from
/// before this step shows none until the next read.
pub(super) const EVENTS: &str = "
    ALTER TABLE issue_content ADD COLUMN earlier_events INTEGER NOT NULL DEFAULT 0;
    CREATE TABLE issue_events (
        repository TEXT NOT NULL COLLATE NOCASE,
        number INTEGER NOT NULL,
        position INTEGER NOT NULL,
        event TEXT NOT NULL,
        PRIMARY KEY (repository, number, position),
        FOREIGN KEY (repository, number) REFERENCES issue_content (repository, number)
    );
";

/// Replaces what's kept of Issue `number` with `content`, in one transaction.
pub(super) fn save(
    connection: &mut Connection,
    repository: &RepositoryName,
    number: u32,
    content: &IssueContent,
) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    save_in(&transaction, repository, number, (content, None))?;
    transaction.commit()
}

/// Replaces what's kept of item `number` with `content`, in `transaction`. `read_at` is the read's
/// `updatedAt` when the caller has one; a read older than the accepted edit that stamped the facts
/// row loses its description columns to it (#1328), so a fetch that started before the edit and
/// lands after it cannot put the old description back.
pub(super) fn save_in(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
    number: u32,
    (content, read_at): (&IssueContent, Option<OffsetDateTime>),
) -> rusqlite::Result<()> {
    save_body(transaction, (repository, number), (content, read_at))?;
    forget_comments(transaction, repository, number)?;
    forget_events(transaction, repository, number)?;
    for (position, comment) in (0_u32..).zip(&content.comments) {
        save_comment(transaction, repository, (number, position), comment)?;
    }
    for (position, event) in (0_u32..).zip(&content.events) {
        save_event(transaction, repository, (number, position), event)?;
    }
    Ok(())
}

/// Appends a confirmed comment if the same GitHub comment wasn't already kept, clears the matching Unsent
/// text revision and Sending record (#394, #397), records any follow-up close from Comment and close, records
/// the comment on the item's activity timeline, and advances Last seen to `seen_at` while clearing Marked
/// unseen (#395) in one transaction.
pub(super) fn save_accepted_comment(
    connection: &mut Connection,
    (repository, number): (&RepositoryName, u32),
    comment: &IssueComment,
    (revision, seen_at, close): (Option<UnsentRevision>, OffsetDateTime, Option<&CloseAction>),
) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    let position: Option<u32> = transaction
        .query_row(
            "SELECT COALESCE(MAX(position) + 1, 0)
         FROM issue_comments
         WHERE repository = :repository AND number = :number
         HAVING COUNT(CASE WHEN database_id = :id THEN 1 END) = 0",
            named_params! { ":repository": repository, ":number": number, ":id": comment.id },
            |row| row.get(0),
        )
        .optional()?;
    if let Some(position) = position {
        save_comment(&transaction, repository, (number, position), comment)?;
    }
    if let Some(revision) = revision {
        let place = UnsentPlace::Conversation { number };
        unsent::clear_accepted(&transaction, repository, &place, revision)?;
    }
    if let Some(action) = close {
        let pending = PendingCommentClose {
            repository: repository.clone(),
            number,
            action: action.clone(),
            sent_at: seen_at,
            phase: PendingClosePhase::Ready,
        };
        unsent::save_comment_close_in(&transaction, &pending)?;
    }
    if let Some(author) = &comment.comment.author {
        let event = Activity {
            kind: ActivityKind::Comment,
            who: author.clone(),
            at: comment.comment.created_at,
        };
        activity::save_event(&transaction, repository, number, &event)?;
    }
    activity::seen_by_write_in(&transaction, repository, number, seen_at)?;
    transaction.commit()
}

/// Replaces the kept Conversation comment `node` with GitHub's accepted edit, clears the matching Posted
/// edit Unsent revision and advances Last seen in one transaction (#1327). Nothing when the comment isn't
/// kept.
pub(super) fn save_accepted_posted_edit(
    connection: &mut Connection,
    (repository, number): (&RepositoryName, u32),
    comment: &IssueComment,
    (place, revision, seen_at): (&UnsentPlace, UnsentRevision, OffsetDateTime),
) -> rusqlite::Result<bool> {
    let transaction = connection.transaction()?;
    let node = comment.node.clone();
    let updated = transaction.execute(
        "UPDATE issue_comments
             SET body_html = :body_html, hidden = :hidden, body = :body, author = :author,
                 created_at = :created_at
             WHERE repository = :repository AND number = :number AND node_id = :node_id",
        named_params! {
            ":repository": repository,
            ":number": number,
            ":node_id": PostedColumn(node.clone()),
            ":body_html": comment.comment.body_html,
            ":hidden": comment.comment.hidden,
            ":body": comment.body,
            ":author": comment.comment.author,
            ":created_at": comment.comment.created_at.unix_timestamp(),
        },
    )?;
    if updated == 0 {
        return Ok(false);
    }
    unsent::clear_accepted(&transaction, repository, place, revision)?;
    activity::seen_by_write_in(&transaction, repository, number, seen_at)?;
    transaction.commit()?;
    Ok(true)
}

/// The accepted edit of an item's title and description, as GitHub returned it (#1328).
pub(crate) struct AcceptedItemEdit {
    pub title: String,
    pub body: String,
    pub body_html: String,
    pub can_edit: bool,
    pub updated_at: OffsetDateTime,
}

/// Replaces the kept title and description of `number` with GitHub's accepted edit, clears the submitted
/// title and body Unsent revisions and advances Last seen in one transaction (#1328). A PR's links are
/// recomputed from the new title and description, as a save of its facts does; an Issue's row takes the
/// new title unless the store holds a newer read. Nothing when no title row is kept for `number`.
#[expect(
    clippy::too_many_lines,
    reason = "one accepted edit saved whole: the title row, then the description, links and both revisions in one transaction"
)]
pub(super) fn save_accepted_item_edit(
    connection: &mut Connection,
    (repository, number): (&RepositoryName, u32),
    edit: &AcceptedItemEdit,
    ((title_place, title_revision), (body_place, body_revision), seen_at): (
        (&UnsentPlace, UnsentRevision),
        (&UnsentPlace, UnsentRevision),
        OffsetDateTime,
    ),
) -> rusqlite::Result<bool> {
    let transaction = connection.transaction()?;
    let updated = transaction.execute(
        "UPDATE issue_content SET body = :body, can_edit = :can_edit, body_html = :body_html
         WHERE repository = :repository AND number = :number",
        named_params! {
            ":repository": repository,
            ":number": number,
            ":body": edit.body,
            ":can_edit": edit.can_edit,
            ":body_html": edit.body_html,
        },
    )?;
    if updated == 0 {
        return Ok(false);
    }
    let titled = transaction.execute(
        "UPDATE issues SET title = :title, updated_at = MAX(updated_at, :updated_at)
         WHERE repository = :repository AND number = :number",
        named_params! {
            ":repository": repository,
            ":number": number,
            ":title": edit.title,
            ":updated_at": edit.updated_at.unix_timestamp(),
        },
    )?;
    if titled > 0 {
        unsent::clear_accepted(&transaction, repository, title_place, title_revision)?;
        unsent::clear_accepted(&transaction, repository, body_place, body_revision)?;
        activity::seen_by_write_in(&transaction, repository, number, seen_at)?;
        transaction.commit()?;
        return Ok(true);
    }
    let read_facts = pull_requests::read(
        &transaction,
        repository,
        Items::Numbered(&super::Numbers::of([number])),
    );
    let mut facts = read_facts?.into_iter().next();
    let Some(facts) = facts.as_mut() else {
        return Ok(false);
    };
    facts.title.clone_from(&edit.title);
    facts.updated_at = facts.updated_at.max(edit.updated_at);
    if let Some(off_default) = facts.off_default.as_mut() {
        off_default.description.clone_from(&edit.body);
    }
    transaction
        .execute(
            "UPDATE pull_requests
         SET title = :title, updated_at = MAX(updated_at, :updated_at),
             off_default_description = CASE WHEN off_default_description IS NULL THEN NULL
                 ELSE :body END
         WHERE repository = :repository AND number = :number",
            named_params! {
                ":repository": repository,
                ":number": number,
                ":title": edit.title,
                ":body": edit.body,
                ":updated_at": edit.updated_at.unix_timestamp(),
            },
        )
        .map(drop)?;
    {
        let mut keeper = pr_links::Keeper::new(&transaction, repository)?;
        keeper.rewrite(facts)?;
    }
    unsent::clear_accepted(&transaction, repository, title_place, title_revision)?;
    unsent::clear_accepted(&transaction, repository, body_place, body_revision)?;
    activity::seen_by_write_in(&transaction, repository, number, seen_at)?;
    transaction.commit()?;
    Ok(true)
}

fn save_body(
    connection: &Connection,
    (repository, number): (&RepositoryName, u32),
    (content, read_at): (&IssueContent, Option<OffsetDateTime>),
) -> rusqlite::Result<()> {
    // A read taken before an accepted edit that stamped the facts row keeps the edited description;
    // the row's `updated_at` carries that stamp, so the guard needs no clock of its own.
    let keep_edited = read_at.is_some_and(|at| {
        let held = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM issues WHERE repository = :repository AND number = :number \
             AND updated_at > :read_at)
                 OR EXISTS(SELECT 1 FROM pull_requests WHERE repository = :repository \
             AND number = :number AND updated_at > :read_at)",
            named_params! {
                ":repository": repository,
                ":number": number,
                ":read_at": at.unix_timestamp(),
            },
            |row| row.get::<_, bool>(0),
        );
        held.unwrap_or(false)
    });
    connection
        .execute(
            "INSERT INTO issue_content
                 (repository, number, node_id, body, can_edit, body_html, earlier_comments,
                  earlier_events, opened_at)
             VALUES (:repository, :number, :node_id, :body, :can_edit, :body_html, :earlier_comments,
                     :earlier_events, :opened_at)
             ON CONFLICT (repository, number) DO UPDATE SET
                 node_id = excluded.node_id,
                 body = CASE WHEN :keep_edited THEN issue_content.body ELSE excluded.body END,
                 can_edit = CASE WHEN :keep_edited THEN issue_content.can_edit ELSE excluded.can_edit END,
                 body_html = CASE WHEN :keep_edited THEN issue_content.body_html
                                  ELSE excluded.body_html END,
                 earlier_comments = excluded.earlier_comments,
                 earlier_events = excluded.earlier_events,
                 opened_at = excluded.opened_at",
            named_params! {
                ":repository": repository,
                ":number": number,
                ":node_id": content.id.clone().map(NodeColumn),
                ":body": content.body,
                ":can_edit": content.can_edit,
                ":body_html": content.body_html,
                ":earlier_comments": content.earlier_comments,
                ":earlier_events": content.earlier_events,
                ":opened_at": content.opened_at.map(OffsetDateTime::unix_timestamp),
                ":keep_edited": keep_edited,
            },
        )
        .map(drop)
}

/// Keeps `pending_review_id`, GitHub's ID of the user's Pending review on PR `number`, until the next read
/// replaces it (#402). A saved ID resolves any unresolved start; a read that found no review leaves the
/// unresolved start for the next reply to check (#409).
pub(super) fn save_pending_review_id(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
    pending_review_id: Option<&NodeId>,
) -> rusqlite::Result<()> {
    connection
        .execute(
            "UPDATE issue_content
             SET pending_review_id = :pending_review_id,
                 pending_review_start_unknown = CASE WHEN :pending_review_id IS NULL
                     THEN pending_review_start_unknown ELSE 0 END
             WHERE repository = :repository AND number = :number",
            named_params! {
                ":repository": repository,
                ":number": number,
                ":pending_review_id": pending_review_id.cloned().map(NodeColumn),
            },
        )
        .map(drop)
}

/// Forgets PR `number`'s Pending review ID when it is still `review` (#409).
pub(super) fn clear_pending_review_id(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
    review: &NodeId,
) -> rusqlite::Result<bool> {
    connection
        .execute(
            "UPDATE issue_content
             SET pending_review_id = NULL, pending_review_start_unknown = 0
             WHERE repository = :repository AND number = :number AND pending_review_id = :review",
            named_params! {
                ":repository": repository,
                ":number": number,
                ":review": NodeColumn(review.clone()),
            },
        )
        .map(|updated| updated > 0)
}

/// Whether PR `number` has a review start whose outcome is unknown (#409).
pub(super) fn pending_review_start_unknown(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<bool> {
    let query = "SELECT pending_review_start_unknown FROM issue_content
                 WHERE repository = :repository AND number = :number";
    let asked = named_params! { ":repository": repository, ":number": number };
    let found: Option<bool> = connection
        .query_row(query, asked, |row| row.get(0))
        .optional()?;
    Ok(found.unwrap_or(false))
}

/// Records that a review start on PR `number` had an unknown outcome (#409).
pub(super) fn mark_pending_review_start_unknown(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<()> {
    connection
        .execute(
            "UPDATE issue_content SET pending_review_start_unknown = 1
             WHERE repository = :repository AND number = :number",
            named_params! { ":repository": repository, ":number": number },
        )
        .map(drop)
}

/// Forgets PR `number`'s unresolved review start once a check found no Pending review or the start was
/// known not to have happened (#409).
pub(super) fn clear_pending_review_start_unknown(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<()> {
    connection
        .execute(
            "UPDATE issue_content SET pending_review_start_unknown = 0
             WHERE repository = :repository AND number = :number",
            named_params! { ":repository": repository, ":number": number },
        )
        .map(drop)
}

fn forget_comments(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<()> {
    connection
        .execute(
            "DELETE FROM issue_comments WHERE repository = :repository AND number = :number",
            named_params! { ":repository": repository, ":number": number },
        )
        .map(drop)
}

fn forget_events(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<()> {
    connection
        .execute(
            "DELETE FROM issue_events WHERE repository = :repository AND number = :number",
            named_params! { ":repository": repository, ":number": number },
        )
        .map(drop)
}

fn save_event(
    connection: &Connection,
    repository: &RepositoryName,
    (number, position): (u32, u32),
    event: &IssueEvent,
) -> rusqlite::Result<()> {
    connection
        .execute(
            "INSERT INTO issue_events (repository, number, position, event)
             VALUES (:repository, :number, :position, :event)",
            named_params! {
                ":repository": repository,
                ":number": number,
                ":position": position,
                ":event": EventColumn(event.clone()),
            },
        )
        .map(drop)
}

fn save_comment(
    connection: &Connection,
    repository: &RepositoryName,
    (number, position): (u32, u32),
    IssueComment {
        id,
        comment,
        body,
        node,
    }: &IssueComment,
) -> rusqlite::Result<()> {
    connection
        .execute(
            "INSERT INTO issue_comments
                 (repository, number, position, database_id, author, created_at, body_html, hidden,
                  node_id, body)
             VALUES (:repository, :number, :position, :database_id, :author, :created_at, :body_html,
                     :hidden, :node_id, :body)",
            named_params! {
                ":repository": repository,
                ":number": number,
                ":position": position,
                ":database_id": id,
                ":author": comment.author,
                ":created_at": comment.created_at.unix_timestamp(),
                ":body_html": comment.body_html,
                ":hidden": comment.hidden,
                ":node_id": PostedColumn(node.clone()),
                ":body": body,
            },
        )
        .map(drop)
}

fn comment_in(row: &Row<'_>) -> rusqlite::Result<IssueComment> {
    let UnixTime(created_at) = row.get("created_at")?;
    let PostedColumn(node) = row.get("node_id")?;
    Ok(IssueComment {
        id: row.get("database_id")?,
        comment: Comment {
            author: row.get("author")?,
            created_at,
            body_html: row.get("body_html")?,
            hidden: row.get("hidden")?,
        },
        body: row.get("body")?,
        node,
    })
}

fn event_in(row: &Row<'_>) -> rusqlite::Result<IssueEvent> {
    Ok(row.get::<_, EventColumn>("event")?.0)
}

const SELECT_BODY: &str =
    "SELECT node_id, body, can_edit, body_html, earlier_comments, earlier_events, opened_at, \
     earlier_reviews, head_sha, pending_review_id
     FROM issue_content WHERE repository = :repository AND number = :number";
const SELECT_COMMENTS: &str =
    "SELECT database_id, author, created_at, body_html, hidden, node_id, body FROM issue_comments
     WHERE repository = :repository AND number = :number ORDER BY position";
const SELECT_EVENTS: &str = "SELECT event FROM issue_events
                             WHERE repository = :repository AND number = :number ORDER BY position";

fn body_in(row: &Row<'_>) -> rusqlite::Result<IssueContent> {
    let id: Option<NodeColumn> = row.get("node_id")?;
    let body_html = row.get("body_html")?;
    let earlier_comments = row.get("earlier_comments")?;
    let earlier_events = row.get("earlier_events")?;
    let opened_at: Option<UnixTime> = row.get("opened_at")?;
    Ok(IssueContent {
        id: id.map(|NodeColumn(id)| id),
        body: row.get("body")?,
        can_edit: row.get("can_edit")?,
        body_html,
        comments: Vec::new(),
        earlier_comments,
        events: Vec::new(),
        earlier_events,
        opened_at: opened_at.map(|UnixTime(at)| at),
    })
}

fn read_details(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
    content: &mut IssueContent,
) -> rusqlite::Result<()> {
    let asked = named_params! { ":repository": repository, ":number": number };
    let mut statement = connection.prepare(SELECT_COMMENTS)?;
    content.comments = statement
        .query_map(asked, comment_in)?
        .collect::<rusqlite::Result<_>>()?;
    let mut statement = connection.prepare(SELECT_EVENTS)?;
    content.events = statement
        .query_map(asked, event_in)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(())
}

/// The content kept for item `number`, with the count of older Reviews, the head its thread lines count
/// in, and GitHub's ID of the user's Pending review on it, from the same row (#206, #402). Nothing, until
/// Tsugiki has read it once.
/// One content row with the count of older Reviews, the head its thread lines count in, and GitHub's
/// ID of the user's Pending review on it (#206, #402).
type ContentRow = (IssueContent, u32, Option<CommitSha>, Option<NodeId>);

fn content_in(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<Option<ContentRow>> {
    let asked = named_params! { ":repository": repository, ":number": number };
    let mut statement = connection.prepare(SELECT_BODY)?;
    let mut found = statement.query(asked)?;
    let Some(row) = found.next()? else {
        return Ok(None);
    };
    let earlier_reviews = row.get("earlier_reviews")?;
    let head = row.get("head_sha")?;
    let pending_review_id: Option<NodeColumn> = row.get("pending_review_id")?;
    let mut content = body_in(row)?;
    read_details(connection, repository, number, &mut content)?;
    Ok(Some((
        content,
        earlier_reviews,
        head,
        pending_review_id.map(|NodeColumn(id)| id),
    )))
}

/// The content kept for Issue `number`. Nothing, until Tsugiki has read it once.
pub(super) fn read(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<Option<IssueContent>> {
    Ok(content_in(connection, repository, number)?.map(|(content, _, _, _)| content))
}

/// The content kept for PR `number`, with the count of older Reviews, the head its thread lines count
/// in, and GitHub's ID of the user's Pending review on it, from one read of the row (#206, #402).
pub(super) fn read_for_pull_request(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<Option<ContentRow>> {
    content_in(connection, repository, number)
}

/// GitHub's ID of the user's Pending review on PR `number` of `repository`, from its last read (#402).
/// Nothing, before Tsugiki has read it, or for a read kept from before Tsugiki asked for it.
pub(super) fn pending_review_id(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<Option<NodeId>> {
    let query = "SELECT pending_review_id FROM issue_content
                 WHERE repository = :repository AND number = :number";
    let asked = named_params! { ":repository": repository, ":number": number };
    let found: Option<Option<NodeColumn>> = connection
        .query_row(query, asked, |row| row.get(0))
        .optional()?;
    Ok(found.flatten().map(|NodeColumn(id)| id))
}

/// GitHub's ID of Issue or PR `number` of `repository`, from its last read. Nothing, before Tsugiki has read
/// it, or for a read kept from before Tsugiki asked.
pub(super) fn node_id(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<Option<NodeId>> {
    let query =
        "SELECT node_id FROM issue_content WHERE repository = :repository AND number = :number";
    let asked = named_params! { ":repository": repository, ":number": number };
    let found: Option<Option<NodeColumn>> = connection
        .query_row(query, asked, |row| row.get(0))
        .optional()?;
    Ok(found.flatten().map(|NodeColumn(id)| id))
}

/// The number of the Issue or PR of `repository` whose GitHub node ID is `node`, from its last read.
/// Nothing when no read kept that node (#417).
pub(super) fn number_for_node(
    connection: &Connection,
    repository: &RepositoryName,
    node: &NodeId,
) -> rusqlite::Result<Option<u32>> {
    connection
        .query_row(
            "SELECT number FROM issue_content WHERE repository = :repository AND node_id = :node_id",
            named_params! { ":repository": repository, ":node_id": NodeColumn(node.clone()) },
            |row| row.get(0),
        )
        .optional()
}

/// The number of the item of `repository` whose kept Conversation comment has node ID `comment`.
/// Nothing when no kept comment names it (#1327).
pub(super) fn number_for_posted(
    connection: &Connection,
    repository: &RepositoryName,
    comment: &PostedId,
) -> rusqlite::Result<Option<u32>> {
    connection
        .query_row(
            "SELECT number FROM issue_comments
             WHERE repository = :repository AND node_id = :node_id ORDER BY number LIMIT 1",
            named_params! {
                ":repository": repository,
                ":node_id": PostedColumn(Some(comment.clone())),
            },
            |row| row.get(0),
        )
        .optional()
}

#[cfg(test)]
mod tests;
