//! A PR's Conversation: its description and recent comments, and its Reviews with a line for each thread a
//! Review started (#156). Files shows the threads themselves under their code (#184).

use serde::{Deserialize, Serialize};
use specta::Type;
use time::OffsetDateTime;

use std::collections::BTreeMap;

use crate::facts::CommitSha;
use crate::facts::issue_content::{Comment, HiddenReason, IssueContent};
use crate::facts::pull_requests::{NodeId, ReviewState};
use crate::facts::unsent::{DraftId, PostedId};
use crate::login::Login;

/// A PR's description, its recent comments, and its Reviews.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct PullRequestContent {
    #[serde(flatten)]
    pub conversation: IssueContent,
    /// Its Reviews, oldest first. A Review that only replied in threads others started isn't one here, as
    /// GitHub doesn't show it either. Nor is the user's own Review before they submit it.
    pub reviews: Vec<Review>,
    /// The count of older Reviews that only GitHub holds. Some may only have replied in threads, which GitHub
    /// doesn't show as Reviews, so the view says there are more without the count.
    pub earlier_reviews: u32,
    /// The PR's head as GitHub had it at this read, which the threads' lines count in. Files places them only
    /// on a diff that ends there.
    #[serde(skip)]
    #[specta(skip)]
    pub head: Option<CommitSha>,
    /// The threads the user's Pending review started, which only they see until they submit it on
    /// github.com. Files shows them, and the Conversation leaves them out until Tsugiki can submit them.
    #[serde(skip)]
    #[specta(skip)]
    pub pending: Vec<ThreadLine>,
    /// GitHub's node ID of the user's Pending review, which Submit names (#402). Nothing until a read
    /// names it, as for a row kept before Tsugiki kept it.
    #[serde(skip)]
    #[specta(skip)]
    pub pending_review_id: Option<NodeId>,
}

impl PullRequestContent {
    /// Every thread: those of each Review, then those of the user's Pending review.
    pub fn threads(&self) -> impl Iterator<Item = &ThreadLine> {
        let reviews = self.reviews.iter().flat_map(|review| &review.threads);
        reviews.chain(&self.pending)
    }
}

/// GitHub's id of a review thread, which a thread's line in the Conversation names to open it in Files.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ThreadId(NodeId);

impl Type for ThreadId {
    fn definition(types: &mut specta::Types) -> specta::datatype::DataType {
        <String as Type>::definition(types)
    }
}

impl ThreadId {
    /// The thread whose node ID is `node`.
    pub fn from_node(node: NodeId) -> Self {
        Self(node)
    }

    /// A thread Tsugiki knows only by its first comment, keyed by that comment until a read brings
    /// the thread's own ID (#419). The mutation's answer names no thread node, so a Comment now
    /// send's thread stands under this ID and the queued read replaces it.
    pub fn from_comment(comment: ThreadCommentId) -> Self {
        Self(NodeId::from_text(format!("comment:{}", comment.get())))
    }

    /// GitHub's node ID of the thread, which a write names it by.
    pub fn node(&self) -> &NodeId {
        &self.0
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

#[cfg(any(test, feature = "testing"))]
impl ThreadId {
    /// The thread whose ID GitHub spells `id`.
    pub fn new(id: &str) -> Self {
        Self(NodeId::new(id.to_owned()))
    }
}

/// The first line of a review thread's range, which can sit on either side of the diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct NewThreadStart {
    pub side: Side,
    pub line: u32,
}

/// A new review thread's place: a line or range of one diff hunk, or a whole file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NewThreadTarget {
    /// The whole file.
    File { path: String },
    /// A line, or a range that starts at `start` when present.
    Line {
        path: String,
        side: Side,
        line: u32,
        #[serde(default)]
        start: Option<NewThreadStart>,
        /// The PR head the line counts in, which #401 uses to remap it if the head moves.
        #[specta(type = String)]
        head: CommitSha,
    },
}

impl NewThreadTarget {
    /// The reason GitHub can't anchor this target before Tsugiki sends anything, if it can't.
    pub fn refusal(&self) -> Option<&'static str> {
        let (path, side, line, start) = match self {
            Self::File { path } => {
                return path
                    .trim()
                    .is_empty()
                    .then_some("A review thread needs a file path.");
            }
            Self::Line {
                path,
                side,
                line,
                start,
                ..
            } => (path, *side, *line, *start),
        };
        if path.trim().is_empty() {
            return Some("A review thread needs a file path.");
        }
        if line == 0 || i32::try_from(line).is_err() {
            return Some("A review thread's line must be between 1 and 2147483647.");
        }
        if let Some(start) = start {
            if start.line == 0 || i32::try_from(start.line).is_err() {
                return Some("A review thread's start line must be between 1 and 2147483647.");
            }
            // Lines on different sides count apart, so only a same-side range can be reversed by its
            // numbers.
            if start.side == side && start.line > line {
                return Some("A review thread's range must start at or before its end line.");
            }
        }
        None
    }
}

