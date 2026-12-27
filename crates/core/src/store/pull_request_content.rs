//! The PR view's last read of a PR's Reviews and their thread lines, beside its description and comments in
//! `issue_content`. Each read replaces the last, as there.

use std::collections::BTreeMap;

use rusqlite::{OptionalExtension, Row, Transaction, named_params};
use time::OffsetDateTime;

use super::Connection;
use super::columns::{DraftColumn, Items, NodeColumn, Numbers, PostedColumn, UnixTime};
use super::{activity, issue_content, pull_requests, sync_state, unsent};
use crate::facts::CommitSha;
use crate::facts::issue_content::Comment;
use crate::facts::pull_request_content::{
    AcceptedReviewWrite, DiffHunk, DraftLineCheck, NewThreadStart, Opening, PullRequestContent,
    Review, Side, Subject, Submission, SubmittedReview, ThreadComment, ThreadId, ThreadLine,
    ThreadPermissions, ThreadState, Viewed, ViewedSnapshot,
};
use crate::facts::pull_requests::{
    MergeObservation, NodeId, PrHead, PullRequestFacts, ReviewState, ReviewedCommit,
};
use crate::facts::unsent::{DraftId, UnsentKey, UnsentPlace, UnsentRevision};
use crate::repository::RepositoryName;

/// The Reviews, and a line for each thread one started (#156). A comment hidden on GitHub keeps its reason.
/// A PR read before this has no Reviews until the next read.
pub(super) const SCHEMA: &str = "
    ALTER TABLE issue_comments ADD COLUMN hidden TEXT;
    ALTER TABLE issue_content ADD COLUMN earlier_reviews INTEGER NOT NULL DEFAULT 0;
    CREATE TABLE pr_reviews (
        repository TEXT NOT NULL COLLATE NOCASE,
        number INTEGER NOT NULL,
        position INTEGER NOT NULL,
        author TEXT,
        state TEXT NOT NULL,
        commit_sha TEXT,
        submitted_at INTEGER NOT NULL,
        body_html TEXT NOT NULL,
        hidden TEXT,
        PRIMARY KEY (repository, number, position),
        FOREIGN KEY (repository, number) REFERENCES issue_content (repository, number)
    );
    CREATE TABLE review_threads (
        repository TEXT NOT NULL COLLATE NOCASE,
        number INTEGER NOT NULL,
        review INTEGER NOT NULL,
        position INTEGER NOT NULL,
        path TEXT NOT NULL,
        line INTEGER,
        words TEXT,
        hidden TEXT,
        replies INTEGER NOT NULL,
        resolution TEXT NOT NULL,
        anchor TEXT NOT NULL,
        PRIMARY KEY (repository, number, review, position),
        FOREIGN KEY (repository, number, review) REFERENCES pr_reviews (repository, number, position)
    ) WITHOUT ROWID;
";

/// Each thread's id, its place in the diff and its first 100 comments, which Files shows under the code
/// (#184), and the head their lines count in. A thread with no `side` is on the whole file. A PR read before
/// this has no Reviews until the next read, as the threads it kept can't gain their comments.
pub(super) const THREAD_COMMENTS: &str = "
    ALTER TABLE issue_content ADD COLUMN head_sha TEXT;
    DROP TABLE review_threads;
    DELETE FROM pr_reviews;
    CREATE TABLE review_threads (
        repository TEXT NOT NULL COLLATE NOCASE,
        number INTEGER NOT NULL,
        review INTEGER NOT NULL,
        position INTEGER NOT NULL,
        node_id TEXT NOT NULL,
        path TEXT NOT NULL,
        side TEXT,
        line INTEGER,
        original_line INTEGER,
        words TEXT,
        hidden TEXT,
        replies INTEGER NOT NULL,
        resolution TEXT NOT NULL,
        anchor TEXT NOT NULL,
        PRIMARY KEY (repository, number, review, position),
        FOREIGN KEY (repository, number, review) REFERENCES pr_reviews (repository, number, position)
    ) WITHOUT ROWID;
    CREATE TABLE review_thread_comments (
        repository TEXT NOT NULL COLLATE NOCASE,
        number INTEGER NOT NULL,
        review INTEGER NOT NULL,
        thread INTEGER NOT NULL,
        position INTEGER NOT NULL,
        author TEXT,
        created_at INTEGER NOT NULL,
        body_html TEXT NOT NULL,
        hidden TEXT,
        PRIMARY KEY (repository, number, review, thread, position),
        FOREIGN KEY (repository, number, review, thread)
            REFERENCES review_threads (repository, number, review, position)
    ) WITHOUT ROWID;
";

/// The hunk GitHub stored with each thread, and the user's Pending review (#185): a Review row in state
/// `PENDING`, after the others, holding the threads it started. A draft reply in another thread is a
/// comment there. A PR read before this shows its Outdated threads without their code until the next read.
pub(super) const PENDING_REVIEW: &str = "
    ALTER TABLE review_threads ADD COLUMN diff_hunk TEXT;
    ALTER TABLE review_thread_comments ADD COLUMN submission TEXT NOT NULL DEFAULT 'submitted';
";

/// GitHub's number for each comment, Review and thread comment, which a link names (#473). A conversation
/// read before this has none until the next read.
pub(super) const DATABASE_IDS: &str = "
    ALTER TABLE issue_comments ADD COLUMN database_id INTEGER;
    ALTER TABLE pr_reviews ADD COLUMN database_id INTEGER;
    ALTER TABLE review_thread_comments ADD COLUMN database_id INTEGER;
";

/// GitHub's permission flags for each thread, which resolving or unresolving updates with its resolution
/// (#399). Threads read before this get no action until the next read.
pub(super) const THREAD_PERMISSIONS: &str = "
    ALTER TABLE review_threads ADD COLUMN can_resolve INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE review_threads ADD COLUMN can_unresolve INTEGER NOT NULL DEFAULT 0;
";

/// The Viewed marks of each file of a PR at one head, which GitHub gives (#582). A complete snapshot keeps
/// its head beside the state of each path at that head; a PR read before this has none until the next read.
pub(super) const VIEWED_FILES: &str = "
    CREATE TABLE pr_viewed (
        repository TEXT NOT NULL COLLATE NOCASE,
        number INTEGER NOT NULL,
        head_sha TEXT NOT NULL,
        PRIMARY KEY (repository, number),
        FOREIGN KEY (repository, number) REFERENCES issue_content (repository, number)
    ) WITHOUT ROWID;
    CREATE TABLE pr_viewed_files (
        repository TEXT NOT NULL COLLATE NOCASE,
        number INTEGER NOT NULL,
        path TEXT NOT NULL,
        state TEXT NOT NULL,
        PRIMARY KEY (repository, number, path),
        FOREIGN KEY (repository, number) REFERENCES pr_viewed (repository, number)
    ) WITHOUT ROWID;
";

/// The result of checking a new draft's line after the PR head moved while GitHub placed it (#401).
pub(super) const LINE_CHECK: &str = "
    ALTER TABLE review_threads ADD COLUMN line_check TEXT;
