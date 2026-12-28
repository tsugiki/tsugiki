//! The one way a write reaches GitHub (#914). It goes to a Repository no reason holds Read-only, the user's
//! choice or the token's mark, which it works out from the settings in force and the store as the write goes
//! out, and it names the item by the ID the store keeps for that number in that Repository.

use std::collections::BTreeSet;

use serde::de::DeserializeOwned;
use time::OffsetDateTime;

use crate::error::{Error, ErrorKind};
use crate::facts::CommitSha;
use crate::facts::issue_content::IssueComment;
use crate::facts::issues::IssueState;
use crate::facts::pull_request_content::{
    AcceptedReviewWrite, NewThreadTarget, ReviewRef, Submission, SubmittedReview, ThreadAction,
    ThreadId, ThreadState, Viewed, ViewedAction,
};
use crate::facts::pull_requests::{NodeId, PrState, SubmitEvent, SubmitTarget};
use crate::facts::unsent::{CloseAction, DraftId, PostedId, UnsentPlace, UnsentRevision};
use crate::fetching::Item;
use crate::github::close::{Close, CloseAnswer, CloseFacts};
use crate::github::in_flight::Asking;
use crate::github::issue_content::{
    ADDED_COMMENT, AcceptedItemEdit, AddedComment, UPDATED_ISSUE, UPDATED_ISSUE_COMMENT,
    UPDATED_PULL_REQUEST, UpdatedIssueAnswer, UpdatedIssueCommentAnswer, UpdatedPullRequestAnswer,
};
use crate::github::pull_request_content::{
    ADDED_REVIEW_REPLY, ADDED_REVIEW_THREAD, AddedReviewReplyAnswer, AddedReviewThreadAnswer,
    COMMENTED_REVIEW_PAYLOAD, CommentNowAnswer, DELETED_REVIEW, DeletedReviewAnswer, FILE_VIEWED,
    STARTED_REVIEW, StartedReviewAnswer, SubmittedReviewAnswer, THREAD_STATE, ThreadAnswer,
    UPDATED_REVIEW_COMMENT, UpdatedReviewCommentAnswer, ViewedAnswer, commented_review_fragments,
    normalized_markdown, submitted_pr_fragment,
};
use crate::github::{GitHub, IssueCloseReason, Selection, ToItem, WriteError};
use crate::latest::LatestReader;
use crate::read_only::{ReadOnly, Unwritable, WritableRepository};
use crate::repository::RepositoryName;
use crate::repository_settings::RepositorySettings;
use crate::settings::SettingsView;
use crate::status::StatusBoard;
use crate::store::{
    AcceptedItemEdit as StoredItemEdit, ConversationSaved, Snapshot, Store, StoreReader,
};

use super::read_only::{ThreadParts, mark_token_read_only};

/// A write to item `number` of `repository`, whose payload asks for `selection`.
pub struct ItemWrite<'a> {
    pub repository: RepositoryName,
    pub number: u32,
    pub write: ToItem,
    pub selection: Selection<'a>,
}

/// The reasons that hold `repository` Read-only, from its settings and the store's mark, in no order: what
/// its state shows, and what refuses a write to it.
pub(crate) fn read_only_reasons(
    repository: &RepositorySettings,
    reader: &StoreReader,
) -> Result<Vec<ReadOnly>, Error> {
    let token = reader
        .token_cant_write(&repository.name)?
        .then_some(ReadOnly::Token);
    Ok([repository.chosen_read_only(), token]
        .into_iter()
        .flatten()
        .collect())
}

#[derive(Debug)]
pub(super) enum SendFailure {
    Unconfirmed {
        subject: NodeId,
        began: OffsetDateTime,
    },
    /// Failed during local checks or while committing Sending, before transport was called.
    BeforeSend(Error),
    /// Transport returned a known refusal after Sending had been committed.
    Refused(Error),
}

impl SendFailure {
    /// The error a failed write reports: its own, or an unknown outcome's.
    pub(super) fn problem(self) -> Error {
        match self {
            Self::Unconfirmed { .. } => Error::write_outcome_unknown(),
            Self::BeforeSend(problem) | Self::Refused(problem) => problem,
        }
    }
}

/// The client, settings, store, reader and status board a single write passes through.
pub(super) struct WriteEnv<'a> {
    pub(super) github: &'a GitHub,
    pub(super) settings: &'a LatestReader<SettingsView>,
    pub(super) store: &'a Store,
    pub(super) reader: &'a StoreReader,
    pub(super) board: &'a mut StatusBoard,
}

#[derive(Clone, Copy)]
enum CloseTargetKind {
    Issue,
    PullRequest,
}

/// Sends `item_write` through `env.github`, running `before_send` after local checks pass and before
/// transport accepts the mutation (#397). Reads the Repository's settings from `env.settings` and its mark
/// from `env.reader` as it sends, so a choice or a mark made since a control showed Send counts. A Read-only
/// Repository refuses the write before anything goes, as GitHub refuses one, so the text stays in the
/// composer with the reason. So does an item whose ID the store doesn't hold yet.
///
/// On a known refusal, `on_refused` cleans up any in-flight Sending state before a fine-grained token's
/// GraphQL permission refusal (`FORBIDDEN` or `INSUFFICIENT_SCOPES`) marks the Repository Read-only and
/// announces the change (#733), so open views read both updates together.
fn send_with<D: DeserializeOwned>(
    env: &mut WriteEnv<'_>,
    item_write: ItemWrite<'_>,
    before_send: impl FnOnce(&NodeId, OffsetDateTime) -> Result<(), Error>,
    on_refused: impl FnOnce(&mut StatusBoard, &Error),
) -> Result<Sent<D>, SendFailure> {
    env.github.space_writes();
    let ItemWrite {
        repository,
        number,
        write,
        selection,
    } = item_write;
    let writable =
        writable(env.settings, env.reader, &repository, number).map_err(SendFailure::BeforeSend)?;
    reject_closed(env.reader, &repository, number, &write).map_err(SendFailure::BeforeSend)?;
    env.github
        .check_write_gate()
        .map_err(SendFailure::BeforeSend)?;
    let subject = writable.subject().clone();
    let began = env.github.clock().now();
    before_send(&subject, began).map_err(SendFailure::BeforeSend)?;
    match env.github.write(writable, write, selection) {
        Ok(answer) => Ok(Sent {
            answer,
            subject,
            began,
        }),
        Err(WriteError::PermissionRefused(problem)) => {
            on_refused(env.board, &problem);
            mark_token_read_only(
                ThreadParts {
                    board: env.board,
                    store: env.store,
                    github: env.github,
                },
                &repository,
            );
            Err(SendFailure::Refused(problem))
        }
        Err(WriteError::Other(problem)) if problem.kind == ErrorKind::WriteOutcomeUnknown => {
            Err(SendFailure::Unconfirmed { subject, began })
        }
        Err(WriteError::Other(problem)) => {
            on_refused(env.board, &problem);
            Err(SendFailure::Refused(problem))
        }
    }
}

#[cfg(test)]
fn send<D: DeserializeOwned>(
    env: &mut WriteEnv<'_>,
    item_write: ItemWrite<'_>,
) -> Result<Sent<D>, SendFailure> {
    send_with(env, item_write, |_, _| Ok(()), |_, _| {})
}

fn reject_closed(
    reader: &StoreReader,
    repository: &RepositoryName,
    number: u32,
    write: &ToItem,
) -> Result<(), Error> {
    let target = match write {
        ToItem::AddComment { .. }
        | ToItem::StartReview { .. }
        | ToItem::AddReviewThread { .. }
        | ToItem::CommentNowThread { .. }
        | ToItem::AddReviewThreadReply { .. }
        | ToItem::ResolveReviewThread { .. }
        | ToItem::UnresolveReviewThread { .. }
        | ToItem::MarkFileAsViewed { .. }
        | ToItem::UnmarkFileAsViewed { .. }
        | ToItem::SubmitReview { .. }
        | ToItem::SubmitNewReview { .. }
        | ToItem::DeleteReview { .. }
        | ToItem::DeleteReviewComment { .. }
        | ToItem::UpdateReviewComment { .. }
        | ToItem::UpdateIssueComment { .. }
        | ToItem::UpdateIssue { .. }
        | ToItem::UpdatePullRequest { .. } => return Ok(()),
        ToItem::CloseIssue(_) => CloseTargetKind::Issue,
        ToItem::ClosePullRequest => CloseTargetKind::PullRequest,
    };
    reject_closed_item(reader, repository, number, target)
}

fn reject_closed_item(
    reader: &StoreReader,
    repository: &RepositoryName,
    number: u32,
    target: CloseTargetKind,
) -> Result<(), Error> {
    let numbers = BTreeSet::from([number]);
    let closed = reader.read_snapshot(repository, move |snapshot| match target {
        CloseTargetKind::Issue => Ok(snapshot
            .issue_places_numbered(&numbers)?
            .iter()
            .any(|issue| issue.state.is_some_and(|state| state != IssueState::Open))),
        CloseTargetKind::PullRequest => Ok(snapshot
            .pull_requests_numbered(&numbers)?
            .iter()
            .any(|pr| pr.state != PrState::Open)),
    });
    if closed? {
        return Err(Error::new(
            ErrorKind::Conflict,
            "This item is already closed.",
        ));
    }
    Ok(())
}

