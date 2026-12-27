//! A PR's Conversation: its description and recent comments, and its Reviews with a line for each thread a
//! Review started (#156). Files shows the threads themselves under their code (#184).

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Deserializer};
use serde_json::json;
use time::OffsetDateTime;

use super::checks::{self, DetailedLastCommitWire};
use super::issue_content::{IssueWire, MinimizedWire, Thread, big_int};
use super::pull_requests::{Nodes, Person, PullRequestWire as FactsWire, RateLimit};
use super::refresh::PageInfo;
use super::{GitHub, RATE_LIMIT_FIELDS, Request, Selection};
use crate::error::{Error, ErrorKind};
use crate::facts::CommitSha;
use crate::facts::checks::PrChecks;
use crate::facts::issue_content::Comment;
use crate::facts::pull_request_content::{
    AcceptedReviewWrite, Anchor, DiffHunk, NewThreadStart, NewThreadTarget, Opening,
    PullRequestContent, Resolution, Review, ReviewId, ReviewRef, Side, Subject, Submission,
    SubmittedReview, ThreadComment, ThreadCommentId, ThreadId, ThreadLine, ThreadPermissions,
    ThreadState, Viewed, ViewedSnapshot,
};
use crate::facts::pull_requests::{
    LatestReview, MergeObservation, MergeableState, NodeId, ReviewState, SubmitEvent,
};
use crate::facts::unsent::{DraftId, PostedId};
use crate::login::Login;
use crate::repository::RepositoryName;

/// The review thread fields a read and the resolve and unresolve mutations both select.
macro_rules! thread_state_fragment {
    () => {
        "fragment ThreadState on PullRequestReviewThread { id isResolved viewerCanResolve \
         viewerCanUnresolve }"
    };
}

pub(crate) const THREAD_STATE_FRAGMENT: &str = thread_state_fragment!();

/// The payload and fragment of a mutation that changes a review thread's resolution.
pub(crate) const THREAD_STATE: Selection<'static> = Selection {
    payload: "{ thread { ...ThreadState } }",
    fragments: THREAD_STATE_FRAGMENT,
};

/// The payload of a mutation that marks a file Viewed or takes the mark off.
pub(crate) const FILE_VIEWED: Selection<'static> = Selection {
    payload: "{ pullRequest { id headRefOid } }",
    fragments: "",
};

/// The comment fields a review thread write returns, including the states the read query leaves out.
macro_rules! written_comment_fragment {
    () => {
        "fragment WrittenReviewComment on PullRequestReviewComment { id body fullDatabaseId state \
         pullRequestReview { id state } author { login } createdAt bodyHTML bodyText isMinimized \
         minimizedReason diffHunk }"
    };
}

pub(crate) const WRITTEN_COMMENT_FRAGMENT: &str = written_comment_fragment!();

/// The payload and fragments of a mutation that adds a review thread.
pub(crate) const ADDED_REVIEW_THREAD: Selection<'static> = Selection {
    payload: "{ thread { ...ThreadState path line originalLine startLine originalStartLine \
              diffSide startDiffSide subjectType isOutdated pullRequest { headRefOid } \
              comments(first: 100) { totalCount nodes { ...WrittenReviewComment } } } }",
    fragments: concat!(thread_state_fragment!(), " ", written_comment_fragment!()),
};

/// The payload and fragments of a mutation that adds a reply to a review thread.
pub(crate) const ADDED_REVIEW_REPLY: Selection<'static> = Selection {
    payload: "{ comment { ...WrittenReviewComment pullRequest { headRefOid } } }",
    fragments: WRITTEN_COMMENT_FRAGMENT,
};

/// The payload of a mutation that adds a Review and submits it as `COMMENT` with one thread
/// (#419): the Review and its PR facts as a Submit's answer gives them, and the comment the
/// thread starts with its place in the diff. Its fragments are built per send beside it, as a
/// Submit's are: the PR fragment is built from the shared PR fields, which no const can splice.
pub(crate) const COMMENTED_REVIEW_PAYLOAD: &str = "{ pullRequestReview { id fullDatabaseId \
     state submittedAt comments(first: 10) { nodes { ...WrittenReviewComment path line \
     originalLine startLine originalStartLine subjectType } } \
     pullRequest { __typename ...SubmittedPr } } }";

/// The fragments a Comment now mutation's answer spreads (#419): the Submit PR fragment and the
/// written-comment fragment. Built per send, as a Submit's fragment is, and borrowed by the send
/// for its duration.
pub(crate) fn commented_review_fragments() -> String {
    format!("{} {WRITTEN_COMMENT_FRAGMENT}", submitted_pr_fragment())
}

/// The payload of a mutation that starts a Pending review (#409).
pub(crate) const STARTED_REVIEW: Selection<'static> = Selection {
    payload: "{ pullRequestReview { id state } }",
    fragments: "",
};

/// The payload of a mutation that deletes a Pending review (#416).
pub(crate) const DELETED_REVIEW: Selection<'static> = Selection {
    payload: "{ pullRequestReview { id } }",
    fragments: "",
};

/// The payload and fragment of a mutation that edits a draft review comment (#417).
pub(crate) const UPDATED_REVIEW_COMMENT: Selection<'static> = Selection {
    payload: "{ pullRequestReviewComment { ...WrittenReviewComment } }",
    fragments: WRITTEN_COMMENT_FRAGMENT,
};

/// The fragment definition a Submit's answer spreads on its PR: the shared PR fields, with its review
/// requests, latest reviews and review decision (#402).
pub(crate) fn submitted_pr_fragment() -> String {
    format!(
        "fragment SubmittedPr on PullRequest {{ {} }}",
        super::pull_requests::PULL_REQUEST_FIELDS
    )
}

