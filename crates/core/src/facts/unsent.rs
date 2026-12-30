//! Composer **Unsent text** keys, revisions and persisted uncertain checks (#394).

use serde::{Deserialize, Serialize};
use specta::Type;
use time::OffsetDateTime;

use crate::facts::pull_request_content::{NewThreadTarget, ReviewId, ThreadId};
use crate::facts::pull_requests::{NodeId, SubmitEvent};
use crate::login::Login;
use crate::repository::RepositoryName;

/// GitHub's UTF-8 byte limit on a comment or review body (#428, live try 14 of #373).
pub const COMMENT_BODY_MAX_BYTES: usize = 262_144;

/// The close actions the Detail pane can send to GitHub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CloseAction {
    Completed,
    NotPlanned,
    Duplicate {
        repository: RepositoryName,
        number: u32,
    },
    PullRequest,
}

/// GitHub's node ID of a draft comment in the user's Pending review, which identifies an edit in progress.
/// It comes from GitHub's answer or the Store, and only tests build one from text.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(transparent)]
pub struct DraftId(NodeId);

impl Type for DraftId {
    fn definition(types: &mut specta::Types) -> specta::datatype::DataType {
        <String as Type>::definition(types)
    }
}

impl DraftId {
    /// GitHub's node ID of the draft comment, which an edit names it by.
    pub fn node(&self) -> &NodeId {
        &self.0
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

#[cfg(any(test, feature = "testing"))]
impl DraftId {
    /// The draft comment whose ID GitHub spells `id`.
    pub fn new(id: &str) -> Self {
        Self(NodeId::new(id.to_owned()))
    }
}

/// GitHub's node ID of a posted comment: a Conversation comment, or a submitted comment in a review
/// thread, which an edit names it by (#1327). It comes from GitHub's answer or the Store, and only
/// tests build one from text.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(transparent)]
pub struct PostedId(NodeId);

impl Type for PostedId {
    fn definition(types: &mut specta::Types) -> specta::datatype::DataType {
        <String as Type>::definition(types)
    }
}

impl PostedId {
    /// The posted comment whose node ID is `node`.
    pub fn from_node(node: NodeId) -> Self {
        Self(node)
    }

    /// GitHub's node ID of the posted comment, which an edit names it by.
    pub fn node(&self) -> &NodeId {
        &self.0
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

#[cfg(any(test, feature = "testing"))]
impl PostedId {
    /// The posted comment whose ID GitHub spells `id`.
    pub fn new(id: &str) -> Self {
        Self(NodeId::new(id.to_owned()))
    }
}

/// Monotonic edit revision for one Unsent text place (#394). Higher revisions win over delayed saves,
/// and an accepted comment clears only the revision it sent. The window receives it as a JS number,
/// which represents integers up to 2^53.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Type,
)]
#[serde(transparent)]
pub struct UnsentRevision(#[specta(type = specta_typescript::Number)] i64);

impl UnsentRevision {
    pub const fn new(revision: i64) -> Self {
        Self(revision)
    }

    pub const fn get(self) -> i64 {
        self.0
    }
}

/// Identifies one composer's Unsent text in a Repository (#394).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, Type)]
pub struct UnsentKey {
    pub repository: RepositoryName,
    #[serde(flatten)]
    pub place: UnsentPlace,
}

impl UnsentKey {
    pub fn conversation(repository: RepositoryName, number: u32) -> Self {
        Self {
            repository,
            place: UnsentPlace::Conversation { number },
        }
    }

    pub fn reply(repository: RepositoryName, number: u32, thread: ThreadId) -> Self {
        Self {
            repository,
            place: UnsentPlace::Reply { number, thread },
        }
    }

    pub fn new_thread(repository: RepositoryName, number: u32, target: NewThreadTarget) -> Self {
        Self {
            repository,
            place: UnsentPlace::NewThread { number, target },
        }
    }
}

/// The composer within a Repository that owns an Unsent text entry (#394).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UnsentPlace {
    /// An Issue's or PR's Conversation comment box.
    Conversation { number: u32 },
    /// A reply to an existing review thread on PR `number`.
    Reply { number: u32, thread: ThreadId },
    /// A new review thread placed on PR `number` at `target`.
    NewThread {
        number: u32,
        target: NewThreadTarget,
    },
    /// An edit in progress on a draft comment in the user's Pending review.
    DraftEdit { draft: DraftId },
    /// An edit in progress on a posted Conversation comment (#1327).
    PostedEdit { comment: PostedId },
    /// An edit in progress on a submitted comment in a review thread (#1327).
    SubmittedEdit { comment: PostedId },
    /// An edit in progress on item `number`'s title (#1328).
    ItemTitle { number: u32 },
    /// An edit in progress on item `number`'s description (#1328).
    ItemBody { number: u32 },
    /// A delete waiting for its exact draft and review to be read back.
    DraftDelete { number: u32, draft: DraftId },
    /// The Pending review's Submit summary on a PR.
    SubmitSummary { number: u32 },
}

/// The persisted state of a composer's Unsent text, as a view model returns it (#394).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct SavedUnsent {
    /// The latest revision stored for this place, even after the text was cleared, so the composer's
    /// next edit uses a higher revision and ignores delayed reads.
    pub revision: UnsentRevision,
    /// The current state of this place.
    pub state: UnsentState,
}

/// The outcome of a conditional Unsent save (#1400). The text landed at its revision, or the Store's
/// stored revision no longer equalled the save's base and the Store kept its own state. The kept state
/// carries the state that stands at the place, for the caller to adopt. A save from before a move
/// lands here at its source: it writes nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SaveOutcome {
    /// The save applied at its revision.
    Saved,
    /// The stored revision no longer equalled the save's base, so nothing was written and the kept
    /// state stands.
    Kept(SavedUnsent),
}