/// Validates local close preconditions (open state and local duplicate target syntax/self-check) before
/// committing Sending or sending a close (#397).
pub(super) fn validate_local_close(
    reader: &StoreReader,
    item: &Item,
    action: &CloseAction,
) -> Result<(), Error> {
    let target = match action {
        CloseAction::Completed | CloseAction::NotPlanned | CloseAction::Duplicate { .. } => {
            CloseTargetKind::Issue
        }
        CloseAction::PullRequest => CloseTargetKind::PullRequest,
    };
    reject_closed_item(reader, &item.repository, item.number, target)?;
    if let CloseAction::Duplicate { repository, number } = action {
        validate_duplicate_target(item, repository, *number)?;
    }
    Ok(())
}

fn self_duplicate_error() -> Error {
    Error::new(
        ErrorKind::Conflict,
        "An Issue can't be a duplicate of itself.",
    )
}

fn validate_duplicate_target(
    item: &Item,
    repository: &RepositoryName,
    number: u32,
) -> Result<(), Error> {
    if number == item.number && repository.is_same(&item.repository) {
        return Err(self_duplicate_error());
    }
    if number == 0 || i32::try_from(number).is_err() {
        return Err(Error::new(
            ErrorKind::QueryRefused,
            "Enter a valid canonical Issue number.",
        ));
    }
    Ok(())
}

#[derive(Debug)]
struct Sent<D> {
    answer: D,
    subject: NodeId,
    began: OffsetDateTime,
}

fn writable(
    settings: &LatestReader<SettingsView>,
    reader: &StoreReader,
    repository: &RepositoryName,
    number: u32,
) -> Result<WritableRepository, Error> {
    let in_force = settings.read(|view| view.repository(repository.clone()));
    let reasons = read_only_reasons(&in_force, reader)?;
    // A Read-only Repository says so before the store is asked for the item, so a failed read can't hide it.
    let subject = if reasons.is_empty() {
        reader.node_id(repository, number)?
    } else {
        None
    };
    #[expect(
        clippy::disallowed_methods,
        reason = "the one caller clippy.toml allows, with the reasons read from the settings in force and the \
                  store just now"
    )]
    let writable = WritableRepository::new(repository.clone(), subject, reasons);
    writable.map_err(|why| refused(why, repository, number))
}

/// Sends a Conversation comment after running `before_send` once local checks pass and reads GitHub's answer.
pub(super) fn post_comment(
    env: &mut WriteEnv<'_>,
    (item, body): (&Item, &str),
    before_send: impl FnOnce(&NodeId, OffsetDateTime) -> Result<(), Error>,
    mut on_refused: impl FnMut(&mut StatusBoard, &Error),
) -> Result<IssueComment, SendFailure> {
    let Item { repository, number } = item;
    let asked = Asking::Comment {
        repository: repository.clone(),
        number: *number,
    };
    let item_write = ItemWrite {
        repository: repository.clone(),
        number: *number,
        write: ToItem::AddComment {
            body: body.to_owned(),
        },
        selection: ADDED_COMMENT,
    };
    let sent = env.github.asking(asked, || {
        send_with::<AddedComment>(env, item_write, before_send, &mut on_refused)
    })?;
    sent.answer.comment().map_err(|problem| {
        on_refused(env.board, &problem);
        SendFailure::Refused(problem)
    })
}

/// Refuses a review thread target GitHub can't anchor before transport.
pub(crate) fn validate_review_target(target: &NewThreadTarget) -> Result<(), Error> {
    target.refusal().map_or(Ok(()), |message| {
        Err(Error::new(ErrorKind::QueryRefused, message))
    })
}

/// Sends a new review thread at `target` and gives GitHub's facts once it accepts. An invalid local target
/// is refused before transport. `before_send` runs after local checks pass and before transport accepts the
/// mutation.
pub(super) fn post_review_thread(
    env: &mut WriteEnv<'_>,
    (item, target, body): (&Item, &NewThreadTarget, &str),
    before_send: impl FnOnce(&NodeId, OffsetDateTime) -> Result<(), Error>,
    mut on_refused: impl FnMut(&mut StatusBoard, &Error),
) -> Result<AcceptedReviewWrite, SendFailure> {
    validate_review_target(target).map_err(SendFailure::BeforeSend)?;
    let item_write = ItemWrite {
        repository: item.repository.clone(),
        number: item.number,
        write: ToItem::AddReviewThread {
            target: target.clone(),
            body: body.to_owned(),
        },
        selection: ADDED_REVIEW_THREAD,
    };
    let asked = Asking::Thread {
        repository: item.repository.clone(),
        number: item.number,
    };
    let sent = env.github.asking(asked, || {
        send_with::<AddedReviewThreadAnswer>(env, item_write, before_send, &mut on_refused)
    })?;
    sent.answer.accepted().map_err(|problem| {
        on_refused(env.board, &problem);
        SendFailure::Refused(problem)
    })
}

/// Starts a Pending review on `item` for `commit_oid`, when it has none, and gives the review GitHub
/// confirmed with its state Pending (#409). Records the start as unresolved before transport, so a retry
/// checks GitHub for the review before starting another; `on_refused` cleans up any Sending state the caller
/// keeps.
pub(super) fn start_pending_review(
    env: &mut WriteEnv<'_>,
    item: &Item,
    commit_oid: Option<&CommitSha>,
    mut on_refused: impl FnMut(&mut StatusBoard, &Error),
) -> Result<ReviewRef, SendFailure> {
    let item_write = ItemWrite {
        repository: item.repository.clone(),
        number: item.number,
        write: ToItem::StartReview {
            commit_oid: commit_oid.cloned(),
        },
        selection: STARTED_REVIEW,
    };
    let asked = Asking::Thread {
        repository: item.repository.clone(),
        number: item.number,
    };
    let store = env.store;
    let repository = item.repository.clone();
    let number = item.number;
    let sent = env.github.asking(asked, || {
        send_with::<StartedReviewAnswer>(
            env,
            item_write,
            |_, _| store.mark_pending_review_start_unknown((&repository, number)),
            &mut on_refused,
        )
    })?;
    sent.answer.started().map_err(|problem| {
        on_refused(env.board, &problem);
        SendFailure::Refused(problem)
    })
}

/// Saves `review` as `item`'s Pending review ID, so a reply that fails keeps the review for the next try
/// (#409).
pub(super) fn save_pending_review(
    store: &Store,
    item: &Item,
    review: &NodeId,
) -> Result<(), Error> {
    store
        .save_pending_review_id((&item.repository, item.number), review)
        .map_err(|problem| {
            Error::new(
                problem.kind,
                &format!(
                    "GitHub started a Pending review, but Tsugiki couldn't save it. {}",
                    problem.message
                ),
            )
        })
}

/// Sends a line or range thread at `target` of `item`, submitted as a `COMMENT` Review at `commit_oid`
/// at once (#419), and gives GitHub's facts once it accepts. A whole-file target can't go this way:
/// GitHub's new-review `threads` input has no whole-file subject type, so it is refused before
/// transport, as an invalid local target is. `before_send` runs after local checks pass and before
/// transport accepts the mutation.
pub(super) fn post_comment_now_thread(
    env: &mut WriteEnv<'_>,
    (item, commit_oid, target, body): (&Item, &CommitSha, &NewThreadTarget, &str),
    before_send: impl FnOnce(&NodeId, OffsetDateTime) -> Result<(), Error>,
    mut on_refused: impl FnMut(&mut StatusBoard, &Error),
) -> Result<AcceptedReviewWrite, SendFailure> {
    validate_review_target(target).map_err(SendFailure::BeforeSend)?;
    let NewThreadTarget::Line {
        path,
        side,
        line,
        start,
        ..
    } = target
    else {
        return Err(SendFailure::BeforeSend(Error::new(
            ErrorKind::QueryRefused,
            "A whole-file comment needs a Pending review.",
        )));
    };
    let fragments = commented_review_fragments();
    let selection = Selection {
        payload: COMMENTED_REVIEW_PAYLOAD,
        fragments: &fragments,
    };
    let item_write = ItemWrite {
        repository: item.repository.clone(),
        number: item.number,
        write: ToItem::CommentNowThread {
            commit_oid: commit_oid.clone(),
            path: path.clone(),
            side: *side,
            line: *line,
            start: *start,
            body: body.to_owned(),
        },
        selection,
    };
    let asked = Asking::Thread {
        repository: item.repository.clone(),
        number: item.number,
    };
    let sent = env.github.asking(asked, || {
        send_with::<CommentNowAnswer>(env, item_write, before_send, &mut on_refused)
    })?;
    // An answer that doesn't confirm the send is unconfirmed, not a refusal (#419): GitHub may
    // already have submitted the Review, so the caller reads the thread back instead.
    let unconfirmed = SendFailure::Unconfirmed {
        subject: sent.subject,
        began: sent.began,
    };
    sent.answer
        .commented((target, body, &item.repository, item.number))
        .map_err(|problem| {
            log::warn!(
                "GitHub's Comment now answer confirmed nothing: {}",
                problem.message
            );
            unconfirmed
        })
}

