//! The settlement of writes whose outcome GitHub left unknown: each sent write's read-back, the
//! queue that runs them ahead of new writes, and the checks restored from Sending records saved
//! before a restart. A check confirms what GitHub accepted and saves it through the write's own
//! path, or leaves the Sending record for the next try.

use std::collections::VecDeque;
use std::time::Instant;

use time::OffsetDateTime;

use crate::error::{Error, ErrorKind};
use crate::facts::CommitSha;
use crate::facts::pull_request_content::{
    AcceptedReviewWrite, NewThreadTarget, ReviewId, Submission, ThreadAction, ThreadId,
    ViewedAction,
};
use crate::facts::pull_requests::{LatestReview, NodeId, ReviewState, SubmitEvent};
use crate::facts::unsent::{
    CloseAction, DraftId, PendingClosePhase, PendingCommentCheck, PendingCommentClose,
    PendingWriteTarget, PostedId, UnsentKey, UnsentPlace, UnsentRevision,
};
use crate::fetching::{Item, WriteAction, WriteAsk, WriteWait};
use crate::github::GitHub;
use crate::github::close::Close;
use crate::github::issue_content::{AcceptedItemEdit, CommentMatch};
use crate::github::pull_request_content::{
    ReadBackReviewComment, ReviewReplyMatch, ReviewThreadMatch, normalized_markdown,
};
use crate::login::Login;
use crate::status::StatusBoard;
use crate::store::{CloseRowUpdate, Snapshot, Store, StoreReader};

use super::super::read_only::ThreadParts;
use super::super::write;
use super::{
    CloseTracked, PendingStop, Reading, Refreshes, WriteContext, answer, close_request,
    comment_request, discard_request, hand_over_head, keep_close, keep_comment, keep_reply,
    keep_review_write, keep_thread, keep_viewed, refresh_item, report_store_error,
    returned_placement, save_new_thread, send_close_action, send_write, submit_request,
    tell_problem, thread_request, viewed_request, written_item,
};

/// A Submit read-back's verdict: the confirmed Review's ID and state, and the PR's review requests
/// and latest reviews as GitHub named them beside it.
type SubmitVerdict = (NodeId, ReviewState, Vec<Login>, Vec<LatestReview>);

/// What a Comment now thread's read-back matches (#419), beside the sent time and body the check
/// carries: the PR subject, the sending account and time, and the mapped target with its baseline.
struct CommentNowThreadCheck<'a> {
    revision: &'a UnsentRevision,
    subject: &'a NodeId,
    account: &'a Option<Login>,
    since: &'a OffsetDateTime,
    body: &'a str,
    anchor: &'a NewThreadTarget,
    target: &'a NewThreadTarget,
    target_branch: Option<&'a str>,
    baseline: Option<ReviewId>,
}

pub(super) struct PendingWrite {
    pub(super) item: Item,
    pub(super) sent_at: OffsetDateTime,
    /// Present for a send started in this run; absent for a persisted check recovered after restart (#394).
    pub(super) wait: Option<WriteWait>,
    pub(super) read_back: ReadBack,
}

pub(super) enum ReadBack {
    Comment {
        revision: UnsentRevision,
        subject: NodeId,
        account: Option<Login>,
        since: OffsetDateTime,
        body: String,
        close: Option<CloseAction>,
    },
    /// A new review thread whose write may have reached GitHub (#732).
    NewThread {
        revision: UnsentRevision,
        subject: NodeId,
        account: Option<Login>,
        since: OffsetDateTime,
        body: String,
        /// The composer key's target, which keeps the original anchor when #401 remaps the line.
        anchor: NewThreadTarget,
        /// The target sent to GitHub, whose coordinates read-back matches.
        target: NewThreadTarget,
        /// The PR's target branch when the write went out, for #401's returned-placement check.
        target_branch: Option<String>,
    },
    /// A reply in review thread `thread` of Pending review `review` whose write may have reached GitHub
    /// (#732, #409).
    Reply {
        revision: UnsentRevision,
        account: Option<Login>,
        since: OffsetDateTime,
        body: String,
        thread: ThreadId,
        /// The Pending review the reply was sent into, when the record saved it (#409).
        review: Option<NodeId>,
    },
    /// A close whose mutation may have reached GitHub (#397). Present as a tracked comment close it
    /// announces on `Unconfirmed` (#1355), so the locked composer shows at once; an untracked close
    /// stays quiet, as it names no Sending record and carries no comment close to explain.
    Close {
        subject: NodeId,
        close: Close,
        /// Present when this close belongs to a Comment and close flow (#397).
        comment_close: Option<CloseAction>,
    },
    /// A review thread whose resolve or unresolve may have reached GitHub (#399). A read-back that does
    /// not find the desired resolution finds the original one, since a thread is either resolved or open.
    /// The send stays quiet on `Unconfirmed` (#1355): the displayed resolution holds at its last
    /// confirmed value until the check's keep announces it.
    Thread {
        thread: ThreadId,
        action: ThreadAction,
        /// Whether the write has already been sent a second time after a read-back confirmed the original
        /// state.
        retried: bool,
    },
    /// A file's Viewed mark whose change may have reached GitHub (#583). The send stays quiet on
    /// `Unconfirmed` (#1355): the displayed mark holds at its last confirmed value until the check's
    /// keep announces it.
    Viewed {
        path: String,
        action: ViewedAction,
        /// Whether the write has already been sent a second time after a read-back confirmed the original
        /// state.
        retried: bool,
        /// The head of the snapshot the change was sent against.
        snapshot_head: CommitSha,
    },
    /// A Submit of Pending review `review` whose mutation may have reached GitHub (#402). The read-back
    /// matches that exact review's state; the mutation goes out once.
    Submit {
        revision: Option<UnsentRevision>,
        /// The Pending review's node ID, which the read-back matches.
        review: NodeId,
        event: SubmitEvent,
        /// The account that sent the Submit, whose latest review the confirmed save stands.
        account: Option<Login>,
    },
    /// A direct Submit whose mutation may have reached GitHub (#1308). The read-back matches a Review
    /// after `baseline`; the mutation goes out once.
    SubmitNew {
        revision: Option<UnsentRevision>,
        /// The ID of the sending account's latest submitted Review when the write went out.
        baseline: Option<ReviewId>,
        event: SubmitEvent,
        account: Option<Login>,
        body: String,
    },
    /// A delete of Pending review `review` whose mutation may have reached GitHub (#416). The read-back
    /// matches that exact review's state; the mutation goes out once. The send stays quiet on
    /// `Unconfirmed` (#1355): Discard names no Sending record to unlock, and the check announces on a
    /// confirmed save.
    Discard { review: NodeId },
    DraftDelete {
        draft: DraftId,
        review: NodeId,
        subject: NodeId,
    },
    /// An edit of draft comment `draft` in Pending review `review` whose mutation may have reached GitHub
    /// (#417). The read-back matches that exact draft ID and review.
    DraftEdit {
        revision: UnsentRevision,
        draft: DraftId,
        review: NodeId,
        body: String,
    },
    /// An edit of posted Conversation comment `comment` whose mutation may have reached GitHub (#1327).
    /// The read-back reads that exact comment back by node ID.
    PostedEdit {
        revision: UnsentRevision,
        comment: PostedId,
        body: String,
    },
    /// An edit of submitted review comment `comment` whose mutation may have reached GitHub (#1327).
    /// The read-back reads that exact comment back by node ID and requires it still submitted.
    SubmittedEdit {
        revision: UnsentRevision,
        comment: PostedId,
        body: String,
    },
    /// An edit of an item's title and body whose mutation may have reached GitHub (#1328). The
    /// read-back reads the item back by its node ID and compares both fields.
    ItemEdit {
        title_revision: UnsentRevision,
        body_revision: UnsentRevision,
        title: String,
        body: String,
    },
    /// A Comment now thread whose mutation may have reached GitHub (#419). The read-back matches the
    /// mapped anchor in a submitted Review after `baseline`; the mutation goes out once.
    CommentNowThread {
        revision: UnsentRevision,
        subject: NodeId,
        account: Option<Login>,
        since: OffsetDateTime,
        body: String,
        /// The composer key's target, which keeps the original anchor when #401 remaps the line.
        anchor: NewThreadTarget,
        /// The target sent to GitHub, whose coordinates read-back matches.
        target: NewThreadTarget,
        /// The PR's target branch when the write went out, for #401's returned-placement check.
        target_branch: Option<String>,
        /// The ID of the sending account's latest submitted Review when the write went out.
        baseline: Option<ReviewId>,
    },
    /// A Comment now reply whose mutation may have reached GitHub (#419). The read-back matches the
    /// thread alone, in whichever Review GitHub put it.
    CommentNowReply {
        revision: UnsentRevision,
        account: Option<Login>,
        since: OffsetDateTime,
        body: String,
        thread: ThreadId,
    },
}

pub(super) struct PendingFollowUpClose {
    pub(super) item: Item,
    pub(super) action: CloseAction,
    pub(super) sent_at: OffsetDateTime,
}

/// The parts, `WriteContext`, and store reader every checker of an active write takes.
pub(super) struct ActiveWrite<'a> {
    pub(super) parts: ThreadParts<'a>,
    pub(super) context: &'a WriteContext<'a>,
    pub(super) reader: &'a StoreReader,
}

pub(super) enum CheckOutcome {
    Done {
        result: Result<(), Error>,
        follow_up: Option<PendingFollowUpClose>,
    },
    /// The read-back confirmed the original state, and the retry's outcome is unknown. Read back once more,
    /// and stop retrying when that finds the original state still there.
    Again(ReadBack),
}