";

/// The first words of each review thread comment, for the rail's list of drafts (#413).
pub(super) const COMMENT_WORDS: &str = "
    ALTER TABLE review_thread_comments ADD COLUMN words TEXT NOT NULL DEFAULT '';
";

/// The first line of a review thread's range, and its side, which a ranged thread names (#407). A thread
/// read before this reads as one on a single line until the next read.
pub(super) const THREAD_RANGE: &str = "
    ALTER TABLE review_threads ADD COLUMN start_line INTEGER;
    ALTER TABLE review_threads ADD COLUMN start_side TEXT;
";

/// GitHub's node ID and raw Markdown of each review thread comment, which edit opens and names it by
/// (#417). A draft read before this has neither until the next read.
pub(super) const DRAFT_COMMENT: &str = "
    ALTER TABLE review_thread_comments ADD COLUMN node_id TEXT;
    ALTER TABLE review_thread_comments ADD COLUMN body TEXT NOT NULL DEFAULT '';
";

/// GitHub's node ID of each submitted review thread comment, which an edit names it by (#1327). A
/// comment read before this has none until the next read; drafts keep their ID in `node_id`.
pub(super) const POSTED_COMMENT: &str = "
    ALTER TABLE review_thread_comments ADD COLUMN posted_id TEXT;
";

/// Replaces PR `number`'s Viewed snapshot with `snapshot` in one transaction, and clears the read-ahead
/// this snapshot finishes. Leaves the last snapshot as it was if the transaction fails.
pub(super) fn save_viewed(
    connection: &mut Connection,
    repository: &RepositoryName,
    number: u32,
    snapshot: &ViewedSnapshot,
) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    let asked = named_params! { ":repository": repository, ":number": number };
    transaction
        .execute(
            "DELETE FROM pr_viewed_files WHERE repository = :repository AND number = :number",
            asked,
        )
        .map(drop)?;
    transaction
        .execute(
            "DELETE FROM pr_viewed WHERE repository = :repository AND number = :number",
            asked,
        )
        .map(drop)?;
    transaction
        .execute(
            "INSERT INTO pr_viewed (repository, number, head_sha)
             VALUES (:repository, :number, :head_sha)",
            named_params! {
                ":repository": repository,
                ":number": number,
                ":head_sha": snapshot.head,
            },
        )
        .map(drop)?;
    for (path, state) in &snapshot.files {
        transaction
            .execute(
                "INSERT INTO pr_viewed_files (repository, number, path, state)
                 VALUES (:repository, :number, :path, :state)",
                named_params! {
                    ":repository": repository,
                    ":number": number,
                    ":path": path,
                    ":state": *state,
                },
            )
            .map(drop)?;
    }
    sync_state::forget_read_ahead_of(&transaction, repository, number)?;
    transaction.commit()
}

/// The Viewed snapshot kept for PR `number`, once Tsugiki has fetched every page of it. Nothing, for a PR
/// whose snapshot isn't there yet.
pub(super) fn read_viewed(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<Option<ViewedSnapshot>> {
    let asked = named_params! { ":repository": repository, ":number": number };
    let head: Option<CommitSha> = connection
        .query_row(
            "SELECT head_sha FROM pr_viewed WHERE repository = :repository AND number = :number",
            asked,
            |row| row.get("head_sha"),
        )
        .optional()?;
    let Some(head) = head else {
        return Ok(None);
    };
    let select = "SELECT path, state FROM pr_viewed_files \
                  WHERE repository = :repository AND number = :number ORDER BY path";
    let mut statement = connection.prepare(select)?;
    let mut files = BTreeMap::new();
    for read in statement.query_map(asked, viewed_file_in)? {
        let (path, state) = read?;
        let _ = files.insert(path, state);
    }
    Ok(Some(ViewedSnapshot { head, files }))
}

fn viewed_file_in(row: &Row<'_>) -> rusqlite::Result<(String, Viewed)> {
    Ok((row.get("path")?, row.get("state")?))
}

/// Replaces what's kept of PR `number` with `content`, read when GitHub's `updatedAt` for it was
/// `updated_at`, and applies its mergeability observation `merge`, in one transaction.
pub(super) fn save(
    connection: &mut Connection,
    repository: &RepositoryName,
    number: u32,
    (content, updated_at, merge): (&PullRequestContent, OffsetDateTime, &MergeObservation),
) -> rusqlite::Result<ConversationSaved> {
    let transaction = connection.transaction()?;
    let reviewed_before = reviewed_commit(&transaction, repository, number)?;
    issue_content::save_in(&transaction, repository, number, &content.conversation)?;
    let pending_review_id = content.pending_review_id.as_ref();
    issue_content::save_pending_review_id(&transaction, repository, number, pending_review_id)?;
    save_reviews_in(&transaction, repository, number, content)?;
    let kept = match &content.head {
        Some(commit) => head_kept(&transaction, repository, number, (commit, updated_at))?,
        None => HeadKept::Unnamed,
    };
    let update = pull_requests::MergeUpdate {
        observed_at: Some(updated_at),
        merge,
        previous_updated_at: None,
    };
    let _ = pull_requests::keep_mergeability(&transaction, repository, number, update)?;
    // A refresh that owed this read, and stops before it finishes, leaves the next one less to read.
    sync_state::forget_read_ahead_of(&transaction, repository, number)?;
    let reviewed_moved = reviewed_commit(&transaction, repository, number)? != reviewed_before;
    transaction.commit()?;
    Ok(ConversationSaved {
        head: kept,
        reviewed_moved,
    })
}

/// Replaces PR `number`'s Reviews, threads and pending threads with `content`'s in `transaction`.
#[expect(
    clippy::too_many_lines,
    reason = "deleting the old Reviews, saving each new one in position, and saving the Pending review's threads are one replacement"
)]
fn save_reviews_in(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
    number: u32,
    content: &PullRequestContent,
) -> rusqlite::Result<()> {
    let asked = named_params! { ":repository": repository, ":number": number };
    let mut checks = read_line_checks(transaction, repository, number)?;
    transaction.execute(
        "DELETE FROM review_thread_comments WHERE repository = :repository AND number = :number",
        asked,
    ).map(drop)?;
    transaction
        .execute(
            "DELETE FROM review_threads WHERE repository = :repository AND number = :number",
            asked,
        )
        .map(drop)?;
    transaction
        .execute(
            "DELETE FROM pr_reviews WHERE repository = :repository AND number = :number",
            asked,
        )
        .map(drop)?;
    transaction
        .execute(
            "UPDATE issue_content SET earlier_reviews = :earlier, head_sha = :head
             WHERE repository = :repository AND number = :number",
            named_params! {
                ":repository": repository,
                ":number": number,
                ":earlier": content.earlier_reviews,
                ":head": content.head,
            },
        )
        .map(drop)?;
    let mut position = 0_u32;
    for review in &content.reviews {
        let saved = save_review(
            transaction,
            (repository, &mut checks),
            (number, position),
            review,
        );
        saved.map(drop)?;
        position += 1;
    }
    if !content.pending.is_empty() {
        transaction.execute(
            "INSERT INTO pr_reviews (repository, number, position, state, submitted_at, body_html)
             VALUES (:repository, :number, :position, :state, 0, '')",
            named_params! {
                ":repository": repository,
                ":number": number,
                ":position": position,
                ":state": ReviewState::Pending,
            },
        ).map(drop)?;
        let pending = (number, position);
        save_threads(
            transaction,
            (repository, &mut checks),
            pending,
            &content.pending,
        )?;
    }
    Ok(())
}

