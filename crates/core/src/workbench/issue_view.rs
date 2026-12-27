//! The Issue view: an Issue with its tree, and what it says (ADR 0008).

use std::collections::BTreeSet;

use serde::Serialize;
use specta::Type;

use super::filters::FilterFacts;
use super::trees::{ItemRead, Named, Trees};
use super::{Hidden, IssueItem, TreeEntry, WorkbenchItem, candidates};
use crate::error::Error;
use crate::facts::activity::ItemKey;
use crate::facts::issue_content::IssueContent;
use crate::facts::issues::IssueFacts;
use crate::facts::labels::Label;
use crate::facts::pull_requests::PrState;
use crate::facts::unsent::{SavedCommentClose, SavedPostedUnsent, SavedUnsent, UnsentPlace};
use crate::login::Login;
use crate::repository_settings::RepositorySettings;
use crate::store::{Snapshot, StoreReader};
use crate::work::Causes;

/// An Issue as the Detail pane shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct IssueView {
    /// Its `pull_requests` leave out the ones in `merged`.
    #[serde(flatten)]
    pub issue: IssueItem,
    /// The Origin PRs that merged with none of their Backports open, and the merged Backports listed on
    /// their own, which the view folds into one line (#588).
    pub merged: Vec<TreeEntry>,
    /// How many PRs `merged` holds, Backports included.
    pub merged_count: u32,
    /// Nothing, for an Issue whose author's account has gone.
    pub author: Option<Login>,
    /// Whom it is assigned to, as the sync last read them (#595).
    pub assignees: Vec<Login>,
    /// Its labels as the sync last read them, in name order, as GitHub lists them (#594).
    pub labels: Vec<Label>,
    /// Nothing, until Tsugiki has read this Issue from GitHub once.
    pub content: Option<IssueContent>,
    /// The PRs and Backports in its tree that Need attention, each by itself (#597).
    pub needs_attention: BTreeSet<u32>,
    /// Whether the Issue is Archived or Muted, so its buttons offer Unarchive (#490) or Unmute (#492).
    pub hidden: Option<Hidden>,
    /// Persisted Unsent text or active uncertain check for this Issue's Conversation (#394).
    pub unsent: Option<SavedUnsent>,
    /// Persisted Unsent text or active uncertain check for each posted comment edit of this Issue (#1327).
    pub unsent_posted_edits: Vec<SavedPostedUnsent>,
    /// Persisted Unsent text or active uncertain check for an edit of this Issue's title (#1328).
    pub unsent_title: Option<SavedUnsent>,
    /// Persisted Unsent text or active uncertain check for an edit of this Issue's description (#1328).
    pub unsent_body: Option<SavedUnsent>,
    /// The signed-in user, whose own posted comments carry Edit (#1327).
    pub viewer: Option<Login>,
    /// Persisted follow-up close state from Comment and close after the comment was confirmed (#397).
    pub pending_close: Option<SavedCommentClose>,
}

impl IssueView {
    /// Open PR numbers in this Issue's PR tree, in display order, deduplicated (#1213).
    pub(crate) fn open_pr_numbers(&self) -> Vec<u32> {
        let mut seen = BTreeSet::new();
        let mut numbers = Vec::new();
        for entry in self.issue.pull_requests.iter().chain(&self.merged) {
            for row in entry.rows() {
                if row.state == PrState::Open && seen.insert(row.number) {
                    numbers.push(row.number);
                }
            }
        }
        numbers
    }