/// The verdict a read-back settles to, once `settle_read_back` has applied the `final_read_back` gate
/// (#1355): what the kind saves, what it refuses, or that the write sends once more. `Accepted` is what
/// `Confirmed` saves, which for a search read-back is the found value unwrapped from its `Option`.
enum Verdict<Accepted> {
    /// GitHub confirmed the write: save `Accepted` through the kind's `keep_*` and announce, done.
    Confirmed(Accepted),
    /// GitHub didn't: finish the unmatched check, refresh where the kind does, announce, and done `Err`.
    Refused(Refusal),
    /// GitHub didn't, and the refusal refreshes the item before it settles (Discard's submitted review):
    /// the kind's own settlement, without the refresh `Refused`'s unlock carries.
    RefusedAndRefresh(&'static str),
    /// This kind retries once after a read-back finds the original state (Thread, Viewed). The retry's
    /// outcome decides.
    RetryOnce,
}

/// Why a read-back refused, and how the refusal settles (#1355): most kinds finish their unmatched
/// check and announce; a few settle as the error the read-back itself is (Viewed's head change, final
/// like `final_read_back`), still shown on the board where the kind did before.
enum Refusal {
    /// Unlock the Sending record, refresh where the kind does, announce, and done `WriteRefused`.
    Unmatched(&'static str),
    /// As `Unmatched`, and refresh the item before settling (Discard's submitted review). Discard is
    /// the only kind that yields it, and it settles its own refusal: `Refresh` never reaches
    /// `unmatched_done`, whose arm for it asserts exactly that.
    Refresh(&'static str),
    /// Done `Err` with this failure, finished and announced as a final read-back does.
    Final(Error),
}

/// How a read-back failure the `final_read_back` gate calls final is handled (#1355).
#[derive(Clone, Copy, PartialEq, Eq)]
enum FinalRead {
    /// Settle the check done `Err` with the failure, without showing it.
    Settle,
    /// Settle the check done `Err` with the failure, and show it on the board too.
    Report,
    /// Return the failure like a transient one, leaving the Sending record locked for the next try:
    /// the gate does not apply. The search-based kinds (`Comment`, `NewThread`, `Reply`,
    /// `CommentNowThread`, `CommentNowReply`) take this, as their reads propagated every failure
    /// before this helper.
    Propagate,
}

/// Settles one read-back, once for every kind (#1355): perform the read, apply the `final_read_back`
/// gate, then dispatch on the kind's verdict.
///
/// - A transient read failure leaves the Sending record alone: the check returns `Err`, and the queue
///   keeps it locked for the next try.
/// - A failure the gate calls final settles the check as unreadable, done `Err` with that failure, its
///   displayed state left as it was. Shown on the board only where the kind did before: `report_final`
///   is the kind's, stated beside its `Verdict`. Under `FinalRead::Propagate` the gate does not apply
///   at all — the search-based kinds' reads propagated failures before this helper and still do, so a
///   final-kind failure there retries with the record locked, exactly as it did (#1355 review).
/// - A read-back that answers (found or not) goes to `judge`, which names the verdict: `Confirmed`
///   saves through the kind's `keep_*` inside `on_confirmed` (which announces), `Refused` finishes the
///   unmatched check, refreshes and announces in `on_refused`, and `RetryOnce` sends the write once
///   more in `on_retry`.
///
/// `read` is the kind's GitHub read (`read_back_*`, `find_*`, `read_back_review` and their kin), run
/// under the kind's `Asking` by the caller. The unlock is `finish_unmatched_comment_check` on the kind's
/// `UnsentKey` and revision, except `ItemEdit`, whose two places finish through
/// `finish_unmatched_item_edit`; a kind with no Sending record (Discard, Thread, Viewed, Close) names
/// its own settlement instead. Nothing here announces on a transient failure: the composer stays locked
/// in Checking, which the queue already told the window when the read-back was queued.
#[expect(
    clippy::too_many_arguments,
    reason = "the read, its gate, the verdict and the three settlements name one check; threading them through a struct would scatter one settlement"
)]
fn settle_read_back<Found, Accepted>(
    active: ActiveWrite<'_>,
    read: Result<Found, Error>,
    report_final: FinalRead,
    judge: impl FnOnce(Found) -> Verdict<Accepted>,
    on_confirmed: impl FnOnce(ActiveWrite<'_>, Accepted) -> Result<CheckOutcome, Error>,
    on_refused: impl FnOnce(ActiveWrite<'_>, Refusal) -> Result<CheckOutcome, Error>,
    on_retry: impl FnOnce(ActiveWrite<'_>) -> Result<CheckOutcome, Error>,
) -> Result<CheckOutcome, Error> {
    let found = match read {
        Ok(found) => found,
        Err(problem) if final_read_back(&problem) && report_final != FinalRead::Propagate => {
            if report_final == FinalRead::Report {
                active.parts.board.problem(problem.clone());
            }
            return Ok(CheckOutcome::Done {
                result: Err(problem),
                follow_up: None,
            });
        }
        Err(problem) => return Err(problem),
    };
    match judge(found) {
        Verdict::Confirmed(accepted) => on_confirmed(active, accepted),
        Verdict::Refused(refusal) => on_refused(active, refusal),
        Verdict::RefusedAndRefresh(message) => on_refused(active, Refusal::Refresh(message)),
        Verdict::RetryOnce => on_retry(active),
    }
}

/// The settlement a kind that never retries hands `settle_read_back` (#1355): its judge never yields
/// `RetryOnce` — only Thread and Viewed retry — so this is never called. If one somehow does, the
/// check settles done `Err` with the unknown outcome and the Sending record stays locked; a restart
/// restores the check from it, so the write is unsettled until then, not lost.
#[expect(
    clippy::unnecessary_wraps,
    reason = "its callers are the settlements `settle_read_back` calls, which return a Result"
)]
fn no_retry(active: ActiveWrite<'_>) -> Result<CheckOutcome, Error> {
    let _ = active;
    Ok(CheckOutcome::Done {
        result: Err(Error::write_outcome_unknown()),
        follow_up: None,
    })
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "its callers are the refusal closures `settle_read_back` calls, which return a Result"
)]
#[expect(
    clippy::unreachable,
    reason = "Refresh is constructed only by Discard's judge, which settles it in its own refusal closure; this is our judges' invariant, not GitHub data reaching a case that looked impossible"
)]
/// Settles a refusal through the checker's own settlement (#1355): an unmatched refusal finishes the
/// check through `settle`, a `Final` one settles done `Err` with the failure itself. The nine lines
/// of that match, repeated at every checker, live here once. `Refresh` never reaches here — Discard
/// is the only kind that yields it and settles it itself — so the arm asserts that instead of
/// silently dropping the refresh (#1355 review).
fn unmatched_done(
    refusal: Refusal,
    settle: impl FnOnce(&'static str) -> CheckOutcome,
) -> Result<CheckOutcome, Error> {
    match refusal {
        Refusal::Unmatched(message) => Ok(settle(message)),
        Refusal::Final(problem) => Ok(CheckOutcome::Done {
            result: Err(problem),
            follow_up: None,
        }),
        Refusal::Refresh(_) => {
            unreachable!("Refresh is Discard's alone and settles in its own closure")
        }
    }
}

/// Finishes `key`'s unmatched check at `revision`, refreshes `item` through `refresh`, announces the
/// change, and settles the check done `Err` with `message`: the refusal settlement every locked
/// composer shares (#1355). A `refresh` of `None` refreshes nothing, as the kinds whose read-back
/// already reread the item do.
#[expect(
    clippy::too_many_arguments,
    reason = "the item, its key and revision, the refresh and the message name one refusal settlement; threading them through a struct would scatter one settlement"
)]
fn refuse_unmatched(
    active: &mut ActiveWrite<'_>,
    item: &Item,
    key: &UnsentKey,
    revision: UnsentRevision,
    refresh: Option<fn(&ActiveWrite<'_>, &Item)>,
    message: &'static str,
) -> CheckOutcome {
    report_store_error(
        active.parts.board,
        active
            .parts
            .store
            .finish_unmatched_comment_check(key.clone(), revision),
    );
    if let Some(refresh) = refresh {
        refresh(active, item);
    }
    active.parts.board.changed(&written_item(item));
    CheckOutcome::Done {
        result: Err(Error::new(ErrorKind::WriteRefused, message)),
        follow_up: None,
    }
}

fn refresh_pr(active: &ActiveWrite<'_>, item: &Item) {
    active
        .context
        .refreshes
        .fetching
        .fetch_pull_request(item.repository.clone(), item.number);
}

fn refresh_item_of(active: &ActiveWrite<'_>, item: &Item) {
    refresh_item(&active.context.refreshes.fetching, active.reader, item);
}

impl PendingWrite {
    #[expect(
        clippy::too_many_lines,
        reason = "each ReadBack kind settles through its own checker here, so a new kind's dispatch is reviewed in one place"
    )]
    pub(super) fn check(&self, active: ActiveWrite<'_>) -> Result<CheckOutcome, Error> {
        match &self.read_back {
            ReadBack::Comment {
                revision,
                subject,
                account,
                since,
                body,
                close,
            } => self.check_comment(
                active,
                (
                    revision,
                    subject,
                    account,
                    since,
                    body.as_str(),
                    close.as_ref(),
                ),
            ),
            ReadBack::NewThread {
                revision,
                subject,
                account,
                since,
                body,
                anchor,
                target,
                target_branch,
            } => self.check_new_thread(
                active,
                (
                    revision,
                    subject,
                    account,
                    since,
                    body.as_str(),
                    anchor,
                    target,
                    target_branch.as_deref(),
                ),
            ),
            ReadBack::Reply {
                revision,
                account,
                since,
                body,
                thread,
                review,
            } => self.check_reply(
                active,
                (
                    revision,
                    account,
                    since,
                    body.as_str(),
                    thread,
                    review.as_ref(),
                ),
            ),
            ReadBack::Close {
                subject,
                close,
                comment_close,
            } => self.check_close(active, (subject, close, comment_close)),
            ReadBack::Thread {
                thread,
                action,
                retried,
            } => self.check_thread(active, (thread, action, *retried)),
            ReadBack::Viewed {
                path,
                action,
                retried,
                snapshot_head,
            } => self.check_viewed(active, (path.as_str(), action, *retried, snapshot_head)),
            ReadBack::DraftEdit {
                revision,
                draft,
                review,
                body,
            } => self.check_draft_edit(active, (revision, draft, review, body.as_str())),
            ReadBack::PostedEdit {
                revision,
                comment,
                body,
            } => self.check_posted_edit(active, (revision, comment, body.as_str())),
            ReadBack::SubmittedEdit {
                revision,
                comment,
                body,
            } => self.check_submitted_edit(active, (revision, comment, body.as_str())),
            ReadBack::ItemEdit {
                title_revision,
                body_revision,
                title,
                body,
            } => self.check_item_edit(
                active,
                (title_revision, body_revision, title.as_str(), body.as_str()),
            ),
            ReadBack::Submit {
                revision,
                review,
                event,
                account,
            } => self.check_submitted(active, (*revision, review, event, account.as_ref())),
            ReadBack::SubmitNew {
                revision,
                baseline,
                event,
                account,
                body,
            } => self.check_new_review(
                active,
                (
                    *revision,
                    baseline.as_ref(),
                    event,
                    account.as_ref(),
                    body.as_str(),
                ),
            ),
            ReadBack::DraftDelete {
                draft,
                review,
                subject,
            } => self.check_draft_delete(active, (draft, review, subject)),
            ReadBack::Discard { review } => self.check_discard(active, review),
            ReadBack::CommentNowThread {
                revision,
                subject,
                account,
                since,
                body,
                anchor,
                target,
                target_branch,
                baseline,
            } => self.check_comment_now_thread(
                active,
                CommentNowThreadCheck {
                    revision,
                    subject,
                    account,
                    since,
                    body: body.as_str(),
                    anchor,
                    target,
                    target_branch: target_branch.as_deref(),
                    baseline: *baseline,
                },
            ),
            ReadBack::CommentNowReply {
                revision,
                account,
                since,
                body,
                thread,
            } => self
                .check_comment_now_reply(active, (revision, account, since, body.as_str(), thread)),
        }
    }

    /// Settles a Submit read-back (#402, #1308) from `verdict`: a confirmed Review reads the PR back
    /// and saves through the shared submitted path, so the summary revision, the Sending record and
    /// Last seen settle in one commit with the original submission time; no verdict unlocks the
    /// summary as not sent. A read that fails leaves the Sending record for the next try.
    fn check_submit(
        &self,
        active: ActiveWrite<'_>,
        (item, revision, account, verdict): (
            &Item,
            Option<UnsentRevision>,
            Option<&Login>,
            Option<SubmitVerdict>,
        ),
    ) -> Result<CheckOutcome, Error> {
        let item_owned = item.clone();
        let sent_at = self.sent_at;
        settle_read_back(
            active,
            Ok(verdict),
            // No read happens here — the verdict arrived already read, and the PR read inside
            // `save_submitted` gates its own final failures (#1355 review).
            FinalRead::Propagate,
            |verdict| match verdict {
                Some(verdict) => Verdict::Confirmed(verdict),
                None => Verdict::Refused(Refusal::Unmatched("Not sent")),
            },
            |active, verdict| {
                Self::save_submitted(
                    active,
                    (verdict, account, revision, sent_at, item_owned.clone()),
                )
            },
            |active, refusal| {
                let ThreadParts { board, store, .. } = active.parts;
                unmatched_done(refusal, |message| {
                    settle_unmatched_submit(board, store, &item_owned, revision);
                    board.changed(&written_item(&item_owned));
                    CheckOutcome::Done {
                        result: Err(Error::new(ErrorKind::WriteRefused, message)),
                        follow_up: None,
                    }
                })
            },
            no_retry,
        )
    }

    /// Saves a confirmed Submit read-back through `keep_submitted`, reading the PR first and settling
    /// any final read failure as unmatched, as `check_submit` did inline (#1355).
    fn save_submitted(
        active: ActiveWrite<'_>,
        (verdict, account, revision, sent_at, item_owned): (
            SubmitVerdict,
            Option<&Login>,
            Option<UnsentRevision>,
            OffsetDateTime,
            Item,
        ),
    ) -> Result<CheckOutcome, Error> {
        let (review, state, requests, latest) = verdict;
        let ThreadParts {
            board,
            store,
            github,
        } = active.parts;
        let read_it = || github.pull_request_content(&item_owned.repository, item_owned.number);
        let read = github.asking(submit_request(&item_owned), read_it)?;
        let parts = (&read, active.reader, &item_owned, (requests, latest));
        let confirmed = (review, state, account);
        let submitted = match submitted_from_read(parts, confirmed) {
            Ok(submitted) => submitted,
            Err(problem) if final_read_back(&problem) => {
                // No stored facts to save through will not come from retrying: settle
                // the check, unlocking the summary, as a final read-back does.
                settle_unmatched_submit(board, store, &item_owned, revision);
                board.changed(&written_item(&item_owned));
                return Ok(CheckOutcome::Done {
                    result: Err(problem),
                    follow_up: None,
                });
            }
            Err(problem) => return Err(problem),
        };
        let place = UnsentPlace::SubmitSummary {
            number: item_owned.number,
        };
        let result = keep_submitted(
            ThreadParts {
                board,
                store,
                github,
            },
            active.context,
            &item_owned,
            (submitted, &place, revision, sent_at, false),
        );
        Ok(CheckOutcome::Done {
            result,
            follow_up: None,
        })
    }

    /// Settles a recovered `Comment` write's read-back.
    fn check_comment(
        &self,
        active: ActiveWrite<'_>,
        (revision, subject, account, since, body, close): (
            &UnsentRevision,
            &NodeId,
            &Option<Login>,
            &OffsetDateTime,
            &str,
            Option<&CloseAction>,
        ),
    ) -> Result<CheckOutcome, Error> {
        let item = self.item.clone();
        let key = UnsentKey::conversation(item.repository.clone(), item.number);
        let read = active.parts.github.find_posted_comment(
            subject,
            CommentMatch {
                body,
                since: *since,
                account: account.as_ref(),
            },
        );
        let sent_at = self.sent_at;
        let recovered = self.wait.is_none();
        settle_read_back(
            active,
            read,
            FinalRead::Propagate,
            |found| match found {
                Some(comment) => Verdict::Confirmed(comment),
                None => Verdict::Refused(Refusal::Unmatched("Not sent")),
            },
            |active, comment| {
                let ThreadParts { board, store, .. } = active.parts;
                let result = keep_comment(
                    board,
                    store,
                    &item,
                    (comment, *revision, sent_at, close.cloned()),
                );
                let follow_up = if result.is_ok() && recovered {
                    close.cloned().map(|action| PendingFollowUpClose {
                        item: item.clone(),
                        action,
                        sent_at,
                    })
                } else {
                    None
                };
                Ok(CheckOutcome::Done { result, follow_up })
            },
            |mut active, refusal| {
                unmatched_done(refusal, |message| {
                    refuse_unmatched(&mut active, &item, &key, *revision, None, message)
                })
            },
            no_retry,
        )
    }

    /// Settles a recovered `NewThread` write's read-back.
    fn check_new_thread(
        &self,
        active: ActiveWrite<'_>,
        (revision, subject, account, since, body, anchor, target, target_branch): (
            &UnsentRevision,
            &NodeId,
            &Option<Login>,
            &OffsetDateTime,
            &str,
            &NewThreadTarget,
            &NewThreadTarget,
            Option<&str>,
        ),
    ) -> Result<CheckOutcome, Error> {
        let item = self.item.clone();
        let place = UnsentPlace::NewThread {
            number: item.number,
            target: anchor.clone(),
        };
        let key = UnsentKey::new_thread(item.repository.clone(), item.number, anchor.clone());
        let read = active.parts.github.asking(thread_request(&item), || {
            active.parts.github.find_posted_review_thread(
                subject,
                ReviewThreadMatch {
                    body,
                    since: *since,
                    account: account.as_ref(),
                    target,
                },
            )
        });
        let sent_at = self.sent_at;
        settle_read_back(
            active,
            read,
            FinalRead::Propagate,
            |found| match found {
                Some(accepted) => Verdict::Confirmed(accepted),
                None => Verdict::Refused(Refusal::Unmatched("Not sent")),
            },
            |active, accepted| {
                let ThreadParts {
                    board,
                    store,
                    github,
                } = active.parts;
                let result = save_new_thread(
                    ThreadParts {
                        board,
                        store,
                        github,
                    },
                    active.context,
                    &item,
                    (accepted, target, target_branch, &place, *revision, sent_at),
                );
                Ok(CheckOutcome::Done {
                    result,
                    follow_up: None,
                })
            },
            |mut active, refusal| {
                unmatched_done(refusal, |message| {
                    refuse_unmatched(&mut active, &item, &key, *revision, None, message)
                })
            },
            no_retry,
        )
    }

    /// Settles a recovered `Reply` write's read-back.
    fn check_reply(
        &self,
        active: ActiveWrite<'_>,
        (revision, account, since, body, thread, review): (
            &UnsentRevision,
            &Option<Login>,
            &OffsetDateTime,
            &str,
            &ThreadId,
            Option<&NodeId>,
        ),
    ) -> Result<CheckOutcome, Error> {
        let item = self.item.clone();
        let place = UnsentPlace::Reply {
            number: item.number,
            thread: thread.clone(),
        };
        let key = UnsentKey::reply(item.repository.clone(), item.number, thread.clone());
        let read = active.parts.github.asking(thread_request(&item), || {
            active.parts.github.find_posted_review_reply(
                thread,
                ReviewReplyMatch {
                    body,
                    since: *since,
                    account: account.as_ref(),
                    review,
                },
            )
        });
        let sent_at = self.sent_at;
        settle_read_back(
            active,
            read,
            FinalRead::Propagate,
            |found| match found {
                Some(accepted) => Verdict::Confirmed(accepted),
                None => Verdict::Refused(Refusal::Unmatched("Not sent")),
            },
            |active, accepted| {
                let ThreadParts {
                    board,
                    store,
                    github,
                } = active.parts;
                let result = keep_review_write(
                    ThreadParts {
                        board,
                        store,
                        github,
                    },
                    active.context,
                    &item,
                    (accepted, &place, *revision, sent_at),
                );
                Ok(CheckOutcome::Done {
                    result,
                    follow_up: None,
                })
            },
            |mut active, refusal| {
                unmatched_done(refusal, |message| {
                    refuse_unmatched(&mut active, &item, &key, *revision, None, message)
                })
            },
            no_retry,
        )
    }

    /// Settles a recovered `CommentNowThread` write's read-back (#419): a thread found in a submitted
    /// Review after the baseline confirms one Review as a direct Submit's read-back does, so the
    /// thread stands under the Review `submitted_from_read` confirms and the PR facts settle with it.
    #[expect(
        clippy::too_many_lines,
        reason = "finding the thread, checking its returned placement, reading the PR back, and saving under its Review are one ordered settlement"
    )]
    fn check_comment_now_thread(
        &self,
        active: ActiveWrite<'_>,
        expected: CommentNowThreadCheck<'_>,
    ) -> Result<CheckOutcome, Error> {
        let CommentNowThreadCheck {
            revision,
            subject,
            account,
            since,
            body,
            anchor,
            target,
            target_branch,
            baseline,
        } = expected;
        let item = self.item.clone();
        let key = UnsentKey::new_thread(item.repository.clone(), item.number, anchor.clone());
        let read = active.parts.github.asking(thread_request(&item), || {
            active.parts.github.find_commented_review_thread(
                subject,
                ReviewThreadMatch {
                    body,
                    since: *since,
                    account: account.as_ref(),
                    target,
                },
                baseline,
            )
        });
        let sent_at = self.sent_at;
        settle_read_back(
            active,
            read,
            FinalRead::Propagate,
            |found| match found {
                Some(found) => Verdict::Confirmed(found),
                None => Verdict::Refused(Refusal::Unmatched("Not sent")),
            },
            |active, (mut thread, review, head)| {
                let context = active.context;
                let placement = returned_placement(
                    &context.refreshes.fetching,
                    (&item, target, target_branch, &head, &mut thread),
                    active.parts.store,
                    active.parts.board.changes(),
                );
                let ThreadParts {
                    board,
                    store,
                    github,
                } = active.parts;
                // The found Review's own read-back names the PR's current review requests and latest
                // reviews, as a Submit read-back's verdict does (#402): the thread search named none, and
                // empty ones would wipe a request someone made while the check waited. A Review GitHub no
                // longer returns confirms nothing, so the check settles unmatched rather than saving it.
                let found_review = github.asking(submit_request(&item), || {
                    github.read_back_review(&review.id)
                })?;
                let Some(back) = found_review.filter(|back| back.state != ReviewState::Pending)
                else {
                    // `active.parts` was destructured into `board`/`store`/`github` for the reads
                    // around this verdict, so the refusal finishes through them (#1355).
                    report_store_error(
                        board,
                        store.finish_unmatched_comment_check(key.clone(), *revision),
                    );
                    board.changed(&written_item(&item));
                    return Ok(CheckOutcome::Done {
                        result: Err(Error::new(ErrorKind::WriteRefused, "Not sent")),
                        follow_up: None,
                    });
                };
                let read_it = || github.pull_request_content(&item.repository, item.number);
                let read = github.asking(submit_request(&item), read_it)?;
                let parts = (
                    &read,
                    active.reader,
                    &item,
                    (back.review_requests, back.latest_reviews),
                );
                let confirmed = (review.id.clone(), review.state, account.as_ref());
                let mut submitted = match submitted_from_read(parts, confirmed) {
                    Ok(submitted) => submitted,
                    Err(problem) if final_read_back(&problem) => {
                        report_store_error(
                            board,
                            store.finish_unmatched_comment_check(key.clone(), *revision),
                        );
                        board.changed(&written_item(&item));
                        return Ok(CheckOutcome::Done {
                            result: Err(problem),
                            follow_up: None,
                        });
                    }
                    Err(problem) => return Err(problem),
                };
                // The thread the read-back found stands under the confirmed Review, at the head the PR
                // read names, as a confirmed send's thread does (#419).
                submitted.author = thread
                    .comments
                    .first()
                    .and_then(|comment| comment.comment.author.clone())
                    .or(submitted.author);
                let accepted = AcceptedReviewWrite::Commented {
                    thread,
                    submitted: Box::new(submitted),
                };
                let place = UnsentPlace::NewThread {
                    number: item.number,
                    target: anchor.clone(),
                };
                let result = keep_review_write(
                    ThreadParts {
                        board,
                        store,
                        github,
                    },
                    context,
                    &item,
                    (accepted, &place, *revision, sent_at),
                );
                if result.is_ok() {
                    context
                        .refreshes
                        .fetching
                        .fetch_pull_request(item.repository.clone(), item.number);
                    placement.start_pending_check();
                }
                Ok(CheckOutcome::Done {
                    result,
                    follow_up: None,
                })
            },
            |mut active, refusal| {
                unmatched_done(refusal, |message| {
                    refuse_unmatched(&mut active, &item, &key, *revision, None, message)
                })
            },
            no_retry,
        )
    }

    /// Settles a recovered `CommentNowReply` write's read-back (#419): a reply found in the thread,
    /// in whichever Review, saves as the send's own answer would; one found in a Pending review
    /// still saved, and the caller says where it went.
    fn check_comment_now_reply(
        &self,
        active: ActiveWrite<'_>,
        (revision, account, since, body, thread): (
            &UnsentRevision,
            &Option<Login>,
            &OffsetDateTime,
            &str,
            &ThreadId,
        ),
    ) -> Result<CheckOutcome, Error> {
        let item = self.item.clone();
        let key = UnsentKey::reply(item.repository.clone(), item.number, thread.clone());
        let read = active.parts.github.asking(thread_request(&item), || {
            active.parts.github.find_posted_review_reply(
                thread,
                ReviewReplyMatch {
                    body,
                    since: *since,
                    account: account.as_ref(),
                    review: None,
                },
            )
        });
        let sent_at = self.sent_at;
        settle_read_back(
            active,
            read,
            FinalRead::Propagate,
            |found| match found {
                Some(accepted) => Verdict::Confirmed(accepted),
                None => Verdict::Refused(Refusal::Unmatched("Not sent")),
            },
            |active, accepted| {
                let ThreadParts {
                    board,
                    store,
                    github,
                } = active.parts;
                let result = keep_reply(
                    ThreadParts {
                        board,
                        store,
                        github,
                    },
                    active.context,
                    &item,
                    (accepted, thread, *revision, sent_at),
                );
                Ok(CheckOutcome::Done {
                    result,
                    follow_up: None,
                })
            },
            |mut active, refusal| {
                unmatched_done(refusal, |message| {
                    refuse_unmatched(&mut active, &item, &key, *revision, None, message)
                })
            },
            no_retry,
        )
    }

    /// Settles a recovered `Close` write's read-back.
    fn check_close(
        &self,
        active: ActiveWrite<'_>,
        (subject, close, comment_close): (&NodeId, &Close, &Option<CloseAction>),
    ) -> Result<CheckOutcome, Error> {
        let ThreadParts {
            board,
            store,
            github,
        } = active.parts;
        let context = active.context;
        let item = &self.item;
        let found = github.asking(close_request(item), || {
            github.read_back_close(subject, close)
        });
        let observed = found?;
        let confirmed = close.matches(&observed);
        let open = observed.is_open();
        let seen_at = confirmed.then_some(self.sent_at);
        let close_row = if confirmed || !open {
            CloseRowUpdate::Clear
        } else if let Some(action) = comment_close {
            CloseRowUpdate::Save(PendingCommentClose {
                repository: item.repository.clone(),
                number: item.number,
                action: action.clone(),
                sent_at: self.sent_at,
                phase: PendingClosePhase::Failed {
                    message: "GitHub reports that this item is still open.".to_owned(),
                    resets_at: None,
                },
            })
        } else {
            CloseRowUpdate::Keep
        };
        let saved = keep_close(board, store, context, (item, observed, seen_at, close_row));
        let seen = if confirmed {
            CloseSeen::Confirmed
        } else if open {
            CloseSeen::StillOpen
        } else {
            CloseSeen::OtherOutcome
        };
        let result = saved.and_then(|()| close_outcome(seen));
        Ok(CheckOutcome::Done {
            result,
            follow_up: None,
        })
    }

    /// Settles a recovered `Thread` write's read-back.
    fn check_thread(
        &self,
        active: ActiveWrite<'_>,
        (thread, action, retried): (&ThreadId, &ThreadAction, bool),
    ) -> Result<CheckOutcome, Error> {
        let item = self.item.clone();
        let read = active.parts.github.asking(thread_request(&item), || {
            active.parts.github.read_back_thread(thread)
        });
        let sent_at = self.sent_at;
        settle_read_back(
            active,
            read,
            FinalRead::Settle,
            |state| {
                let desired = action.resolution();
                if state.resolution == desired {
                    Verdict::Confirmed(state)
                } else if retried {
                    Verdict::Refused(Refusal::Unmatched(match action {
                        ThreadAction::Resolve => {
                            "GitHub reports that this review thread is still unresolved."
                        }
                        ThreadAction::Unresolve => {
                            "GitHub reports that this review thread is still resolved."
                        }
                    }))
                } else {
                    Verdict::RetryOnce
                }
            },
            |active, state| {
                let ThreadParts { board, store, .. } = active.parts;
                let result = keep_thread(board, store, (&item, &state, sent_at));
                Ok(CheckOutcome::Done {
                    result,
                    follow_up: None,
                })
            },
            |_, refusal| {
                let result = match refusal {
                    Refusal::Unmatched(message) | Refusal::Refresh(message) => {
                        Err(Error::new(ErrorKind::WriteRefused, message))
                    }
                    Refusal::Final(problem) => Err(problem),
                };
                Ok(CheckOutcome::Done {
                    result,
                    follow_up: None,
                })
            },
            |active| Ok(self.retry_thread(active, (thread, action))),
        )
    }

    /// Retries a thread resolution GitHub didn't report, and settles its outcome.
    fn retry_thread(
        &self,
        active: ActiveWrite<'_>,
        (thread, action): (&ThreadId, &ThreadAction),
    ) -> CheckOutcome {
        let ThreadParts {
            board,
            store,
            github,
        } = active.parts;
        let context = active.context;
        let reader = active.reader;
        let item = &self.item;
        let mut env = write::WriteEnv {
            github,
            settings: &context.refreshes.settings,
            store,
            reader,
            board,
        };
        match github.asking(thread_request(item), || {
            write::change_thread(&mut env, item, thread, *action)
        }) {
            Ok(state) => {
                let result = keep_thread(env.board, store, (item, &state, self.sent_at));
                CheckOutcome::Done {
                    result,
                    follow_up: None,
                }
            }
            Err(write::SendFailure::Unconfirmed(_)) => CheckOutcome::Again(ReadBack::Thread {
                thread: thread.clone(),
                action: *action,
                retried: true,
            }),
            Err(write::SendFailure::BeforeSend(problem) | write::SendFailure::Refused(problem)) => {
                CheckOutcome::Done {
                    result: Err(problem),
                    follow_up: None,
                }
            }
        }
    }

    /// Settles a refused `Viewed` read-back (#1355): no Sending record to unlock, and the problem
    /// goes to the status board as well as settling the check, final refusals included.
    fn viewed_refusal(active: &mut ActiveWrite<'_>, refusal: Refusal) -> CheckOutcome {
        let problem = match refusal {
            Refusal::Final(problem) => problem,
            Refusal::Unmatched(message) | Refusal::Refresh(message) => {
                Error::new(ErrorKind::WriteRefused, message)
            }
        };
        active.parts.board.problem(problem.clone());
        CheckOutcome::Done {
            result: Err(problem),
            follow_up: None,
        }
    }

    /// Settles a recovered `Viewed` write's read-back.
    fn check_viewed(
        &self,
        active: ActiveWrite<'_>,
        (path, action, retried, snapshot_head): (&str, &ViewedAction, bool, &CommitSha),
    ) -> Result<CheckOutcome, Error> {
        let item = self.item.clone();
        let read = active.parts.github.asking(viewed_request(&item), || {
            active
                .parts
                .github
                .read_back_file_viewed(&item.repository, item.number, path)
        });
        settle_read_back(
            active,
            read,
            FinalRead::Report,
            |(head, state)| {
                if head != *snapshot_head {
                    Verdict::Refused(Refusal::Final(Error::new(
                        ErrorKind::Conflict,
                        "GitHub's PR head changed before Tsugiki saved the Viewed mark. Refresh the PR \
                         and check the file again.",
                    )))
                } else if state == action.state() {
                    Verdict::Confirmed((head, state))
                } else if retried {
                    Verdict::Refused(Refusal::Unmatched(match action {
                        ViewedAction::Mark => {
                            "GitHub reports that this file is still not marked Viewed."
                        }
                        ViewedAction::Unmark => {
                            "GitHub reports that this file is still marked Viewed."
                        }
                    }))
                } else {
                    Verdict::RetryOnce
                }
            },
            |active, (_, state)| {
                let ThreadParts { board, store, .. } = active.parts;
                let result = keep_viewed(
                    board,
                    store,
                    active.context.refreshes,
                    (&item, path, snapshot_head, state),
                );
                Ok(CheckOutcome::Done {
                    result,
                    follow_up: None,
                })
            },
            |mut active, refusal| Ok(Self::viewed_refusal(&mut active, refusal)),
            |active| Ok(self.retry_viewed(active, (path, action, snapshot_head))),
        )
    }

    /// Retries a Viewed mark GitHub didn't report, and settles its outcome.
    fn retry_viewed(
        &self,
        active: ActiveWrite<'_>,
        (path, action, snapshot_head): (&str, &ViewedAction, &CommitSha),
    ) -> CheckOutcome {
        let ThreadParts {
            board,
            store,
            github,
        } = active.parts;
        let context = active.context;
        let reader = active.reader;
        let item = &self.item;
        let mut env = write::WriteEnv {
            github,
            settings: &context.refreshes.settings,
            store,
            reader,
            board,
        };
        match github.asking(viewed_request(item), || {
            write::change_viewed(&mut env, item, (path, snapshot_head, *action))
        }) {
            Ok(state) => {
                let result = keep_viewed(
                    env.board,
                    store,
                    context.refreshes,
                    (item, path, snapshot_head, state),
                );
                CheckOutcome::Done {
                    result,
                    follow_up: None,
                }
            }
            Err(write::SendFailure::Unconfirmed(_)) => CheckOutcome::Again(ReadBack::Viewed {
                path: path.to_owned(),
                action: *action,
                retried: true,
                snapshot_head: snapshot_head.clone(),
            }),
            Err(write::SendFailure::BeforeSend(problem) | write::SendFailure::Refused(problem)) => {
                env.board.problem(problem.clone());
                CheckOutcome::Done {
                    result: Err(problem),
                    follow_up: None,
                }
            }
        }
    }

    /// Settles a recovered `DraftEdit` write's read-back.
    fn check_draft_edit(
        &self,
        active: ActiveWrite<'_>,
        (revision, draft, review, body): (&UnsentRevision, &DraftId, &NodeId, &str),
    ) -> Result<CheckOutcome, Error> {
        let item = self.item.clone();
        let place = UnsentPlace::DraftEdit {
            draft: draft.clone(),
        };
        let key = UnsentKey {
            repository: item.repository.clone(),
            place: place.clone(),
        };
        let read = active.parts.github.asking(thread_request(&item), || {
            active.parts.github.read_back_review_comment(draft)
        });
        let sent_at = self.sent_at;
        settle_read_back(
            active,
            read,
            FinalRead::Settle,
            |verdict| match verdict {
                Some(ReadBackReviewComment {
                    comment,
                    review: Some(review_ref),
                }) if comment.submission == Submission::Pending
                    && comment.draft.as_ref() == Some(draft)
                    && &review_ref.id == review
                    && review_ref.state == ReviewState::Pending =>
                {
                    if normalized_markdown(&comment.body) == normalized_markdown(body) {
                        Verdict::Confirmed(AcceptedReviewWrite::Edit {
                            comment,
                            review: review_ref,
                        })
                    } else {
                        Verdict::Refused(Refusal::Unmatched(
                            "GitHub has a different text for this draft. Your edit was not saved.",
                        ))
                    }
                }
                _ => Verdict::Refused(Refusal::Unmatched(
                    "This draft is no longer in your Pending review. Your edit was not saved.",
                )),
            },
            |active, accepted| {
                Ok(Self::save_review_read_back(
                    active,
                    (&item, accepted, &place, *revision, sent_at),
                ))
            },
            |mut active, refusal| {
                unmatched_done(refusal, |message| {
                    refuse_unmatched(
                        &mut active,
                        &item,
                        &key,
                        *revision,
                        Some(refresh_pr),
                        message,
                    )
                })
            },
            no_retry,
        )
    }

    /// Saves a confirmed `DraftEdit` or `SubmittedEdit` read-back (#1355).
    fn save_review_read_back(
        active: ActiveWrite<'_>,
        (item, accepted, place, revision, sent_at): (
            &Item,
            AcceptedReviewWrite,
            &UnsentPlace,
            UnsentRevision,
            OffsetDateTime,
        ),
    ) -> CheckOutcome {
        let ThreadParts {
            board,
            store,
            github,
        } = active.parts;
        let result = keep_review_write(
            ThreadParts {
                board,
                store,
                github,
            },
            active.context,
            item,
            (accepted, place, revision, sent_at),
        );
        CheckOutcome::Done {
            result,
            follow_up: None,
        }
    }

    /// Settles a recovered `PostedEdit` write's read-back (#1327).
    fn check_posted_edit(
        &self,
        active: ActiveWrite<'_>,
        (revision, comment_id, body): (&UnsentRevision, &PostedId, &str),
    ) -> Result<CheckOutcome, Error> {
        let item = self.item.clone();
        let place = UnsentPlace::PostedEdit {
            comment: comment_id.clone(),
        };
        let key = UnsentKey {
            repository: item.repository.clone(),
            place: place.clone(),
        };
        let read = active.parts.github.asking(comment_request(&item), || {
            active.parts.github.read_back_issue_comment(comment_id)
        });
        let sent_at = self.sent_at;
        settle_read_back(
            active,
            read,
            FinalRead::Settle,
            |verdict| match verdict {
                Some(comment)
                    if normalized_markdown(&comment.body) == normalized_markdown(body) =>
                {
                    Verdict::Confirmed(comment)
                }
                Some(_) => Verdict::Refused(Refusal::Unmatched(
                    "GitHub has a different text for this comment. Your edit was not saved.",
                )),
                None => Verdict::Refused(Refusal::Unmatched(
                    "This comment is no longer in the Conversation. Your edit was not saved.",
                )),
            },
            |active, comment| {
                let ThreadParts { board, store, .. } = active.parts;
                let saved =
                    write::save_posted_edit(store, &item, comment, (&place, *revision, sent_at));
                if let Err(problem) = &saved {
                    board.problem(problem.clone());
                } else {
                    board.changed(&written_item(&item));
                }
                Ok(CheckOutcome::Done {
                    result: saved,
                    follow_up: None,
                })
            },
            |mut active, refusal| {
                unmatched_done(refusal, |message| {
                    refuse_unmatched(
                        &mut active,
                        &item,
                        &key,
                        *revision,
                        Some(refresh_item_of),
                        message,
                    )
                })
            },
            no_retry,
        )
    }

    /// Settles a recovered `SubmittedEdit` write's read-back (#1327).
    fn check_submitted_edit(
        &self,
        active: ActiveWrite<'_>,
        (revision, comment_id, body): (&UnsentRevision, &PostedId, &str),
    ) -> Result<CheckOutcome, Error> {
        let item = self.item.clone();
        let place = UnsentPlace::SubmittedEdit {
            comment: comment_id.clone(),
        };
        let key = UnsentKey {
            repository: item.repository.clone(),
            place: place.clone(),
        };
        let read = active.parts.github.asking(thread_request(&item), || {
            active.parts.github.read_back_submitted_comment(comment_id)
        });
        let sent_at = self.sent_at;
        settle_read_back(
            active,
            read,
            FinalRead::Settle,
            |verdict| match verdict {
                Some(comment)
                    if comment.submission == Submission::Submitted
                        && comment.posted.as_ref() == Some(comment_id)
                        && normalized_markdown(&comment.body) == normalized_markdown(body) =>
                {
                    Verdict::Confirmed(AcceptedReviewWrite::SubmittedEdit { comment })
                }
                Some(_) => Verdict::Refused(Refusal::Unmatched(
                    "GitHub has a different text for this comment. Your edit was not saved.",
                )),
                None => Verdict::Refused(Refusal::Unmatched(
                    "This comment is no longer in the PR. Your edit was not saved.",
                )),
            },
            |active, accepted| {
                Ok(Self::save_review_read_back(
                    active,
                    (&item, accepted, &place, *revision, sent_at),
                ))
            },
            |mut active, refusal| {
                unmatched_done(refusal, |message| {
                    refuse_unmatched(
                        &mut active,
                        &item,
                        &key,
                        *revision,
                        Some(refresh_pr),
                        message,
                    )
                })
            },
            no_retry,
        )
    }

    /// Settles an `ItemEdit` read-back whose item is gone from Tsugiki before any read goes out:
    /// finish both places unmatched, as a refusal settles them, with no refresh and no announcement
    /// (#1355, ex-`check_item_edit`).
    fn item_edit_gone(
        active: &mut ActiveWrite<'_>,
        item: &Item,
        ((title_place, title_revision), (body_place, body_revision)): (
            (&UnsentPlace, UnsentRevision),
            (&UnsentPlace, UnsentRevision),
        ),
    ) -> CheckOutcome {
        let settled = active.parts.store.finish_unmatched_item_edit(
            &item.repository,
            title_place,
            title_revision,
            body_place,
            body_revision,
        );
        if let Err(problem) = settled {
            active.parts.board.problem(problem);
        }
        CheckOutcome::Done {
            result: Err(Error::new(
                ErrorKind::WriteRefused,
                "This item is no longer in Tsugiki. Your edit was not saved.",
            )),
            follow_up: None,
        }
    }

    /// Judges an `ItemEdit` read-back (#1355): the edit GitHub holds, or why it refused.
    fn item_edit_verdict(
        verdict: Option<AcceptedItemEdit>,
        (title, body): (&str, &str),
    ) -> Verdict<AcceptedItemEdit> {
        match verdict {
            Some(edited)
                if normalized_markdown(&edited.title) == normalized_markdown(title)
                    && normalized_markdown(&edited.body) == normalized_markdown(body) =>
            {
                Verdict::Confirmed(edited)
            }
            Some(_) => Verdict::Refused(Refusal::Unmatched(
                "GitHub has a different title or description for this item. Your edit was not saved.",
            )),
            None => Verdict::Refused(Refusal::Unmatched(
                "This item is no longer on GitHub. Your edit was not saved.",
            )),
        }
    }

    /// Reads an `ItemEdit` read-back's subject from the store (#1355): its node ID, or the gone
    /// settlement when the item no longer resolves, which `check_item_edit` returns at once.
    fn item_edit_subject(
        active: &mut ActiveWrite<'_>,
        item: &Item,
        places: (
            (&UnsentPlace, UnsentRevision),
            (&UnsentPlace, UnsentRevision),
        ),
    ) -> Result<Result<NodeId, CheckOutcome>, Error> {
        let number = item.number;
        let read_subject = move |snapshot: &Snapshot<'_>| snapshot.issue_content(number);
        let subject = active
            .reader
            .read_snapshot(&item.repository, read_subject)?;
        match subject.and_then(|content| content.id) {
            Some(subject) => Ok(Ok(subject)),
            None => Ok(Err(Self::item_edit_gone(active, item, places))),
        }
    }

    /// Settles a recovered `ItemEdit` write's read-back (#1328).
    fn check_item_edit(
        &self,
        mut active: ActiveWrite<'_>,
        (title_revision, body_revision, title, body): (
            &UnsentRevision,
            &UnsentRevision,
            &str,
            &str,
        ),
    ) -> Result<CheckOutcome, Error> {
        let item = self.item.clone();
        let title_place = UnsentPlace::ItemTitle {
            number: item.number,
        };
        let body_place = UnsentPlace::ItemBody {
            number: item.number,
        };
        let subject = match Self::item_edit_subject(
            &mut active,
            &item,
            (
                (&title_place, *title_revision),
                (&body_place, *body_revision),
            ),
        )? {
            Ok(subject) => subject,
            Err(outcome) => return Ok(outcome),
        };
        let read = active.parts.github.asking(comment_request(&item), || {
            active.parts.github.read_back_item(&subject)
        });
        let sent_at = self.sent_at;
        settle_read_back(
            active,
            read,
            FinalRead::Settle,
            |verdict| Self::item_edit_verdict(verdict, (title, body)),
            |active, edited| {
                Ok(Self::save_item_read_back(
                    active,
                    (
                        &item,
                        edited,
                        (&title_place, *title_revision),
                        (&body_place, *body_revision),
                        sent_at,
                    ),
                ))
            },
            |mut active, refusal| {
                Self::item_edit_refusal(
                    &mut active,
                    (
                        &item,
                        refusal,
                        (&title_place, *title_revision),
                        (&body_place, *body_revision),
                    ),
                )
            },
            no_retry,
        )
    }

    /// Settles a refused `ItemEdit` read-back (#1355): it settles its two places through
    /// `finish_unmatched_item_edit`, not the shared single-key unlock, so it names its refusal here.
    fn item_edit_refusal(
        active: &mut ActiveWrite<'_>,
        (item, refusal, (title_place, title_revision), (body_place, body_revision)): (
            &Item,
            Refusal,
            (&UnsentPlace, UnsentRevision),
            (&UnsentPlace, UnsentRevision),
        ),
    ) -> Result<CheckOutcome, Error> {
        unmatched_done(refusal, |message| {
            report_store_error(
                active.parts.board,
                active.parts.store.finish_unmatched_item_edit(
                    &item.repository,
                    title_place,
                    title_revision,
                    body_place,
                    body_revision,
                ),
            );
            refresh_item_of(active, item);
            active.parts.board.changed(&written_item(item));
            CheckOutcome::Done {
                result: Err(Error::new(ErrorKind::WriteRefused, message)),
                follow_up: None,
            }
        })
    }

    /// Saves a confirmed `ItemEdit` read-back (#1355).
    fn save_item_read_back(
        active: ActiveWrite<'_>,
        (item, edited, (title_place, title_revision), (body_place, body_revision), sent_at): (
            &Item,
            AcceptedItemEdit,
            (&UnsentPlace, UnsentRevision),
            (&UnsentPlace, UnsentRevision),
            OffsetDateTime,
        ),
    ) -> CheckOutcome {
        let ThreadParts { board, store, .. } = active.parts;
        let saved = write::save_item_edit(
            store,
            item,
            edited,
            title_place,
            title_revision,
            body_place,
            body_revision,
            sent_at,
        );
        if let Err(problem) = &saved {
            board.problem(problem.clone());
        } else {
            board.changed(&written_item(item));
        }
        CheckOutcome::Done {
            result: saved,
            follow_up: None,
        }
    }

    /// Settles a recovered `Submit` write's read-back.
    fn check_submitted(
        &self,
        active: ActiveWrite<'_>,
        (revision, review, event, account): (
            Option<UnsentRevision>,
            &NodeId,
            &SubmitEvent,
            Option<&Login>,
        ),
    ) -> Result<CheckOutcome, Error> {
        let ThreadParts {
            board,
            store,
            github,
        } = active.parts;
        let item = &self.item;
        let found = github.asking(submit_request(item), || github.read_back_review(review))?;
        let verdict = found
            .filter(|back| back.state == event.state())
            .map(|back| {
                (
                    back.review,
                    back.state,
                    back.review_requests,
                    back.latest_reviews,
                )
            });
        self.check_submit(
            ActiveWrite {
                parts: ThreadParts {
                    board,
                    store,
                    github,
                },
                context: active.context,
                reader: active.reader,
            },
            (item, revision, account, verdict),
        )
    }

    /// Settles a recovered `SubmitNew` write's read-back.
    fn check_new_review(
        &self,
        active: ActiveWrite<'_>,
        (revision, baseline, event, account, body): (
            Option<UnsentRevision>,
            Option<&ReviewId>,
            &SubmitEvent,
            Option<&Login>,
            &str,
        ),
    ) -> Result<CheckOutcome, Error> {
        let ThreadParts {
            board: _,
            store: _,
            github,
        } = active.parts;
        let item = &self.item;
        let matching = (baseline.copied(), *event, account, body);
        let read_it = || github.read_back_new_review(&item.repository, item.number, matching);
        let found = github.asking(submit_request(item), read_it)?;
        let verdict = found.map(|back| {
            (
                back.review,
                back.state,
                back.review_requests,
                back.latest_reviews,
            )
        });
        self.check_submit(active, (item, revision, account, verdict))
    }

    /// Settles a recovered `DraftDelete` write's read-back.
    fn check_draft_delete(
        &self,
        active: ActiveWrite<'_>,
        (draft, review, subject): (&DraftId, &NodeId, &NodeId),
    ) -> Result<CheckOutcome, Error> {
        use crate::github::pull_request_content::DraftDeletion;

        let ThreadParts {
            board,
            store,
            github,
        } = active.parts;
        let context = active.context;
        let item = &self.item;
        let check = || github.draft_deletion(subject, draft, review);
        let found = github.asking(thread_request(item), check)?;
        let result = match found {
            DraftDeletion::Removed { review_pending } => store.save_deleted_draft(
                (&item.repository, item.number),
                (draft.clone(), (!review_pending).then(|| review.clone())),
                self.sent_at,
            ),
            other @ (DraftDeletion::StillPending | DraftDeletion::NoLongerDraft) => {
                let key = UnsentKey {
                    repository: item.repository.clone(),
                    place: UnsentPlace::DraftDelete {
                        number: item.number,
                        draft: draft.clone(),
                    },
                };
                store.clear_sending_comment(key, UnsentRevision::new(0))?;
                let message = if matches!(other, DraftDeletion::StillPending) {
                    "GitHub still has your draft. Delete was not confirmed."
                } else {
                    "This comment is no longer a draft."
                };
                Err(Error::new(ErrorKind::WriteRefused, message))
            }
        };
        context
            .refreshes
            .fetching
            .fetch_pull_request(item.repository.clone(), item.number);
        board.changed(&written_item(item));
        Ok(CheckOutcome::Done {
            result,
            follow_up: None,
        })
    }

    /// Settles a recovered `Discard` write's read-back.
    fn check_discard(
        &self,
        active: ActiveWrite<'_>,
        review: &NodeId,
    ) -> Result<CheckOutcome, Error> {
        let item = self.item.clone();
        let read = active.parts.github.asking(discard_request(&item), || {
            active.parts.github.read_back_review(review)
        });
        let sent_at = self.sent_at;
        settle_read_back(
            active,
            read,
            FinalRead::Settle,
            |verdict| match verdict {
                // Absent on a complete read counts as discarded.
                None => Verdict::Confirmed(()),
                Some(back) if back.state == ReviewState::Pending => {
                    Verdict::Refused(Refusal::Unmatched(
                        "GitHub still has your Pending review. Discard was not confirmed.",
                    ))
                }
                Some(_) => {
                    Verdict::RefusedAndRefresh("Your Pending review was submitted on GitHub.")
                }
            },
            |active, ()| {
                let ThreadParts { board, store, .. } = active.parts;
                let result = write::save_discarded(store, &item, review, sent_at);
                if result.is_ok() {
                    board.changed(&written_item(&item));
                }
                Ok(CheckOutcome::Done {
                    result,
                    follow_up: None,
                })
            },
            |active, refusal| {
                // Discard names no Sending record to unlock, so its refusals settle in place: a
                // still-Pending review stays visible, a submitted one refreshes the PR (#1355).
                let (message, refresh) = match refusal {
                    Refusal::Unmatched(message) => (message, false),
                    Refusal::Refresh(message) => (message, true),
                    Refusal::Final(problem) => {
                        return Ok(CheckOutcome::Done {
                            result: Err(problem),
                            follow_up: None,
                        });
                    }
                };
                if refresh {
                    active
                        .context
                        .refreshes
                        .fetching
                        .fetch_pull_request(item.repository.clone(), item.number);
                }
                Ok(CheckOutcome::Done {
                    result: Err(Error::new(ErrorKind::WriteRefused, message)),
                    follow_up: None,
                })
            },
            no_retry,
        )
    }

    pub(super) fn checking(&mut self) {
        if let Some(wait) = &mut self.wait
            && let Some(tell) = wait.checking.0.take()
        {
            tell();
        }
    }

    pub(super) fn finish(self, result: Result<(), Error>) {
        if let Some(wait) = self.wait {
            answer(&wait.reply, result);
        }
    }
}

