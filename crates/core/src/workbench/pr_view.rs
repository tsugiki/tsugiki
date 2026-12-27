//! The PR view: a PR's row, and its Conversation (ADR 0008). The Files tab comes with the diff.

use std::collections::BTreeSet;

use serde::Serialize;
use specta::Type;

use super::trees::{ItemRead, Named, Trees};
use super::{Hidden, WorkbenchItem, WorkbenchRow, candidates};
use crate::error::Error;
use crate::facts::checks::PrChecks;
use crate::facts::pull_request_content::{
    Opening, PullRequestContent, Subject, Submission, ThreadId, ThreadLine,
};
use crate::facts::pull_requests::{NodeId, PrTotals};
use crate::facts::unsent::{
    DraftId, SavedCommentClose, SavedDraftUnsent, SavedPostedUnsent, SavedReplyUnsent,
    SavedThreadUnsent, SavedUnsent, UnsentPlace,
};
use crate::login::Login;
use crate::repository_settings::RepositorySettings;
use crate::store::{Snapshot, StoreReader};
use crate::work::{Causes, Hiding, SharedReviews};

/// A PR as the Detail pane shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct PrView {
    #[serde(flatten)]
    pub row: WorkbenchRow,
    /// GitHub's totals for the PR's whole change. Nothing until a fetch saves them.
    pub totals: Option<PrTotals>,
    /// Its description, comments and Reviews. Nothing, until Tsugiki has read this PR from GitHub once.
    pub content: Option<PullRequestContent>,
    /// The user's Pending review on the PR, with its drafts (#413). Nothing while the PR has none.
    pub pending_review: Option<PendingReview>,
    /// Its head's checks, when Tsugiki has read them for the head the PR's facts keep (#1256).
    pub checks: Option<PrChecks>,
    /// The Origin PR whose review state this Bot backport shares (ADR 0011), so its `your_review` names that
    /// PR's reviewed commit and files.
    pub shares_review_of: Option<u32>,
    /// Whether the user's own state hides the item that holds the PR. On a Muted item the header offers no
    /// Mark Seen or Mark Unseen (#492), whether or not the list holds the item.
    pub hidden: Option<Hidden>,
    /// The Issues whose trees hold the PR, in number order. Pin acts on one of them while the PR is on show
    /// (#488), and on none for a Standalone PR.
    pub issues: Vec<HoldingIssue>,
    /// The item that holds the PR, with its part in Mark Seen: the Issue whose tree holds it, or the
    /// Standalone PR or Standalone Backport that is its own item (#1077). Archive, Mute and Mute author act
    /// on it, whether or not the list on show holds it.
    pub holding: Hiding,
    /// Persisted Unsent text or active uncertain check for this PR's Conversation (#394).
    pub unsent: Option<SavedUnsent>,
    /// Persisted Unsent text or active uncertain check for each new review thread composer of this PR
    /// (#404, #413).
    pub unsent_threads: Vec<SavedThreadUnsent>,
    /// Persisted Unsent text or active uncertain check for each review thread reply composer of this PR
    /// (#409).
    pub unsent_replies: Vec<SavedReplyUnsent>,
    /// Persisted Unsent text or active uncertain check for each draft edit of this PR (#417).
    pub unsent_edits: Vec<SavedDraftUnsent>,
    /// Persisted Unsent text or active uncertain check for each posted Conversation comment edit of
    /// this PR (#1327).
    pub unsent_posted_edits: Vec<SavedPostedUnsent>,
    /// Persisted Unsent text or active uncertain check for each submitted review comment edit of this
    /// PR (#1327).
    pub unsent_submitted_edits: Vec<SavedPostedUnsent>,
    /// Persisted Unsent text or active uncertain check for an edit of this PR's title (#1328).
    pub unsent_title: Option<SavedUnsent>,
    /// Persisted Unsent text or active uncertain check for an edit of this PR's description (#1328).
    pub unsent_body: Option<SavedUnsent>,
    /// The signed-in user, whose own posted comments carry Edit (#1327).
    pub viewer: Option<Login>,
    /// Persisted Unsent text or active uncertain check for the Submit summary of this PR (#415).
    pub unsent_submit: Option<SavedUnsent>,
    /// Whether the PR is the viewer's own, so GitHub refuses Approve and Request changes on it (#415).
    pub own: bool,
    /// Persisted follow-up close state from Comment and close after the comment was confirmed (#397).
    pub pending_close: Option<SavedCommentClose>,
}