/// Saved Unsent text or an active uncertain check for a new review thread target on a PR (#404).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct SavedThreadUnsent {
    /// The line, range or file the composer opens on.
    pub target: NewThreadTarget,
    /// The saved text or active check for that target.
    pub saved: SavedUnsent,
}

/// Saved Unsent text or an active uncertain check for a reply in review thread `thread` (#409).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct SavedReplyUnsent {
    /// The review thread the reply composer opens in.
    pub thread: ThreadId,
    /// The saved text or active check for that thread.
    pub saved: SavedUnsent,
}

/// Saved Unsent text or an active uncertain check for editing draft `draft` (#417).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct SavedDraftUnsent {
    /// The draft comment the edit changes.
    pub draft: DraftId,
    /// The saved text or active check for that draft.
    pub saved: SavedUnsent,
}

/// Saved Unsent text or an active uncertain check for editing a posted comment (#1327).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct SavedPostedUnsent {
    /// The posted comment the edit changes, by its GitHub node ID.
    pub comment: PostedId,
    /// The saved text or active check for that comment.
    pub saved: SavedUnsent,
}

/// The state of a saved Unsent text place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UnsentState {
    /// The place was cleared or its submitted revision was accepted.
    Empty,
    /// Editable Unsent text saved in the Store.
    Draft {
        body: String,
        /// True when a read-back for this revision finished and found no matching comment on GitHub.
        not_sent: bool,
    },
    /// A new review thread's Unsent text whose line changed in a newer push, so the text keeps its old
    /// anchor until the user places it again (#420). Only a new review thread can strand, so only it
    /// reads back this way.
    Stranded {
        body: String,
        /// True when a read-back for this revision finished and found no matching comment on GitHub.
        not_sent: bool,
    },
    /// A send for this revision had an uncertain outcome and waits for read-back to confirm or clear it.
    Checking { body: String },
}

