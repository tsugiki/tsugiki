//! A PR's Conversation: its description and recent comments, and its Reviews with a line for each thread a
//! Review started (#156). Files shows the threads themselves under their code (#184).

use std::collections::HashSet;

use serde::{Deserialize, Deserializer};
use serde_json::json;
use time::OffsetDateTime;

use super::checks::{self, DetailedLastCommitWire};
use super::issue_content::{IssueWire, MinimizedWire, Thread, big_int};
use super::pull_requests::{Nodes, Person, RateLimit};
use super::{GitHub, RATE_LIMIT_FIELDS, Request, Selection};
use crate::error::{Error, ErrorKind};
use crate::facts::CommitSha;
use crate::facts::checks::PrChecks;
use crate::facts::issue_content::Comment;
use crate::facts::pull_request_content::{
    Anchor, DiffHunk, Opening, PullRequestContent, Resolution, Review, ReviewId, Side, Subject,
    Submission, ThreadComment, ThreadCommentId, ThreadId, ThreadLine, ThreadPermissions,
    ThreadState,
};
use crate::facts::pull_requests::{MergeObservation, MergeableState, ReviewState};
use crate::repository::RepositoryName;

/// The review thread fields a read and the resolve and unresolve mutations both select.
pub(crate) const THREAD_STATE_FRAGMENT: &str = "fragment ThreadState on PullRequestReviewThread { id isResolved viewerCanResolve \
     viewerCanUnresolve }";

/// The payload and fragment of a mutation that changes a review thread's resolution.
pub(crate) const THREAD_STATE: Selection<'static> = Selection {
    payload: "{ thread { ...ThreadState } }",
    fragments: THREAD_STATE_FRAGMENT,
};

/// The Reviews and threads the Conversation reads beside the comments. The last 100 Reviews and the last 100
/// threads, with the first 100 comments of each, cost GitHub about 104 requests: one point (ADR 0015). GitHub
/// counts a request for each thread's comments, however many it gives. Each reply in a thread is a Review of
/// its own on GitHub, so a busy PR needs all 100 to hold the Reviews worth showing.
pub(super) const REVIEW_FIELDS: &str = " updatedAt baseRefOid headRefOid mergeable \
     reviews(last: 100) { totalCount nodes { id \
     fullDatabaseId author { login } state submittedAt bodyHTML \
     isMinimized minimizedReason commit { oid } } } \
     reviewThreads(last: 100) { nodes { ...ThreadState path line originalLine \
     diffSide subjectType isOutdated comments(first: 100) { \
     totalCount nodes { fullDatabaseId pullRequestReview { id } \
     author { login } createdAt bodyHTML bodyText isMinimized \
     minimizedReason diffHunk } } } }";

/// The longest start of a thread's first comment that Tsugiki keeps. The line cuts it again to fit the
/// pane.
const FIRST_WORDS: usize = 120;

/// GitHub's `isResolved`.
fn resolution<'de, D: Deserializer<'de>>(answer: D) -> Result<Resolution, D::Error> {
    let resolved = bool::deserialize(answer)?;
    Ok(if resolved {
        Resolution::Resolved
    } else {
        Resolution::Open
    })
}

/// GitHub's `isOutdated`.
fn anchor<'de, D: Deserializer<'de>>(answer: D) -> Result<Anchor, D::Error> {
    let outdated = bool::deserialize(answer)?;
    Ok(if outdated {
        Anchor::Outdated
    } else {
        Anchor::Current
    })
}

/// GitHub's node id of a Review, which ties a thread's comments to the Review that wrote them.
#[derive(Deserialize, PartialEq, Eq, Clone)]
struct ReviewNodeId(String);