/// The Reviews, threads, and first page of files the Conversation reads beside the comments. The last 100
/// Reviews and the last 100 threads, with the first 100 comments of each, cost GitHub about 104 requests:
/// one point (ADR 0015). GitHub counts a request for each thread's comments, however many it gives. Each
/// reply in a thread is a Review of its own on GitHub, so a busy PR needs all 100 to hold the Reviews worth
/// showing. A PR with more than 100 files reads its further pages as steps of their own.
pub(super) const REVIEW_FIELDS: &str = " updatedAt baseRefOid headRefOid mergeable \
     reviews(last: 100) { totalCount nodes { id \
     fullDatabaseId author { login } state submittedAt bodyHTML \
     isMinimized minimizedReason commit { oid } } } \
     reviewThreads(last: 100) { nodes { ...ThreadState path line originalLine \
     startLine originalStartLine diffSide startDiffSide subjectType isOutdated \
     comments(first: 100) { \
     totalCount nodes { id body fullDatabaseId pullRequestReview { id } \
     author { login } createdAt bodyHTML bodyText isMinimized \
     minimizedReason diffHunk } } } } \
     files(first: 100) { pageInfo { hasNextPage endCursor } nodes { path viewerViewedState } }";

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
struct ReviewNodeId(NodeId);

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

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum SubjectType {
    Line,
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum CommentStateWire {
    Pending,
    Submitted,
}

impl CommentStateWire {
    fn submission(self) -> Submission {
        match self {
            Self::Pending => Submission::Pending,
            Self::Submitted => Submission::Submitted,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadCommentWire {
    #[serde(default)]
    id: Option<DraftId>,
    #[serde(default, deserialize_with = "big_int")]
    full_database_id: Option<u64>,
    #[serde(default)]
    state: Option<CommentStateWire>,
    pull_request_review: Option<ReviewIdWire>,
    #[serde(default)]
    pull_request: Option<HeadWire>,
    author: Option<Person>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(default)]
    body: String,
    #[serde(rename = "bodyHTML")]
    body_html: String,
    body_text: String,
    #[serde(flatten)]
    minimized: MinimizedWire,
    diff_hunk: String,
    #[serde(default)]
    viewer_did_author: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReviewIdWire {
    id: ReviewNodeId,
    #[serde(default, deserialize_with = "big_int")]
    full_database_id: Option<u64>,
    #[serde(default)]
    state: Option<ReviewState>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HeadWire {
    head_ref_oid: String,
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
    #[serde(default)]
    start_line: Option<u32>,
    #[serde(default)]
    original_start_line: Option<u32>,
    #[serde(default)]
    start_diff_side: Option<Side>,
    diff_side: Side,
    subject_type: SubjectType,
    #[serde(rename = "isOutdated", deserialize_with = "anchor")]
    anchor: Anchor,
    comments: ThreadCommentsWire,
    #[serde(default)]
    pull_request: Option<HeadWire>,
}

#[derive(Deserialize)]
struct ThreadsWire {
    nodes: Vec<Option<ThreadWire>>,
}

/// GitHub's `viewerViewedState` of a file of a PR.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum ViewedStateWire {
    Viewed,
    Unviewed,
    /// The user marked the file Viewed, and it has changed since.
    Dismissed,
}

impl From<ViewedStateWire> for Viewed {
    fn from(state: ViewedStateWire) -> Self {
        match state {
            ViewedStateWire::Viewed => Self::Viewed,
            ViewedStateWire::Unviewed => Self::Unviewed,
            ViewedStateWire::Dismissed => Self::ChangedSinceViewed,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileWire {
    path: String,
    viewer_viewed_state: ViewedStateWire,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FilesWire {
    page_info: PageInfo,
    nodes: Vec<Option<FileWire>>,
}

/// The Viewed state of each file in `nodes`, by its path.
fn viewed_files(nodes: Vec<Option<FileWire>>) -> BTreeMap<String, Viewed> {
    nodes
        .into_iter()
        .flatten()
        .map(|file| (file.path, Viewed::from(file.viewer_viewed_state)))
        .collect()
}

/// What a Conversation read learned of the PR's Viewed files (#582).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewedRead {
    /// The read didn't ask for Viewed marks, or GitHub gave no usable head.
    Unknown,
    /// Every file page of one head was read.
    Complete(ViewedSnapshot),
    /// The first page was read, and more pages remain.
    Partial(ViewedWalk),
}

/// A snapshot of a PR's Viewed files being built across pages at one head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewedWalk {
    head: CommitSha,
    files: BTreeMap<String, Viewed>,
    after: Option<String>,
    seen: HashSet<String>,
}

/// The next request of a [`ViewedWalk`], or the end of one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ViewedStep {
    /// Read another page at `after`, or the first page at the snapshot's head when it has no cursor.
    More(ViewedWalk),
    /// Every page was read, and the snapshot is complete.
    Done(ViewedSnapshot),
}

/// What advancing a [`ViewedWalk`] by one page gave.
enum Advance {
    More(ViewedWalk),
    Done(ViewedSnapshot),
    /// GitHub gave the same cursor twice, so the walk stopped without a snapshot.
    Stopped,
}

/// A page of a PR's files as GitHub gave it, with the PR's head at that read.
#[derive(Debug)]
pub(crate) struct ViewedPage {
    head: CommitSha,
    files: BTreeMap<String, Viewed>,
    next: Option<String>,
}

impl ViewedWalk {
    /// Reads this walk's next page from GitHub and advances it by that answer (#582). Gives `None` when
    /// GitHub won't give this PR another page or repeats a cursor, which the log says.
    pub(crate) fn read_next(
        &self,
        github: &GitHub,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<Option<ViewedStep>, Error> {
        let after = self.after.clone();
        let page = match github.pull_request_files_page(repository, number, after.as_deref()) {
            Ok(page) => page,
            Err(problem) if !problem.kind.speaks_for_all_of_github() => {
                log::warn!(
                    "GitHub wouldn't give PR #{number}'s Viewed files: {}",
                    problem.message
                );
                return Ok(None);
            }
            Err(problem) => return Err(problem),
        };
        match self.advance(page) {
            Advance::More(walk) => Ok(Some(ViewedStep::More(walk))),
            Advance::Done(snapshot) => Ok(Some(ViewedStep::Done(snapshot))),
            Advance::Stopped => {
                log::warn!("GitHub gave PR #{number} the same Viewed files cursor twice");
                Ok(None)
            }
        }
    }

    fn advance(&self, page: ViewedPage) -> Advance {
        if page.head != self.head {
            return Advance::More(Self {
                head: page.head,
                files: BTreeMap::new(),
                after: None,
                seen: HashSet::new(),
            });
        }
        let mut files = self.files.clone();
        files.extend(page.files);
        let Some(cursor) = page.next else {
            return Advance::Done(ViewedSnapshot {
                head: self.head.clone(),
                files,
            });
        };
        let mut seen = self.seen.clone();
        if !seen.insert(cursor.clone()) {
            return Advance::Stopped;
        }
        Advance::More(Self {
            head: self.head.clone(),
            files,
            after: Some(cursor),
            seen,
        })
    }
}

/// What first `files` page of a PR at `head` says of its Viewed files.
fn first_viewed(head: &str, files: Option<FilesWire>) -> ViewedRead {
    let Some(files) = files else {
        return ViewedRead::Unknown;
    };
    let Some(head) = CommitSha::parse(head) else {
        return ViewedRead::Unknown;
    };
    let FilesWire { page_info, nodes } = files;
    let files = viewed_files(nodes);
    match page_info.next() {
        None => ViewedRead::Complete(ViewedSnapshot { head, files }),
        Some(cursor) => ViewedRead::Partial(ViewedWalk {
            head,
            files,
            after: Some(cursor.clone()),
            seen: HashSet::from([cursor]),
        }),
    }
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
    files: Option<FilesWire>,
    #[serde(default)]
    last_commit: Option<Nodes<DetailedLastCommitWire>>,
}

impl ThreadWire {
    /// The thread's first comment, which starts it.
    fn first_comment(&self) -> Option<&ThreadCommentWire> {
        self.comments.nodes.iter().flatten().next()
    }
}

impl ThreadCommentWire {
    /// Whether this comment is a draft in the user's open Pending review.
    fn is_pending_review(&self) -> bool {
        self.state == Some(CommentStateWire::Pending)
            || self
                .pull_request_review
                .as_ref()
                .and_then(|review| review.state)
                == Some(ReviewState::Pending)
    }
}

/// Criteria used by #732 read-back to match a new review thread on GitHub.
pub(crate) struct ReviewThreadMatch<'a> {
    pub(crate) body: &'a str,
    pub(crate) since: OffsetDateTime,
    pub(crate) account: Option<&'a Login>,
    pub(crate) target: &'a NewThreadTarget,
}

/// Criteria used by #732 read-back to match a reply in a review thread on GitHub.
pub(crate) struct ReviewReplyMatch<'a> {
    pub(crate) body: &'a str,
    pub(crate) since: OffsetDateTime,
    pub(crate) account: Option<&'a Login>,
    /// The Pending review the reply was sent into, which the matching comment must belong to (#409). Absent
    /// only for a Sending record saved before the reply recorded its review.
    pub(crate) review: Option<&'a NodeId>,
}

/// A body to compare as GitHub stores and returns Markdown: line endings are `\n`, and no line has trailing
/// spaces.
pub(crate) fn normalized_markdown(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether `comment` was written by the sending account, or by the viewer when no account was recorded.
fn authored(comment: &ThreadCommentWire, account: Option<&Login>) -> bool {
    match account {
        Some(login) => comment
            .author
            .as_ref()
            .is_some_and(|author| &author.login == login),
        None => comment.viewer_did_author,
    }
}

/// Whether a thread's `first` comment matches the review write's body and author.
fn comment_matches(comment: &ThreadCommentWire, (body, account): (&str, Option<&Login>)) -> bool {
    authored(comment, account) && normalized_markdown(&comment.body) == normalized_markdown(body)
}

/// Whether `thread` was placed at the review write's `target`, using either its current or original
/// coordinates.
fn thread_matches_target(thread: &ThreadWire, target: &NewThreadTarget) -> bool {
    match target {
        NewThreadTarget::File { path } => {
            thread.subject_type == SubjectType::File && thread.path == *path
        }
        NewThreadTarget::Line {
            path,
            side,
            line,
            start,
            ..
        } => {
            if thread.subject_type != SubjectType::Line
                || thread.path != *path
                || thread.diff_side != *side
                || (thread.line != Some(*line) && thread.original_line != Some(*line))
            {
                return false;
            }
            let start_side = thread.start_diff_side.unwrap_or(thread.diff_side);
            match start {
                Some(start) => {
                    (thread.start_line == Some(start.line)
                        || thread.original_start_line == Some(start.line))
                        && start_side == start.side
                }
                None => thread.start_line.is_none() && thread.original_start_line.is_none(),
            }
        }
    }
}

/// One page of a connection read backwards, as `reviewThreads` and `comments` give it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PreviousPage {
    has_previous_page: bool,
    start_cursor: Option<String>,
}

impl GitHub {
    /// Looks for a new review thread matching `expected` in the sending user's open Pending review on PR
    /// `pull_request` (#732).
    #[expect(
        clippy::too_many_lines,
        reason = "the paging loop reads its own wire types and cursor in one scenario; splitting it would hide the page order"
    )]
    pub(crate) fn find_posted_review_thread(
        &self,
        pull_request: &NodeId,
        expected: ReviewThreadMatch<'_>,
    ) -> Result<Option<AcceptedReviewWrite>, Error> {
        #[derive(Deserialize)]
        struct Data {
            node: Option<ThreadSubject>,
        }
        #[derive(Deserialize)]
        #[serde(tag = "__typename")]
        enum ThreadSubject {
            PullRequest(ThreadsPage),
            #[serde(other)]
            Other,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct ThreadsPage {
            review_threads: ThreadsConnection,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct ThreadsConnection {
            nodes: Vec<Option<ThreadWire>>,
            page_info: PreviousPage,
        }
        let query = format!(
            "query ReadBackReviewThread($id: ID!, $before: String) {{ node(id: $id) {{
                __typename
                ... on PullRequest {{ reviewThreads(last: 30, before: $before) {{
                    nodes {{ ...ThreadState path line originalLine startLine originalStartLine \
                              diffSide startDiffSide subjectType isOutdated \
                              pullRequest {{ headRefOid }} comments(first: 100) {{ totalCount \
                              nodes {{ ...WrittenReviewComment body viewerDidAuthor }} }} }}
                    pageInfo {{ hasPreviousPage startCursor }}
                }} }}
            }} {RATE_LIMIT_FIELDS} }} {THREAD_STATE_FRAGMENT} {WRITTEN_COMMENT_FRAGMENT}"
        );
        let mut before = None;
        loop {
            let Data { node } = self.query(&Request {
                operation: "ReadBackReviewThread",
                query: query.as_str().into(),
                variables: json!({ "id": pull_request, "before": before }),
            })?;
            let Some(ThreadSubject::PullRequest(ThreadsPage { review_threads })) = node else {
                return Err(Error::new(
                    ErrorKind::NotFound,
                    "GitHub no longer returns the PR.",
                ));
            };
            for thread in review_threads.nodes.into_iter().rev().flatten() {
                let Some(comment) = thread.first_comment() else {
                    continue;
                };
                if comment.created_at < expected.since {
                    return Ok(None);
                }
                let matched = comment.is_pending_review()
                    && comment_matches(comment, (expected.body, expected.account))
                    && thread_matches_target(&thread, expected.target);
                if !matched {
                    continue;
                }
                let ParsedThread {
                    review,
                    review_state,
                    head,
                    thread,
                } = thread.into_line(None).ok_or_else(no_review_thread)?;
                return Ok(Some(AcceptedReviewWrite::NewThread {
                    thread,
                    review: ReviewRef {
                        id: review.0,
                        state: review_state.ok_or_else(no_review_state)?,
                    },
                    head: head.ok_or_else(no_review_head)?,
                }));
            }
            if !review_threads.page_info.has_previous_page {
                return Ok(None);
            }
            let cursor = review_threads.page_info.start_cursor;
            if cursor.is_none() || cursor == before {
                return Err(Error::new(
                    ErrorKind::QueryRefused,
                    "GitHub returned no earlier review thread page.",
                ));
            }
            before = cursor;
        }
    }

    /// Looks for a thread a Comment now send created (#419): the sending account's thread, at the
    /// mapped anchor, whose first comment matches the body and was created at or after `since`,
    /// in a submitted Review after `baseline`. Gives the thread and its Review, or nothing when
    /// no thread after the baseline matches, so an older matching thread can't confirm the send.
    #[expect(
        clippy::too_many_lines,
        reason = "the paging loop reads its own wire types and cursor in one scenario; splitting it would hide the page order"
    )]
    pub(crate) fn find_commented_review_thread(
        &self,
        pull_request: &NodeId,
        expected: ReviewThreadMatch<'_>,
        baseline: Option<ReviewId>,
    ) -> Result<Option<(ThreadLine, ReviewRef, CommitSha)>, Error> {
        #[derive(Deserialize)]
        struct Data {
            node: Option<ThreadSubject>,
        }
        #[derive(Deserialize)]
        #[serde(tag = "__typename")]
        enum ThreadSubject {
            PullRequest(ThreadsPage),
            #[serde(other)]
            Other,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct ThreadsPage {
            review_threads: ThreadsConnection,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct ThreadsConnection {
            nodes: Vec<Option<ThreadWire>>,
            page_info: PreviousPage,
        }
        let query = format!(
            "query ReadBackCommentedThread($id: ID!, $before: String) {{ node(id: $id) {{
                __typename
                ... on PullRequest {{ reviewThreads(last: 30, before: $before) {{
                    nodes {{ ...ThreadState path line originalLine startLine originalStartLine \
                              diffSide startDiffSide subjectType isOutdated \
                              pullRequest {{ headRefOid }} comments(first: 100) {{ totalCount \
                              nodes {{ ...WrittenReviewComment body viewerDidAuthor \
                              pullRequestReview {{ fullDatabaseId }} }} }} }}
                    pageInfo {{ hasPreviousPage startCursor }}
                }} }}
            }} {RATE_LIMIT_FIELDS} }} {THREAD_STATE_FRAGMENT} {WRITTEN_COMMENT_FRAGMENT}"
        );
        let mut before = None;
        loop {
            let Data { node } = self.query(&Request {
                operation: "ReadBackCommentedThread",
                query: query.as_str().into(),
                variables: json!({ "id": pull_request, "before": before }),
            })?;
            let Some(ThreadSubject::PullRequest(ThreadsPage { review_threads })) = node else {
                return Err(Error::new(
                    ErrorKind::NotFound,
                    "GitHub no longer returns the PR.",
                ));
            };
            for thread in review_threads.nodes.into_iter().rev().flatten() {
                let Some(comment) = thread.first_comment() else {
                    continue;
                };
                if comment.created_at < expected.since {
                    return Ok(None);
                }
                if !comment_matches(comment, (expected.body, expected.account))
                    || !thread_matches_target(&thread, expected.target)
                {
                    continue;
                }
                let database = comment
                    .pull_request_review
                    .as_ref()
                    .and_then(|review| review.full_database_id);
                // A matching thread too incomplete to save doesn't confirm the send, but it
                // doesn't stop the search either: a later thread may still be this send's, and
                // erroring out here would leave the Sending record locked forever.
                let Some(ParsedThread {
                    review,
                    review_state,
                    head,
                    thread,
                }) = thread.into_line(None)
                else {
                    continue;
                };
                let Some(state) = review_state else {
                    continue;
                };
                // A thread in a Pending review is a draft, not this send's submitted Review.
                if state == ReviewState::Pending {
                    continue;
                }
                // With a baseline, the candidate Review must be newer than everything known
                // when the send went out: the account's latest submitted Review, or, when they
                // had none, the newest Review of any author then known (`comment_now_baseline`
                // records one or the other, so a new send always carries one). Without either,
                // a same-author comment posted on github.com seconds earlier, at or after
                // `since`, would confirm a send that never landed; that fallback is only for a
                // Sending record an earlier build persisted, and the `since` guard above is
                // all that remains for it. A candidate whose Review names no database ID never
                // confirms either way.
                let after_baseline = match (baseline, database) {
                    (Some(baseline), Some(database)) => database > baseline.get(),
                    (Some(_), None) => false,
                    (None, _) => true,
                };
                if !after_baseline {
                    continue;
                }
                let Some(head) = head else {
                    continue;
                };
                return Ok(Some((
                    thread,
                    ReviewRef {
                        id: review.0,
                        state,
                    },
                    head,
                )));
            }
            if !review_threads.page_info.has_previous_page {
                return Ok(None);
            }
            let cursor = review_threads.page_info.start_cursor;
            if cursor.is_none() || cursor == before {
                return Err(Error::new(
                    ErrorKind::QueryRefused,
                    "GitHub returned no earlier review thread page.",
                ));
            }
            before = cursor;
        }
    }

    /// Looks for a reply matching `expected` in review thread `thread` (#732), whether it is a draft in the
    /// viewer's Pending review or a submitted reply, in the exact review the write named (#409).
    #[expect(
        clippy::too_many_lines,
        reason = "the paging loop reads its own wire types and cursor in one scenario; splitting it would hide the page order"
    )]
    pub(crate) fn find_posted_review_reply(
        &self,
        thread: &ThreadId,
        expected: ReviewReplyMatch<'_>,
    ) -> Result<Option<AcceptedReviewWrite>, Error> {
        #[derive(Deserialize)]
        struct Data {
            node: Option<ReplySubject>,
        }
        #[derive(Deserialize)]
        #[serde(tag = "__typename")]
        enum ReplySubject {
            PullRequestReviewThread(ReplyThread),
            #[serde(other)]
            Other,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct ReplyThread {
            id: ThreadId,
            pull_request: Option<HeadWire>,
            comments: ReplyComments,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct ReplyComments {
            nodes: Vec<Option<ThreadCommentWire>>,
            page_info: PreviousPage,
        }
        let query = format!(
            "query ReadBackReviewReply($id: ID!, $before: String) {{ node(id: $id) {{
                __typename
                ... on PullRequestReviewThread {{
                    id
                    pullRequest {{ headRefOid }}
                    comments(last: 30, before: $before) {{
                        nodes {{ ...WrittenReviewComment body viewerDidAuthor }}
                        pageInfo {{ hasPreviousPage startCursor }}
                    }}
                }}
            }} {RATE_LIMIT_FIELDS} }} {WRITTEN_COMMENT_FRAGMENT}"
        );
        let mut before = None;
        loop {
            let Data { node } = self.query(&Request {
                operation: "ReadBackReviewReply",
                query: query.as_str().into(),
                variables: json!({ "id": thread.node(), "before": before }),
            })?;
            let Some(ReplySubject::PullRequestReviewThread(reply_thread)) = node else {
                return Err(Error::new(
                    ErrorKind::NotFound,
                    "GitHub no longer returns this review thread.",
                ));
            };
            if reply_thread.id != *thread {
                // A reply in another thread cannot confirm this send.
                return Ok(None);
            }
            for comment in reply_thread.comments.nodes.into_iter().rev().flatten() {
                if comment.created_at < expected.since {
                    return Ok(None);
                }
                if !comment_matches(&comment, (expected.body, expected.account)) {
                    continue;
                }
                let review = comment.pull_request_review.as_ref().ok_or_else(no_review)?;
                if let Some(expected) = expected.review
                    && &review.id.0 != expected
                {
                    // A reply in another review cannot confirm this send (#409).
                    continue;
                }
                let state = review.state.ok_or_else(no_review_state)?;
                let review = ReviewRef {
                    id: review.id.0.clone(),
                    state,
                };
                let head = reply_thread
                    .pull_request
                    .as_ref()
                    .and_then(|head| CommitSha::parse(&head.head_ref_oid))
                    .ok_or_else(no_review_head)?;
                let comment = comment_from_wire(comment, None);
                return Ok(Some(AcceptedReviewWrite::Reply {
                    thread: thread.clone(),
                    comment,
                    review,
                    head,
                }));
            }
            if !reply_thread.comments.page_info.has_previous_page {
                return Ok(None);
            }
            let cursor = reply_thread.comments.page_info.start_cursor;
            if cursor.is_none() || cursor == before {
                return Err(Error::new(
                    ErrorKind::QueryRefused,
                    "GitHub returned no earlier review comment page.",
                ));
            }
            before = cursor;
        }
    }
}