    /// Reads Issue `number`, or nothing if Tsugiki doesn't hold it or nobody has signed in yet. This waits
    /// on the database and never on GitHub, so the view opens on what was last read (ADR 0018). It reads the
    /// Issue's tree alone, through the links the store keeps (#842).
    #[expect(
        clippy::too_many_lines,
        reason = "the snapshot read, the Issue it names, and its view fill are one read; splitting would thread the facts, links, and carried text through new parameters"
    )]
    pub(crate) fn read(
        reader: &StoreReader,
        repository: &RepositorySettings,
        number: u32,
    ) -> Result<Option<Self>, Error> {
        let trees_of = move |trees: &mut Trees<'_, '_>| {
            let issues = BTreeSet::from([number]);
            let prs = trees.under(&issues)?;
            Ok(Named { issues, prs })
        };
        let more = move |snapshot: &Snapshot<'_>| {
            Ok((
                snapshot.filter_results()?,
                snapshot.issue_content(number)?,
                snapshot.posted_edit_unsent(number)?,
                snapshot.unsent_text(&UnsentPlace::ItemTitle { number })?,
                snapshot.unsent_text(&UnsentPlace::ItemBody { number })?,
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
            more: (filters, content, unsent_posted_edits, unsent_title, unsent_body),
        } = read;
        let viewer = facts.viewer.clone();
        let held = facts.issues.iter().find(|issue| issue.number == number);
        let (author, assignees, labels) = held
            .map(|issue| {
                let IssueFacts {
                    author,
                    assignees,
                    labels,
                    ..
                } = issue.clone();
                (author, assignees, labels)
            })
            .unwrap_or_default();
        // A Matched PR is one any Filter found, on the Workbench or off it, as its view lists it first.
        let matched = FilterFacts::new(repository, filters).found();
        let causes = Causes::of(&facts, repository);
        let found = candidates((facts, &links), repository, &BTreeSet::new(), &causes)
            .into_iter()
            .find_map(|item| match item {
                WorkbenchItem::Issue(issue) if issue.number == number => Some(issue),
                WorkbenchItem::Issue(_)
                | WorkbenchItem::StandalonePr(_)
                | WorkbenchItem::StandaloneBackport(_)
                | WorkbenchItem::Placeholder(_) => None,
            });
        Ok(found.map(|issue| {
            viewed(
                issue,
                &IssueSeen {
                    number,
                    causes: &causes,
                    matched: &matched,
                    unsent,
                    unsent_posted_edits,
                    unsent_title,
                    unsent_body,
                    viewer,
                    pending_close,
                },
                (author, assignees, labels, content),
            )
        }))
    }
}

/// The number, row causes, matched filters, and carried `SavedUnsent` and `SavedCommentClose` an Issue
/// view reads with (ADR 0008).
struct IssueSeen<'a> {
    number: u32,
    causes: &'a Causes,
    matched: &'a BTreeSet<u32>,
    unsent: Option<SavedUnsent>,
    unsent_posted_edits: Vec<SavedPostedUnsent>,
    unsent_title: Option<SavedUnsent>,
    unsent_body: Option<SavedUnsent>,
    viewer: Option<Login>,
    pending_close: Option<SavedCommentClose>,
}

/// The view of Issue `number` as `issue` holds it, with its merged PRs folded and what it Needs attention
/// for, beside its author, assignees and labels.
fn viewed(
    mut issue: IssueItem,
    seen: &IssueSeen<'_>,
    (author, assignees, labels, content): (
        Option<Login>,
        Vec<Login>,
        Vec<Label>,
        Option<IssueContent>,
    ),
) -> IssueView {
    let IssueSeen {
        number,
        causes,
        matched,
        unsent,
        unsent_posted_edits,
        unsent_title,
        unsent_body,
        viewer,
        pending_close,
    } = seen;
    let number = *number;
    let key = ItemKey::Issue { number };
    let hidden = Hidden::of(causes, key, &issue.numbers());
    let prs: Vec<u32> = issue.rows().into_iter().map(|row| row.number).collect();
    let needs_attention = causes.needing_attention_in(key, &prs);
    let stays = |pr: u32| matched.contains(&pr) || needs_attention.contains(&pr);
    let (open, merged) = fold(std::mem::take(&mut issue.pull_requests), stays);
    let merged_count: usize = merged.iter().map(|entry| entry.rows().len()).sum();
    IssueView {
        issue: IssueItem {
            pull_requests: open,
            ..issue
        },
        merged,
        merged_count: u32::try_from(merged_count).unwrap_or(u32::MAX),
        author,
        assignees,
        labels,
        content,
        needs_attention,
        hidden,
        unsent: unsent.clone(),
        unsent_posted_edits: unsent_posted_edits.clone(),
        unsent_title: unsent_title.clone(),
        unsent_body: unsent_body.clone(),
        viewer: viewer.clone(),
        pending_close: pending_close.clone(),
    }
}

/// Splits an Issue's tree into the entries the view lists and the ones it folds. An Origin PR folds once it
/// has merged and none of its Backports is open: a Backport closed unmerged is done too, as when a manual one
/// replaced a bot's that conflicted. A Backport listed on its own folds once it has merged. Either stays
/// listed when one of its PRs Needs attention or a Filter matched it, which `stays` says of each number.
fn fold(entries: Vec<TreeEntry>, stays: impl Fn(u32) -> bool) -> (Vec<TreeEntry>, Vec<TreeEntry>) {
    entries.into_iter().partition(|entry| {
        let done = match entry {
            TreeEntry::Pr(tree) => {
                let beneath = tree.backports.iter().map(|backport| &backport.row);
                tree.row.state == PrState::Merged
                    && beneath.into_iter().all(|row| row.state != PrState::Open)
            }
            TreeEntry::Backport(backport) => backport.row.state == PrState::Merged,
        };
        !done || entry.rows().iter().any(|row| stays(row.number))
    })
}

#[cfg(test)]
mod tests;