#[derive(Default)]
pub(super) struct ReadBackQueue {
    pub(super) writes: VecDeque<PendingWrite>,
    pub(super) follow_ups: VecDeque<PendingFollowUpClose>,
    pub(super) retry_at: Option<Instant>,
}

/// The item number a saved `DraftEdit` check names, resolved from its subject the way a contested check is
/// settled: none, with the check finished or the problem reported, when the store knows no such item.
fn draft_edit_number(
    store: &Store,
    board: &mut StatusBoard,
    (key, revision, subject): (&UnsentKey, UnsentRevision, &NodeId),
) -> Option<u32> {
    match store.number_for_node(&key.repository, subject) {
        Ok(Some(number)) => Some(number),
        Ok(None) => {
            let settled = store.finish_unmatched_comment_check(key.clone(), revision);
            if let Err(problem) = settled {
                board.problem(problem);
            }
            None
        }
        Err(problem) => {
            board.problem(problem);
            None
        }
    }
}

/// The read-back a saved pending check resumes with, and the item it names: none when the check's
/// target and place don't match, or a `DraftEdit` names no item the store knows.
#[expect(
    clippy::too_many_lines,
    reason = "each saved target and place resumes as one table entry, so a new write kind is reviewed in one place"
)]
fn restored_write(
    store: &Store,
    board: &mut StatusBoard,
    check: &PendingCommentCheck,
) -> Option<(u32, ReadBack)> {
    match (&check.target, &check.key.place) {
        (PendingWriteTarget::Conversation, UnsentPlace::Conversation { number }) => Some((
            *number,
            ReadBack::Comment {
                revision: check.revision,
                subject: check.subject.clone(),
                account: check.account.clone(),
                since: check.since,
                body: check.body.clone(),
                close: check.close.clone(),
            },
        )),
        (
            PendingWriteTarget::NewThread {
                target,
                target_branch,
            },
            UnsentPlace::NewThread {
                number,
                target: anchor,
            },
        ) => Some((
            *number,
            ReadBack::NewThread {
                revision: check.revision,
                subject: check.subject.clone(),
                account: check.account.clone(),
                since: check.since,
                body: check.body.clone(),
                anchor: anchor.clone(),
                target: target.clone(),
                target_branch: target_branch.clone(),
            },
        )),
        (
            PendingWriteTarget::Reply { thread, review },
            UnsentPlace::Reply {
                number,
                thread: place_thread,
            },
        ) if thread == place_thread => Some((
            *number,
            ReadBack::Reply {
                revision: check.revision,
                account: check.account.clone(),
                since: check.since,
                body: check.body.clone(),
                thread: thread.clone(),
                review: review.clone(),
            },
        )),
        (PendingWriteTarget::Submit { review, event }, UnsentPlace::SubmitSummary { number }) => {
            Some((
                *number,
                ReadBack::Submit {
                    revision: Some(check.revision),
                    review: review.clone(),
                    event: *event,
                    account: check.account.clone(),
                },
            ))
        }
        (
            PendingWriteTarget::SubmitNew { baseline, event },
            UnsentPlace::SubmitSummary { number },
        ) => Some((
            *number,
            ReadBack::SubmitNew {
                revision: Some(check.revision),
                baseline: *baseline,
                event: *event,
                account: check.account.clone(),
                body: check.body.clone(),
            },
        )),
        (
            PendingWriteTarget::CommentNowThread {
                target,
                target_branch,
                baseline,
            },
            UnsentPlace::NewThread {
                number,
                target: anchor,
            },
        ) => Some((
            *number,
            ReadBack::CommentNowThread {
                revision: check.revision,
                subject: check.subject.clone(),
                account: check.account.clone(),
                since: check.since,
                body: check.body.clone(),
                anchor: anchor.clone(),
                target: target.clone(),
                target_branch: target_branch.clone(),
                baseline: *baseline,
            },
        )),
        (
            PendingWriteTarget::CommentNowReply { thread },
            UnsentPlace::Reply {
                number,
                thread: place_thread,
            },
        ) if thread == place_thread => Some((
            *number,
            ReadBack::CommentNowReply {
                revision: check.revision,
                account: check.account.clone(),
                since: check.since,
                body: check.body.clone(),
                thread: thread.clone(),
            },
        )),
        (
            PendingWriteTarget::DraftDelete { review },
            UnsentPlace::DraftDelete { number, draft },
        ) => Some((
            *number,
            ReadBack::DraftDelete {
                draft: draft.clone(),
                review: review.clone(),
                subject: check.subject.clone(),
            },
        )),
        (
            PendingWriteTarget::PostedEdit { comment },
            UnsentPlace::PostedEdit {
                comment: place_comment,
            },
        ) if comment == place_comment => {
            let resolved = store.number_for_posted(&check.key.repository, comment.clone());
            let number = match resolved {
                Ok(Some(number)) => number,
                Ok(None) => {
                    let settled =
                        store.finish_unmatched_comment_check(check.key.clone(), check.revision);
                    if let Err(problem) = settled {
                        board.problem(problem);
                    }
                    return None;
                }
                Err(problem) => {
                    board.problem(problem);
                    return None;
                }
            };
            Some((
                number,
                ReadBack::PostedEdit {
                    revision: check.revision,
                    comment: comment.clone(),
                    body: check.body.clone(),
                },
            ))
        }
        (
            PendingWriteTarget::SubmittedEdit { comment },
            UnsentPlace::SubmittedEdit {
                comment: place_comment,
            },
        ) if comment == place_comment => {
            let resolved = store.number_for_submitted(&check.key.repository, comment.clone());
            let number = match resolved {
                Ok(Some(number)) => number,
                Ok(None) => {
                    let settled =
                        store.finish_unmatched_comment_check(check.key.clone(), check.revision);
                    if let Err(problem) = settled {
                        board.problem(problem);
                    }
                    return None;
                }
                Err(problem) => {
                    board.problem(problem);
                    return None;
                }
            };
            Some((
                number,
                ReadBack::SubmittedEdit {
                    revision: check.revision,
                    comment: comment.clone(),
                    body: check.body.clone(),
                },
            ))
        }
        (
            PendingWriteTarget::ItemEdit {
                title,
                body,
                title_revision,
                body_revision,
            },
            UnsentPlace::ItemBody { number },
        ) => Some((
            *number,
            ReadBack::ItemEdit {
                title_revision: *title_revision,
                body_revision: *body_revision,
                title: title.clone(),
                body: body.clone(),
            },
        )),
        (
            PendingWriteTarget::DraftEdit { draft, review },
            UnsentPlace::DraftEdit { draft: place_draft },
        ) if draft == place_draft => {
            let number =
                draft_edit_number(store, board, (&check.key, check.revision, &check.subject))?;
            Some((
                number,
                ReadBack::DraftEdit {
                    revision: check.revision,
                    draft: draft.clone(),
                    review: review.clone(),
                    body: check.body.clone(),
                },
            ))
        }
        _ => None,
    }
}