#[derive(Deserialize)]
struct CommitWire {
    oid: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReviewWire {
    id: ReviewNodeId,
    #[serde(default, deserialize_with = "big_int")]
    full_database_id: Option<u64>,
    author: Option<Person>,
    state: ReviewState,
    #[serde(with = "time::serde::rfc3339::option")]
    submitted_at: Option<OffsetDateTime>,
    #[serde(rename = "bodyHTML")]
    body_html: String,
    #[serde(flatten)]
    minimized: MinimizedWire,
    commit: Option<CommitWire>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReviewsWire {
    total_count: u32,
    nodes: Vec<Option<ReviewWire>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum SubjectType {
    Line,
    File,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadCommentWire {
    #[serde(default, deserialize_with = "big_int")]
    full_database_id: Option<u64>,
    pull_request_review: Option<ReviewIdWire>,
    author: Option<Person>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(rename = "bodyHTML")]
    body_html: String,
    body_text: String,
    #[serde(flatten)]
    minimized: MinimizedWire,
    diff_hunk: String,
}

#[derive(Deserialize)]
struct ReviewIdWire {
    id: ReviewNodeId,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadCommentsWire {
    total_count: u32,
    nodes: Vec<Option<ThreadCommentWire>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadStateWire {
    id: ThreadId,
    #[serde(rename = "isResolved", deserialize_with = "resolution")]
    resolution: Resolution,
    #[serde(flatten)]
    permissions: ThreadPermissions,
}

impl ThreadStateWire {
    fn state(self) -> ThreadState {
        ThreadState {
            id: self.id,
            resolution: self.resolution,
            permissions: self.permissions,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadWire {
    #[serde(flatten)]
    state: ThreadStateWire,
    path: String,
    line: Option<u32>,
    original_line: Option<u32>,
    diff_side: Side,
    subject_type: SubjectType,
    #[serde(rename = "isOutdated", deserialize_with = "anchor")]
    anchor: Anchor,
    comments: ThreadCommentsWire,
}

#[derive(Deserialize)]
struct ThreadsWire {
    nodes: Vec<Option<ThreadWire>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PullRequestWire {
    #[serde(flatten)]
    conversation: IssueWire,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
    #[serde(default)]
    base_ref_oid: Option<String>,
    head_ref_oid: String,
    #[serde(default)]
    mergeable: Option<MergeableState>,
    reviews: ReviewsWire,
    review_threads: ThreadsWire,
    #[serde(default)]
    last_commit: Option<Nodes<DetailedLastCommitWire>>,
}

/// The first line of `text` with words in it, cut to [`FIRST_WORDS`] characters.
fn first_words(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty());
    line.unwrap_or_default().chars().take(FIRST_WORDS).collect()
}

impl ThreadWire {
    /// The id of the Review that started it, and the thread. Nothing, for a thread with no first comment.
    /// A comment of the user's Pending review, `pending`, is a draft, which the replies don't count.
    fn into_line(self, pending: Option<&ReviewNodeId>) -> Option<(ReviewNodeId, ThreadLine)> {
        let ThreadWire {
            state,
            path,
            line,
            original_line,
            diff_side,
            subject_type,
            anchor,
            comments,
        } = self;
        let id = state.id.clone();
        let resolution = state.resolution;
        let permissions = state.permissions;
        let total = comments.total_count;
        let comments: Vec<ThreadCommentWire> = comments.nodes.into_iter().flatten().collect();
        let first = comments.first()?;
        let review = first.pull_request_review.as_ref()?.id.clone();
        let opening = match first.minimized.reason() {
            Some(reason) => Opening::Hidden { reason },
            None => Opening::Words {
                words: first_words(&first.body_text),
            },
        };
        let (subject, hunk) = match subject_type {
            SubjectType::Line => (
                Subject::Line {
                    side: diff_side,
                    line,
                    original: original_line,
                },
                DiffHunk::parse(&first.diff_hunk),
            ),
            SubjectType::File => (Subject::File, None),
        };
        let comments = comments.into_iter().map(|comment| {
            let drafted = comment
                .pull_request_review
                .is_some_and(|review| Some(&review.id) == pending);
            ThreadComment {
                id: comment.full_database_id.map(ThreadCommentId::new),
                comment: Comment {
                    author: comment.author.map(|person| person.login),
                    created_at: comment.created_at,
                    body_html: comment.body_html,
                    hidden: comment.minimized.reason(),
                },
                submission: if drafted {
                    Submission::Pending
                } else {
                    Submission::Submitted
                },
            }
        });
        let comments: Vec<ThreadComment> = comments.collect();
        let drafts = comments
            .iter()
            .skip(1)
            .filter(|comment| comment.submission == Submission::Pending);
        let drafts = u32::try_from(drafts.count()).unwrap_or(u32::MAX);
        let replies = total.saturating_sub(1).saturating_sub(drafts);
        let thread = ThreadLine {
            id,
            path,
            opening,
            replies,
            resolution,
            anchor,
            action: permissions.action(resolution),
            permissions,
            subject,
            comments,
            hunk,
        };
        Some((review, thread))
    }
}

impl From<PullRequestWire> for PullRequestContent {
    fn from(wire: PullRequestWire) -> Self {
        let read: Vec<ReviewWire> = wire.reviews.nodes.into_iter().flatten().collect();
        // GitHub shows a Pending review to its author alone, so one here is the user's.
        let pending = read
            .iter()
            .find(|review| review.state == ReviewState::Pending)
            .map(|review| review.id.clone());
        let mut threads: Vec<(ReviewNodeId, ThreadLine)> = wire
            .review_threads
            .nodes
            .into_iter()
            .flatten()
            .filter_map(|thread| thread.into_line(pending.as_ref()))
            .collect();
        let drafts = threads.extract_if(.., |(id, _)| Some(&*id) == pending.as_ref());
        let mut drafts: Vec<ThreadLine> = drafts.map(|(_, thread)| thread).collect();
        for thread in &mut drafts {
            thread.action = thread.permissions.pending_action(thread.resolution);
        }
        let held = u32::try_from(read.len()).unwrap_or(u32::MAX);
        let mut reviews: Vec<Review> = read
            .into_iter()
            .filter_map(|review| {
                let submitted_at = review.submitted_at?;
                let started = threads.extract_if(.., |(id, _)| *id == review.id);
                let started: Vec<ThreadLine> = started.map(|(_, thread)| thread).collect();
                let only_replied = review.state == ReviewState::Commented
                    && review.body_html.trim().is_empty()
                    && started.is_empty();
                (review.state != ReviewState::Pending && !only_replied).then(|| Review {
                    id: review.full_database_id.map(ReviewId::new),
                    author: review.author.map(|person| person.login),
                    state: review.state,
                    commit: review
                        .commit
                        .and_then(|commit| CommitSha::parse(&commit.oid)),
                    submitted_at,
                    body_html: review.body_html,
                    hidden: review.minimized.reason(),
                    threads: started,
                })
            })
            .collect();
        reviews.sort_by_key(|review| review.submitted_at);
        Self {
            conversation: wire.conversation.into(),
            reviews,
            earlier_reviews: wire.reviews.total_count.saturating_sub(held),
            head: CommitSha::parse(&wire.head_ref_oid),
            pending: drafts,
        }
    }
}

/// The PR head's checks a Conversation read brought.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChecksRead {
    /// The read didn't ask for them.
    NotAsked,
    /// The read asked, but GitHub wouldn't give a page.
    Unavailable,
    Known(PrChecks),
}

/// A PR's Conversation as GitHub gave it, and the points GitHub has left.
#[derive(Debug)]
pub struct PullRequestRead {
    pub content: PullRequestContent,
    /// GitHub's `updatedAt` for the PR at this read, which tells the store whether the head the content
    /// names is newer than the head it keeps.
    pub updated_at: OffsetDateTime,
    /// The commit pair and `mergeable` state read with this Conversation, for the PR's merge conflict cache.
    pub merge: MergeObservation,
    /// The PR head's checks, or why the read has none.
    pub checks: ChecksRead,
    pub rate_limit: RateLimit,
}

/// GitHub's answer to a mutation that resolves or unresolves a review thread.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ThreadAnswer {
    resolve_review_thread: Option<ThreadPayload>,
    unresolve_review_thread: Option<ThreadPayload>,
}

#[derive(Deserialize)]
struct ThreadPayload {
    thread: Option<ThreadStateWire>,
}

impl ThreadAnswer {
    pub(crate) fn state(self) -> Result<ThreadState, Error> {
        self.resolve_review_thread
            .and_then(|payload| payload.thread)
            .or_else(|| {
                self.unresolve_review_thread
                    .and_then(|payload| payload.thread)
            })
            .map(ThreadStateWire::state)
            .ok_or_else(|| Error::new(ErrorKind::QueryRefused, "GitHub returned no review thread."))
    }
}

impl GitHub {
    /// Reads review thread `thread`'s state by its node ID, after a write whose outcome was unknown (#399).
    pub(crate) fn read_back_thread(&self, thread: &ThreadId) -> Result<ThreadState, Error> {
        #[derive(Deserialize)]
        struct Data {
            node: Option<ThreadNode>,
        }
        #[derive(Deserialize)]
        #[serde(tag = "__typename")]
        enum ThreadNode {
            PullRequestReviewThread(ThreadStateWire),
            #[serde(other)]
            Other,
        }
        let query = format!(
            "query ReadBackThread($id: ID!) {{ node(id: $id) {{ __typename ... on \
             PullRequestReviewThread {{ ...ThreadState }} }} {RATE_LIMIT_FIELDS} }} \
             {THREAD_STATE_FRAGMENT}"
        );
        let data: Data = self.query(&Request {
            operation: "ReadBackThread",
            query: query.into(),
            variables: json!({ "id": thread.node() }),
        })?;
        match data.node {
            Some(ThreadNode::PullRequestReviewThread(state)) => {
                let state = state.state();
                if &state.id != thread {
                    return Err(Error::new(
                        ErrorKind::QueryRefused,
                        "GitHub returned another review thread.",
                    ));
                }
                Ok(state)
            }
            _ => Err(Error::new(
                ErrorKind::NotFound,
                "GitHub no longer returns this review thread.",
            )),
        }
    }

    /// PR `number`'s Conversation: its description, recent comments, Reviews and its head's checks.
    pub fn pull_request_content(
        &self,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<PullRequestRead, Error> {
        self.pull_request_read(repository, number, Thread::PullRequest)
    }

    /// PR `number`'s Conversation without its checks, for a read-ahead that only wants the Conversation.
    pub(crate) fn pull_request_conversation(
        &self,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<PullRequestRead, Error> {
        self.pull_request_read(repository, number, Thread::PullRequestConversation)
    }

    fn pull_request_read(
        &self,
        repository: &RepositoryName,
        number: u32,
        thread: Thread,
    ) -> Result<PullRequestRead, Error> {
        let (mut wire, mut rate_limit): (PullRequestWire, RateLimit) =
            self.conversation(thread, repository, number)?;
        let updated_at = wire.updated_at;
        let merge = MergeObservation {
            head: CommitSha::parse(&wire.head_ref_oid),
            base: wire.base_ref_oid.as_deref().and_then(CommitSha::parse),
            mergeable: wire.mergeable,
        };
        let checks = if thread.with_checks() {
            let first = wire
                .last_commit
                .take()
                .unwrap_or(Nodes { nodes: Vec::new() });
            match self.all_checks(ChecksWalk {
                repository,
                number,
                head_fallback: &wire.head_ref_oid,
                last_commit: first,
                rate_limit: &mut rate_limit,
            }) {
                Some(checks) => ChecksRead::Known(checks),
                None => ChecksRead::Unavailable,
            }
        } else {
            ChecksRead::NotAsked
        };
        Ok(PullRequestRead {
            updated_at,
            content: wire.into(),
            merge,
            checks,
            rate_limit,
        })
    }

    /// Reads all pages of PR `number`'s checks after `last_commit`. Gives `None` if a later page names
    /// another head or GitHub won't give it.
    fn all_checks(&self, walk: ChecksWalk<'_>) -> Option<PrChecks> {
        let ChecksWalk {
            repository,
            number,
            head_fallback,
            last_commit,
            rate_limit,
        } = walk;
        let mut read = checks::first_page(head_fallback, last_commit)?;
        let mut seen = HashSet::new();
        while let Some(cursor) = read.next.take() {
            if !seen.insert(cursor.clone()) {
                log::warn!("GitHub gave PR #{number} in {repository} the same checks cursor twice");
                return None;
            }
            let page = match self.pull_request_checks_page(repository, number, &cursor) {
                Ok(page) => page,
                Err(problem) => {
                    log::warn!(
                        "GitHub wouldn't give PR #{number} in {repository} another page of checks: {}",
                        problem.message
                    );
                    return None;
                }
            };
            *rate_limit = page.rate_limit;
            if page.head.as_ref() != Some(&read.checks.head) {
                return None;
            }
            if page.state.is_some() {
                read.checks.state = page.state;
            }
            read.checks.checks.extend(page.checks);
            checks::sort_checks(&mut read.checks.checks);
            read.next = page.next;
        }
        Some(read.checks)
    }
}

/// The repository, head and first page that reading a PR's remaining check pages needs, with where to put
/// the points of those pages.
struct ChecksWalk<'a> {
    repository: &'a RepositoryName,
    number: u32,
    head_fallback: &'a str,
    last_commit: Nodes<DetailedLastCommitWire>,
    rate_limit: &'a mut RateLimit,
}

#[cfg(test)]
mod tests;