/// The user's Pending review on a PR, with its drafts (#413).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct PendingReview {
    /// GitHub's node ID of the review, which Submit names (#402). Nothing for a Pending review kept from
    /// before Tsugiki kept its ID, until the next read.
    #[specta(type = Option<String>)]
    pub id: Option<NodeId>,
    /// Each draft comment in the review, its threads started by the review first, oldest comment first.
    pub drafts: Vec<PendingDraft>,
}

/// A draft comment in the user's Pending review (#413).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct PendingDraft {
    /// The thread the draft sits in, which a click opens in Files.
    pub thread: ThreadId,
    /// The file, as GitHub names it.
    pub path: String,
    /// The line or whole file the thread sits on.
    pub subject: Subject,
    /// The first words of the draft's text.
    pub words: String,
    /// GitHub's node ID of the draft comment, which Edit and Delete name (#417, #418). Nothing for a comment
    /// kept from before Tsugiki asked for it.
    pub id: Option<DraftId>,
}

/// The Issues whose trees hold PR `number` among `items`, in number order.
fn holding_issues(items: &[WorkbenchItem], number: u32) -> Vec<HoldingIssue> {
    let holds = |item: &WorkbenchItem| item.rows().iter().any(|row| row.number == number);
    (items.iter().filter(|item| holds(item)))
        .filter_map(|item| match item {
            WorkbenchItem::Issue(issue) => Some(HoldingIssue {
                number: issue.number,
                pinned: issue.pinned,
            }),
            WorkbenchItem::StandalonePr(_)
            | WorkbenchItem::StandaloneBackport(_)
            | WorkbenchItem::Placeholder(_) => None,
        })
        .collect()
}

/// The user's Pending review in `content`, with its drafts. Nothing when the PR has none; a Pending review
/// GitHub holds open with no drafts is here with an empty list.
fn pending_review(content: Option<&PullRequestContent>) -> Option<PendingReview> {
    let content = content?;
    let mut drafts = Vec::new();
    for thread in &content.pending {
        push_drafts(&mut drafts, thread);
    }
    for review in &content.reviews {
        for thread in &review.threads {
            push_drafts(&mut drafts, thread);
        }
    }
    if content.pending_review_id.is_none() && content.pending.is_empty() && drafts.is_empty() {
        return None;
    }
    Some(PendingReview {
        id: content.pending_review_id.clone(),
        drafts,
    })
}

/// Adds each Pending draft comment of `thread` to `drafts`, in the thread's own order.
fn push_drafts(drafts: &mut Vec<PendingDraft>, thread: &ThreadLine) {
    let opening = match &thread.opening {
        Opening::Words { words } => words.as_str(),
        Opening::Hidden { .. } => "",
    };
    for (at, comment) in thread.comments.iter().enumerate() {
        if comment.submission != Submission::Pending {
            continue;
        }
        let words = if at == 0 && comment.words.is_empty() {
            opening.to_owned()
        } else {
            comment.words.clone()
        };
        drafts.push(PendingDraft {
            thread: thread.id.clone(),
            path: thread.path.clone(),
            subject: thread.subject,
            words,
            id: comment.draft.clone(),
        });
    }
}

/// An Issue whose tree holds the PR on show, with whether the user pinned it (#488).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub struct HoldingIssue {
    pub number: u32,
    pub pinned: bool,
}