impl ReadBackQueue {
    /// Restores any Sending or uncertain checks and unfinished Comment and close follow-ups saved before a
    /// restart so they resume ahead of syncs and new writes once reads are possible (#394, #397).
    pub(super) fn load_persisted(store: &Store, board: &mut StatusBoard) -> Self {
        let mut queue = Self::default();
        match store.pending_comment_checks() {
            Ok(checks) => {
                for check in checks {
                    let Some((item, read_back)) = restored_write(store, board, &check) else {
                        continue;
                    };
                    queue.writes.push_back(PendingWrite {
                        item: Item {
                            repository: check.key.repository,
                            number: item,
                        },
                        sent_at: check.sent_at,
                        wait: None,
                        read_back,
                    });
                }
            }
            Err(problem) => board.problem(problem),
        }
        match store.pending_comment_closes() {
            Ok(closes) => {
                for close in closes {
                    let item = Item {
                        repository: close.repository,
                        number: close.number,
                    };
                    match close.phase {
                        PendingClosePhase::Ready => {
                            queue.follow_ups.push_back(PendingFollowUpClose {
                                item,
                                action: close.action,
                                sent_at: close.sent_at,
                            });
                        }
                        PendingClosePhase::Checking { subject, target } => {
                            queue.writes.push_back(PendingWrite {
                                item,
                                sent_at: close.sent_at,
                                wait: None,
                                read_back: ReadBack::Close {
                                    subject,
                                    close: Close::from_resolved(&target),
                                    comment_close: Some(close.action),
                                },
                            });
                        }
                        PendingClosePhase::Failed { .. } => {}
                    }
                }
            }
            Err(problem) => board.problem(problem),
        }
        queue
    }