/// Sends a reply in `thread` of `item` into Pending review `review`, or with no review named straight
/// out when none is open (#419), and gives GitHub's facts once it accepts. A thread the store doesn't
/// hold for the selected PR is refused before transport. `before_send` runs after local checks pass and
/// before transport accepts the mutation.
pub(super) fn post_review_reply(
    env: &mut WriteEnv<'_>,
    (item, review, thread, body): (&Item, Option<&NodeId>, &ThreadId, &str),
    before_send: impl FnOnce(&NodeId, OffsetDateTime) -> Result<(), Error>,
    mut on_refused: impl FnMut(&mut StatusBoard, &Error),
) -> Result<AcceptedReviewWrite, SendFailure> {
    let _ = thread_state(env.reader, item, thread).map_err(SendFailure::BeforeSend)?;
    let item_write = ItemWrite {
        repository: item.repository.clone(),
        number: item.number,
        write: ToItem::AddReviewThreadReply {
            review: review.cloned(),
            thread: thread.node().clone(),
            body: body.to_owned(),
        },
        selection: ADDED_REVIEW_REPLY,
    };
    let asked = Asking::Thread {
        repository: item.repository.clone(),
        number: item.number,
    };
    let sent = env.github.asking(asked, || {
        send_with::<AddedReviewReplyAnswer>(env, item_write, before_send, &mut on_refused)
    })?;
    sent.answer.accepted(thread.clone()).map_err(|problem| {
        on_refused(env.board, &problem);
        SendFailure::Refused(problem)
    })
}

/// The Pending review Submit names, and why Tsugiki can't send one without it (#402). Submit names the
/// review Tsugiki showed, whose node ID the store keeps from the last read of the PR's Conversation.
pub(super) fn pending_review_id(reader: &StoreReader, item: &Item) -> Result<NodeId, Error> {
    reader
        .pending_review_id(&item.repository, item.number)?
        .ok_or_else(|| {
            Error::new(
                ErrorKind::Conflict,
                "Tsugiki hasn't read this PR's Pending review from GitHub yet. Open the PR again, and \
                 submit once it has.",
            )
        })
}

/// Sends a Submit on `item` as `event` with an optional summary `body`, and gives GitHub's submitted
/// Review and the PR's facts once it accepts. `target` names the Pending review to submit (#402), or a
/// new Review submitted in one write (#1308). `before_send` runs after local checks pass and before
/// transport accepts the mutation.
pub(super) fn submit_review(
    env: &mut WriteEnv<'_>,
    (item, target, event, body): (&Item, &SubmitTarget, SubmitEvent, Option<&str>),
    before_send: impl FnOnce(&NodeId, OffsetDateTime) -> Result<(), Error>,
    mut on_refused: impl FnMut(&mut StatusBoard, &Error),
) -> Result<SubmittedReview, SendFailure> {
    let fragment = submitted_pr_fragment();
    let selection = Selection {
        payload: "{ pullRequestReview { id fullDatabaseId state submittedAt pullRequest { \
                  __typename ...SubmittedPr } } }",
        fragments: &fragment,
    };
    let item_write = ItemWrite {
        repository: item.repository.clone(),
        number: item.number,
        write: match target {
            SubmitTarget::Pending { review } => ToItem::SubmitReview {
                review: review.clone(),
                event,
                body: body.map(str::to_owned),
            },
            SubmitTarget::New => ToItem::SubmitNewReview {
                event,
                body: body.map(str::to_owned),
            },
        },
        selection,
    };
    let asked = Asking::Submit {
        repository: item.repository.clone(),
        number: item.number,
    };
    let sent = env.github.asking(asked, || {
        send_with::<SubmittedReviewAnswer>(env, item_write, before_send, &mut on_refused)
    })?;
    // An answer that doesn't confirm the Submit is unconfirmed, not a refusal (#402): GitHub may
    // already have published the review, so the caller reads the review back instead.
    let unconfirmed = SendFailure::Unconfirmed {
        subject: sent.subject,
        began: sent.began,
    };
    let confirmed = match target {
        SubmitTarget::Pending { review } => {
            sent.answer
                .submitted((review, event, &item.repository, item.number))
        }
        SubmitTarget::New => sent
            .answer
            .submitted_new((event, &item.repository, item.number)),
    };
    confirmed.map_err(|problem| {
        log::warn!(
            "GitHub's Submit answer confirmed nothing: {}",
            problem.message
        );
        unconfirmed
    })
}

/// The Pending review that holds draft comment `draft`, and checks that the cached draft is still Pending
/// and has `original_body`, or why Tsugiki refuses the edit before transport (#417).
pub(super) fn pending_draft(
    reader: &StoreReader,
    item: &Item,
    draft: &DraftId,
    original_body: &str,
) -> Result<NodeId, Error> {
    let (repository, number) = (item.repository.clone(), item.number);
    let draft_for_read = draft.clone();
    let read = move |snapshot: &Snapshot<'_>| snapshot.pull_request_content(number);
    let content = reader.read_snapshot(&repository, read)?;
    let Some(content) = content else {
        return Err(Error::new(
            ErrorKind::Conflict,
            "Tsugiki hasn't read this PR's reviews from GitHub yet. Open the PR again, and try once it \
             has.",
        ));
    };
    let Some(review) = content.pending_review_id else {
        return Err(Error::new(
            ErrorKind::Conflict,
            "Your Pending review has changed on GitHub. Reopen the PR to edit this draft.",
        ));
    };
    let comment = content
        .pending
        .iter()
        .flat_map(|thread| &thread.comments)
        .chain(
            content
                .reviews
                .iter()
                .flat_map(|review| &review.threads)
                .flat_map(|thread| &thread.comments),
        )
        .find(|comment| comment.draft.as_ref() == Some(&draft_for_read));
    let Some(comment) = comment else {
        return Err(Error::new(
            ErrorKind::Conflict,
            "This draft is no longer in your Pending review. Reopen the PR to see your drafts.",
        ));
    };
    if comment.submission != Submission::Pending {
        return Err(Error::new(
            ErrorKind::Conflict,
            "This draft is no longer in your Pending review. Reopen the PR to see your drafts.",
        ));
    }
    if normalized_markdown(&comment.body) != normalized_markdown(original_body) {
        return Err(Error::new(
            ErrorKind::Conflict,
            "This draft has changed on GitHub since you opened it. Reopen the PR to see the change.",
        ));
    }
    Ok(review)
}

/// Checks that the cached posted Conversation comment `comment` still holds `original_body`, or why
/// Tsugiki refuses the edit before transport (#1327).
pub(super) fn posted_comment(
    reader: &StoreReader,
    item: &Item,
    comment: &PostedId,
    original_body: &str,
) -> Result<(), Error> {
    let (repository, number) = (item.repository.clone(), item.number);
    let read = move |snapshot: &Snapshot<'_>| snapshot.issue_content(number);
    let content = reader.read_snapshot(&repository, read)?;
    let Some(content) = content else {
        return Err(Error::new(
            ErrorKind::Conflict,
            "Tsugiki hasn't read this item's comments from GitHub yet. Open it again, and try once it \
             has.",
        ));
    };
    let Some(held) = content
        .comments
        .iter()
        .find(|held| held.node.as_ref() == Some(comment))
    else {
        return Err(Error::new(
            ErrorKind::Conflict,
            "This comment is no longer in the Conversation Tsugiki holds. Reopen the item to see it.",
        ));
    };
    if normalized_markdown(&held.body) != normalized_markdown(original_body) {
        return Err(Error::new(
            ErrorKind::Conflict,
            "This comment has changed on GitHub since you opened it. Reopen the item to see the change.",
        ));
    }
    Ok(())
}

/// Checks that the cached submitted review comment `comment` still holds `original_body`, or why Tsugiki
/// refuses the edit before transport (#1327).
pub(super) fn submitted_comment(
    reader: &StoreReader,
    item: &Item,
    comment: &PostedId,
    original_body: &str,
) -> Result<(), Error> {
    let (repository, number) = (item.repository.clone(), item.number);
    let read = move |snapshot: &Snapshot<'_>| snapshot.pull_request_content(number);
    let content = reader.read_snapshot(&repository, read)?;
    let Some(content) = content else {
        return Err(Error::new(
            ErrorKind::Conflict,
            "Tsugiki hasn't read this PR's reviews from GitHub yet. Open the PR again, and try once it \
             has.",
        ));
    };
    let found = content
        .pending
        .iter()
        .flat_map(|thread| &thread.comments)
        .chain(
            content
                .reviews
                .iter()
                .flat_map(|review| &review.threads)
                .flat_map(|thread| &thread.comments),
        )
        .find(|held| held.posted.as_ref() == Some(comment));
    let Some(held) = found else {
        return Err(Error::new(
            ErrorKind::Conflict,
            "This comment is no longer in the PR Tsugiki holds. Reopen the PR to see it.",
        ));
    };
    if held.submission != Submission::Submitted {
        return Err(Error::new(
            ErrorKind::Conflict,
            "This comment is no longer submitted. Reopen the PR to see its state.",
        ));
    }
    if normalized_markdown(&held.body) != normalized_markdown(original_body) {
        return Err(Error::new(
            ErrorKind::Conflict,
            "This comment has changed on GitHub since you opened it. Reopen the PR to see the change.",
        ));
    }
    Ok(())
}