impl PrView {
    /// Reads PR `number`, or nothing if Tsugiki doesn't hold it or nobody has signed in yet. This waits on
    /// the database and never on GitHub, so the view opens on what was last read (ADR 0018). It reads the
    /// trees of the items that hold the PR alone, through the links the store keeps (#842).
    #[expect(
        clippy::too_many_lines,
        reason = "the trees to read, the extra reads beside them, and the view they build are one read; splitting would thread the reader and snapshot through new parameters"
    )]
    pub(crate) fn read(
        reader: &StoreReader,
        repository: &RepositorySettings,
        number: u32,
    ) -> Result<Option<Self>, Error> {
        let conventions = repository.conventions;
        let trees_of = move |trees: &mut Trees<'_, '_>| {
            let own = trees.of_prs(&BTreeSet::from([number]))?;
            let issues = trees.issues_holding(&own, number);
            let mut prs = trees.under(&issues)?;
            prs.extend(own);
            Ok(Named { issues, prs })
        };
        let more = move |snapshot: &Snapshot<'_>| {
            Ok((
                snapshot.pull_request_content(number)?,
                snapshot.pull_request_checks(number)?,
                snapshot.new_thread_unsent(number)?,
                snapshot.reply_unsent(number)?,
                snapshot.draft_edit_unsent(number)?,
                snapshot.posted_edit_unsent(number)?,
                snapshot.submitted_edit_unsent(number)?,
                snapshot.unsent_text(&UnsentPlace::ItemTitle { number })?,
                snapshot.unsent_text(&UnsentPlace::ItemBody { number })?,
                snapshot.unsent_text(&UnsentPlace::SubmitSummary { number })?,
            ))
        };
        let Some(read) = ItemRead::read(reader, (repository, number), trees_of, more)? else {
            return Ok(None);
        };
        let ItemRead {
            facts,
            links,
            unsent,
            pending_close,
            more:
                (
                    content,
                    checks,
                    unsent_threads,
                    unsent_replies,
                    unsent_edits,
                    unsent_posted_edits,
                    unsent_submitted_edits,
                    unsent_title,
                    unsent_body,
                    unsent_submit,
                ),
        } = read;
        let viewer = facts.viewer.clone();
        let pr = facts.pull_requests.iter().find(|pr| pr.number == number);
        let own = pr.is_some_and(|pr| {
            facts
                .viewer
                .as_ref()
                .is_some_and(|viewer| pr.author.as_ref() == Some(viewer))
        });
        let head = pr.and_then(|pr| pr.head.clone());
        let totals = pr.and_then(|pr| pr.totals);
        let checks = checks.filter(|checks| Some(&checks.head) == head.as_ref());
        let causes = Causes::of(&facts, repository);
        let shares_review_of =
            SharedReviews::of(&facts.pull_requests, conventions).origin_of(number);
        let items = candidates((facts, &links), repository, &BTreeSet::new(), &causes);
        let issues = holding_issues(&items, number);
        let pending_review = pending_review(content.as_ref());
        let found = items.iter().find_map(|item| {
            let row = item.rows().into_iter().find(|row| row.number == number)?;
            let hidden = Hidden::of(&causes, item.key(), &item.numbers());
            let holding = Hiding {
                key: item.key(),
                mark: item.seen()?.mark.clone(),
            };
            Some((row.clone(), hidden, holding))
        });
        Ok(found.map(|(row, hidden, holding)| Self {
            row,
            totals,
            content,
            pending_review,
            checks,
            shares_review_of,
            hidden,
            issues,
            holding,
            unsent,
            unsent_threads,
            unsent_replies,
            unsent_edits,
            unsent_posted_edits,
            unsent_submitted_edits,
            unsent_title,
            unsent_body,
            viewer,
            unsent_submit,
            own,
            pending_close,
        }))
    }
}

#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod tests;