/// How a new thread or a reply is sent (#419): as a draft in the Pending review, which is what
/// shows today, or straight out on its own when the viewer has no Pending review. The window
/// chooses; the core checks again before transport.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SendMode {
    /// Draft into the Pending review: the thread mutation, or a reply in the named review.
    #[default]
    PendingReview,
    /// Out at once: one `addPullRequestReview` as `COMMENT` for a line or range, or a reply with
    /// no review named. Whole-file threads have no such path and never carry this mode.
    CommentNow,
}

/// GitHub's node ID and state of the Review that a review thread write landed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewRef {
    pub id: NodeId,
    pub state: ReviewState,
}

/// The facts GitHub returned when it accepted a Submit of the user's Pending review (#402): the submitted
/// Review and the PR's facts as the same answer gave them, which the Store commits in one transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmittedReview {
    /// The Review's node ID, which the read-back matches on.
    pub id: NodeId,
    /// GitHub's number for the Review, which a link names after `#pullrequestreview-`. Nothing, when
    /// the answer or read that confirms the Submit named none.
    pub database_id: Option<ReviewId>,
    /// When GitHub recorded the submission, which the placed Review sorts by. The local submission
    /// time, when neither the answer nor the read named one.
    pub submitted_at: OffsetDateTime,
    /// The Review's author as GitHub confirmed it, which the placed Review stands under (#402).
    /// Nothing, when neither the answer nor the read named one.
    pub author: Option<Login>,
    pub state: ReviewState,
    /// The PR's facts, with `review_requests`, `latest_reviews` and `review_decision` as the answer gave
    /// them.
    pub facts: crate::facts::pull_requests::PullRequestFacts,
    pub activity: crate::facts::activity::ItemActivity,
}

/// The facts GitHub returned when it accepted a review thread write, which the Store commits and #732's
/// read-back can save again.
///
/// # Errors
///
/// `Commented` boxes its `SubmittedReview`: that variant is by far the largest, because the facts it
/// carries are a Submit's worth, so the enum would otherwise size every write by them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcceptedReviewWrite {
    /// A new thread, in the Review `review` names.
    NewThread {
        thread: ThreadLine,
        review: ReviewRef,
        head: CommitSha,
    },
    /// A reply in existing thread `thread`, in Review `review`.
    Reply {
        thread: ThreadId,
        comment: ThreadComment,
        review: ReviewRef,
        head: CommitSha,
    },
    /// An edit of a draft comment, in Review `review` (#417). The comment carries its draft ID.
    Edit {
        comment: ThreadComment,
        review: ReviewRef,
    },
    /// An edit of a submitted comment in a review thread (#1327). The comment carries its posted ID.
    SubmittedEdit { comment: ThreadComment },
    /// A line or range comment sent at once as its own submitted Review (#419). `submitted`
    /// carries the Review and the PR's facts as GitHub's answer gave them, as a Submit's does.
    Commented {
        thread: ThreadLine,
        submitted: Box<SubmittedReview>,
    },
}

/// A thread's subject: a whole file, or a line on one side of the diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Subject {
    /// The whole file.
    File,
    /// Lines of the file at the head, on the right, or at the merge base, on the left.
    Line {
        side: Side,
        /// The line it is on now. Nothing, when the code under it has changed and GitHub can't place it in
        /// the diff any more.
        line: Option<u32>,
        /// The line it was on when it began.
        original: Option<u32>,
        /// The first line of a range, when the thread covers one. It can sit on either side of the diff.
        start: Option<NewThreadStart>,
    },
}

/// The version of the file a thread's line is in, as GitHub's `diffSide` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Type)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Side {
    /// The merge base's.
    Left,
    /// The head's.
    Right,
}