/// The line check of each thread of PR `number` that has one, by its node ID, before a save replaces them.
fn read_line_checks(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<BTreeMap<String, DraftLineCheck>> {
    let asked = named_params! { ":repository": repository, ":number": number };
    let prepared = transaction.prepare(
        "SELECT node_id, line_check FROM review_threads
         WHERE repository = :repository AND number = :number AND line_check IS NOT NULL",
    );
    let mut statement = prepared?;
    let checks = statement.query_map(asked, line_check_in)?;
    checks.collect()
}

fn line_check_in(row: &Row<'_>) -> rusqlite::Result<(String, DraftLineCheck)> {
    let node_id = row.get("node_id")?;
    let line_check = row.get("line_check")?;
    Ok((node_id, line_check))
}

/// The outcome of saving GitHub's accepted review thread write in the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ReviewWriteSaved {
    Saved(ConversationSaved),
    NoContent,
    NoThread,
    /// The store no longer holds the draft the edit changed (#417).
    NoDraft,
    /// The store holds a newer read of the PR than the Comment now answer's facts (#419). Nothing
    /// commits, so the Sending record stays for the read-back.
    StaleFacts,
}

/// Places `thread` in the submitted Reviews of `content`: replacing a thread with its identity, or starting
/// the Review `state` names when the cached Conversation has no Review for it.
fn place_submitted_thread(
    content: &mut PullRequestContent,
    thread: ThreadLine,
    (state, head, submitted_at): (ReviewState, &CommitSha, OffsetDateTime),
) {
    if let Some(kept) = content
        .reviews
        .iter_mut()
        .flat_map(|review| &mut review.threads)
        .find(|kept| kept.id == thread.id)
    {
        *kept = thread;
        return;
    }
    let first = thread.comments.first();
    content.reviews.push(Review {
        id: None,
        author: first.and_then(|comment| comment.comment.author.clone()),
        state,
        commit: Some(head.clone()),
        submitted_at,
        body_html: String::new(),
        hidden: None,
        threads: vec![thread],
    });
    content.reviews.sort_by_key(|review| review.submitted_at);
}

/// Places the threads `threads` the user's Pending review started under one new Review in `state`
/// (#402), as GitHub shows the submitted review. A bare Submit creates it too, with no threads: the
/// reviewed commit and the submitted state stand until the queued read lands, and they must not go
/// stale if that read fails.
fn place_submitted_review(
    content: &mut PullRequestContent,
    threads: Vec<ThreadLine>,
    submitted: &SubmittedReview,
    head: Option<&CommitSha>,
) {
    // A Review that only replied on existing threads hasn't a thread of its own in the Conversation,
    // and GitHub still shows it as the user's latest Review. `submission_of` moved those replies onto
    // the existing threads; the Review stands on its own here, under the author GitHub confirmed for
    // it (#402) — never one guessed from a thread it merely touched, which may be a colleague's.
    let author = submitted.author.clone();
    content.reviews.push(Review {
        id: submitted.database_id,
        author,
        state: submitted.state,
        commit: head.cloned(),
        submitted_at: submitted.submitted_at,
        body_html: String::new(),
        hidden: None,
        threads,
    });
    content.reviews.sort_by_key(|review| review.submitted_at);
}

/// Applies GitHub's accepted reply `comment` to `thread`, replacing the cached comment with its GitHub
/// identity or keeping the first 100 cached comments and counting a submitted reply once.
fn apply_reply(thread: &mut ThreadLine, comment: &ThreadComment) {
    let existing = comment.id.and_then(|id| {
        thread
            .comments
            .iter_mut()
            .enumerate()
            .find(|(_, kept)| kept.id == Some(id))
    });
    if let Some((index, existing)) = existing {
        let before = existing.submission;
        *existing = comment.clone();
        if index == 0 {
            thread.opening_comment = Some(comment.clone());
        }
        if index > 0 {
            match (before, comment.submission) {
                (Submission::Pending, Submission::Submitted) => {
                    thread.replies = thread.replies.saturating_add(1);
                }
                (Submission::Submitted, Submission::Pending) => {
                    thread.replies = thread.replies.saturating_sub(1);
                }
                _ => {}
            }
        }
    } else {
        if thread.comments.is_empty() {
            thread.opening_comment = Some(comment.clone());
        }
        if thread.comments.len() < 100 {
            thread.comments.push(comment.clone());
        }
        if comment.submission == Submission::Submitted {
            thread.replies = thread.replies.saturating_add(1);
        }
    }
}

/// Marks a cached Pending review's comments as submitted, counting the replies among them once.
fn submission_of(thread: &mut ThreadLine) {
    let mut revealed = 0_u32;
    for (index, comment) in thread.comments.iter_mut().enumerate() {
        if comment.submission == Submission::Pending {
            comment.submission = Submission::Submitted;
            if index > 0 {
                revealed = revealed.saturating_add(1);
            }
        }
    }
    thread.replies = thread.replies.saturating_add(revealed);
}

/// The outcome of saving a confirmed Submit in the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SubmittedSaved {
    Saved(ConversationSaved),
    NoContent,
    /// The store holds a newer read of the PR than the Submit's facts, so saving them would keep the
    /// stale review facts while clearing the summary (#402). Nothing commits.
    StaleFacts,
}