    /// Whether `ask` would duplicate a read-back already waiting, or a follow-up close on its item.
    #[expect(
        clippy::too_many_lines,
        reason = "each pending read-back against each asked action is one conflict table, so a new pairing is judged against the others"
    )]
    fn conflicts(&self, ask: &WriteAsk) -> bool {
        self.writes
            .iter()
            .any(|check| match (&check.read_back, &ask.action) {
                (ReadBack::Comment { .. }, WriteAction::Comment { .. })
                | (ReadBack::Close { .. }, WriteAction::Close(_))
                | (
                    ReadBack::Submit { .. } | ReadBack::SubmitNew { .. } | ReadBack::Discard { .. },
                    WriteAction::Submit { .. } | WriteAction::Discard { .. },
                )
                | (
                    ReadBack::NewThread { .. }
                    | ReadBack::CommentNowThread { .. }
                    | ReadBack::Reply { .. }
                    | ReadBack::CommentNowReply { .. }
                    | ReadBack::DraftDelete { .. }
                    | ReadBack::DraftEdit { .. },
                    WriteAction::Submit { .. } | WriteAction::Discard { .. },
                )
                | (
                    ReadBack::Submit { .. } | ReadBack::SubmitNew { .. } | ReadBack::Discard { .. },
                    WriteAction::NewThread { .. }
                    | WriteAction::Reply { .. }
                    | WriteAction::DeleteDraft { .. }
                    | WriteAction::EditDraft { .. }
                    | WriteAction::EditPosted { .. }
                    | WriteAction::EditSubmitted { .. }
                    | WriteAction::EditItem { .. },
                )
                | (
                    ReadBack::PostedEdit { .. }
                    | ReadBack::SubmittedEdit { .. }
                    | ReadBack::ItemEdit { .. },
                    WriteAction::Submit { .. } | WriteAction::Discard { .. },
                )
                | (ReadBack::ItemEdit { .. }, WriteAction::EditItem { .. }) => {
                    check.item.is(&ask.item)
                }
                (
                    ReadBack::Thread {
                        thread: pending, ..
                    },
                    WriteAction::Thread { thread: asked, .. }
                    | WriteAction::Reply { thread: asked, .. },
                )
                | (
                    ReadBack::Reply {
                        thread: pending, ..
                    },
                    WriteAction::Reply { thread: asked, .. }
                    | WriteAction::Thread { thread: asked, .. },
                )
                | (
                    ReadBack::CommentNowReply {
                        thread: pending, ..
                    },
                    WriteAction::Reply { thread: asked, .. }
                    | WriteAction::Thread { thread: asked, .. },
                ) => check.item.is(&ask.item) && pending == asked,
                (
                    ReadBack::NewThread {
                        anchor,
                        target: pending,
                        ..
                    },
                    WriteAction::NewThread {
                        prepared: asked, ..
                    },
                )
                | (
                    ReadBack::CommentNowThread {
                        anchor,
                        target: pending,
                        ..
                    },
                    WriteAction::NewThread {
                        prepared: asked, ..
                    },
                ) => {
                    check.item.is(&ask.item)
                        && (&asked.anchor == anchor || &asked.target == pending)
                }
                (
                    ReadBack::Viewed { path: pending, .. },
                    WriteAction::Viewed { path: asked, .. },
                ) => check.item.is(&ask.item) && pending == asked,
                (
                    ReadBack::DraftEdit { draft: pending, .. }
                    | ReadBack::DraftDelete { draft: pending, .. },
                    WriteAction::EditDraft { draft: asked, .. }
                    | WriteAction::DeleteDraft { draft: asked, .. },
                ) => check.item.is(&ask.item) && pending == asked,
                (
                    ReadBack::PostedEdit {
                        comment: pending, ..
                    },
                    WriteAction::EditPosted { comment: asked, .. },
                )
                | (
                    ReadBack::SubmittedEdit {
                        comment: pending, ..
                    },
                    WriteAction::EditSubmitted { comment: asked, .. },
                ) => check.item.is(&ask.item) && pending == asked,
                _ => false,
            })
            || (matches!(&ask.action, WriteAction::Close(_))
                && self.follow_ups.iter().any(|next| next.item.is(&ask.item)))
    }

    pub(super) fn write(
        &mut self,
        parts: ThreadParts<'_>,
        context: WriteContext<'_>,
        (reader, ask): (&StoreReader, WriteAsk),
    ) {
        let conflicts = self.conflicts(&ask);
        if conflicts {
            answer(&ask.wait.reply, Err(Error::write_outcome_unknown()));
            return;
        }
        // Give any pending recovery read-back priority ahead of new GitHub writes (#397).
        if !self.writes.is_empty() {
            if parts.board.is_offline() {
                answer(
                    &ask.wait.reply,
                    Err(Error::new(
                        ErrorKind::Offline,
                        "Tsugiki can't reach GitHub.",
                    )),
                );
                return;
            }
            self.retry_at = None;
            while self.check_next(
                ThreadParts {
                    board: parts.board,
                    store: parts.store,
                    github: parts.github,
                },
                WriteContext {
                    refreshes: context.refreshes,
                    syncs: context.syncs,
                    status_due: context.status_due,
                },
                reader,
            ) {}
        }
        if let Some(check) = send_write(parts, context, (reader, ask)) {
            self.writes.push_back(check);
        }
    }

    /// Checks the oldest write before taking the next turn. A finished check makes the next one eligible.
    fn check_next(
        &mut self,
        ThreadParts {
            board,
            store,
            github,
        }: ThreadParts<'_>,
        mut context: WriteContext<'_>,
        reader: &StoreReader,
    ) -> bool {
        let Some(mut check) = self.writes.pop_front() else {
            return false;
        };
        let waiting = board.is_offline()
            || github.points_back().is_some()
            || self.retry_at.is_some_and(|at| Instant::now() < at);
        if waiting {
            self.writes.push_front(check);
            for check in &mut self.writes {
                check.checking();
            }
            return false;
        }
        match check.check(ActiveWrite {
            parts: ThreadParts {
                board,
                store,
                github,
            },
            context: &context,
            reader,
        }) {
            Ok(CheckOutcome::Done { result, follow_up }) => {
                check.finish(result);
                if let Some(follow_up) = follow_up {
                    self.follow_ups.push_back(follow_up);
                }
                board.hour_points(github.hour_points());
                board.points_back(github.points_back());
                self.retry_at = None;
                true
            }
            Ok(CheckOutcome::Again(read_back)) => {
                check.read_back = read_back;
                check.checking();
                self.writes.push_front(check);
                board.hour_points(github.hour_points());
                board.points_back(github.points_back());
                self.retry_at = None;
                true
            }
            Err(problem) => {
                check.checking();
                self.writes.push_front(check);
                board.hour_points(github.hour_points());
                board.points_back(github.points_back());
                self.retry_after(&mut context, (board, store, github, &problem));
                false
            }
        }
    }

    /// After a failed check: schedules the retry, pauses the syncs for a failure of all of GitHub, and
    /// tells the window when the failure speaks for all of GitHub.
    fn retry_after(
        &mut self,
        context: &mut WriteContext<'_>,
        (board, store, _github, problem): (&mut StatusBoard, &Store, &GitHub, &Error),
    ) {
        context
            .syncs
            .after_fetch_failure(problem, context.status_due);
        self.retry_at = if matches!(
            problem.kind,
            ErrorKind::Offline | ErrorKind::RateLimited { .. }
        ) {
            None
        } else {
            Some(Instant::now() + context.refreshes.intervals.status)
        };
        if problem.kind.speaks_for_all_of_github() {
            tell_problem(board, problem.clone(), store);
        }
    }

    /// Runs the next pending read-back, or the next recovered follow-up close once no read-back waits (#397).
    pub(super) fn run_next(
        &mut self,
        parts: ThreadParts<'_>,
        context: WriteContext<'_>,
        reader: &StoreReader,
    ) -> bool {
        let ThreadParts {
            board,
            store,
            github,
        } = parts;
        let WriteContext {
            refreshes,
            syncs,
            status_due,
        } = context;
        self.check_next(
            ThreadParts {
                board,
                store,
                github,
            },
            WriteContext {
                refreshes,
                syncs,
                status_due,
            },
            reader,
        ) || self.continue_next_close(
            ThreadParts {
                board,
                store,
                github,
            },
            WriteContext {
                refreshes,
                syncs,
                status_due,
            },
            reader,
        )
    }

    /// Continues the oldest recovered Comment and close follow-up close once no read-back waits and writes
    /// can run under the normal write gate (#397).
    pub(super) fn continue_next_close(
        &mut self,
        ThreadParts {
            board,
            store,
            github,
        }: ThreadParts<'_>,
        context: WriteContext<'_>,
        reader: &StoreReader,
    ) -> bool {
        if !self.writes.is_empty() || board.is_offline() || github.check_write_gate().is_err() {
            return false;
        }
        let Some(next) = self.follow_ups.pop_front() else {
            return false;
        };
        let result = send_close_action(
            ThreadParts {
                board,
                store,
                github,
            },
            &context,
            reader,
            (&next.item, next.action, next.sent_at, CloseTracked::Tracked),
        );
        match result {
            Ok(Some(read_back)) => {
                self.writes.push_back(PendingWrite {
                    item: next.item,
                    sent_at: next.sent_at,
                    wait: None,
                    read_back,
                });
            }
            Ok(None) => {}
            Err(problem) => {
                if problem.kind.speaks_for_all_of_github() {
                    context
                        .syncs
                        .after_fetch_failure(&problem, context.status_due);
                    tell_problem(board, problem, store);
                }
            }
        }
        board.hour_points(github.hour_points());
        board.points_back(github.points_back());
        true
    }

    /// Checks for a stop while recovery work is queued, so quitting starts no more read-backs or follow-up
    /// closes (#397). With an empty queue, `next_turn` drains messages in order.
    pub(super) fn stop_if_requested(&self, board: &mut StatusBoard, refreshes: &Refreshes) -> bool {
        if self.writes.is_empty() && self.follow_ups.is_empty() {
            return false;
        }
        let Some(stopped) = refreshes.pending_stop() else {
            return false;
        };
        if let PendingStop::Stopped(problem) = stopped {
            board.stopped(problem);
        }
        true
    }
}