/// Sends an edit of posted Conversation comment `comment` to `body`, and gives GitHub's accepted comment
/// once it confirms the edit. An answer that doesn't confirm the edit is unconfirmed, so the caller reads
/// the exact comment back (#1327).
pub(super) fn update_issue_comment(
    env: &mut WriteEnv<'_>,
    (item, comment, body): (&Item, &PostedId, &str),
    before_send: impl FnOnce(&NodeId, OffsetDateTime) -> Result<(), Error>,
    mut on_refused: impl FnMut(&mut StatusBoard, &Error),
) -> Result<IssueComment, SendFailure> {
    let item_write = ItemWrite {
        repository: item.repository.clone(),
        number: item.number,
        write: ToItem::UpdateIssueComment {
            comment: comment.node().clone(),
            body: body.to_owned(),
        },
        selection: UPDATED_ISSUE_COMMENT,
    };
    let asked = Asking::Comment {
        repository: item.repository.clone(),
        number: item.number,
    };
    let sent = env.github.asking(asked, || {
        send_with::<UpdatedIssueCommentAnswer>(env, item_write, before_send, &mut on_refused)
    })?;
    let unconfirmed = SendFailure::Unconfirmed {
        subject: sent.subject,
        began: sent.began,
    };
    sent.answer.accepted((comment, body)).map_err(|problem| {
        log::warn!(
            "GitHub's UpdateIssueComment answer confirmed nothing: {}",
            problem.message
        );
        unconfirmed
    })
}

/// Sends an edit of submitted review comment `comment` to `body`, and gives GitHub's accepted write once
/// it confirms the edit. An answer that doesn't confirm the edit is unconfirmed, so the caller reads the
/// exact comment back (#1327).
pub(super) fn update_submitted_review_comment(
    env: &mut WriteEnv<'_>,
    (item, comment, body): (&Item, &PostedId, &str),
    before_send: impl FnOnce(&NodeId, OffsetDateTime) -> Result<(), Error>,
    mut on_refused: impl FnMut(&mut StatusBoard, &Error),
) -> Result<AcceptedReviewWrite, SendFailure> {
    let item_write = ItemWrite {
        repository: item.repository.clone(),
        number: item.number,
        write: ToItem::UpdateReviewComment {
            comment: comment.node().clone(),
            body: body.to_owned(),
        },
        selection: UPDATED_REVIEW_COMMENT,
    };
    let asked = Asking::Thread {
        repository: item.repository.clone(),
        number: item.number,
    };
    let sent = env.github.asking(asked, || {
        send_with::<UpdatedReviewCommentAnswer>(env, item_write, before_send, &mut on_refused)
    })?;
    let unconfirmed = SendFailure::Unconfirmed {
        subject: sent.subject,
        began: sent.began,
    };
    sent.answer
        .accepted_submitted((comment, body))
        .map_err(|problem| {
            log::warn!(
                "GitHub's UpdatePullRequestReviewComment answer confirmed nothing: {}",
                problem.message
            );
            unconfirmed
        })
}

/// Checks that the cached item `item` still holds `original_title` and `original_body`, or why Tsugiki
/// refuses the edit before transport (#1328). Both parts compare under the normalization of #732.
pub(super) fn item_title_body(
    reader: &StoreReader,
    item: &Item,
    original_title: &str,
    original_body: &str,
) -> Result<(), Error> {
    let (repository, number) = (item.repository.clone(), item.number);
    let read = move |snapshot: &Snapshot<'_>| {
        let held_title = snapshot
            .pull_requests_numbered(&BTreeSet::from([number]))?
            .first()
            .map(|held| held.title.clone());
        let held_title = match held_title {
            Some(title) => Some(title),
            None => snapshot
                .issues_numbered(&BTreeSet::from([number]))?
                .first()
                .map(|held| held.title.clone()),
        };
        let body = snapshot.issue_content(number)?.map(|content| content.body);
        Ok((held_title, body))
    };
    let (held_title, held_body) = reader.read_snapshot(&repository, read)?;
    let Some(held_body) = held_body else {
        return Err(Error::new(
            ErrorKind::Conflict,
            "Tsugiki hasn't read this item from GitHub yet. Open it again, and try once it has.",
        ));
    };
    let Some(held_title) = held_title else {
        return Err(Error::new(
            ErrorKind::Conflict,
            "Tsugiki no longer holds this item. Reopen it to read it again.",
        ));
    };
    if normalized_markdown(&held_title) != normalized_markdown(original_title)
        || normalized_markdown(&held_body) != normalized_markdown(original_body)
    {
        return Err(Error::new(
            ErrorKind::Conflict,
            "This item has changed on GitHub since you opened it. Reopen it to see the change.",
        ));
    }
    Ok(())
}

/// Sends an edit of item `item`'s title and body, each part only when it changed, and gives GitHub's
/// accepted edit once it confirms the edit (#1328). An answer that doesn't confirm the edit is
/// unconfirmed, so the caller reads the item back by its node ID. `wants` is the submitted pair the
/// answer must confirm.
#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "one edit, its changed parts, the pair to confirm and the transport hooks: splitting it would scatter one send"
)]
pub(super) fn update_item_with(
    env: &mut WriteEnv<'_>,
    (item, title, body): (&Item, Option<&str>, Option<&str>),
    wants: (&str, &str),
    before_send: impl FnOnce(&NodeId, OffsetDateTime) -> Result<(), Error>,
    mut on_refused: impl FnMut(&mut StatusBoard, &Error),
) -> Result<AcceptedItemEdit, SendFailure> {
    enum Sent {
        Issue(UpdatedIssueAnswer, NodeId, OffsetDateTime),
        PullRequest(UpdatedPullRequestAnswer, NodeId, OffsetDateTime),
    }
    let number = item.number;
    let read = move |snapshot: &Snapshot<'_>| {
        Ok(!snapshot
            .pull_requests_numbered(&BTreeSet::from([number]))?
            .is_empty())
    };
    let is_pull_request = env
        .reader
        .read_snapshot(&item.repository, read)
        .map_err(SendFailure::BeforeSend)?;
    let sent = if is_pull_request {
        let item_write = ItemWrite {
            repository: item.repository.clone(),
            number: item.number,
            write: ToItem::UpdatePullRequest {
                title: title.map(str::to_owned),
                body: body.map(str::to_owned),
            },
            selection: UPDATED_PULL_REQUEST,
        };
        let asked = Asking::Thread {
            repository: item.repository.clone(),
            number: item.number,
        };
        let sent = env.github.asking(asked, || {
            send_with::<UpdatedPullRequestAnswer>(env, item_write, before_send, &mut on_refused)
        })?;
        Sent::PullRequest(sent.answer, sent.subject, sent.began)
    } else {
        let item_write = ItemWrite {
            repository: item.repository.clone(),
            number: item.number,
            write: ToItem::UpdateIssue {
                title: title.map(str::to_owned),
                body: body.map(str::to_owned),
            },
            selection: UPDATED_ISSUE,
        };
        let asked = Asking::Comment {
            repository: item.repository.clone(),
            number: item.number,
        };
        let sent = env.github.asking(asked, || {
            send_with::<UpdatedIssueAnswer>(env, item_write, before_send, &mut on_refused)
        })?;
        Sent::Issue(sent.answer, sent.subject, sent.began)
    };
    let (subject, began, confirmed) = match sent {
        Sent::Issue(answer, subject, began) => {
            let confirmed = answer.accepted((&subject, wants.0, wants.1));
            (subject, began, confirmed)
        }
        Sent::PullRequest(answer, subject, began) => {
            let confirmed = answer.accepted((&subject, wants.0, wants.1));
            (subject, began, confirmed)
        }
    };
    confirmed.map_err(|problem| {
        log::warn!(
            "GitHub's item edit answer confirmed nothing: {}",
            problem.message
        );
        SendFailure::Unconfirmed { subject, began }
    })
}

/// Saves GitHub's accepted edit of item `item`'s title and description, clears the submitted title and
/// body Unsent revisions and advances Last seen to `seen_at` (#1328).
#[expect(
    clippy::too_many_arguments,
    reason = "one accepted edit, its two places with their revisions and the seen time: splitting it would scatter one save"
)]
pub(super) fn save_item_edit(
    store: &Store,
    item: &Item,
    edit: AcceptedItemEdit,
    title_place: &UnsentPlace,
    title_revision: UnsentRevision,
    body_place: &UnsentPlace,
    body_revision: UnsentRevision,
    seen_at: OffsetDateTime,
) -> Result<(), Error> {
    store
        .save_accepted_item_edit(
            (&item.repository, item.number),
            StoredItemEdit {
                title: edit.title,
                body: edit.body,
                body_html: edit.body_html,
                can_edit: edit.can_edit,
                updated_at: edit.updated_at,
            },
            (title_place, title_revision),
            (body_place, body_revision),
            seen_at,
        )
        .map_err(|problem| {
            Error::new(
                ErrorKind::WriteOutcomeUnknown,
                &format!(
                    "GitHub accepted the edit, but Tsugiki couldn't save it. {}",
                    problem.message
                ),
            )
        })
}