/// The first line of `text` with words in it, cut to [`FIRST_WORDS`] characters.
fn first_words(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty());
    line.unwrap_or_default().chars().take(FIRST_WORDS).collect()
}

/// A thread parsed from GitHub's answer, with the Review that started it and the head a write returned.
struct ParsedThread {
    review: ReviewNodeId,
    review_state: Option<ReviewState>,
    head: Option<CommitSha>,
    thread: ThreadLine,
}

/// A comment as GitHub returned it, with its submission state from the comment or review state when selected.
fn comment_from_wire(comment: ThreadCommentWire, pending: Option<&ReviewNodeId>) -> ThreadComment {
    let words = first_words(&comment.body_text);
    let submission = if let Some(state) = comment.state {
        state.submission()
    } else {
        let review = comment.pull_request_review.as_ref();
        match review.and_then(|review| review.state) {
            Some(ReviewState::Pending) => Submission::Pending,
            Some(_) => Submission::Submitted,
            None => match review {
                Some(review) if Some(&review.id) == pending => Submission::Pending,
                _ => Submission::Submitted,
            },
        }
    };
    let draft = (submission == Submission::Pending)
        .then_some(comment.id.clone())
        .flatten();
    let posted = (submission == Submission::Submitted)
        .then_some(comment.id.clone())
        .flatten()
        .map(|draft| PostedId::from_node(draft.node().clone()));
    ThreadComment {
        id: comment.full_database_id.map(ThreadCommentId::new),
        comment: Comment {
            author: comment.author.map(|person| person.login),
            created_at: comment.created_at,
            body_html: comment.body_html,
            hidden: comment.minimized.reason(),
        },
        submission,
        body: comment.body,
        draft,
        posted,
        words,
    }
}