/// GitHub's number for a Review, which a link names after `#pullrequestreview-`. The window gets it as a
/// number, as it gets a comment's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(transparent)]
pub struct ReviewId(#[specta(type = specta_typescript::Number)] u64);

impl ReviewId {
    pub const fn new(id: u64) -> Self {
        Self(id)
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

/// GitHub's number for a comment in a review thread, which a link names after `#discussion_r`. The window
/// gets it as a number, as it gets a comment's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Type)]
#[serde(transparent)]
pub struct ThreadCommentId(#[specta(type = specta_typescript::Number)] u64);

impl ThreadCommentId {
    pub const fn new(id: u64) -> Self {
        Self(id)
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Someone's Review of a PR, as the Conversation shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct Review {
    /// Nothing, for a Review kept from before Tsugiki asked for it, until the next read.
    pub id: Option<ReviewId>,
    /// Nothing, for a Review whose author's account has gone.
    pub author: Option<Login>,
    pub state: ReviewState,
    /// The commit it reviewed. Nothing, when GitHub no longer has it.
    #[specta(type = Option<String>)]
    pub commit: Option<CommitSha>,
    #[serde(with = "time::serde::rfc3339")]
    #[specta(type = String)]
    pub submitted_at: OffsetDateTime,
    /// GitHub's rendering, written by a stranger, and empty for a Review that says nothing beyond its state.
    /// The webview's content security policy holds it (ADR 0005).
    pub body_html: String,
    /// The reason its body is hidden on GitHub. Nothing, for one that isn't.
    pub hidden: Option<HiddenReason>,
    /// A line for each thread it started, in the order GitHub gives them.
    pub threads: Vec<ThreadLine>,
}

/// One thread a Review started: a line of the Conversation, and the comments Files shows under the code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct ThreadLine {
    /// The thread, which a click on the line opens in Files.
    pub id: ThreadId,
    /// The file, as GitHub names it.
    pub path: String,
    /// The whole file, or the line it is on and the line it began on.
    pub subject: Subject,
    pub opening: Opening,
    /// The thread's first comment, as the Conversation read it, so its Edit opens here (#1327). Nothing
    /// while the Conversation hasn't read it, or holds no posted ID for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening_comment: Option<ThreadComment>,
    /// The comments after the first.
    pub replies: u32,
    pub resolution: Resolution,
    pub anchor: Anchor,
    /// The action the viewer may take on this thread, if any.
    pub action: Option<ThreadAction>,
    /// GitHub's permission flags, which an updated resolution keeps beside it.
    #[serde(skip)]
    #[specta(skip)]
    pub permissions: ThreadPermissions,
    /// Its first 100 comments, oldest first, which Files shows under the code. The window reads them with
    /// the diff, not with the Conversation.
    #[serde(skip)]
    #[specta(skip)]
    pub comments: Vec<ThreadComment>,
    /// The code it was written against, which Files shows with an Outdated thread. Nothing, for a thread
    /// on a whole file, whose hunk GitHub fills with a placeholder.
    #[serde(skip)]
    #[specta(skip)]
    pub hunk: Option<DiffHunk>,
    /// What checking a new draft's line found after GitHub placed it against a newer head (#401).
    #[serde(skip)]
    #[specta(skip)]
    pub line_check: Option<DraftLineCheck>,
}

/// What checking a new draft's placement found after the PR head moved while GitHub placed it (#401).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum DraftLineCheck {
    /// GitHub placed the draft against a newer head, and its placement may not cover the selected code.
    CheckItsLine,
    /// The Mirror could not fetch the returned head yet, so the check waits for it.
    Pending,
}

/// A comment in a review thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct ThreadComment {
    /// Nothing, for a comment kept from before Tsugiki asked for it, until the next read.
    pub id: Option<ThreadCommentId>,
    #[serde(flatten)]
    pub comment: Comment,
    pub submission: Submission,
    /// The comment's raw Markdown, which an edit opens (#417). Empty for a comment kept from before
    /// Tsugiki kept it, until the next read.
    pub body: String,
    /// GitHub's node ID of this comment when it is a draft in the user's Pending review, which an edit
    /// names it by (#417). Nothing for a submitted comment, or one kept from before Tsugiki asked for it.
    pub draft: Option<DraftId>,
    /// GitHub's node ID of this comment when it is submitted, which an edit names it by (#1327). Nothing
    /// for a draft, or one kept from before Tsugiki asked for it.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub posted: Option<PostedId>,
    /// The first words of its text, for the rail's list of drafts (#413). Empty for a comment kept from
    /// before Tsugiki kept them, until the next read.
    #[serde(skip)]
    #[specta(skip)]
    pub words: String,
}

/// Whether others can read a comment, or it is a draft in the user's Pending review, which only they see
/// until they submit it on github.com.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Submission {
    Submitted,
    Pending,
}

/// The hunk GitHub stores with a thread's first comment: its `@@` line, then the lines of the diff down to
/// the line the thread began on. It keeps the text it was read from, to store, and its rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffHunk {
    text: String,
    rows: Vec<CodeRow>,
}

/// A row of a stored hunk: its `@@` line, a line of the diff, or what git says in place of a line, such as
/// a missing newline at the end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CodeRow {
    Hunk { text: String },
    Context { old: u32, new: u32, text: String },
    Added { new: u32, text: String },
    Removed { old: u32, text: String },
    Note { text: String },
}