/// Saves GitHub's accepted edit of a posted Conversation comment, clears the matching Unsent revision and
/// advances Last seen to `seen_at` (#1327).
pub(super) fn save_posted_edit(
    store: &Store,
    item: &Item,
    comment: IssueComment,
    (place, revision, seen_at): (&UnsentPlace, UnsentRevision, OffsetDateTime),
) -> Result<(), Error> {
    store
        .save_accepted_posted_edit(
            (&item.repository, item.number),
            comment,
            (place, revision, seen_at),
        )
        .map_err(|problem| {
            Error::new(
                ErrorKind::WriteOutcomeUnknown,
                &format!(
                    "GitHub accepted the edit, but Tsugiki couldn't save it. {}",
                    problem.message
                ),
            )
        })
}

/// Sends an edit of draft comment `draft` in Pending review `review` to `body`, and gives GitHub's accepted
/// comment once it confirms the edit. An answer that doesn't confirm the edit is unconfirmed, so the caller
/// reads the exact draft back (#417).
pub(super) fn update_review_comment(
    env: &mut WriteEnv<'_>,
    (item, review, draft, body): (&Item, &NodeId, &DraftId, &str),
    before_send: impl FnOnce(&NodeId, OffsetDateTime) -> Result<(), Error>,
    mut on_refused: impl FnMut(&mut StatusBoard, &Error),
) -> Result<AcceptedReviewWrite, SendFailure> {
    let item_write = ItemWrite {
        repository: item.repository.clone(),
        number: item.number,
        write: ToItem::UpdateReviewComment {
            comment: draft.node().clone(),
            body: body.to_owned(),
        },
        selection: UPDATED_REVIEW_COMMENT,
    };
    let asked = Asking::Thread {
        repository: item.repository.clone(),
        number: item.number,
    };
    let sent = env.github.asking(asked, || {
        send_with::<UpdatedReviewCommentAnswer>(env, item_write, before_send, &mut on_refused)
    })?;
    let unconfirmed = SendFailure::Unconfirmed {
        subject: sent.subject,
        began: sent.began,
    };
    sent.answer
        .accepted((draft, review, body))
        .map_err(|problem| {
            log::warn!(
                "GitHub's UpdatePullRequestReviewComment answer confirmed nothing: {}",
                problem.message
            );
            unconfirmed
        })
}

/// Sends one deletion. Even a successful mutation returns both deleted IDs, so the caller reads
/// the draft and review before deciding whether the review remains.
pub(super) fn delete_draft(
    env: &mut WriteEnv<'_>,
    (item, draft): (&Item, &DraftId),
    before_send: impl FnOnce(&NodeId, OffsetDateTime) -> Result<(), Error>,
    on_refused: impl FnOnce(&mut StatusBoard, &Error),
) -> Result<NodeId, SendFailure> {
    let item_write = ItemWrite {
        repository: item.repository.clone(),
        number: item.number,
        write: ToItem::DeleteReviewComment {
            comment: draft.node().clone(),
        },
        selection: crate::github::pull_request_content::DELETED_COMMENT,
    };
    let asked = Asking::Thread {
        repository: item.repository.clone(),
        number: item.number,
    };
    match env.github.asking(asked, || {
        send_with::<serde_json::Value>(env, item_write, before_send, on_refused)
    }) {
        Ok(sent) => Ok(sent.subject),
        Err(SendFailure::Unconfirmed { subject, .. }) => Ok(subject),
        Err(other) => Err(other),
    }
}

/// Sends a delete of Pending review `review` on `item` (#416). An answer that doesn't confirm the deletion
/// is unconfirmed, so the caller reads the exact review back.
pub(super) fn discard_review(
    env: &mut WriteEnv<'_>,
    (item, review): (&Item, &NodeId),
    mut on_refused: impl FnMut(&mut StatusBoard, &Error),
) -> Result<(), SendFailure> {
    let item_write = ItemWrite {
        repository: item.repository.clone(),
        number: item.number,
        write: ToItem::DeleteReview {
            review: review.clone(),
        },
        selection: DELETED_REVIEW,
    };
    let asked = Asking::Discard {
        repository: item.repository.clone(),
        number: item.number,
    };
    let sent = env.github.asking(asked, || {
        send_with::<DeletedReviewAnswer>(env, item_write, |_, _| Ok(()), &mut on_refused)
    })?;
    let unconfirmed = SendFailure::Unconfirmed {
        subject: sent.subject,
        began: sent.began,
    };
    sent.answer.deleted(review).map_err(|problem| {
        log::warn!(
            "GitHub's DeletePullRequestReview answer confirmed nothing: {}",
            problem.message
        );
        unconfirmed
    })
}

pub(super) fn resolve_close(
    env: &WriteEnv<'_>,
    (item, action): (&Item, CloseAction),
) -> Result<Close, Error> {
    let reason = match action {
        CloseAction::Completed => IssueCloseReason::Completed,
        CloseAction::NotPlanned => IssueCloseReason::NotPlanned,
        CloseAction::PullRequest => return Ok(Close::PullRequest),
        CloseAction::Duplicate { repository, number } => {
            let source = writable(env.settings, env.reader, &item.repository, item.number)?;
            validate_duplicate_target(item, &repository, number)?;
            let canonical = env.github.canonical_issue(&repository, number)?;
            if &canonical == source.subject() {
                return Err(self_duplicate_error());
            }
            IssueCloseReason::Duplicate { canonical }
        }
    };
    Ok(Close::Issue(reason))
}

pub(super) fn close_item(
    env: &mut WriteEnv<'_>,
    (item, close): (&Item, &Close),
    before_send: impl FnOnce(&NodeId) -> Result<(), Error>,
    on_refused: impl FnOnce(&mut StatusBoard, &Error),
) -> Result<CloseFacts, SendFailure> {
    let fragment = close.fragment();
    let item_write = ItemWrite {
        repository: item.repository.clone(),
        number: item.number,
        write: close.write(),
        selection: close.selection(&fragment),
    };
    let sent = send_with::<CloseAnswer>(
        env,
        item_write,
        |subject, _| before_send(subject),
        on_refused,
    )?;
    if let Some(observed) = sent.answer.facts()
        && observed.is(&item.repository, item.number)
        && close.matches(&observed)
    {
        return Ok(observed);
    }
    Err(SendFailure::Unconfirmed {
        subject: sent.subject,
        began: sent.began,
    })
}

/// The state the store last confirmed for review thread `thread` of `item`, or why Tsugiki can't send a
/// change to it.
pub(super) fn thread_state(
    reader: &StoreReader,
    item: &Item,
    thread: &ThreadId,
) -> Result<ThreadState, Error> {
    reader
        .thread_state(&item.repository, item.number, thread)?
        .ok_or_else(|| {
            Error::new(
                ErrorKind::Conflict,
                "Tsugiki hasn't read this review thread from GitHub yet. Open the PR again, and try once \
                 it has.",
            )
        })
}

/// Resolves or unresolves review thread `thread` of `item`, and gives GitHub's state once it answers with the
/// desired resolution. An answer that doesn't confirm the change is unconfirmed, so the caller reads the
/// thread back (#399).
pub(super) fn change_thread(
    env: &mut WriteEnv<'_>,
    item: &Item,
    thread: &ThreadId,
    action: ThreadAction,
) -> Result<ThreadState, SendFailure> {
    let _confirmed = thread_state(env.reader, item, thread).map_err(SendFailure::BeforeSend)?;
    let node = thread.node().clone();
    let item_write = ItemWrite {
        repository: item.repository.clone(),
        number: item.number,
        write: match action {
            ThreadAction::Resolve => ToItem::ResolveReviewThread { thread: node },
            ThreadAction::Unresolve => ToItem::UnresolveReviewThread { thread: node },
        },
        selection: THREAD_STATE,
    };
    let asked = Asking::Thread {
        repository: item.repository.clone(),
        number: item.number,
    };
    let sent = env.github.asking(asked, || {
        send_with::<ThreadAnswer>(env, item_write, |_, _| Ok(()), |_, _| {})
    })?;
    match sent.answer.state() {
        Ok(state) if state.id == *thread && state.resolution == action.resolution() => Ok(state),
        Ok(_) | Err(_) => Err(SendFailure::Unconfirmed {
            subject: sent.subject,
            began: sent.began,
        }),
    }
}

/// The head and Viewed state the store last confirmed for file `path` of `item`, or why Tsugiki can't send
/// a change to it.
pub(super) fn viewed_state(
    reader: &StoreReader,
    item: &Item,
    path: &str,
) -> Result<(CommitSha, Viewed), Error> {
    let missing = || {
        Error::new(
            ErrorKind::Conflict,
            "Tsugiki hasn't read this file's Viewed state from GitHub yet. Open the PR again, and try \
             once it has.",
        )
    };
    let snapshot = reader
        .pull_request_viewed(&item.repository, item.number)?
        .ok_or_else(missing)?;
    let state = snapshot.files.get(path).copied().ok_or_else(missing)?;
    Ok((snapshot.head, state))
}