impl ThreadWire {
    /// The id of the Review that started it, and the thread. Nothing, for a thread with no first comment.
    /// A comment of the user's Pending review, `pending`, is a draft, which the replies don't count.
    #[expect(
        clippy::too_many_lines,
        reason = "one wire thread becomes one line moving through its fields in order; splitting it would scatter which fields came from the wire"
    )]
    fn into_line(self, pending: Option<&ReviewNodeId>) -> Option<ParsedThread> {
        let ThreadWire {
            state,
            path,
            line,
            original_line,
            start_line,
            original_start_line,
            start_diff_side,
            diff_side,
            subject_type,
            anchor,
            comments,
            pull_request,
        } = self;
        let id = state.id.clone();
        let resolution = state.resolution;
        let permissions = state.permissions;
        let total = comments.total_count;
        let comments: Vec<ThreadCommentWire> = comments.nodes.into_iter().flatten().collect();
        let first = comments.first()?;
        let first_review = first.pull_request_review.as_ref()?;
        let review = first_review.id.clone();
        let review_state = first_review.state;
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
                    start: start_line
                        .or(original_start_line)
                        .map(|line| NewThreadStart {
                            side: start_diff_side.unwrap_or(diff_side),
                            line,
                        }),
                },
                DiffHunk::parse(&first.diff_hunk),
            ),
            SubjectType::File => (Subject::File, None),
        };
        let comments: Vec<ThreadComment> = comments
            .into_iter()
            .map(|comment| comment_from_wire(comment, pending))
            .collect();
        let drafts = comments
            .iter()
            .skip(1)
            .filter(|comment| comment.submission == Submission::Pending);
        let drafts = u32::try_from(drafts.count()).unwrap_or(u32::MAX);
        let replies = total.saturating_sub(1).saturating_sub(drafts);
        let opening_comment = comments.first().cloned();
        let thread = ThreadLine {
            id,
            path,
            opening,
            opening_comment,
            replies,
            resolution,
            anchor,
            action: permissions.action(resolution),
            permissions,
            subject,
            comments,
            hunk,
            line_check: None,
        };
        let head = pull_request.and_then(|head| CommitSha::parse(&head.head_ref_oid));
        Some(ParsedThread {
            review,
            review_state,
            head,
            thread,
        })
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
            .filter_map(|thread| {
                thread
                    .into_line(pending.as_ref())
                    .map(|parsed| (parsed.review, parsed.thread))
            })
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
            pending_review_id: pending.map(|id| id.0),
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
    /// What the read learned of which files GitHub has as Viewed (#582).
    pub viewed: ViewedRead,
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

    /// Reads draft comment `draft` back by its node ID after an edit whose outcome was unknown (#417).
    /// Gives nothing when GitHub no longer returns that comment.
    pub(crate) fn read_back_review_comment(
        &self,
        draft: &DraftId,
    ) -> Result<Option<ReadBackReviewComment>, Error> {
        #[derive(Deserialize)]
        struct Data {
            node: Option<CommentNode>,
        }
        #[derive(Deserialize)]
        #[serde(tag = "__typename")]
        enum CommentNode {
            PullRequestReviewComment(Box<ThreadCommentWire>),
            #[serde(other)]
            Other,
        }
        let query = format!(
            "query ReadBackReviewComment($id: ID!) {{ node(id: $id) {{ __typename ... on \
             PullRequestReviewComment {{ ...WrittenReviewComment viewerDidAuthor }} }} \
             {RATE_LIMIT_FIELDS} }} {WRITTEN_COMMENT_FRAGMENT}"
        );
        let Data { node } = self.query(&Request {
            operation: "ReadBackReviewComment",
            query: query.as_str().into(),
            variables: json!({ "id": draft.node() }),
        })?;
        match node {
            Some(CommentNode::PullRequestReviewComment(wire)) => {
                let wire = *wire;
                if wire.id.as_ref() != Some(draft) {
                    return Err(Error::new(
                        ErrorKind::QueryRefused,
                        "GitHub returned another review comment.",
                    ));
                }
                let review = wire.pull_request_review.as_ref().and_then(|review| {
                    review.state.map(|state| ReviewRef {
                        id: review.id.0.clone(),
                        state,
                    })
                });
                let comment = comment_from_wire(wire, None);
                Ok(Some(ReadBackReviewComment { comment, review }))
            }
            _ => Ok(None),
        }
    }

    /// Reads submitted comment `comment` back by its node ID after an edit whose outcome was unknown
    /// (#1327). Gives nothing when GitHub no longer returns that comment.
    pub(crate) fn read_back_submitted_comment(
        &self,
        comment: &PostedId,
    ) -> Result<Option<ThreadComment>, Error> {
        #[derive(Deserialize)]
        struct Data {
            node: Option<CommentNode>,
        }
        #[derive(Deserialize)]
        #[serde(tag = "__typename")]
        enum CommentNode {
            PullRequestReviewComment(Box<ThreadCommentWire>),
            #[serde(other)]
            Other,
        }
        let query = format!(
            "query ReadBackSubmittedComment($id: ID!) {{ node(id: $id) {{ __typename ... on \
             PullRequestReviewComment {{ ...WrittenReviewComment viewerDidAuthor }} }} \
             {RATE_LIMIT_FIELDS} }} {WRITTEN_COMMENT_FRAGMENT}"
        );
        let Data { node } = self.query(&Request {
            operation: "ReadBackSubmittedComment",
            query: query.as_str().into(),
            variables: json!({ "id": comment.node() }),
        })?;
        match node {
            Some(CommentNode::PullRequestReviewComment(wire)) => {
                let wire = *wire;
                let wire_id = wire.id.as_ref().map(|draft| draft.node().clone());
                if wire_id.as_ref() != Some(comment.node()) {
                    return Err(Error::new(
                        ErrorKind::QueryRefused,
                        "GitHub returned another review comment.",
                    ));
                }
                Ok(Some(comment_from_wire(wire, None)))
            }
            _ => Ok(None),
        }
    }

    /// Reads review `review` back by its node ID after a Submit or Discard whose outcome was unknown
    /// (#402, #416). Gives its state, or nothing when GitHub no longer returns it: a complete read that
    /// shows the review still Pending, gone, or in a different state gives no confirmation. Its answer
    /// names the PR it belongs to with the PR's current review requests and latest reviews, as
    /// `submitted_from_read` needs them: a request made since the lost response must survive the
    /// recovery (#402).
    #[expect(
        clippy::too_many_lines,
        reason = "the read-back reads its own wire types and the PR's request state in one scenario"
    )]
    pub(crate) fn read_back_review(
        &self,
        review: &NodeId,
    ) -> Result<Option<ReadBackReview>, Error> {
        #[derive(Deserialize)]
        struct Data {
            node: Option<ReviewNode>,
        }
        #[derive(Deserialize)]
        #[serde(tag = "__typename")]
        enum ReviewNode {
            PullRequestReview(ReviewStateWire),
            #[serde(other)]
            Other,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct ReviewStateWire {
            id: NodeId,
            state: ReviewState,
            pull_request: Option<ReadBackPrWire>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct ReadBackPrWire {
            #[expect(
                dead_code,
                reason = "deserialized to prove the answer names this Repository"
            )]
            repository: ReadBackRepositoryWire,
            review_requests: Nodes<super::pull_requests::ReviewRequestWire>,
            latest_reviews: Nodes<super::pull_requests::LatestReviewWire>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct ReadBackRepositoryWire {
            // Read only to say which Repository GitHub answered for; the fields are otherwise
            // unread, and deserializing them is the parse.
            #[expect(
                dead_code,
                reason = "deserialized to prove the answer names this Repository"
            )]
            name_with_owner: RepositoryName,
        }
        const REVIEW_FIELDS: &str = "id state pullRequest { number \
            repository { nameWithOwner } \
            reviewRequests(first: 100) { nodes { requestedReviewer { \
            ... on User { login } ... on Bot { login } } } } \
            latestReviews(first: 100) { nodes { author { login } state } } }";
        let query = format!(
            "query ReadBackReview($id: ID!) {{ node(id: $id) {{ __typename ... on \
             PullRequestReview {{ {REVIEW_FIELDS} }} }} {RATE_LIMIT_FIELDS} }}"
        );
        let data: Data = self.query(&Request {
            operation: "ReadBackReview",
            query: query.into(),
            variables: json!({ "id": review }),
        })?;
        match data.node {
            Some(ReviewNode::PullRequestReview(wire)) if &wire.id == review => {
                let Some(pr) = wire.pull_request else {
                    return Err(Error::new(
                        ErrorKind::QueryRefused,
                        "GitHub returned no PR for this review.",
                    ));
                };
                let ReadBackPrWire {
                    review_requests,
                    latest_reviews,
                    ..
                } = pr;
                Ok(Some(ReadBackReview {
                    review: wire.id,
                    state: wire.state,
                    review_requests: super::pull_requests::requested_logins(review_requests),
                    latest_reviews: super::pull_requests::reviews_of(latest_reviews),
                }))
            }
            _ => Ok(None),
        }
    }

    /// Looks for the Review a direct Submit created (#1308): the sending account's Review in
    /// `event`'s state with `body` as its summary, after `baseline`, the ID of their latest
    /// submitted Review when the write went out. Gives nothing when no Review after the baseline
    /// matches, so an older matching Review can't confirm the send. The answer names the PR's
    /// current review requests and latest reviews with it, as `submitted_from_read` needs them.
    #[expect(
        clippy::too_many_lines,
        reason = "the read-back reads its own wire types and matches the newest review against the baseline in one scenario"
    )]
    pub(crate) fn read_back_new_review(
        &self,
        repository: &RepositoryName,
        number: u32,
        (baseline, event, account, body): (Option<ReviewId>, SubmitEvent, Option<&Login>, &str),
    ) -> Result<Option<ReadBackReview>, Error> {
        #[derive(Deserialize)]
        struct Data {
            repository: Holder,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Holder {
            pull_request: Option<PrWire>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct PrWire {
            reviews: ReviewsWire,
            review_requests: Nodes<super::pull_requests::ReviewRequestWire>,
            latest_reviews: Nodes<super::pull_requests::LatestReviewWire>,
        }
        #[derive(Deserialize)]
        struct ReviewsWire {
            nodes: Vec<Option<ReviewBodyWire>>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct ReviewBodyWire {
            id: NodeId,
            #[serde(default, deserialize_with = "big_int")]
            full_database_id: Option<u64>,
            author: Option<Person>,
            state: ReviewState,
            #[serde(default)]
            body: String,
        }
        const REQUESTS_AND_LATEST: &str = "reviewRequests(first: 100) { nodes { \
             requestedReviewer { ... on User { login } ... on Bot { login } } } } \
             latestReviews(first: 100) { nodes { author { login } state } }";
        let query = format!(
            "query ReadBackNewReview($owner: String!, $name: String!, $number: Int!) {{ \
             repository(owner: $owner, name: $name) {{ pullRequest(number: $number) {{ \
             reviews(last: 100) {{ nodes {{ id fullDatabaseId author {{ login }} state body }} }} \
             {REQUESTS_AND_LATEST} }} }} {RATE_LIMIT_FIELDS} }}"
        );
        let Data { repository: holder } = self.query(&Request {
            operation: "ReadBackNewReview",
            query: query.into(),
            variables: json!({
                "owner": repository.owner(),
                "name": repository.name(),
                "number": number,
            }),
        })?;
        let Some(pr) = holder.pull_request else {
            return Ok(None);
        };
        let sent = normalized_markdown(body);
        let matched = pr.reviews.nodes.into_iter().flatten().rev().find(|review| {
            review.state == event.state()
                && account.is_some_and(|account| {
                    review
                        .author
                        .as_ref()
                        .is_some_and(|author| &author.login == account)
                })
                && normalized_markdown(&review.body) == sent
                && baseline.is_none_or(|baseline| {
                    review
                        .full_database_id
                        .is_some_and(|id| id > baseline.get())
                })
        });
        Ok(matched.map(|review| ReadBackReview {
            review: review.id,
            state: review.state,
            review_requests: super::pull_requests::requested_logins(pr.review_requests),
            latest_reviews: super::pull_requests::reviews_of(pr.latest_reviews),
        }))
    }
}

/// GitHub's answer to a mutation that adds a review thread.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AddedReviewThreadAnswer {
    add_pull_request_review_thread: Option<AddedReviewThreadPayload>,
}

#[derive(Deserialize)]
struct AddedReviewThreadPayload {
    thread: Option<ThreadWire>,
}

impl AddedReviewThreadAnswer {
    /// The accepted thread, its Review and the PR head, or why GitHub's answer confirms nothing.
    pub(crate) fn accepted(self) -> Result<AcceptedReviewWrite, Error> {
        let wire = self
            .add_pull_request_review_thread
            .and_then(|payload| payload.thread)
            .ok_or_else(no_review_thread)?;
        let ParsedThread {
            review,
            review_state,
            head,
            thread,
        } = wire.into_line(None).ok_or_else(no_review_thread)?;
        let state = review_state.ok_or_else(no_review_state)?;
        let head = head.ok_or_else(no_review_head)?;
        Ok(AcceptedReviewWrite::NewThread {
            thread,
            review: ReviewRef {
                id: review.0,
                state,
            },
            head,
        })
    }
}

/// GitHub returns both IDs even when deleting the last draft also removed the review.
pub(crate) const DELETED_COMMENT: Selection<'static> = Selection {
    payload: "{ pullRequestReviewComment { id } pullRequestReview { id } }",
    fragments: "",
};