/// What a Sending record's read-back looks for besides the Conversation comment (#732).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PendingWriteTarget {
    /// A Conversation comment on `PendingCommentCheck::subject`.
    Conversation,
    /// A new review thread on PR `PendingCommentCheck::subject`, at the target sent to GitHub. The composer
    /// key keeps the original anchor when #401 remaps the line.
    NewThread {
        target: NewThreadTarget,
        /// The PR's target branch when the write went out, for #401's returned-placement check.
        #[serde(default)]
        target_branch: Option<String>,
    },
    /// A reply in review thread `thread` of PR `PendingCommentCheck::subject`, sent into Pending review
    /// `review`. The read-back requires that review, so an identical reply in a replacement review can't
    /// confirm it (#409). A record saved before this field existed has no review and keeps the thread-only
    /// match.
    Reply {
        thread: ThreadId,
        #[serde(default)]
        review: Option<NodeId>,
    },
    /// A Submit of Pending review `review` on PR `PendingCommentCheck::subject`, as `event` (#402). The
    /// read-back matches that exact review's state.
    Submit {
        review: NodeId,
        event: SubmitEvent,
    },
    /// A direct Submit with no Pending review (#1308). `baseline` is the ID of the sending account's
    /// latest submitted Review when the write went out, or nothing when they had none, so an older
    /// matching Review can't confirm the read-back.
    SubmitNew {
        baseline: Option<ReviewId>,
        event: SubmitEvent,
    },
    /// An edit of draft comment `draft` in Pending review `review` on PR `PendingCommentCheck::subject`
    /// (#417). The read-back reads that exact draft and requires it still in that Pending review.
    DraftEdit {
        draft: DraftId,
        review: NodeId,
    },
    DraftDelete {
        review: NodeId,
    },
    /// A line or range sent at once as its own submitted Review (#419). `baseline` is the newest
    /// Review then on record, the sending account's own when they had one, so an older matching
    /// comment, or one posted on github.com while the send was out, can't confirm the read-back.
    CommentNowThread {
        target: NewThreadTarget,
        #[serde(default)]
        target_branch: Option<String>,
        baseline: Option<ReviewId>,
    },
    /// A reply sent with no review named (#419). The read-back matches the thread alone, as a
    /// record saved before #409 recorded its review does; a match in a Pending review the
    /// reply joined meanwhile still confirms, and the caller says where it went.
    CommentNowReply {
        thread: ThreadId,
    },
    /// An edit of posted Conversation comment `comment` (#1327). The read-back reads that exact
    /// comment back by node ID.
    PostedEdit {
        comment: PostedId,
    },
    /// An edit of submitted review comment `comment` (#1327). The read-back reads that exact
    /// comment back by node ID and requires it still submitted.
    SubmittedEdit {
        comment: PostedId,
    },
    /// An edit of the title and description of `PendingCommentCheck::subject`, naming the item by
    /// node ID (#1328). One editor sends both fields in one mutation; `title` and `body` carry the
    /// submitted pair so read-back compares both, and each revision clears its own place.
    ItemEdit {
        title: String,
        body: String,
        title_revision: UnsentRevision,
        body_revision: UnsentRevision,
    },
}

/// A comment committed as Sending before transport, or waiting for #396 read-back across restarts
/// (#394, #397).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingCommentCheck {
    pub key: UnsentKey,
    pub revision: UnsentRevision,
    pub subject: NodeId,
    /// The GitHub account that started the send, kept so #396 read-back matches only that account.
    pub account: Option<Login>,
    /// GitHub's clock at send start (whole seconds), used by #396 read-back.
    pub since: OffsetDateTime,
    /// Original local submission time, carried into Last seen once confirmed (#395).
    pub sent_at: OffsetDateTime,
    pub body: String,
    /// The close action requested with Comment and close, if any (#397).
    pub close: Option<CloseAction>,
    /// The review thread or reply target to read back, or the Conversation comment (#732).
    pub target: PendingWriteTarget,
}

/// The resolved GitHub close target persisted once a Comment and close close mutation is about to go out
/// (#397).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedClose {
    Completed,
    NotPlanned,
    Duplicate { canonical: NodeId },
    PullRequest,
}

/// The stage of a confirmed Comment and close follow-up close (#397).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingClosePhase {
    /// Comment confirmed; the close mutation has not been sent yet.
    Ready,
    /// Close passed local checks and canonical lookup and was committed as Sending before transport (or had
    /// an unknown outcome); read back the item's state before offering Retry close.
    Checking {
        subject: NodeId,
        target: ResolvedClose,
    },
    /// Close failed after the comment posted (refused, or read-back found the item still open); Retry close
    /// sends the close alone.
    Failed {
        message: String,
        resets_at: Option<OffsetDateTime>,
    },
}

/// Persisted state of the close step of Comment and close after the comment has been confirmed (#397).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingCommentClose {
    pub repository: RepositoryName,
    pub number: u32,
    pub action: CloseAction,
    pub sent_at: OffsetDateTime,
    pub phase: PendingClosePhase,
}

/// Persisted follow-up close state exposed on Issue and PR view models (#397).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SavedCommentClose {
    /// Comment confirmed; the close is in progress or queued to continue after restart.
    Closing,
    /// Close may already have reached GitHub; waiting for #1170 read-back before offering Retry close.
    Checking,
    /// Close failed after the comment posted; Retry close sends only the close action.
    Failed {
        action: CloseAction,
        message: String,
        #[serde(with = "time::serde::rfc3339::option")]
        #[specta(type = Option<String>)]
        resets_at: Option<OffsetDateTime>,
    },
}