/// The outcome a close read-back found for the item, against the close it confirmed.
enum CloseSeen {
    /// The outcome matches what the user asked for.
    Confirmed,
    /// GitHub reports the item still open.
    StillOpen,
    /// GitHub reports the item closed with a different outcome.
    OtherOutcome,
}

/// The outcome of a close read-back that has been saved: `Ok` when GitHub reports the outcome the user
/// asked for, and otherwise why the item still doesn't match it.
fn close_outcome(seen: CloseSeen) -> Result<(), Error> {
    let message = match seen {
        CloseSeen::Confirmed => return Ok(()),
        CloseSeen::StillOpen => "GitHub reports that this item is still open.",
        CloseSeen::OtherOutcome => "GitHub reports that this item closed with a different outcome.",
    };
    Err(Error::new(ErrorKind::WriteRefused, message))
}

/// Unlocks `item`'s Submit summary as not sent, finishing its unmatched check when `revision` names one.
fn settle_unmatched_submit(
    board: &mut StatusBoard,
    store: &Store,
    item: &Item,
    revision: Option<UnsentRevision>,
) {
    if let Some(revision) = revision {
        let key = UnsentKey {
            repository: item.repository.clone(),
            place: UnsentPlace::SubmitSummary {
                number: item.number,
            },
        };
        report_store_error(board, store.finish_unmatched_comment_check(key, revision));
    }
}

