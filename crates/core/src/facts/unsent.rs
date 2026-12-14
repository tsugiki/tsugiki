//! Composer **Unsent text** keys, revisions and persisted uncertain checks (#394).

use serde::{Deserialize, Serialize};
use specta::Type;
use time::OffsetDateTime;

use crate::facts::CommitSha;
use crate::facts::pull_request_content::{Side, ThreadId};
use crate::facts::pull_requests::NodeId;
use crate::repository::RepositoryName;

/// GitHub's ID of a draft comment in the user's Pending review, which identifies an edit in progress.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize, Serialize, Type)]
#[serde(transparent)]
pub struct DraftId(String);

impl DraftId {
    pub fn new(id: &str) -> Self {
        Self(id.to_owned())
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
}

/// The composer within a Repository that owns an Unsent text entry (#394).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UnsentPlace {
    /// An Issue's or PR's Conversation comment box.
    Conversation { number: u32 },
    /// A reply to an existing review thread.
    Reply { thread: ThreadId },
    /// A new review thread placed on a line or line range of a diff at `head`.
    NewThread {
        path: String,
        side: Side,
        line: u32,
        start_line: Option<u32>,
        #[specta(type = String)]
        head: CommitSha,
    },
    /// An edit in progress on a draft comment in the user's Pending review.
    DraftEdit { draft: DraftId },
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
    /// A send for this revision had an uncertain outcome and waits for read-back to confirm or clear it.
    Checking { body: String },
}

/// A comment whose send outcome was uncertain and whose #396 read-back is persisted across restarts
/// (#394).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingCommentCheck {
    pub key: UnsentKey,
    pub revision: UnsentRevision,
    pub subject: NodeId,
    pub since: OffsetDateTime,
    pub body: String,
}