/// Commits a confirmed Submit of the user's Pending review (#402): the PR's facts as GitHub's answer gave
/// them, the cached pending threads now submitted under a Review in the submitted state, the cleared
/// Submit summary revision and Sending record, and Last seen advanced to `seen_at`, in one transaction.
/// The queued read of the PR's Conversation brings any draft GitHub added meanwhile and the Review's
/// summary body.
pub(super) fn save_submitted(
    connection: &mut Connection,
    (repository, number): (&RepositoryName, u32),
    submitted: &SubmittedReview,
    (place, revision, seen_at): (&UnsentPlace, Option<UnsentRevision>, OffsetDateTime),
) -> rusqlite::Result<SubmittedSaved> {
    let transaction = connection.transaction()?;
    let Some(mut content) = read(&transaction, repository, number)? else {
        return Ok(SubmittedSaved::NoContent);
    };
    // A newer synced read wins over a lagging answer's facts, as everywhere (`save_in` keeps it). Refuse
    // the whole save then, rather than moving the threads and clearing the summary while the review
    // facts stay stale: the Sending record stays, and the next read settles it.
    let asked = Numbers::of(std::iter::once(number));
    let stored = pull_requests::read(&transaction, repository, Items::Numbered(&asked))?;
    if stored
        .first()
        .is_some_and(|held| held.updated_at > submitted.facts.updated_at)
    {
        return Ok(SubmittedSaved::StaleFacts);
    }
    let facts: &[PullRequestFacts] = std::slice::from_ref(&submitted.facts);
    let events = std::slice::from_ref(&submitted.activity);
    let saving = (facts, pull_requests::FirstSave::Loaded);
    pull_requests::save_in(&transaction, repository, saving, events)?;
    let reviewed_before = reviewed_commit(&transaction, repository, number)?;
    // The head the submitted Review covered: the PR facts' head, or the cached Conversation's. A
    // Conversation naming none keeps none, as `save` does.
    let head = submitted
        .facts
        .head
        .clone()
        .or_else(|| content.head.clone());
    // Only the drafts of the Pending review this Submit confirms go out with it (#402). A refresh
    // may since have cached a replacement Pending review B, whose drafts are still unpublished:
    // recovering A must not mark B's comments submitted, nor clear B's ID, nor place A's threads
    // over them. B's drafts stand until their own Submit or the queued read settles them.
    let confirmed = content.pending_review_id.as_ref() == Some(&submitted.id);
    let mut threads = Vec::new();
    if confirmed {
        for thread in &mut content.pending {
            submission_of(thread);
            thread.action = thread.permissions.action(thread.resolution);
        }
        // Pending replies the confirmed review holds on existing threads go out with it too
        // (#402): a reply Tsugiki saved under its Pending review lands in a thread
        // `content.reviews` already keeps, so marking it submitted is enough; the reply counts
        // stay true because `submission_of` adds each revealed reply once.
        for review in &mut content.reviews {
            for thread in &mut review.threads {
                submission_of(thread);
                thread.action = thread.permissions.action(thread.resolution);
            }
        }
        threads = std::mem::take(&mut content.pending);
        content.pending_review_id = None;
    }
    place_submitted_review(&mut content, threads, submitted, head.as_ref());
    let kept = match &head {
        Some(head) => {
            let updated_at = submitted.facts.updated_at;
            head_kept(&transaction, repository, number, (head, updated_at))?
        }
        None => HeadKept::Unnamed,
    };
    let reviewed_moved = reviewed_commit(&transaction, repository, number)? != reviewed_before;
    save_reviews_in(&transaction, repository, number, &content)?;
    let kept_id = content.pending_review_id.as_ref();
    issue_content::save_pending_review_id(&transaction, repository, number, kept_id)?;
    if let Some(revision) = revision {
        unsent::clear_accepted(&transaction, repository, place, revision)?;
    }
    activity::seen_by_write_in(&transaction, repository, number, seen_at)?;
    transaction.commit()?;
    Ok(SubmittedSaved::Saved(ConversationSaved {
        head: kept,
        reviewed_moved,
    }))
}

fn clear_pending(content: &mut PullRequestContent) {
    content.pending.clear();
    for held in &mut content.reviews {
        for thread in &mut held.threads {
            thread
                .comments
                .retain(|comment| comment.submission != Submission::Pending);
        }
    }
    content.pending_review_id = None;
}

/// Removes the exact comment and its check together. A replacement Pending review stays open.
pub(super) fn save_deleted_draft(
    connection: &mut Connection,
    (repository, number): (&RepositoryName, u32),
    (draft, ended_review): (DraftId, Option<&NodeId>),
    seen_at: OffsetDateTime,
) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    if let Some(mut content) = read(&transaction, repository, number)? {
        for threads in std::iter::once(&mut content.pending)
            .chain(content.reviews.iter_mut().map(|one| &mut one.threads))
        {
            threads.retain_mut(|thread| {
                let Some(at) = thread
                    .comments
                    .iter()
                    .position(|one| one.draft.as_ref() == Some(&draft))
                else {
                    return true;
                };
                if at == 0 {
                    return false;
                }
                drop(thread.comments.remove(at));
                thread.replies = thread.replies.saturating_sub(1);
                true
            });
        }
        if ended_review.is_some() && content.pending_review_id.as_ref() == ended_review {
            clear_pending(&mut content);
            issue_content::save_pending_review_id(&transaction, repository, number, None)?;
        }
        save_reviews_in(&transaction, repository, number, &content)?;
    }
    let key = UnsentKey {
        repository: repository.clone(),
        place: UnsentPlace::DraftDelete { number, draft },
    };
    unsent::clear_sending(&transaction, &key, UnsentRevision::new(0))?;
    activity::seen_by_write_in(&transaction, repository, number, seen_at)?;
    transaction.commit()
}

/// Commits a confirmed discard of the user's Pending review `review` (#416): when the cached Conversation
/// still holds that review, its drafts leave the Store and its kept ID clears, in one transaction. A
/// replacement Pending review a newer read cached stays open. Advances Last seen to `seen_at` while clearing
/// Marked unseen either way. Gives whether the PR's Conversation is kept.
pub(super) fn save_discarded(
    connection: &mut Connection,
    (repository, number): (&RepositoryName, u32),
    review: &NodeId,
    seen_at: OffsetDateTime,
) -> rusqlite::Result<bool> {
    let transaction = connection.transaction()?;
    let Some(mut content) = read(&transaction, repository, number)? else {
        return Ok(false);
    };
    if content.pending_review_id.as_ref() == Some(review) {
        clear_pending(&mut content);
        save_reviews_in(&transaction, repository, number, &content)?;
        issue_content::save_pending_review_id(&transaction, repository, number, None)?;
    }
    activity::seen_by_write_in(&transaction, repository, number, seen_at)?;
    transaction.commit()?;
    Ok(true)
}