/// The identities left on GitHub after one deletion, read together so a partial answer cannot offer Undo.
pub(crate) enum DraftDeletion {
    Removed { review_pending: bool },
    StillPending,
    NoLongerDraft,
}

impl GitHub {
    #[expect(
        clippy::too_many_lines,
        reason = "the three nodes read together decide one deletion; splitting the reads would hide which answers confirm it"
    )]
    pub(crate) fn draft_deletion(
        &self,
        subject: &NodeId,
        draft: &DraftId,
        review: &NodeId,
    ) -> Result<DraftDeletion, Error> {
        #[derive(Deserialize)]
        struct Data {
            nodes: [Option<Node>; 3],
        }
        #[derive(Deserialize)]
        #[serde(tag = "__typename")]
        enum Node {
            #[serde(rename = "PullRequest")]
            Pr { id: NodeId },
            #[serde(rename = "PullRequestReview")]
            Review { id: NodeId, state: ReviewState },
            #[serde(rename = "PullRequestReviewComment")]
            Comment {
                id: DraftId,
                #[serde(rename = "commentState")]
                state: CommentStateWire,
                #[serde(rename = "pullRequestReview")]
                review: Option<ReviewIdentity>,
            },
        }
        #[derive(Deserialize)]
        struct ReviewIdentity {
            id: NodeId,
            state: ReviewState,
        }
        let query = format!(
            "query ReadDeletedDraft($ids: [ID!]!) {{ nodes(ids: $ids) {{ __typename id \
            ... on PullRequestReview {{ state }} ... on PullRequestReviewComment {{ commentState: state pullRequestReview \
            {{ id state }} }} }} {RATE_LIMIT_FIELDS} }}"
        );
        let Data {
            nodes: [pr, comment, held],
        } = self.query(&Request {
            operation: "ReadDeletedDraft",
            query: query.as_str().into(),
            variables: json!({ "ids": [subject, draft.node(), review] }),
        })?;
        let incomplete = || {
            Error::new(
                ErrorKind::QueryRefused,
                "GitHub could not confirm the draft deletion.",
            )
        };
        if !matches!(pr, Some(Node::Pr { id }) if &id == subject) {
            return Err(incomplete());
        }
        let review_pending = match held {
            Some(Node::Review { id, state }) if &id == review => state == ReviewState::Pending,
            None => false,
            _ => return Err(incomplete()),
        };
        match comment {
            None => Ok(DraftDeletion::Removed { review_pending }),
            Some(Node::Comment {
                id,
                state,
                review: Some(parent),
            }) if &id == draft => {
                if state == CommentStateWire::Pending
                    && review_pending
                    && &parent.id == review
                    && parent.state == ReviewState::Pending
                {
                    Ok(DraftDeletion::StillPending)
                } else {
                    Ok(DraftDeletion::NoLongerDraft)
                }
            }
            _ => Err(incomplete()),
        }
    }
}