/// Marks file `path` of `item` Viewed, or takes the mark off, at snapshot `head`, and gives the state
/// GitHub's answer confirms. An answer that doesn't confirm the change is unconfirmed, so the caller reads
/// the mark back (#583).
pub(super) fn change_viewed(
    env: &mut WriteEnv<'_>,
    item: &Item,
    (path, head, action): (&str, &CommitSha, ViewedAction),
) -> Result<Viewed, SendFailure> {
    let item_write = ItemWrite {
        repository: item.repository.clone(),
        number: item.number,
        write: match action {
            ViewedAction::Mark => ToItem::MarkFileAsViewed {
                path: path.to_owned(),
            },
            ViewedAction::Unmark => ToItem::UnmarkFileAsViewed {
                path: path.to_owned(),
            },
        },
        selection: FILE_VIEWED,
    };
    let asked = Asking::Viewed {
        repository: item.repository.clone(),
        number: item.number,
    };
    let sent = env.github.asking(asked, || {
        send_with::<ViewedAnswer>(
            env,
            item_write,
            |_, _| Ok(()),
            |board, problem| {
                board.problem(problem.clone());
            },
        )
    })?;
    match sent.answer.pull_request() {
        Ok((id, answer_head)) if id == sent.subject.as_str() && answer_head == head => {
            Ok(action.state())
        }
        Ok(_) | Err(_) => Err(SendFailure::Unconfirmed {
            subject: sent.subject,
            began: sent.began,
        }),
    }
}

/// Saves GitHub's Viewed state of file `path` of `item` at `head`, when the store still keeps that head
/// (#583).
pub(super) fn save_viewed(
    store: &Store,
    item: &Item,
    (path, head, state): (&str, &CommitSha, Viewed),
) -> Result<(), Error> {
    store
        .save_file_viewed((&item.repository, item.number), (head, path, state))
        .map_err(|problem| {
            Error::new(
                problem.kind,
                &format!(
                    "GitHub accepted the change, but Tsugiki couldn't save it. {}",
                    problem.message
                ),
            )
        })
}

/// Saves GitHub's state of a review thread, and advances Last seen on its PR to `seen_at` (#379, #399).
pub(super) fn save_thread(
    store: &Store,
    item: &Item,
    state: &ThreadState,
    seen_at: OffsetDateTime,
) -> Result<(), Error> {
    store
        .save_thread_resolution((&item.repository, item.number), state, seen_at)
        .map_err(|problem| {
            Error::new(
                problem.kind,
                &format!(
                    "GitHub accepted the change, but Tsugiki couldn't save it. {}",
                    problem.message
                ),
            )
        })
}

/// Saves GitHub's accepted review thread write, clears the matching Unsent text revision and advances Last
/// seen to `seen_at` (#400).
pub(super) fn save_review_write(
    store: &Store,
    item: &Item,
    accepted: AcceptedReviewWrite,
    (place, revision, seen_at): (&UnsentPlace, UnsentRevision, OffsetDateTime),
) -> Result<ConversationSaved, Error> {
    store
        .save_accepted_review_write(
            (&item.repository, item.number),
            accepted,
            (place, revision, seen_at),
        )
        .map_err(|problem| {
            Error::new(
                ErrorKind::WriteOutcomeUnknown,
                &format!(
                    "GitHub accepted the review comment, but Tsugiki couldn't save it. {}",
                    problem.message
                ),
            )
        })
}

/// Saves a confirmed Submit, clears the matching Submit summary revision and Sending record and advances
/// Last seen to `seen_at` (#402). Saying the outcome is unknown when the save fails keeps the Sending
/// record, so the read-back can confirm the Submit again.
pub(super) fn save_submitted(
    store: &Store,
    item: &Item,
    submitted: SubmittedReview,
    (place, revision, seen_at): (&UnsentPlace, Option<UnsentRevision>, OffsetDateTime),
) -> Result<ConversationSaved, Error> {
    store
        .save_submitted_review(
            (&item.repository, item.number),
            submitted,
            (place, revision, seen_at),
        )
        .map_err(|problem| {
            Error::new(
                ErrorKind::WriteOutcomeUnknown,
                &format!(
                    "GitHub accepted the Submit, but Tsugiki couldn't save it. {}",
                    problem.message
                ),
            )
        })
}

/// Saves a confirmed discard of Pending review `review` and advances Last seen to `seen_at` (#416).
pub(super) fn save_discarded(
    store: &Store,
    item: &Item,
    review: &NodeId,
    seen_at: OffsetDateTime,
) -> Result<(), Error> {
    store
        .save_discarded_review((&item.repository, item.number), review, seen_at)
        .map_err(|problem| {
            Error::new(
                ErrorKind::WriteOutcomeUnknown,
                &format!(
                    "GitHub deleted the review, but Tsugiki couldn't save it. {}",
                    problem.message
                ),
            )
        })
}

/// Saves or clears a composer's Unsent text at `revision` (#394).
pub(super) fn save_comment(
    store: &Store,
    item: &Item,
    comment: IssueComment,
    (revision, seen_at, close): (Option<UnsentRevision>, OffsetDateTime, Option<CloseAction>),
) -> Result<(), Error> {
    store
        .save_accepted_comment(
            (&item.repository, item.number),
            comment,
            (revision, seen_at, close),
        )
        .map_err(|problem| {
            Error::new(
                ErrorKind::WriteOutcomeUnknown,
                &format!("GitHub accepted the comment. {}", problem.message),
            )
        })
}

/// The error of a write to item `number` of `repository` that Tsugiki didn't send, for `why`.
fn refused(why: Unwritable, repository: &RepositoryName, number: u32) -> Error {
    let (kind, why) = match why {
        Unwritable::ReadOnly(ReadOnly::Chosen) => (
            ErrorKind::WriteRefused,
            format!("you chose Read-only in {repository}'s settings"),
        ),
        Unwritable::ReadOnly(ReadOnly::Token) => (
            ErrorKind::WriteRefused,
            format!("your token can't write to {repository}"),
        ),
        // Tsugiki's copy is behind what the write needs, and GitHub may well have the item.
        Unwritable::Unread => (
            ErrorKind::Conflict,
            format!(
                "it hasn't read #{number} of {repository} from GitHub yet. Open it again, and send once it \
                 has"
            ),
        ),
    };
    Error::new(kind, &format!("Tsugiki sent nothing, as {why}."))
}

/// Records a comment through the live write path on the repository's dedicated fixture PR.
///
/// # Errors
///
/// Returns an error when GitHub or the store fails while the comment is read, posted or saved on the
/// fixture PR.
#[cfg(any(test, feature = "testing"))]
pub fn record_fixture_comment(github: &GitHub, path: &std::path::Path) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let content = github
        .pull_request_content(&item.repository, item.number)?
        .content;
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let mut env = WriteEnv {
        github,
        settings: &settings,
        store: &store,
        reader: &reader,
        board: &mut board,
    };
    let result = store
        .save_issue_content(&item.repository, item.number, content.conversation)
        .and_then(|()| {
            post_comment(
                &mut env,
                (&item, "Conversation write fixture."),
                |_, _| Ok(()),
                |_, _| {},
            )
            .map_err(SendFailure::problem)
            .and_then(|comment| {
                save_comment(
                    &store,
                    &item,
                    comment,
                    (None, OffsetDateTime::now_utc(), None),
                )
            })
        });
    open.close();
    store.close();
    result
}

/// Records both review thread mutations through the live write path on the repository's dedicated fixture
/// PR, one after the other, and returns the thread to its starting resolution once both succeed.
///
/// # Errors
///
/// Returns an error when the fixture PR has no review thread the user may change (`Conflict`), or when
/// GitHub or the store fails while resolving or unresolving it and saving the result.
#[cfg(any(test, feature = "testing"))]
pub fn record_fixture_thread_resolution(
    github: &GitHub,
    path: &std::path::Path,
) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    let (thread, first) = read
        .content
        .reviews
        .iter()
        .flat_map(|review| &review.threads)
        .chain(&read.content.pending)
        .find_map(|thread| thread.action.map(|action| (thread.id.clone(), action)))
        .ok_or_else(|| {
            Error::new(
                ErrorKind::Conflict,
                "The fixture PR has no review thread the user may change.",
            )
        })?;
    let second = match first {
        ThreadAction::Resolve => ThreadAction::Unresolve,
        ThreadAction::Unresolve => ThreadAction::Resolve,
    };
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        let mut env = WriteEnv {
            github,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        for action in [first, second] {
            let state =
                change_thread(&mut env, &item, &thread, action).map_err(SendFailure::problem)?;
            save_thread(&store, &item, &state, OffsetDateTime::now_utc())?;
        }
        Ok(())
    });
    open.close();
    store.close();
    result
}

/// Records a new review thread through the live write path on the repository's dedicated fixture PR.
///
/// # Errors
///
/// Returns an error when GitHub or the store fails while reading, creating or saving the thread on the
/// fixture PR, or when GitHub refuses the write.
#[cfg(any(test, feature = "testing"))]
pub fn record_fixture_review_thread(
    github: &GitHub,
    path: &std::path::Path,
    (target, body): (NewThreadTarget, &str),
) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        let mut env = WriteEnv {
            github,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        let accepted =
            post_review_thread(&mut env, (&item, &target, body), |_, _| Ok(()), |_, _| {})
                .map_err(SendFailure::problem)?;
        let place = UnsentPlace::NewThread {
            number: item.number,
            target,
        };
        save_review_write(
            &store,
            &item,
            accepted,
            (&place, UnsentRevision::new(1), OffsetDateTime::now_utc()),
        )
        .map(|_| ())
    });
    open.close();
    store.close();
    result
}