/// Commits GitHub's accepted review thread write, clears the matching Unsent text revision and advances Last
/// seen to `seen_at` in one transaction (#400). A thread or comment already kept under its GitHub identity
/// is replaced, not added twice.
#[expect(
    clippy::too_many_lines,
    reason = "each accepted write kind folds into the kept content, then the head, pending ID and seen time settle in one transaction"
)]
#[expect(
    clippy::cognitive_complexity,
    reason = "the facts save, the fold-in per write kind, and the head, pending ID and seen-time settlement are one transaction"
)]
pub(super) fn save_accepted_review(
    connection: &mut Connection,
    (repository, number): (&RepositoryName, u32),
    accepted: &AcceptedReviewWrite,
    (place, revision, seen_at): (&UnsentPlace, UnsentRevision, OffsetDateTime),
) -> rusqlite::Result<ReviewWriteSaved> {
    let transaction = connection.transaction()?;
    let Some(mut content) = read(&transaction, repository, number)? else {
        return Ok(ReviewWriteSaved::NoContent);
    };
    let reviewed_before = reviewed_commit(&transaction, repository, number)?;
    let head = match accepted {
        AcceptedReviewWrite::NewThread { head, .. } | AcceptedReviewWrite::Reply { head, .. } => {
            Some(head.clone())
        }
        AcceptedReviewWrite::Commented { submitted, .. } => submitted.facts.head.clone(),
        AcceptedReviewWrite::Edit { .. } | AcceptedReviewWrite::SubmittedEdit { .. } => None,
    };
    if let Some(head) = &head {
        content.head = Some(head.clone());
    }
    // A Comment now send carries its Review's PR facts (#419). Save them as a Submit's does, refusing
    // the whole save when the store holds a newer read, so the facts and the thread settle together or
    // not at all: the Sending record stays, and the next read settles it.
    let commented = match accepted {
        AcceptedReviewWrite::Commented { submitted, .. } => Some(submitted),
        AcceptedReviewWrite::NewThread { .. }
        | AcceptedReviewWrite::Reply { .. }
        | AcceptedReviewWrite::Edit { .. }
        | AcceptedReviewWrite::SubmittedEdit { .. } => None,
    };
    if let Some(submitted) = commented {
        let asked = Numbers::of(std::iter::once(number));
        let stored = pull_requests::read(&transaction, repository, Items::Numbered(&asked))?;
        if stored
            .first()
            .is_some_and(|held| held.updated_at > submitted.facts.updated_at)
        {
            return Ok(ReviewWriteSaved::StaleFacts);
        }
        let facts: &[PullRequestFacts] = std::slice::from_ref(&submitted.facts);
        let events = std::slice::from_ref(&submitted.activity);
        let saving = (facts, pull_requests::FirstSave::Loaded);
        pull_requests::save_in(&transaction, repository, saving, events)?;
    }
    let submitted_at = match accepted {
        AcceptedReviewWrite::NewThread { thread, .. } => thread
            .comments
            .first()
            .map_or(seen_at, |comment| comment.comment.created_at),
        AcceptedReviewWrite::Reply { comment, .. }
        | AcceptedReviewWrite::Edit { comment, .. }
        | AcceptedReviewWrite::SubmittedEdit { comment, .. } => comment.comment.created_at,
        AcceptedReviewWrite::Commented { submitted, .. } => submitted.submitted_at,
    };
    match accepted {
        AcceptedReviewWrite::NewThread {
            thread,
            review,
            head,
            ..
        } => {
            if review.state == ReviewState::Pending {
                for kept in &mut content.reviews {
                    kept.threads.retain(|kept| kept.id != thread.id);
                }
                let mut thread = thread.clone();
                thread.action = thread.permissions.pending_action(thread.resolution);
                if let Some(kept) = content.pending.iter_mut().find(|kept| kept.id == thread.id) {
                    *kept = thread;
                } else {
                    content.pending.push(thread);
                }
            } else {
                content.pending.retain(|kept| kept.id != thread.id);
                place_submitted_thread(
                    &mut content,
                    thread.clone(),
                    (review.state, head, submitted_at),
                );
            }
        }
        AcceptedReviewWrite::Reply {
            thread: target,
            comment,
            review,
            head,
        } => {
            let in_reviews = content
                .reviews
                .iter_mut()
                .flat_map(|review| &mut review.threads)
                .find(|thread| &thread.id == target);
            if let Some(thread) = in_reviews {
                apply_reply(thread, comment);
            } else if review.state == ReviewState::Pending {
                let Some(thread) = content
                    .pending
                    .iter_mut()
                    .find(|thread| &thread.id == target)
                else {
                    return Ok(ReviewWriteSaved::NoThread);
                };
                apply_reply(thread, comment);
            } else {
                let Some(mut moved) = content
                    .pending
                    .iter()
                    .find(|thread| &thread.id == target)
                    .cloned()
                else {
                    return Ok(ReviewWriteSaved::NoThread);
                };
                apply_reply(&mut moved, comment);
                submission_of(&mut moved);
                moved.action = moved.permissions.action(moved.resolution);
                content.pending.retain(|kept| &kept.id != target);
                place_submitted_thread(&mut content, moved, (review.state, head, submitted_at));
            }
        }
        AcceptedReviewWrite::Edit { comment, .. } => {
            let found = content
                .pending
                .iter_mut()
                .chain(
                    content
                        .reviews
                        .iter_mut()
                        .flat_map(|review| &mut review.threads),
                )
                .any(|thread| {
                    let Some((position, kept)) = thread
                        .comments
                        .iter_mut()
                        .enumerate()
                        .find(|(_, one)| one.draft.is_some() && one.draft == comment.draft)
                    else {
                        return false;
                    };
                    *kept = comment.clone();
                    if position == 0 {
                        thread.opening = match comment.comment.hidden {
                            Some(reason) => Opening::Hidden { reason },
                            None => Opening::Words {
                                words: comment.words.clone(),
                            },
                        };
                        thread.opening_comment = Some(comment.clone());
                    }
                    true
                });
            if !found {
                return Ok(ReviewWriteSaved::NoDraft);
            }
        }
        AcceptedReviewWrite::SubmittedEdit { comment } => {
            let found = content
                .pending
                .iter_mut()
                .chain(
                    content
                        .reviews
                        .iter_mut()
                        .flat_map(|review| &mut review.threads),
                )
                .any(|thread| {
                    let Some((position, kept)) = thread
                        .comments
                        .iter_mut()
                        .enumerate()
                        .find(|(_, one)| one.posted.is_some() && one.posted == comment.posted)
                    else {
                        return false;
                    };
                    *kept = comment.clone();
                    if position == 0 {
                        thread.opening = match comment.comment.hidden {
                            Some(reason) => Opening::Hidden { reason },
                            None => Opening::Words {
                                words: comment.words.clone(),
                            },
                        };
                        thread.opening_comment = Some(comment.clone());
                    }
                    true
                });
            if !found {
                return Ok(ReviewWriteSaved::NoThread);
            }
        }
        AcceptedReviewWrite::Commented { thread, submitted } => {
            // The mutation's answer names no thread node, so a confirmed thread stands under its
            // Review keyed by its comment until the queued read brings the thread's own ID; a
            // read-back thread carries the real ID and dedupes by it (#419).
            for kept in &mut content.reviews {
                kept.threads.retain(|one| one.id != thread.id);
            }
            content.pending.retain(|one| one.id != thread.id);
            let head = submitted
                .facts
                .head
                .clone()
                .or_else(|| content.head.clone());
            place_submitted_review(&mut content, vec![thread.clone()], submitted, head.as_ref());
            if content.pending_review_id.as_ref() == Some(&submitted.id) {
                content.pending_review_id = None;
            }
        }
    }
    let review = match accepted {
        AcceptedReviewWrite::NewThread { review, .. }
        | AcceptedReviewWrite::Reply { review, .. }
        | AcceptedReviewWrite::Edit { review, .. } => Some(review),
        AcceptedReviewWrite::SubmittedEdit { .. } | AcceptedReviewWrite::Commented { .. } => None,
    };
    if let Some(review) = review {
        if review.state == ReviewState::Pending {
            content.pending_review_id = Some(review.id.clone());
        } else if content.pending_review_id.as_ref() == Some(&review.id) {
            content.pending_review_id = None;
        }
    }
    let kept = match &head {
        Some(head) => head_kept(&transaction, repository, number, (head, submitted_at))?,
        None => HeadKept::Unnamed,
    };
    let reviewed_moved = reviewed_commit(&transaction, repository, number)? != reviewed_before;
    save_reviews_in(&transaction, repository, number, &content)?;
    let pending_id = content.pending_review_id.as_ref();
    issue_content::save_pending_review_id(&transaction, repository, number, pending_id)?;
    unsent::clear_accepted(&transaction, repository, place, revision)?;
    activity::seen_by_write_in(&transaction, repository, number, seen_at)?;
    transaction.commit()?;
    Ok(ReviewWriteSaved::Saved(ConversationSaved {
        head: kept,
        reviewed_moved,
    }))
}