/// GitHub's answer to a mutation that edits a draft review comment (#417).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdatedReviewCommentAnswer {
    update_pull_request_review_comment: Option<UpdatedReviewCommentPayload>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdatedReviewCommentPayload {
    pull_request_review_comment: Option<ThreadCommentWire>,
}

impl UpdatedReviewCommentAnswer {
    /// The accepted edit to `draft`, in `review`, with `body`, or why GitHub's answer confirms nothing.
    pub(crate) fn accepted(
        self,
        (draft, review, body): (&DraftId, &NodeId, &str),
    ) -> Result<AcceptedReviewWrite, Error> {
        let unconfirmed = || {
            Error::new(
                ErrorKind::WriteOutcomeUnknown,
                "GitHub returned a comment that doesn't confirm the edit.",
            )
        };
        let wire = self
            .update_pull_request_review_comment
            .and_then(|payload| payload.pull_request_review_comment)
            .ok_or_else(unconfirmed)?;
        if wire.id.as_ref() != Some(draft)
            || normalized_markdown(&wire.body) != normalized_markdown(body)
        {
            return Err(unconfirmed());
        }
        let review_wire = wire.pull_request_review.as_ref().ok_or_else(unconfirmed)?;
        if &review_wire.id.0 != review || review_wire.state != Some(ReviewState::Pending) {
            return Err(unconfirmed());
        }
        let comment = comment_from_wire(wire, None);
        if comment.submission != Submission::Pending || comment.draft.as_ref() != Some(draft) {
            return Err(unconfirmed());
        }
        Ok(AcceptedReviewWrite::Edit {
            comment,
            review: ReviewRef {
                id: review.clone(),
                state: ReviewState::Pending,
            },
        })
    }

    /// The accepted edit of submitted comment `comment` to `body`, or why GitHub's answer confirms
    /// nothing (#1327).
    pub(crate) fn accepted_submitted(
        self,
        (expected, body): (&PostedId, &str),
    ) -> Result<AcceptedReviewWrite, Error> {
        let unconfirmed = || {
            Error::new(
                ErrorKind::WriteOutcomeUnknown,
                "GitHub returned a comment that doesn't confirm the edit.",
            )
        };
        let wire = self
            .update_pull_request_review_comment
            .and_then(|payload| payload.pull_request_review_comment)
            .ok_or_else(unconfirmed)?;
        let wire_id = wire.id.as_ref().map(|draft| draft.node().clone());
        if wire_id.as_ref() != Some(expected.node())
            || normalized_markdown(&wire.body) != normalized_markdown(body)
        {
            return Err(unconfirmed());
        }
        let comment = comment_from_wire(wire, None);
        if comment.submission != Submission::Submitted || comment.posted.as_ref() != Some(expected)
        {
            return Err(unconfirmed());
        }
        Ok(AcceptedReviewWrite::SubmittedEdit { comment })
    }
}

/// A draft comment read back by its node ID after an edit whose outcome was unknown (#417).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReadBackReviewComment {
    pub comment: ThreadComment,
    pub review: Option<ReviewRef>,
}

/// GitHub's answer to a mutation that starts a Pending review (#409).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StartedReviewAnswer {
    add_pull_request_review: Option<StartedReviewPayload>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartedReviewPayload {
    pull_request_review: Option<StartedReviewWire>,
}

#[derive(Deserialize)]
struct StartedReviewWire {
    id: NodeId,
    state: ReviewState,
}

impl StartedReviewAnswer {
    /// The Pending review GitHub opened, or why GitHub's answer confirms none.
    pub(crate) fn started(self) -> Result<ReviewRef, Error> {
        let review = self
            .add_pull_request_review
            .and_then(|payload| payload.pull_request_review)
            .ok_or_else(no_review)?;
        if review.state != ReviewState::Pending {
            return Err(Error::new(
                ErrorKind::QueryRefused,
                "GitHub returned a review that isn't pending.",
            ));
        }
        Ok(ReviewRef {
            id: review.id,
            state: review.state,
        })
    }
}

/// GitHub's answer to a mutation that adds a reply to a review thread.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AddedReviewReplyAnswer {
    add_pull_request_review_thread_reply: Option<AddedReviewReplyPayload>,
}

#[derive(Deserialize)]
struct AddedReviewReplyPayload {
    comment: Option<ThreadCommentWire>,
}

impl AddedReviewReplyAnswer {
    /// The accepted reply in `thread`, its Review and the PR head, or why GitHub's answer confirms nothing.
    pub(crate) fn accepted(self, thread: ThreadId) -> Result<AcceptedReviewWrite, Error> {
        let comment = self
            .add_pull_request_review_thread_reply
            .and_then(|payload| payload.comment)
            .ok_or_else(no_review_comment)?;
        let review = comment
            .pull_request_review
            .as_ref()
            .ok_or_else(|| Error::new(ErrorKind::QueryRefused, "GitHub returned no review."))?;
        let state = review.state.ok_or_else(no_review_state)?;
        let review = ReviewRef {
            id: review.id.0.clone(),
            state,
        };
        let head = comment
            .pull_request
            .as_ref()
            .and_then(|head| CommitSha::parse(&head.head_ref_oid))
            .ok_or_else(no_review_head)?;
        let comment = comment_from_wire(comment, None);
        Ok(AcceptedReviewWrite::Reply {
            thread,
            comment,
            review,
            head,
        })
    }
}

/// A review read back by its node ID after a Submit whose outcome was unknown (#402): its state, and
/// the PR's current review requests and latest reviews as GitHub named them with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReadBackReview {
    pub review: NodeId,
    pub state: ReviewState,
    pub review_requests: Vec<Login>,
    pub latest_reviews: Vec<LatestReview>,
}