/// Whether a read-back error settles the check as unreadable, leaving the displayed resolution as it was
/// (#399), instead of waiting for another try.
fn final_read_back(problem: &Error) -> bool {
    matches!(
        problem.kind,
        ErrorKind::NotFound | ErrorKind::QueryRefused | ErrorKind::Conflict
    )
}

/// The conflict for a confirmed read-back with no stored PR facts to save through (#402).
fn missing_pr_facts() -> Error {
    let message = "Tsugiki no longer holds this PR. Open the PR again to read it.";
    Error::new(ErrorKind::Conflict, message)
}

/// The [`SubmittedReview`](crate::facts::pull_request_content::SubmittedReview) a confirmed read-back
/// saves (#402): the stored PR facts with `review_requests` and `latest_reviews` as GitHub's
/// read-back answer to the review named them, the submitter's latest review in the submitted state
/// stood when the answer names none of their own, and the read's `updatedAt`. A PR the store lacks
/// has none to save through.
fn submitted_from_read(
    parts: (
        &crate::github::pull_request_content::PullRequestRead,
        &StoreReader,
        &Item,
        (Vec<Login>, Vec<crate::facts::pull_requests::LatestReview>),
    ),
    (review, state, account): (
        NodeId,
        crate::facts::pull_requests::ReviewState,
        Option<&Login>,
    ),
) -> Result<crate::facts::pull_request_content::SubmittedReview, Error> {
    let (read, reader, item, (requests, latest)) = parts;
    let stored = reader.pull_request(&item.repository, item.number)?;
    let (mut facts, _content) = stored.ok_or_else(missing_pr_facts)?;
    // The review requests and latest reviews are GitHub's as the read-back answer named them, not
    // the stored facts': someone may have requested the submitter's review again while the check
    // waited, and that newer request must survive (#402). GitHub takes a reviewer off the
    // requested list when they submit, so a request still standing in the answer stands.
    facts.review_requests = requests;
    facts.latest_reviews = latest;
    // The sending account's latest review stands too, as the read-back confirmed its state, when
    // the answer names none of their own in it: a lagging answer may not show the just-submitted
    // review yet. Another author's review in the same state must never take its place, as that
    // would credit the wrong reviewer. Only with no account known does the read's own latest
    // review in that state stand.
    let author = account.cloned().or_else(|| {
        read.content
            .reviews
            .iter()
            .rev()
            .find(|review| review.state == state)
            .and_then(|review| review.author.clone())
    });
    let author = author.as_ref();
    let shown = read
        .content
        .reviews
        .iter()
        .rev()
        .find(|shown| shown.state == state && shown.author.as_ref() == author);
    // Stand the confirmed state only when GitHub's answer names no latest review of the author's
    // (#402): a lagging answer may not show the just-submitted review yet, but one naming a newer
    // review in another state is newer than the Submit, and must not be overwritten by it.
    if !facts
        .latest_reviews
        .iter()
        .any(|latest| Some(&latest.author) == author)
    {
        stand_latest_review(&mut facts, author.cloned(), state);
    }
    facts.updated_at = read.updated_at;
    if let Some(head) = &read.content.head {
        facts.head = Some(head.clone());
    }
    Ok(crate::facts::pull_request_content::SubmittedReview {
        id: review,
        database_id: shown.and_then(|shown| shown.id),
        submitted_at: shown.map_or(read.updated_at, |shown| shown.submitted_at),
        author: author.cloned(),
        state,
        facts,
        activity: crate::facts::activity::ItemActivity {
            number: item.number,
            events: Vec::new(),
        },
    })
}