/// What saving a PR's Conversation changed beside it: the head in the PR's facts, and whether the commit the
/// user's latest Review of the PR covered moved, which the Mirror keeps for the Stale review check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationSaved {
    pub head: HeadKept,
    pub reviewed_moved: bool,
}

/// What saving a PR's Conversation did to the head in the PR's facts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeadKept {
    /// The Conversation names no head.
    Unnamed,
    /// The facts hold no PR of that number, so nothing there keeps the head.
    NoFacts,
    /// The facts keep the head they held: a read as new as the Conversation's or newer named it, or it is
    /// the head the Conversation names. The Files tab asks for it.
    Had(PrHead),
    /// The facts held no head or an older read's, and keep the one the Conversation names.
    Moved(PrHead),
}

/// The commit the user's latest Review of PR `number` covered, as `reviewed_commits` says.
fn reviewed_commit(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<Option<CommitSha>> {
    let reviewed = reviewed_commits(transaction, repository)?;
    Ok((reviewed.into_iter())
        .find(|reviewed| reviewed.number == number)
        .map(|reviewed| reviewed.commit))
}

/// Keeps `commit`, the head a Conversation read at GitHub's `updatedAt` `updated_at` names, in the PR's
/// facts if that read is the newer, as `pull_requests::keep_head` decides. A PR stored before Tsugiki kept
/// heads has none, and the sync reads it again only once it changes, so it takes the Conversation's whatever
/// its age (#782).
fn head_kept(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
    number: u32,
    (commit, updated_at): (&CommitSha, OffsetDateTime),
) -> rusqlite::Result<HeadKept> {
    let before = stored_head(transaction, repository, number)?;
    pull_requests::keep_head(transaction, repository, number, (commit, updated_at))?;
    // `keep_head` leaves no PR it finds without a head.
    let Some((Some(commit), target_branch)) = stored_head(transaction, repository, number)? else {
        return Ok(HeadKept::NoFacts);
    };
    let moved = before.and_then(|(head, _)| head).as_ref() != Some(&commit);
    let head = PrHead {
        number,
        commit,
        target_branch,
    };
    Ok(if moved {
        HeadKept::Moved(head)
    } else {
        HeadKept::Had(head)
    })
}

/// PR `number`'s head and Target branch as the store keeps them, if it holds the PR.
fn stored_head(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<Option<(Option<CommitSha>, String)>> {
    transaction
        .query_row(
            "SELECT head, target_branch FROM pull_requests
             WHERE repository = :repository AND number = :number",
            named_params! { ":repository": repository, ":number": number },
            |row| Ok((row.get("head")?, row.get("target_branch")?)),
        )
        .optional()
}

fn save_review(
    transaction: &Transaction<'_>,
    (repository, checks): (&RepositoryName, &mut BTreeMap<String, DraftLineCheck>),
    (number, position): (u32, u32),
    review: &Review,
) -> rusqlite::Result<()> {
    transaction.execute(
        "INSERT INTO pr_reviews (repository, number, position, database_id, author, state, commit_sha,
                                 submitted_at, body_html, hidden)
         VALUES (:repository, :number, :position, :database_id, :author, :state, :commit, :submitted_at,
                 :body_html, :hidden)",
        named_params! {
            ":repository": repository,
            ":number": number,
            ":position": position,
            ":database_id": review.id,
            ":author": review.author,
            ":state": review.state,
            ":commit": review.commit,
            ":submitted_at": review.submitted_at.unix_timestamp(),
            ":body_html": review.body_html,
            ":hidden": review.hidden,
        },
    ).map(drop)?;
    save_threads(
        transaction,
        (repository, &mut *checks),
        (number, position),
        &review.threads,
    )
}

/// Keeps `threads`, which Review `review` started.
fn save_threads(
    transaction: &Transaction<'_>,
    (repository, checks): (&RepositoryName, &mut BTreeMap<String, DraftLineCheck>),
    (number, review): (u32, u32),
    threads: &[ThreadLine],
) -> rusqlite::Result<()> {
    for (at, thread) in (0_u32..).zip(threads) {
        save_thread(
            transaction,
            (repository, &mut *checks),
            (number, review, at),
            thread,
        )?;
    }
    Ok(())
}

#[expect(
    clippy::too_many_lines,
    reason = "the thread row and its comment rows are one save, column list and parameters side by side"
)]
fn save_thread(
    transaction: &Transaction<'_>,
    (repository, checks): (&RepositoryName, &mut BTreeMap<String, DraftLineCheck>),
    (number, review, position): (u32, u32, u32),
    thread: &ThreadLine,
) -> rusqlite::Result<()> {
    let line_check = thread
        .line_check
        .or_else(|| checks.remove(thread.id.as_str()));
    let (words, hidden) = match &thread.opening {
        Opening::Words { words } => (Some(words), None),
        Opening::Hidden { reason } => (None, Some(reason)),
    };
    let (side, line, original, start_line, start_side) = match thread.subject {
        Subject::File => (None, None, None, None, None),
        Subject::Line {
            side,
            line,
            original,
            start,
        } => (
            Some(side),
            line,
            original,
            start.map(|start| start.line),
            start.map(|start| start.side),
        ),
    };
    transaction.execute(
        "INSERT INTO review_threads (repository, number, review, position, node_id, path, side, line,
                                     original_line, start_line, start_side, words, hidden, replies,
                                     resolution, anchor, diff_hunk, can_resolve, can_unresolve, line_check)
         VALUES (:repository, :number, :review, :position, :node_id, :path, :side, :line, :original,
                 :start_line, :start_side, :words, :hidden, :replies, :resolution, :anchor, :diff_hunk,
                 :can_resolve, :can_unresolve, :line_check)",
        named_params! {
            ":repository": repository,
            ":number": number,
            ":review": review,
            ":position": position,
            ":node_id": thread.id.as_str(),
            ":path": thread.path,
            ":side": side,
            ":line": line,
            ":original": original,
            ":start_line": start_line,
            ":start_side": start_side,
            ":words": words,
            ":hidden": hidden,
            ":replies": thread.replies,
            ":resolution": thread.resolution,
            ":anchor": thread.anchor,
            ":diff_hunk": thread.hunk.as_ref().map(DiffHunk::as_str),
            ":can_resolve": thread.permissions.can_resolve,
            ":can_unresolve": thread.permissions.can_unresolve,
            ":line_check": line_check,
        },
    ).map(drop)?;
    for (
        at,
        ThreadComment {
            id,
            comment,
            submission,
            body,
            draft,
            posted,
            words,
        },
    ) in (0_u32..).zip(&thread.comments)
    {
        let draft = DraftColumn(draft.clone());
        transaction.execute(
            "INSERT INTO review_thread_comments (repository, number, review, thread, position, database_id,
                                                 node_id, posted_id, author, created_at, body_html, hidden,
                                                 submission, body, words)
             VALUES (:repository, :number, :review, :thread, :position, :database_id, :node_id, :posted_id,
                     :author, :created_at, :body_html, :hidden, :submission, :body, :words)",
            named_params! {
                ":repository": repository,
                ":number": number,
                ":review": review,
                ":thread": position,
                ":position": at,
                ":database_id": id,
                ":node_id": draft,
                ":posted_id": PostedColumn(posted.clone()),
                ":author": comment.author,
                ":created_at": comment.created_at.unix_timestamp(),
                ":body_html": comment.body_html,
                ":hidden": comment.hidden,
                ":submission": submission,
                ":body": body,
                ":words": words,
            },
        ).map(drop)?;
    }
    Ok(())
}