/// Records a Comment now thread through the live write path on the repository's dedicated fixture PR
/// (#419). The maintainer makes sure the fixture PR has no Pending review of theirs first, as the
/// send refuses one.
///
/// # Errors
///
/// Returns an error when the fixture PR has no head (`Conflict`), or when GitHub or the store fails
/// while reading, creating or saving the thread, or when GitHub refuses the write.
#[cfg(any(test, feature = "testing"))]
pub fn record_fixture_comment_now(
    github: &GitHub,
    path: &std::path::Path,
    (target, body): (NewThreadTarget, &str),
) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    let commit_oid = read.content.head.clone().ok_or_else(|| {
        Error::new(
            ErrorKind::Conflict,
            "The fixture PR has no head to comment on.",
        )
    })?;
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        let mut env = WriteEnv {
            github,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        let accepted = post_comment_now_thread(
            &mut env,
            (&item, &commit_oid, &target, body),
            |_, _| Ok(()),
            |_, _| {},
        )
        .map_err(SendFailure::problem)?;
        let place = UnsentPlace::NewThread {
            number: item.number,
            target,
        };
        save_review_write(
            &store,
            &item,
            accepted,
            (&place, UnsentRevision::new(1), OffsetDateTime::now_utc()),
        )
        .map(|_| ())
    });
    open.close();
    store.close();
    result
}

/// Records a reply to the fixture PR's first review thread through the live write path.
///
/// # Errors
///
/// Returns an error when the fixture PR has no review thread (`Conflict`), when no pending review exists
/// and one can't be started or saved, or when GitHub or the store fails while replying and saving.
#[expect(
    clippy::too_many_lines,
    reason = "the recording is one end-to-end scenario: read the fixture PR, open the store, reply \
              through the live path and save, kept together so the order reads in one place"
)]
#[cfg(any(test, feature = "testing"))]
pub fn record_fixture_review_reply(
    github: &GitHub,
    path: &std::path::Path,
    body: &str,
) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    let thread = read
        .content
        .threads()
        .map(|thread| thread.id.clone())
        .next()
        .ok_or_else(|| {
            Error::new(
                ErrorKind::Conflict,
                "The fixture PR has no review thread to reply in.",
            )
        })?;
    let (pending_review, head) = (
        read.content.pending_review_id.clone(),
        read.content.head.clone(),
    );
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        let mut env = WriteEnv {
            github,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        let review = if let Some(review) = pending_review {
            review
        } else {
            let review = start_pending_review(&mut env, &item, head.as_ref(), |_, _| {})
                .map_err(SendFailure::problem)?;
            store.save_pending_review_id((&item.repository, item.number), &review.id)?;
            review.id
        };
        let accepted = post_review_reply(
            &mut env,
            (&item, Some(&review), &thread, body),
            |_, _| Ok(()),
            |_, _| {},
        )
        .map_err(SendFailure::problem)?;
        let place = UnsentPlace::Reply {
            number: item.number,
            thread,
        };
        save_review_write(
            &store,
            &item,
            accepted,
            (&place, UnsentRevision::new(1), OffsetDateTime::now_utc()),
        )
        .map(|_| ())
    });
    open.close();
    store.close();
    result
}

/// Records both file Viewed mutations through the live write path on the repository's dedicated fixture PR,
/// one after the other, leaving the fixture file's Viewed state as it started.
///
/// # Errors
///
/// Returns an error when the fixture PR has no complete Viewed snapshot or no file whose Viewed mark
/// can be restored (`Conflict`), or when GitHub or the store fails while toggling it and saving.
#[expect(
    clippy::too_many_lines,
    reason = "the recording toggles the mark and restores it in one end-to-end scenario, kept together \
              so the toggle-and-restore order reads in one place"
)]
#[cfg(any(test, feature = "testing"))]
pub fn record_fixture_file_viewed(github: &GitHub, path: &std::path::Path) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    let snapshot = match read.viewed {
        crate::github::pull_request_content::ViewedRead::Complete(snapshot) => snapshot,
        crate::github::pull_request_content::ViewedRead::Unknown
        | crate::github::pull_request_content::ViewedRead::Partial(_) => {
            return Err(Error::new(
                ErrorKind::Conflict,
                "The fixture PR has no complete Viewed snapshot.",
            ));
        }
    };
    let (file, initial) = snapshot
        .files
        .iter()
        .find(|(_, state)| **state != Viewed::ChangedSinceViewed)
        .map(|(file, state)| (file.clone(), *state))
        .ok_or_else(|| {
            Error::new(
                ErrorKind::Conflict,
                "The fixture PR has no file whose Viewed mark can be restored.",
            )
        })?;
    let (first, second) = if initial == Viewed::Viewed {
        (ViewedAction::Unmark, ViewedAction::Mark)
    } else {
        (ViewedAction::Mark, ViewedAction::Unmark)
    };
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let head = snapshot.head.clone();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        store
            .save_pull_request_viewed(&item.repository, item.number, snapshot)
            .and_then(|()| {
                let mut env = WriteEnv {
                    github,
                    settings: &settings,
                    store: &store,
                    reader: &reader,
                    board: &mut board,
                };
                for action in [first, second] {
                    let state = change_viewed(&mut env, &item, (&file, &head, action))
                        .map_err(SendFailure::problem)?;
                    save_viewed(&store, &item, (&file, &head, state))?;
                }
                Ok(())
            })
    });
    open.close();
    store.close();
    result
}

/// Records a Submit of the fixture PR's Pending review through the live write path (#402). The
/// recording starts its Pending review on github.com, or with a draft thread first: recording all
/// three choices one after the other needs a fresh Pending review for each, so the maintainer
/// discards the submitted review's drafts on github.com between runs, or starts a new one with a
/// thread write.
///
/// # Errors
///
/// Returns an error when the fixture PR has no known Pending review to submit (`Conflict`), or when
/// GitHub or the store fails while submitting it or saving the result.
#[cfg(any(test, feature = "testing"))]
pub fn record_fixture_submit(
    github: &GitHub,
    path: &std::path::Path,
    (event, body): (SubmitEvent, Option<&str>),
) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        let review = pending_review_id(&reader, &item)?;
        let mut env = WriteEnv {
            github,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        let submitted = submit_review(
            &mut env,
            (&item, &SubmitTarget::Pending { review }, event, body),
            |_, _| Ok(()),
            |_, _| {},
        )
        .map_err(SendFailure::problem)?;
        let place = UnsentPlace::SubmitSummary {
            number: item.number,
        };
        save_submitted(
            &store,
            &item,
            submitted,
            (&place, None, OffsetDateTime::now_utc()),
        )
        .map(|_| ())
    });
    open.close();
    store.close();
    result
}

/// Records a direct Submit through the live write path (#1308, #1315): a new Review submitted in
/// one `addPullRequestReview` write, with no Pending review involved. The target is an open PR in
/// `sergey-miryanov/gcmon` authored by someone else, because GitHub refuses an Approve on the
/// maintainer's own PR (#1173); a Dependabot version-bump PR there is the recording's PR. The
/// maintainer makes sure GitHub shows no Pending review of theirs on it first. The recording lands
/// under `pr-1173/direct-submit-approve/` beside the other write fixtures, and its PR fields are
/// scrubbed onto the stand-in seeds the replay test uses (see `replays_the_direct_submit_recording`).
///
/// # Errors
///
/// Returns an error when the recording PR already has a known Pending review to submit over
/// (`Conflict`), or when GitHub or the store fails while submitting it or saving the result.
#[cfg(any(test, feature = "testing"))]
pub fn record_fixture_direct_submit(
    github: &GitHub,
    path: &std::path::Path,
    (event, body): (SubmitEvent, Option<&str>),
) -> Result<(), Error> {
    const RECORDING_PR: u32 = 278;
    let repository = RepositoryName::parse("sergey-miryanov/gcmon")?;
    let item = Item {
        repository,
        number: RECORDING_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    if read.content.pending_review_id.is_some() {
        return Err(Error::new(
            ErrorKind::Conflict,
            "The recording PR already has a Pending review. Discard it on github.com first.",
        ));
    }
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        let mut env = WriteEnv {
            github,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        let submitted = submit_review(
            &mut env,
            (&item, &SubmitTarget::New, event, body),
            |_, _| Ok(()),
            |_, _| {},
        )
        .map_err(SendFailure::problem)?;
        let place = UnsentPlace::SubmitSummary {
            number: item.number,
        };
        save_submitted(
            &store,
            &item,
            submitted,
            (&place, None, OffsetDateTime::now_utc()),
        )
        .map(|_| ())
    });
    open.close();
    store.close();
    result
}