/// GitHub's answer to a mutation that submits a Pending review (#402), or that adds a Review and
/// submits it at once (#1308).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SubmittedReviewAnswer {
    submit_pull_request_review: Option<SubmittedReviewPayload>,
    add_pull_request_review: Option<SubmittedReviewPayload>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubmittedReviewPayload {
    pull_request_review: Option<SubmittedReviewWire>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubmittedReviewWire {
    id: NodeId,
    #[serde(default)]
    author: Option<Person>,
    #[serde(default, deserialize_with = "big_int")]
    full_database_id: Option<u64>,
    state: ReviewState,
    #[serde(with = "time::serde::rfc3339::option")]
    submitted_at: Option<OffsetDateTime>,
    pull_request: Option<SubmittedPrWire>,
}

#[derive(Deserialize)]
#[serde(tag = "__typename")]
enum SubmittedPrWire {
    PullRequest(Box<FactsWire>),
    #[serde(other)]
    Other,
}

impl SubmittedReviewAnswer {
    /// The submitted Review and the PR's facts as the answer gave them, or why GitHub's answer confirms
    /// nothing. An answer whose PR or Review doesn't match the submission confirms nothing either, so
    /// the caller reads the review back (#402).
    pub(crate) fn submitted(
        self,
        (review, event, repository, number): (
            &NodeId,
            crate::facts::pull_requests::SubmitEvent,
            &RepositoryName,
            u32,
        ),
    ) -> Result<SubmittedReview, Error> {
        let wire = self
            .submit_pull_request_review
            .and_then(|payload| payload.pull_request_review)
            .filter(|wire| &wire.id == review)
            .ok_or_else(unconfirmed)?;
        Self::confirm(wire, event, repository, number)
    }

    /// The submitted new Review and the PR's facts as `addPullRequestReview`'s answer gave them (#1308),
    /// or why GitHub's answer confirms nothing. No Review is named beforehand, so only its state and
    /// PR matching confirm it; the caller reads back otherwise.
    pub(crate) fn submitted_new(
        self,
        (event, repository, number): (
            crate::facts::pull_requests::SubmitEvent,
            &RepositoryName,
            u32,
        ),
    ) -> Result<SubmittedReview, Error> {
        let wire = self
            .add_pull_request_review
            .and_then(|payload| payload.pull_request_review)
            .ok_or_else(unconfirmed)?;
        Self::confirm(wire, event, repository, number)
    }

    fn confirm(
        wire: SubmittedReviewWire,
        event: crate::facts::pull_requests::SubmitEvent,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<SubmittedReview, Error> {
        if wire.state != event.state() {
            return Err(unconfirmed());
        }
        let Some(SubmittedPrWire::PullRequest(pr)) = wire.pull_request else {
            return Err(unconfirmed());
        };
        if pr.number() != number || !pr.repository().is_same(repository) {
            return Err(unconfirmed());
        }
        let (facts, activity) = (*pr).into();
        Ok(SubmittedReview {
            id: wire.id,
            database_id: wire.full_database_id.map(ReviewId::new),
            submitted_at: wire.submitted_at.unwrap_or_else(OffsetDateTime::now_utc),
            author: wire.author.map(|person| person.login),
            state: wire.state,
            facts,
            activity,
        })
    }
}

fn unconfirmed() -> Error {
    Error::new(
        ErrorKind::WriteOutcomeUnknown,
        "GitHub returned a review that doesn't confirm the Submit.",
    )
}

/// The comment a Comment now Review carries, as the mutation's answer gives it (#419). A review
/// comment names no side, only its thread does, so the thread it starts stands at the target's
/// side until the queued read brings the thread's own.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommentNowCommentWire {
    #[serde(flatten)]
    comment: ThreadCommentWire,
    path: String,
    line: Option<u32>,
    original_line: Option<u32>,
    #[serde(default)]
    start_line: Option<u32>,
    #[serde(default)]
    original_start_line: Option<u32>,
    subject_type: SubjectType,
}

impl CommentNowCommentWire {
    /// The thread this comment starts, in the Review `review` names, at the target's `side`
    /// (#419). The resolution and permissions a read gives a thread aren't selected here, so they
    /// stand open, as a fresh thread's do.
    fn thread(self, review: &NodeId, side: Side) -> Option<ThreadLine> {
        let comment = self.comment;
        let first_review = comment.pull_request_review.as_ref()?;
        if &first_review.id.0 != review {
            return None;
        }
        let opening = match comment.minimized.reason() {
            Some(reason) => Opening::Hidden { reason },
            None => Opening::Words {
                words: first_words(&comment.body_text),
            },
        };
        // Only a line comment reaches here: `commented` matches line comments only, so a
        // whole-file subject in the answer is one the send never made.
        if self.subject_type != SubjectType::Line {
            return None;
        }
        let subject = Subject::Line {
            side,
            line: self.line,
            original: self.original_line,
            start: self
                .start_line
                .or(self.original_start_line)
                .map(|line| NewThreadStart { side, line }),
        };
        let hunk = DiffHunk::parse(&comment.diff_hunk);
        let parsed = comment_from_wire(comment, None);
        // Without the comment's database ID there's no per-thread key to stand the thread under:
        // every such thread would share one synthetic ID, and the store's retain-by-ID would
        // drop the earlier one when a later one saved. So this answer confirms nothing, and the
        // caller reads the thread back instead.
        let comment_id = parsed.id?;
        let thread = ThreadLine {
            // The mutation's answer names no thread node, so the store keys this one by its
            // comment until the queued read brings the thread's own ID.
            id: ThreadId::from_comment(comment_id),
            path: self.path,
            opening,
            opening_comment: Some(parsed.clone()),
            replies: 0,
            resolution: Resolution::Open,
            anchor: Anchor::Current,
            action: None,
            permissions: ThreadPermissions::default(),
            subject,
            comments: vec![parsed],
            hunk,
            line_check: None,
        };
        Some(thread)
    }
}

/// GitHub's answer to a mutation that adds a Review and submits it as `COMMENT` with one thread
/// (#419).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CommentNowAnswer {
    add_pull_request_review: Option<CommentNowPayload>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommentNowPayload {
    pull_request_review: Option<CommentNowReviewWire>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommentNowReviewWire {
    id: NodeId,
    #[serde(default)]
    author: Option<Person>,
    #[serde(default, deserialize_with = "big_int")]
    full_database_id: Option<u64>,
    state: ReviewState,
    #[serde(with = "time::serde::rfc3339::option")]
    submitted_at: Option<OffsetDateTime>,
    comments: Option<CommentNowCommentsWire>,
    pull_request: Option<SubmittedPrWire>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommentNowCommentsWire {
    nodes: Vec<Option<CommentNowCommentWire>>,
}

impl CommentNowAnswer {
    /// The accepted thread in its submitted Review, and the PR's facts as the answer gave them
    /// (#419), or why GitHub's answer confirms nothing. An answer whose thread or Review doesn't
    /// match the send confirms nothing either, so the caller reads the thread back.
    pub(crate) fn commented(
        self,
        (target, body, repository, number): (&NewThreadTarget, &str, &RepositoryName, u32),
    ) -> Result<AcceptedReviewWrite, Error> {
        // A whole-file target can't be made this way, so the answer confirms nothing for one
        // before any of it is read: the send path refuses it before transport too.
        let NewThreadTarget::Line {
            path: target_path,
            side,
            line,
            start,
            ..
        } = target
        else {
            return Err(unconfirmed());
        };
        let wire = self
            .add_pull_request_review
            .and_then(|payload| payload.pull_request_review)
            .ok_or_else(unconfirmed)?;
        if wire.state != ReviewState::Commented {
            return Err(unconfirmed());
        }
        let Some(SubmittedPrWire::PullRequest(pr)) = wire.pull_request else {
            return Err(unconfirmed());
        };
        if pr.number() != number || !pr.repository().is_same(repository) {
            return Err(unconfirmed());
        }
        let (facts, activity) = (*pr).into();
        let submitted = SubmittedReview {
            id: wire.id.clone(),
            database_id: wire.full_database_id.map(ReviewId::new),
            submitted_at: wire.submitted_at.unwrap_or_else(OffsetDateTime::now_utc),
            author: wire.author.map(|person| person.login),
            state: wire.state,
            facts,
            activity,
        };
        let nodes = wire
            .comments
            .map(|comments| comments.nodes)
            .unwrap_or_default();
        let comment = nodes
            .into_iter()
            .flatten()
            .find(|comment| {
                normalized_markdown(&comment.comment.body) == normalized_markdown(body)
                    && &comment.path == target_path
                    && comment_line_matches(comment, *line, *start)
            })
            .ok_or_else(unconfirmed)?;
        let thread = comment.thread(&wire.id, *side).ok_or_else(unconfirmed)?;
        Ok(AcceptedReviewWrite::Commented {
            thread,
            submitted: Box::new(submitted),
        })
    }
}

/// Whether `comment` sits where the send put it: its line and range start (#419). A review
/// comment carries no side, so the side isn't matched here; the thread the queued read brings
/// names the sides, and a range's start side stands at the end's until then.
fn comment_line_matches(
    comment: &CommentNowCommentWire,
    line: u32,
    start: Option<NewThreadStart>,
) -> bool {
    if comment.subject_type != SubjectType::Line
        || (comment.line != Some(line) && comment.original_line != Some(line))
    {
        return false;
    }
    match start {
        Some(start) => {
            comment.start_line == Some(start.line)
                || comment.original_start_line == Some(start.line)
        }
        None => comment.start_line.is_none() && comment.original_start_line.is_none(),
    }
}

/// GitHub's answer to a mutation that deletes a Pending review (#416).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeletedReviewAnswer {
    delete_pull_request_review: Option<DeletedReviewPayload>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeletedReviewPayload {
    pull_request_review: Option<DeletedReviewWire>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeletedReviewWire {
    id: NodeId,
}

impl DeletedReviewAnswer {
    /// Whether GitHub's answer confirms that it deleted `review`, or why it confirms nothing.
    pub(crate) fn deleted(self, review: &NodeId) -> Result<(), Error> {
        let wire = self
            .delete_pull_request_review
            .and_then(|payload| payload.pull_request_review)
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::WriteOutcomeUnknown,
                    "GitHub returned no deleted review.",
                )
            })?;
        if &wire.id != review {
            return Err(Error::new(
                ErrorKind::WriteOutcomeUnknown,
                "GitHub deleted another review.",
            ));
        }
        Ok(())
    }
}

fn no_review_thread() -> Error {
    Error::new(ErrorKind::QueryRefused, "GitHub returned no review thread.")
}

fn no_review() -> Error {
    Error::new(ErrorKind::QueryRefused, "GitHub returned no review.")
}

fn no_review_comment() -> Error {
    Error::new(
        ErrorKind::QueryRefused,
        "GitHub returned no review comment.",
    )
}

fn no_review_state() -> Error {
    Error::new(ErrorKind::QueryRefused, "GitHub returned no review state.")
}

fn no_review_head() -> Error {
    Error::new(
        ErrorKind::QueryRefused,
        "GitHub returned no valid head of the PR.",
    )
}

/// GitHub's answer to a mutation that marks a file Viewed or takes the mark off.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ViewedAnswer {
    mark_file_as_viewed: Option<ViewedPayload>,
    unmark_file_as_viewed: Option<ViewedPayload>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ViewedPayload {
    pull_request: Option<ViewedPullRequest>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ViewedPullRequest {
    id: String,
    head_ref_oid: CommitSha,
}

impl ViewedAnswer {
    /// The PR the answer says the mark changed on, and its head, or why the answer didn't confirm it.
    pub(crate) fn pull_request(&self) -> Result<(&str, &CommitSha), Error> {
        self.mark_file_as_viewed
            .as_ref()
            .or(self.unmark_file_as_viewed.as_ref())
            .and_then(|payload| payload.pull_request.as_ref())
            .map(|pull_request| (pull_request.id.as_str(), &pull_request.head_ref_oid))
            .ok_or_else(|| Error::new(ErrorKind::QueryRefused, "GitHub returned no pull request."))
    }
}

/// The PR's ID, head and pending reviews as the release write check reads them.
#[cfg(any(test, feature = "testing"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingReviewRead {
    pub(crate) pull_request: NodeId,
    pub(crate) head: CommitSha,
    pub(crate) pending: Vec<PendingReview>,
}

/// A Pending review on the PR, with its draft comments.
#[cfg(any(test, feature = "testing"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingReview {
    pub(crate) id: NodeId,
    pub(crate) comments: Vec<PendingDraft>,
}