fn review_in(row: &Row<'_>) -> rusqlite::Result<(u32, Review)> {
    let UnixTime(submitted_at) = row.get("submitted_at")?;
    let review = Review {
        id: row.get("database_id")?,
        author: row.get("author")?,
        state: row.get("state")?,
        commit: row.get("commit_sha")?,
        submitted_at,
        body_html: row.get("body_html")?,
        hidden: row.get("hidden")?,
        threads: Vec::new(),
    };
    Ok((row.get("position")?, review))
}

fn thread_in(row: &Row<'_>) -> rusqlite::Result<((u32, u32), ThreadLine)> {
    let opening = match row.get("hidden")? {
        Some(reason) => Opening::Hidden { reason },
        None => Opening::Words {
            words: row.get::<_, Option<String>>("words")?.unwrap_or_default(),
        },
    };
    let subject = match row.get::<_, Option<Side>>("side")? {
        None => Subject::File,
        Some(side) => Subject::Line {
            side,
            line: row.get("line")?,
            original: row.get("original_line")?,
            start: row
                .get::<_, Option<u32>>("start_line")?
                .zip(row.get::<_, Option<Side>>("start_side")?)
                .map(|(line, side)| NewThreadStart { side, line }),
        },
    };
    let NodeColumn(node) = row.get("node_id")?;
    let resolution = row.get("resolution")?;
    let permissions = ThreadPermissions {
        can_resolve: row.get("can_resolve")?,
        can_unresolve: row.get("can_unresolve")?,
    };
    let thread = ThreadLine {
        id: ThreadId::from_node(node),
        path: row.get("path")?,
        opening,
        replies: row.get("replies")?,
        resolution,
        anchor: row.get("anchor")?,
        action: permissions.action(resolution),
        permissions,
        opening_comment: None,
        subject,
        comments: Vec::new(),
        hunk: row
            .get_ref("diff_hunk")?
            .as_str_or_null()?
            .and_then(DiffHunk::parse),
        line_check: row.get("line_check")?,
    };
    Ok(((row.get("review")?, row.get("position")?), thread))
}

fn comment_in(row: &Row<'_>) -> rusqlite::Result<((u32, u32), ThreadComment)> {
    let UnixTime(created_at) = row.get("created_at")?;
    let DraftColumn(draft) = row.get("node_id")?;
    let PostedColumn(posted) = row.get("posted_id")?;
    let comment = ThreadComment {
        id: row.get("database_id")?,
        comment: Comment {
            author: row.get("author")?,
            created_at,
            body_html: row.get("body_html")?,
            hidden: row.get("hidden")?,
        },
        submission: row.get("submission")?,
        body: row.get("body")?,
        draft,
        posted,
        words: row.get("words")?,
    };
    Ok(((row.get("review")?, row.get("thread")?), comment))
}

/// The number of the PR of `repository` whose kept submitted review comment has node ID `comment`.
/// Nothing when no kept comment names it (#1327).
pub(super) fn number_for_submitted(
    connection: &Connection,
    repository: &RepositoryName,
    comment: &crate::facts::unsent::PostedId,
) -> rusqlite::Result<Option<u32>> {
    connection
        .query_row(
            "SELECT number FROM review_thread_comments
             WHERE repository = :repository AND posted_id = :posted_id ORDER BY number LIMIT 1",
            named_params! {
                ":repository": repository,
                ":posted_id": PostedColumn(Some(comment.clone())),
            },
            |row| row.get(0),
        )
        .optional()
}

/// The head each of `repository`'s held Conversations was read at, of those read with one.
pub(super) fn read_heads(
    connection: &Connection,
    repository: &RepositoryName,
) -> rusqlite::Result<BTreeMap<u32, CommitSha>> {
    let mut select = connection.prepare(SELECT_HEADS)?;
    let asked = named_params! { ":repository": repository };
    let heads = select.query_map(asked, |row| Ok((row.get("number")?, row.get("head_sha")?)))?;
    heads.collect()
}

const SELECT_HEADS: &str = "SELECT number, head_sha FROM issue_content
                            WHERE repository = :repository AND head_sha IS NOT NULL";

const SELECT_REVIEWS: &str =
    "SELECT position, database_id, author, state, commit_sha, submitted_at, body_html, hidden FROM pr_reviews
     WHERE repository = :repository AND number = :number ORDER BY position";

const SELECT_THREADS: &str =
    "SELECT review, position, node_id, path, side, line, original_line, start_line, start_side, words,
            hidden, replies, resolution, anchor, diff_hunk, can_resolve, can_unresolve, line_check
     FROM review_threads WHERE repository = :repository AND number = :number ORDER BY review, position";

const SELECT_COMMENTS: &str =
    "SELECT review, thread, database_id, node_id, posted_id, author, created_at, body_html, hidden,
            submission, body, words
     FROM review_thread_comments WHERE repository = :repository AND number = :number
     ORDER BY review, thread, position";