/// Records a Discard of the fixture PR's Pending review through the live write path (#416). The
/// maintainer starts a Pending review on github.com first, as `record-submit-review` needs.
///
/// # Errors
///
/// Returns an error when the fixture PR has no known Pending review to discard (`Conflict`), or when
/// GitHub or the store fails while discarding it or saving the result.
#[cfg(any(test, feature = "testing"))]
pub fn record_fixture_discard(github: &GitHub, path: &std::path::Path) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        let review = pending_review_id(&reader, &item)?;
        let mut env = WriteEnv {
            github,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        discard_review(&mut env, (&item, &review), |_, _| {}).map_err(SendFailure::problem)?;
        save_discarded(&store, &item, &review, OffsetDateTime::now_utc())
    });
    open.close();
    store.close();
    result
}

/// Records an edit of a draft in the fixture PR's Pending review through the live write path (#417). The
/// maintainer starts a Pending review with a draft on github.com first, as `record-discard-review` needs.
///
/// # Errors
///
/// Returns an error when the fixture PR has no draft comment in its Pending review (`NotFound`), when
/// the store knows no Pending review for it yet (`Conflict`), or when GitHub or the store fails while
/// editing and saving it.
#[expect(
    clippy::too_many_lines,
    reason = "the recording is one end-to-end scenario: find the draft, open the store, edit through \
              the live path and save, kept together so the order reads in one place"
)]
#[cfg(any(test, feature = "testing"))]
pub fn record_fixture_edit_draft(github: &GitHub, path: &std::path::Path) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    const EDITED: &str = "Fixture edited draft.";
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    let draft = std::iter::once(&read.content.pending)
        .flat_map(|threads| threads.iter())
        .flat_map(|thread| &thread.comments)
        .chain(
            read.content
                .reviews
                .iter()
                .flat_map(|review| &review.threads)
                .flat_map(|thread| &thread.comments),
        )
        .find_map(|comment| {
            (comment.submission == Submission::Pending)
                .then(|| comment.draft.clone())
                .flatten()
        })
        .ok_or_else(|| {
            Error::new(
                ErrorKind::NotFound,
                "The fixture PR has no draft comment in its Pending review. Add a draft on the fixture \
                 PR first.",
            )
        })?;
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        let review = pending_review_id(&reader, &item)?;
        let mut env = WriteEnv {
            github,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        let accepted = update_review_comment(
            &mut env,
            (&item, &review, &draft, EDITED),
            |_, _| Ok(()),
            |_, _| {},
        )
        .map_err(SendFailure::problem)?;
        let place = UnsentPlace::DraftEdit { draft };
        save_review_write(
            &store,
            &item,
            accepted,
            (&place, UnsentRevision::new(1), OffsetDateTime::now_utc()),
        )
        .map(|_| ())
    });
    open.close();
    store.close();
    result
}

/// Records an edit of a posted Conversation comment on the fixture PR through the live write path
/// (#1327, #1329). The comment is the viewer's own first Conversation comment among the last 30 the
/// fixture read returned; each run edits that real comment to "Fixture edited comment.".
///
/// # Errors
///
/// Returns an error when no Conversation comment by the viewer is among the last 30 the fixture read
/// returned (`NotFound`), or when GitHub or the store fails while editing and saving it.
#[expect(
    clippy::too_many_lines,
    reason = "the recording is one end-to-end scenario: find the comment, open the store, edit through \
              the live path and save, kept together so the order reads in one place"
)]
#[cfg(any(test, feature = "testing"))]
pub fn record_fixture_edit_posted(github: &GitHub, path: &std::path::Path) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    const EDITED: &str = "Fixture edited comment.";
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    let viewer = github.viewer()?;
    let comment = read
        .content
        .conversation
        .comments
        .iter()
        .find_map(|comment| {
            (comment.comment.author.as_ref() == Some(&viewer.login))
                .then(|| comment.node.clone())
                .flatten()
        })
        .ok_or_else(|| {
            Error::new(
                ErrorKind::NotFound,
                "No Conversation comment by the viewer is among the fixture PR's last 30 comments. \
                 Post one on the fixture PR first.",
            )
        })?;
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        let mut env = WriteEnv {
            github,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        let accepted = update_issue_comment(
            &mut env,
            (&item, &comment, EDITED),
            |_, _| Ok(()),
            |_, _| {},
        )
        .map_err(SendFailure::problem)?;
        let place = UnsentPlace::PostedEdit { comment };
        save_posted_edit(
            &store,
            &item,
            accepted,
            (&place, UnsentRevision::new(1), OffsetDateTime::now_utc()),
        )
    });
    open.close();
    store.close();
    result
}

/// Records an edit of a submitted review comment on the fixture PR through the live write path
/// (#1327, #1329). The comment is the viewer's own first submitted comment among the last 100
/// Reviews and last 100 threads (the first 100 comments of each) the fixture read returned; each
/// run edits that real comment to "Fixture edited submitted comment.".
///
/// # Errors
///
/// Returns an error when no submitted review comment by the viewer is among those Reviews and
/// threads the read returned (`NotFound`), or when GitHub or the store fails while editing and
/// saving it.
#[expect(
    clippy::too_many_lines,
    reason = "the recording is one end-to-end scenario: find the comment, open the store, edit through \
              the live path and save, kept together so the order reads in one place"
)]
#[cfg(any(test, feature = "testing"))]
pub fn record_fixture_edit_submitted(github: &GitHub, path: &std::path::Path) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    const EDITED: &str = "Fixture edited submitted comment.";
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    let viewer = github.viewer()?;
    let comment = read
        .content
        .reviews
        .iter()
        .flat_map(|review| review.threads.iter())
        .flat_map(|thread| thread.comments.iter())
        .find_map(|comment| {
            (comment.submission == Submission::Submitted
                && comment.comment.author.as_ref() == Some(&viewer.login))
            .then(|| comment.posted.clone())
            .flatten()
        })
        .ok_or_else(|| {
            Error::new(
                ErrorKind::NotFound,
                "No submitted review comment by the viewer is among the fixture PR's last 100 \
                 Reviews and last 100 threads. Submit one on the fixture PR first.",
            )
        })?;
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        let mut env = WriteEnv {
            github,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        let accepted = update_submitted_review_comment(
            &mut env,
            (&item, &comment, EDITED),
            |_, _| Ok(()),
            |_, _| {},
        )
        .map_err(SendFailure::problem)?;
        let place = UnsentPlace::SubmittedEdit { comment };
        save_review_write(
            &store,
            &item,
            accepted,
            (&place, UnsentRevision::new(1), OffsetDateTime::now_utc()),
        )
        .map(|_| ())
    });
    open.close();
    store.close();
    result
}

/// Records an edit of the fixture PR's title and description through the live write path (#1328): it
/// changes both, records that answer, then changes them back, so the fixture PR reads as it did. The
/// restoring edit goes through `restore`, which the recording caller gives a transport that records
/// nothing, since one recording is kept per operation.
///
/// # Errors
///
/// Returns an error when GitHub or the store fails while editing and saving the title and description.
#[expect(
    clippy::too_many_lines,
    reason = "the recording is one end-to-end scenario: read the PR, edit both parts, save, restore \
              them, kept together so the order reads in one place"
)]
#[cfg(any(test, feature = "testing"))]
pub fn record_fixture_edit_item(
    github: &GitHub,
    restore: &GitHub,
    path: &std::path::Path,
) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    const EDITED_TITLE: &str = "Permanent GitHub write fixture for tests (edited)";
    const EDITED_BODY: &str = "Fixture edited description.";
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    let original_body = read.content.conversation.body.clone();
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        let saved_facts = store.save_pull_requests(
            &item.repository,
            vec![crate::facts::pull_requests::PullRequestFacts {
                title: "Permanent GitHub write fixture for tests".to_owned(),
                ..crate::testing::pr_facts(FIXTURE_PR)
            }],
        );
        saved_facts?;
        let title_place = UnsentPlace::ItemTitle {
            number: item.number,
        };
        let body_place = UnsentPlace::ItemBody {
            number: item.number,
        };
        let mut env = WriteEnv {
            github,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        let accepted = update_item_with(
            &mut env,
            (&item, Some(EDITED_TITLE), Some(EDITED_BODY)),
            (EDITED_TITLE, EDITED_BODY),
            |_, _| Ok(()),
            |_, _| {},
        )
        .map_err(SendFailure::problem)?;
        let saved_edit = save_item_edit(
            &store,
            &item,
            accepted,
            &title_place,
            UnsentRevision::new(1),
            &body_place,
            UnsentRevision::new(1),
            OffsetDateTime::now_utc(),
        );
        saved_edit?;
        let mut env = WriteEnv {
            github: restore,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        let restored = update_item_with(
            &mut env,
            (
                &item,
                Some("Permanent GitHub write fixture for tests"),
                Some(original_body.as_str()),
            ),
            (
                "Permanent GitHub write fixture for tests",
                original_body.as_str(),
            ),
            |_, _| Ok(()),
            |_, _| {},
        )
        .map_err(SendFailure::problem)?;
        save_item_edit(
            &store,
            &item,
            restored,
            &title_place,
            UnsentRevision::new(2),
            &body_place,
            UnsentRevision::new(2),
            OffsetDateTime::now_utc(),
        )
    });
    open.close();
    store.close();
    result
}

#[cfg(test)]
mod tests;