/// Stands `author`'s latest review in `state` in `facts` (#402). Nothing, when no author is known.
/// The review requests are GitHub's as the read-back named them, so they stand untouched: an
/// answer still holding the author's request holds a newer one, which must survive.
pub(super) fn stand_latest_review(
    facts: &mut crate::facts::pull_requests::PullRequestFacts,
    author: Option<Login>,
    state: crate::facts::pull_requests::ReviewState,
) {
    if let Some(author) = author {
        facts
            .latest_reviews
            .retain(|latest| latest.author != author);
        facts.latest_reviews.push(LatestReview {
            author: author.clone(),
            state,
        });
    }
}

/// Keeps a confirmed Submit (#402): the submitted Review, the cleared summary revision and Last seen
/// through the shared save path, then queues one read of the PR ahead of the sync, for drafts added on
/// github.com meanwhile. The read-back path passes `read_again = false`: it already read the PR to
/// confirm, so a queued second read would only repeat it.
pub(super) fn keep_submitted(
    ThreadParts {
        board,
        store,
        github,
    }: ThreadParts<'_>,
    context: &WriteContext<'_>,
    item: &Item,
    (submitted, place, revision, seen_at, read_again): (
        crate::facts::pull_request_content::SubmittedReview,
        &UnsentPlace,
        Option<UnsentRevision>,
        OffsetDateTime,
        bool,
    ),
) -> Result<(), Error> {
    let saved = write::save_submitted(store, item, submitted, (place, revision, seen_at));
    // Queue the read even when the save fails: GitHub accepted the Submit, so the PR has changed
    // there either way, and the read is what converges the store.
    if read_again {
        context
            .refreshes
            .fetching
            .fetch_pull_request(item.repository.clone(), item.number);
    }
    let saved = saved?;
    let read = Reading {
        github,
        queue: context.refreshes,
        syncs: &*context.syncs,
    };
    hand_over_head(&read, item, &saved);
    board.changed(&written_item(item));
    Ok(())
}