/// The content kept for PR `number`, oldest Review first, with the threads of the user's Pending review.
/// Nothing, until Tsugiki has read it once.
pub(super) fn read(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<Option<PullRequestContent>> {
    let Some((conversation, earlier_reviews, head, pending_review_id)) =
        issue_content::read_for_pull_request(connection, repository, number)?
    else {
        return Ok(None);
    };
    let asked = named_params! { ":repository": repository, ":number": number };
    let mut comments: BTreeMap<(u32, u32), Vec<ThreadComment>> = BTreeMap::new();
    let mut statement = connection.prepare(SELECT_COMMENTS)?;
    for read in statement.query_map(asked, comment_in)? {
        let (thread, comment) = read?;
        comments.entry(thread).or_default().push(comment);
    }
    let mut threads: BTreeMap<u32, Vec<ThreadLine>> = BTreeMap::new();
    let mut statement = connection.prepare(SELECT_THREADS)?;
    for read in statement.query_map(asked, thread_in)? {
        let ((review, position), mut thread) = read?;
        thread.comments = comments.remove(&(review, position)).unwrap_or_default();
        // The Conversation's Edit names the opening comment by its posted ID (#1327); it is the first
        // comment the store still holds, so nothing is kept for it besides the comments themselves.
        thread.opening_comment = thread.comments.first().cloned();
        threads.entry(review).or_default().push(thread);
    }
    let mut statement = connection.prepare(SELECT_REVIEWS)?;
    let mut reviews = Vec::new();
    let mut pending = Vec::new();
    for read in statement.query_map(asked, review_in)? {
        let (position, mut review) = read?;
        let started = threads.remove(&position).unwrap_or_default();
        if review.state == ReviewState::Pending {
            pending = started;
        } else {
            review.threads = started;
            reviews.push(review);
        }
    }
    for thread in &mut pending {
        thread.action = thread.permissions.pending_action(thread.resolution);
    }
    Ok(Some(PullRequestContent {
        conversation,
        reviews,
        earlier_reviews,
        head,
        pending,
        pending_review_id,
    }))
}

/// Whether PR `number` has a Pending review open or a draft comment in it (#404, #409).
pub(super) fn pending_review(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
) -> rusqlite::Result<bool> {
    let params = named_params! { ":repository": repository, ":number": number };
    connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM issue_content
         WHERE repository = :repository AND number = :number AND pending_review_id IS NOT NULL)
         OR EXISTS(SELECT 1 FROM review_thread_comments
         WHERE repository = :repository AND number = :number AND submission = 'pending')",
        params,
        |row| row.get(0),
    )
}

const SELECT_REVIEWED: &str = "SELECT number, commit_sha FROM pr_reviews AS review
     WHERE repository = :repository AND author = :viewer COLLATE NOCASE AND commit_sha IS NOT NULL
       AND position = (SELECT MAX(position) FROM pr_reviews
                       WHERE repository = review.repository AND number = review.number
                         AND author = :viewer COLLATE NOCASE)
     ORDER BY number";

/// The commit of the user's Review of each PR in `repository` whose Conversation Tsugiki has read: their
/// latest submitted Review, in any state. The Conversation's read leaves out a Review that only replies to
/// threads, and a PR whose latest Review GitHub no longer has the commit of has none. None before Tsugiki
/// knows who the user is.
pub(super) fn reviewed_commits(
    connection: &Connection,
    repository: &RepositoryName,
) -> rusqlite::Result<Vec<ReviewedCommit>> {
    let Some(viewer) = super::read_last_login(connection)? else {
        return Ok(Vec::new());
    };
    let mut statement = connection.prepare(SELECT_REVIEWED)?;
    let asked = named_params! { ":repository": repository, ":viewer": &viewer };
    let rows = statement.query_map(asked, reviewed_in)?;
    rows.collect()
}

fn reviewed_in(row: &Row<'_>) -> rusqlite::Result<ReviewedCommit> {
    Ok(ReviewedCommit {
        number: row.get("number")?,
        commit: row.get("commit_sha")?,
    })
}

/// The store's last confirmed state of review thread `thread` of PR `number`: its resolution and
/// permissions. Nothing, if it doesn't hold the thread.
pub(super) fn thread_state(
    connection: &Connection,
    repository: &RepositoryName,
    number: u32,
    thread: &ThreadId,
) -> rusqlite::Result<Option<ThreadState>> {
    connection
        .query_row(
            "SELECT node_id, resolution, can_resolve, can_unresolve FROM review_threads
             WHERE repository = :repository AND number = :number AND node_id = :node_id",
            named_params! {
                ":repository": repository,
                ":number": number,
                ":node_id": thread.as_str(),
            },
            |row| {
                let NodeColumn(id) = row.get("node_id")?;
                Ok(ThreadState {
                    id: ThreadId::from_node(id),
                    resolution: row.get("resolution")?,
                    permissions: ThreadPermissions {
                        can_resolve: row.get("can_resolve")?,
                        can_unresolve: row.get("can_unresolve")?,
                    },
                })
            },
        )
        .optional()
}

/// Saves `state` as thread `state.id`'s resolution and permissions of PR `number`, and advances Last seen on
/// the PR to `seen_at` while clearing Marked unseen (#379, #399). Gives whether the store held the thread.
pub(super) fn update_thread(
    connection: &mut Connection,
    (repository, number): (&RepositoryName, u32),
    state: &ThreadState,
    seen_at: OffsetDateTime,
) -> rusqlite::Result<bool> {
    let transaction = connection.transaction()?;
    let changed = transaction.execute(
        "UPDATE review_threads SET resolution = :resolution, can_resolve = :can_resolve,
                can_unresolve = :can_unresolve
         WHERE repository = :repository AND number = :number AND node_id = :node_id",
        named_params! {
            ":repository": repository,
            ":number": number,
            ":node_id": state.id.as_str(),
            ":resolution": state.resolution,
            ":can_resolve": state.permissions.can_resolve,
            ":can_unresolve": state.permissions.can_unresolve,
        },
    )?;
    if changed == 0 {
        return Ok(false);
    }
    activity::seen_by_write_in(&transaction, repository, number, seen_at)?;
    transaction.commit()?;
    Ok(true)
}

/// Saves GitHub's Viewed mark `state` for file `path` of PR `number` (#583), without moving Last seen, as a
/// mark is no activity another person sees. Gives whether the store held the file's mark.
pub(super) fn update_viewed(
    connection: &Connection,
    (repository, number): (&RepositoryName, u32),
    (head, path, state): (&CommitSha, &str, Viewed),
) -> rusqlite::Result<bool> {
    let changed = connection.execute(
        "UPDATE pr_viewed_files SET state = :state
         WHERE repository = :repository AND number = :number AND path = :path
         AND EXISTS (
             SELECT 1 FROM pr_viewed
             WHERE repository = :repository AND number = :number AND head_sha = :head
         )",
        named_params! {
            ":repository": repository,
            ":number": number,
            ":path": path,
            ":head": head,
            ":state": state,
        },
    )?;
    if changed > 0 {
        sync_state::forget_read_ahead_of(connection, repository, number)?;
    }
    Ok(changed > 0)
}

/// Replaces thread `thread`'s pending line check of PR `number` with `check`, once a background check
/// finishes (#401). Gives whether the thread still had a pending check.
pub(super) fn update_line_check(
    connection: &Connection,
    (repository, number): (&RepositoryName, u32),
    thread: &ThreadId,
    check: Option<DraftLineCheck>,
) -> rusqlite::Result<bool> {
    let updated = connection.execute(
        "UPDATE review_threads SET line_check = :line_check
         WHERE repository = :repository AND number = :number AND node_id = :node_id
           AND line_check = 'pending'",
        named_params! {
            ":repository": repository,
            ":number": number,
            ":node_id": thread.as_str(),
            ":line_check": check,
        },
    );
    updated.map(|changed| changed > 0)
}

#[cfg(test)]
mod tests;