/// A draft comment in a Pending review.
#[cfg(any(test, feature = "testing"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingDraft {
    pub(crate) id: NodeId,
    pub(crate) body: String,
    pub(crate) path: String,
    pub(crate) line: Option<u32>,
}

impl GitHub {
    /// The viewer's Pending review on PR `number` of `repository`, if one is open (#409).
    pub(crate) fn find_pending_review(
        &self,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<Option<NodeId>, Error> {
        #[derive(Deserialize)]
        struct Data {
            repository: Holder,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Holder {
            pull_request: Option<PrWire>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct PrWire {
            reviews: ReviewsWire,
        }
        #[derive(Deserialize)]
        struct ReviewsWire {
            nodes: Vec<Option<ReviewWire>>,
        }
        #[derive(Deserialize)]
        struct ReviewWire {
            id: NodeId,
            state: ReviewState,
        }
        let query = format!(
            "query FindPendingReview($owner: String!, $name: String!, $number: Int!) {{ \
             repository(owner: $owner, name: $name) {{ pullRequest(number: $number) {{ \
             reviews(first: 10, states: [PENDING]) {{ nodes {{ id state }} }} }} }} \
             {RATE_LIMIT_FIELDS} }}"
        );
        let Data { repository: holder } = self.query(&Request {
            operation: "FindPendingReview",
            query: query.into(),
            variables: json!({
                "owner": repository.owner(),
                "name": repository.name(),
                "number": number,
            }),
        })?;
        let pull_request = holder.pull_request.ok_or_else(|| {
            Error::new(
                ErrorKind::NotFound,
                &format!("GitHub has no PR #{number} in {repository}."),
            )
        })?;
        Ok(pull_request
            .reviews
            .nodes
            .into_iter()
            .flatten()
            .find(|review| review.state == ReviewState::Pending)
            .map(|review| review.id))
    }

    /// The fixture PR's ID, head and pending reviews, which only their author sees.
    #[cfg(any(test, feature = "testing"))]
    #[expect(
        clippy::too_many_lines,
        reason = "the fixture read maps the answer's reviews and comments in one scenario for the tests that use it"
    )]
    pub(crate) fn pending_review(
        &self,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<PendingReviewRead, Error> {
        #[derive(Deserialize)]
        struct Data {
            repository: Holder,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Holder {
            pull_request: Option<PrWire>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct PrWire {
            id: NodeId,
            head_ref_oid: String,
            reviews: ReviewsWire,
        }
        #[derive(Deserialize)]
        struct ReviewsWire {
            nodes: Vec<Option<ReviewWire>>,
        }
        #[derive(Deserialize)]
        struct ReviewWire {
            id: NodeId,
            comments: CommentsWire,
        }
        #[derive(Deserialize)]
        struct CommentsWire {
            nodes: Vec<Option<CommentWire>>,
        }
        #[derive(Deserialize)]
        struct CommentWire {
            id: NodeId,
            body: String,
            path: String,
            line: Option<u32>,
        }
        let query = format!(
            "query FetchPendingReview($owner: String!, $name: String!, $number: Int!) {{ \
             repository(owner: $owner, name: $name) {{ pullRequest(number: $number) {{ id headRefOid \
             reviews(first: 100, states: [PENDING]) {{ nodes {{ id comments(first: 100) {{ \
             nodes {{ id body path line }} }} }} }} }} }} {RATE_LIMIT_FIELDS} }}"
        );
        let Data { repository: holder } = self.query(&Request {
            operation: "FetchPendingReview",
            query: query.into(),
            variables: json!({
                "owner": repository.owner(),
                "name": repository.name(),
                "number": number,
            }),
        })?;
        let Some(pull_request) = holder.pull_request else {
            return Err(Error::new(
                ErrorKind::NotFound,
                &format!("GitHub has no PR #{number} in {repository}."),
            ));
        };
        let head = CommitSha::parse(&pull_request.head_ref_oid).ok_or_else(|| {
            Error::new(
                ErrorKind::QueryRefused,
                "GitHub returned no valid head of the PR.",
            )
        })?;
        let pending = pull_request
            .reviews
            .nodes
            .into_iter()
            .flatten()
            .map(|review| PendingReview {
                id: review.id,
                comments: review
                    .comments
                    .nodes
                    .into_iter()
                    .flatten()
                    .map(|comment| PendingDraft {
                        id: comment.id,
                        body: comment.body,
                        path: comment.path,
                        line: comment.line,
                    })
                    .collect(),
            })
            .collect();
        Ok(PendingReviewRead {
            pull_request: pull_request.id,
            head,
            pending,
        })
    }

    /// Reads file `path`'s Viewed state on PR `number` and the PR's head, after a write whose outcome was
    /// unknown (#583).
    pub(crate) fn read_back_file_viewed(
        &self,
        repository: &RepositoryName,
        number: u32,
        path: &str,
    ) -> Result<(CommitSha, Viewed), Error> {
        const MAX_HEAD_MOVES: u32 = 8;
        let first = self.pull_request_files_page(repository, number, None)?;
        let mut page = first;
        let mut walk = ViewedWalk {
            head: page.head.clone(),
            files: BTreeMap::new(),
            after: None,
            seen: HashSet::new(),
        };
        let mut head_moves = 0;
        loop {
            if let Some(state) = page.files.get(path) {
                return Ok((page.head.clone(), *state));
            }
            let next = match walk.advance(page) {
                Advance::More(next) => next,
                Advance::Done(_) => {
                    return Err(Error::new(
                        ErrorKind::NotFound,
                        "GitHub no longer lists this file on the PR.",
                    ));
                }
                Advance::Stopped => {
                    return Err(Error::new(
                        ErrorKind::QueryRefused,
                        "GitHub repeated a page cursor of the PR's files.",
                    ));
                }
            };
            if next.after.is_none() {
                head_moves += 1;
                if head_moves > MAX_HEAD_MOVES {
                    return Err(Error::new(
                        ErrorKind::QueryRefused,
                        "GitHub kept moving the PR's head while its files were read.",
                    ));
                }
            }
            let after = next.after.clone();
            walk = next;
            page = self.pull_request_files_page(repository, number, after.as_deref())?;
        }
    }

    /// PR `number`'s Conversation: its description, recent comments, Reviews and its head's checks.
    ///
    /// # Errors
    ///
    /// Returns `ErrorKind::Offline` when GitHub can't be reached, `ErrorKind::CertificateDates` when its
    /// certificate dates don't fit this computer's clock, `ErrorKind::Unauthorized` when it refuses the
    /// token, `ErrorKind::RateLimited` when the rate limit holds or refuses the request,
    /// `ErrorKind::QueryRefused` when GitHub refuses the query, and `ErrorKind::Internal` when GitHub
    /// sends an answer Tsugiki can't read or parse.
    ///
    /// Returns `ErrorKind::NotFound` when `repository` doesn't exist or the token can't see it, or when
    /// `repository` has no PR `#number`. A failure reading the PR's checks leaves `checks` as
    /// `ChecksRead::Unavailable` instead of failing.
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
        let viewed = first_viewed(&wire.head_ref_oid, wire.files.take());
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
            viewed,
            rate_limit,
        })
    }

    /// The next page of PR `number`'s files after `after`, or its first page when `after` is nothing.
    pub(crate) fn pull_request_files_page(
        &self,
        repository: &RepositoryName,
        number: u32,
        after: Option<&str>,
    ) -> Result<ViewedPage, Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Holder {
            pull_request: Option<PageWire>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct PageWire {
            head_ref_oid: String,
            files: FilesWire,
        }
        #[derive(Deserialize)]
        struct Data {
            repository: Holder,
        }
        let Data { repository: holder } = self.query(&Request {
            operation: FETCH_PULL_REQUEST_FILES,
            query: files_page_query().into(),
            variables: json!({
                "owner": repository.owner(),
                "name": repository.name(),
                "number": number,
                "after": after,
            }),
        })?;
        let Some(pull_request) = holder.pull_request else {
            return Err(Error::new(
                ErrorKind::NotFound,
                &format!("GitHub has no PR #{number} in {repository}."),
            ));
        };
        let Some(head) = CommitSha::parse(&pull_request.head_ref_oid) else {
            return Err(Error::new(
                ErrorKind::QueryRefused,
                "GitHub returned no valid head of the PR's files.",
            ));
        };
        let FilesWire { page_info, nodes } = pull_request.files;
        Ok(ViewedPage {
            head,
            files: viewed_files(nodes),
            next: page_info.next(),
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

/// The operation that reads a further page of a PR's files (#582).
const FETCH_PULL_REQUEST_FILES: &str = "FetchPullRequestFiles";

/// Reads one page of PR `number`'s files after `after`, with the PR's head at that read.
fn files_page_query() -> String {
    format!(
        "query {FETCH_PULL_REQUEST_FILES}($owner: String!, $name: String!, $number: Int!, $after: String) {{ \
         repository(owner: $owner, name: $name) {{ pullRequest(number: $number) {{ headRefOid \
         files(first: 100, after: $after) {{ pageInfo {{ hasNextPage endCursor }} \
         nodes {{ path viewerViewedState }} }} }} }} {RATE_LIMIT_FIELDS} }}"
    )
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