impl DiffHunk {
    /// The hunk `text` holds. Nothing, if its `@@` line doesn't say where it starts.
    pub fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        let header = lines.next()?;
        let (mut old, mut new) = starts(header)?;
        let mut rows = vec![CodeRow::Hunk {
            text: header.to_owned(),
        }];
        for line in lines {
            let (marker, code) = line.split_at_checked(1).unwrap_or((" ", line));
            let code = code.to_owned();
            rows.push(match marker {
                "+" => {
                    new = new.saturating_add(1);
                    CodeRow::Added {
                        new: new - 1,
                        text: code,
                    }
                }
                "-" => {
                    old = old.saturating_add(1);
                    CodeRow::Removed {
                        old: old - 1,
                        text: code,
                    }
                }
                "\\" => CodeRow::Note {
                    text: line.to_owned(),
                },
                _ => {
                    old = old.saturating_add(1);
                    new = new.saturating_add(1);
                    CodeRow::Context {
                        old: old - 1,
                        new: new - 1,
                        text: code,
                    }
                }
            });
        }
        Some(Self {
            text: text.to_owned(),
            rows,
        })
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Its rows, the `@@` line first.
    pub fn rows(&self) -> &[CodeRow] {
        &self.rows
    }
}

/// The first lines at the merge base and at the head that a `@@ -a,b +c,d @@` line names.
fn starts(header: &str) -> Option<(u32, u32)> {
    let ranges = header.strip_prefix("@@ -")?;
    let (old, rest) = ranges.split_once(" +")?;
    let (new, _) = rest.split_once(' ')?;
    let first = |range: &str| range.split(',').next()?.parse::<u32>().ok();
    Some((first(old)?, first(new)?))
}

impl ThreadLine {
    /// The count of later comments that only GitHub holds.
    pub fn later_comments(&self) -> u32 {
        let held = u32::try_from(self.comments.len()).unwrap_or(u32::MAX);
        (self.replies + 1).saturating_sub(held)
    }
}

/// An action the user may take on a file's Viewed mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ViewedAction {
    Mark,
    Unmark,
}

impl ViewedAction {
    /// The Viewed state this action gives the file.
    pub const fn state(self) -> Viewed {
        match self {
            Self::Mark => Viewed::Viewed,
            Self::Unmark => Viewed::Unviewed,
        }
    }
}

/// Whether GitHub marks a file of a PR as Viewed, and whether the user has changed it since they marked it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Viewed {
    /// The user marked the file Viewed, and it hasn't changed since.
    Viewed,
    /// The user hasn't marked the file Viewed.
    Unviewed,
    /// The user marked the file Viewed, and it has changed since.
    ChangedSinceViewed,
}

/// The Viewed marks of every file of a PR at one head, by the file's path at that head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewedSnapshot {
    pub head: CommitSha,
    pub files: BTreeMap<String, Viewed>,
}

/// Whether someone marked a thread resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    Open,
    Resolved,
}

/// Whether the code under a thread has changed since it began.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    Current,
    Outdated,
}

/// An action the viewer may take on a review thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ThreadAction {
    Resolve,
    Unresolve,
}

impl ThreadAction {
    /// The resolution this action gives the thread.
    pub const fn resolution(self) -> Resolution {
        match self {
            Self::Resolve => Resolution::Resolved,
            Self::Unresolve => Resolution::Open,
        }
    }
}

/// Whether GitHub says the viewer may resolve or unresolve a review thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "GitHub grants Resolve and Unresolve separately, and all four combinations are valid"
)]
pub struct ThreadPermissions {
    #[serde(rename = "viewerCanResolve", default)]
    pub can_resolve: bool,
    #[serde(rename = "viewerCanUnresolve", default)]
    pub can_unresolve: bool,
}

impl ThreadPermissions {
    /// The action the viewer may take on a submitted thread with `resolution`.
    pub const fn action(self, resolution: Resolution) -> Option<ThreadAction> {
        match resolution {
            Resolution::Open if self.can_resolve => Some(ThreadAction::Resolve),
            Resolution::Resolved if self.can_unresolve => Some(ThreadAction::Unresolve),
            Resolution::Open | Resolution::Resolved => None,
        }
    }

    /// The action the viewer may take on a thread in the user's Pending review. Such a thread can be
    /// resolved even though GitHub reports `viewerCanResolve` false for it (#373).
    pub const fn pending_action(self, resolution: Resolution) -> Option<ThreadAction> {
        match resolution {
            Resolution::Open => Some(ThreadAction::Resolve),
            Resolution::Resolved => self.action(resolution),
        }
    }
}

/// A review thread's state as GitHub answers it, to save after a mutation or read back after an unknown
/// outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadState {
    pub id: ThreadId,
    pub resolution: Resolution,
    pub permissions: ThreadPermissions,
}

/// The start of a thread's line: the first words of its first comment, or the reason that comment is hidden.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Opening {
    Words { words: String },
    Hidden { reason: HiddenReason },
}
