//! The one way to ask for data from GitHub or the Mirrors (ADR 0022). Two actors ask. The user asks through
//! the window, with demands: urgent, and the newer wins where two conflict. The rules in `work` state wants:
//! the whole set for a Repository each time, which replaces the last.
//!
//! [`Fetching`] is a handle with no thread of its own, which the session and the core's calls each hold a
//! clone of. Only the core can name it: the app asks through `calls` (ADR 0023). Two queues stay behind it,
//! each with one owner: the session's GitHub thread runs GitHub's, one request at a time (ADR 0015), and the
//! Mirror worker runs git's. Each ranks the user's demands first, then the rules' wants, then its own
//! background work, such as the sync's tiers or a Mirror's upkeep. The session's own thread takes what this
//! handle sends it at once, and passes what needs GitHub on to the GitHub thread.

use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use specta::Type;
use time::OffsetDateTime;

use crate::error::{Error, ErrorKind};
use crate::facts::activity::{ItemKey, PutAway, ShowMuted, UndoAction};
use crate::facts::patch_ids::PatchesOf;
use crate::facts::pull_request_content::{
    NewThreadTarget, SendMode, ThreadAction, ThreadId, ThreadLine, ViewedAction,
};
use crate::facts::pull_requests::{
    HeadInMirror, NodeId, PrHead, ReviewedCommit, SubmitEvent, SubmitTarget,
};
pub use crate::facts::unsent::CloseAction;
use crate::facts::unsent::{DraftId, PostedId, UnsentKey, UnsentRevision};
use crate::filters::FilterQuery;
use crate::folders::Folders;
use crate::login::Login;
use crate::mirror::{CloneRefusal, LookupAt, MirrorRequests};
use crate::mirror_source::MirrorSource;
use crate::patch_ids::PatchReads;
use crate::repository::RepositoryName;
use crate::repository_settings::{RepositoryCheck, SettingsSave};
use crate::status::{Announced, Change, ItemUnread};
use crate::store::{StoreHandle, StoreReader, UnsentWriter};
use crate::work::{Hiding, SeenMark, Unseen};
use crate::workbench::Asked;

mod review_lines;
pub(crate) use review_lines::PreparedNewThread;
// Re-exported so the one spelling is crate::fetching::ReturnedPlacement everywhere,
// matching check_returned_review_thread's return below; review_lines itself stays private.
pub(crate) use review_lines::ReturnedPlacement;
use review_lines::ReviewLines;

pub(crate) const NOT_CONNECTED: &str =
    "Tsugiki isn't connected to GitHub. The status bar says why.";

/// The most placeholders one fetch of the Inbox fills (#466).
pub(crate) const PLACEHOLDER_BATCH: usize = 50;

/// Sends `to` the message `asking` makes around a reply channel, and waits for its answer. A thread that has
/// stopped, or drops the message with its reply, answers that Tsugiki isn't connected.
pub(crate) fn answered<M, T>(
    to: &Sender<M>,
    asking: impl FnOnce(Sender<Result<T, Error>>) -> M,
) -> Result<T, Error> {
    let (reply, answer) = mpsc::channel();
    (to.send(asking(reply)).ok())
        .and_then(|()| answer.recv().ok())
        .unwrap_or_else(|| Err(Error::new(ErrorKind::Offline, NOT_CONNECTED)))
}

/// What the rules want of a Repository's Mirror, worked out each time a sync step saves the Repository's
/// facts. Each part is the whole set, and replaces the last one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirrorWant {
    /// The heads of the PRs in Reach, to fetch.
    pub heads: Vec<PrHead>,
    /// The commits the user's Reviews covered, to keep, or nothing when the store couldn't read them: the
    /// Mirror worker then goes on with the last want's.
    pub reviewed: Option<Vec<ReviewedCommit>>,
    /// The commits whose patch-ids the Stale review check needs and the store lacks, to read.
    pub patches: Vec<PatchesOf>,
}

/// The local moment the app accepted a write action, carried across the Comment and close steps (#395).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(transparent)]
pub struct SubmittedAt(
    #[serde(with = "time::serde::rfc3339")]
    #[specta(type = String)]
    OffsetDateTime,
);

impl SubmittedAt {
    /// Captures the current local UTC timestamp when the app accepts a write action.
    pub fn now() -> Self {
        Self(OffsetDateTime::now_utc())
    }

    pub(crate) fn at(self) -> OffsetDateTime {
        self.0
    }
}

#[derive(Debug)]
pub(crate) enum WriteAction {
    Comment {
        body: String,
        revision: UnsentRevision,
        close: Option<CloseAction>,
    },
    Close(CloseAction),
    Thread {
        thread: ThreadId,
        action: ThreadAction,
    },
    Viewed {
        path: String,
        action: ViewedAction,
    },
    /// A new review thread prepared from the user's target, with its text and Unsent text revision.
    /// `mode` says whether it drafts into the Pending review or submits as its own Review (#419).
    NewThread {
        prepared: Box<PreparedNewThread>,
        body: String,
        revision: UnsentRevision,
        mode: SendMode,
    },
    /// A reply in existing thread `thread`, with its text and Unsent text revision, drafted into the
    /// Pending review or sent straight out with no review named (#419).
    Reply {
        thread: ThreadId,
        body: String,
        revision: UnsentRevision,
        mode: SendMode,
    },
    /// A Submit of the Pending review the user saw, or of a new Review (#402, #1308), with its summary
    /// text and Unsent revision.
    Submit {
        target: SubmitTarget,
        event: SubmitEvent,
        body: Option<String>,
        revision: Option<UnsentRevision>,
    },
    /// A delete of the Pending review `review` the user saw (#416).
    Discard {
        review: NodeId,
    },
    DeleteDraft {
        draft: DraftId,
        original_body: String,
    },
    /// An edit of draft comment `draft` from `original_body` to `body` (#417).
    EditDraft {
        draft: DraftId,
        original_body: String,
        body: String,
        revision: UnsentRevision,
    },
    /// An edit of posted Conversation comment `comment` from `original_body` to `body` (#1327).
    EditPosted {
        comment: PostedId,
        original_body: String,
        body: String,
        revision: UnsentRevision,
    },
    /// An edit of submitted review comment `comment` from `original_body` to `body` (#1327).
    EditSubmitted {
        comment: PostedId,
        original_body: String,
        body: String,
        revision: UnsentRevision,
    },
    /// An edit of an item's title and body at once (#1328). One editor holds both, so one send carries
    /// both revisions; the title and body only go when each differs from what the edit began with.
    EditItem {
        original_title: String,
        original_body: String,
        title: String,
        body: String,
        title_revision: UnsentRevision,
        body_revision: UnsentRevision,
    },
}

/// Sends a write to an Issue or PR and replies after the Store commits it.
#[derive(Debug)]
pub(crate) struct WriteAsk {
    pub(crate) item: Item,
    pub(crate) action: WriteAction,
    pub(crate) sent_at: OffsetDateTime,
    pub(crate) wait: WriteWait,
}

#[derive(Debug)]
pub(crate) struct WriteWait {
    pub(crate) reply: Sender<Result<(), Error>>,
    pub(crate) checking: CheckingWrite,
}

/// Tells the caller an unresolved send is waiting for a read-back.
#[derive(Default)]
pub(crate) struct CheckingWrite(pub(crate) Option<Box<dyn FnOnce() + Send>>);

impl std::fmt::Debug for CheckingWrite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CheckingWrite").finish_non_exhaustive()
    }
}

/// An Issue or a PR of a Repository, in a message to the session's thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    pub(crate) repository: RepositoryName,
    pub(crate) number: u32,
}

impl Item {
    /// Whether `other` names this item, whatever the case of its Repository's name.
    pub(crate) fn is(&self, other: &Self) -> bool {
        self.repository.is_same(&other.repository) && self.number == other.number
    }
}

/// A mark the user made on an item: seen or unseen, archived or not, muted or not, pinned or not.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Marked {
    Seen {
        repository: RepositoryName,
        mark: SeenMark,
    },
    /// The flag on Issue or PR `number` starts at `at`, and `archived`, the item the window draws Archived
    /// that holds it, if any, is unarchived.
    Unseen {
        repository: RepositoryName,
        number: u32,
        archived: Option<ItemKey>,
        at: OffsetDateTime,
    },
    /// Archive on the item `key` names, with the Mark Seen the window drew for it, at `at`, putting the item
    /// away as `put_away` says.
    Archived {
        repository: RepositoryName,
        key: ItemKey,
        mark: SeenMark,
        put_away: PutAway,
        at: OffsetDateTime,
    },
    Unarchived {
        repository: RepositoryName,
        key: ItemKey,
    },
    /// Mute on the item `key` names, with the Mark Seen the window drew for it, at `at` (#492).
    Muted {
        repository: RepositoryName,
        key: ItemKey,
        mark: SeenMark,
        at: OffsetDateTime,
    },
    Unmuted {
        repository: RepositoryName,
        key: ItemKey,
    },
    /// Mute author on `author` in `repository`, at `at` (#494). The session finds their open items, whose
    /// trees the mute marks seen, by the link rules under the Repository's settings as it takes the mark.
    AuthorMuted {
        repository: RepositoryName,
        author: Login,
        at: OffsetDateTime,
    },
    /// Unmute author on `author` in `repository`, under whose settings as the session takes the mark it finds
    /// the items that come back.
    AuthorUnmuted {
        repository: RepositoryName,
        author: Login,
    },
    /// Pin on Issue `number` (#488).
    Pinned {
        repository: RepositoryName,
        number: u32,
    },
    Unpinned {
        repository: RepositoryName,
        number: u32,
    },
}

impl Marked {
    /// Archive on the item `key` names now, with the Mark Seen the window drew for it in `mark`, putting the
    /// item away as `put_away` says.
    fn archived(
        repository: RepositoryName,
        key: ItemKey,
        mark: SeenMark,
        put_away: PutAway,
    ) -> Self {
        Self::Archived {
            repository,
            key,
            mark,
            put_away,
            at: OffsetDateTime::now_utc(),
        }
    }

    /// Whether the mark moves Reach: Mute and Unmute, on an item or an author (#918), and Pin and Unpin
    /// (#488).
    pub(crate) fn moves_reach(&self) -> bool {
        match self {
            Self::Muted { .. }
            | Self::Unmuted { .. }
            | Self::AuthorMuted { .. }
            | Self::AuthorUnmuted { .. }
            | Self::Pinned { .. }
            | Self::Unpinned { .. } => true,
            Self::Seen { .. }
            | Self::Unseen { .. }
            | Self::Archived { .. }
            | Self::Unarchived { .. } => false,
        }
    }

    /// The Repository whose item or author the mark is on.
    pub(crate) fn repository(&self) -> &RepositoryName {
        match self {
            Self::Seen { repository, .. }
            | Self::Unseen { repository, .. }
            | Self::Archived { repository, .. }
            | Self::Unarchived { repository, .. }
            | Self::Muted { repository, .. }
            | Self::Unmuted { repository, .. }
            | Self::AuthorMuted { repository, .. }
            | Self::AuthorUnmuted { repository, .. }
            | Self::Pinned { repository, .. }
            | Self::Unpinned { repository, .. } => repository,
        }
    }
}

/// An Issue or a PR on screen, whose conversation the session reads from GitHub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Fetched {
    Issue(Item),
    PullRequest(Item),
}

impl Fetched {
    pub(crate) fn item(&self) -> &Item {
        let (Self::Issue(item) | Self::PullRequest(item)) = self;
        item
    }

    /// Whether `other` is the same read: of the same kind, of the same item.
    pub(crate) fn is(&self, other: &Self) -> bool {
        let same_kind = matches!(
            (self, other),
            (Self::Issue(_), Self::Issue(_)) | (Self::PullRequest(_), Self::PullRequest(_))
        );
        same_kind && self.item().is(other.item())
    }
}

/// Screen surface that reported the open PR rows it displays, so refreshes can probe their mergeability
/// even when they lie outside the user's tracked set (#1213).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DisplayedSurface {
    /// The Workbench, a Filter, a Built-in view or Pinned issues.
    Workbench,
    /// The Inbox list. `append` is true when loading an older page below existing pages.
    Inbox { append: bool },
    /// An Issue view's PR tree.
    Issue(u32),
}

/// What the user did with an Issue or a PR in the window, or with the window itself, which says what the
/// session reads from GitHub again each minute.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ScreenMove {
    /// A view opened this item, which shows. Each view of an item sends one, as two can overlap while one
    /// takes over from the other.
    Opened(Fetched),
    /// Another view hides this item, which stays open.
    Hid(Item),
    /// This item shows again.
    Showed(Item),
    /// A view of this item went, and the item goes off screen once all its views have.
    Closed(Item),
    WindowHid,
    WindowShowed,
    /// The window loaded afresh and shows: the views of the page before went without closing.
    WindowLoaded,
}

/// A request to run the Inbox's search on GitHub and reply to the caller.
#[derive(Debug)]
pub(crate) struct InboxSearchAsk {
    pub(crate) repository: RepositoryName,
    pub(crate) text: String,
    pub(crate) reply: Sender<Result<(), Error>>,
}

/// What the session's thread is asked. It takes each at once: it saves a mark or the Mirror's patch-ids
/// itself, and passes a demand on GitHub to the GitHub thread, which alone holds the token and the client,
/// and takes it between two sync steps, so the user's demands go ahead of the sync's tiers.
pub(crate) enum SessionMessage {
    Stop,
    Check {
        name: RepositoryName,
        reply: Sender<Result<RepositoryCheck, Error>>,
    },
    /// The user opened this Repository, whose settings the session reads from the settings owner's view.
    Sync {
        repository: RepositoryName,
    },
    /// The user asked to refresh the open Repository now.
    Refresh,
    Write(WriteAsk),
    /// The user saved the Filter that searches `query` in `repository`, whose first whole search runs ahead
    /// of the sync's next step (#471).
    FilterSearch {
        repository: RepositoryName,
        query: FilterQuery,
    },
    /// The user changed what a Repository's settings say, and nothing on GitHub changed with them.
    SettingsChanged(SettingsSave),
    /// The user's mark, with the number and the list it asks the core to answer about (#1052). Unmute and
    /// Unmute author ask nothing, as they bring items back and leave the cursor where it is.
    Mark {
        marked: Marked,
        asked: Option<Asked>,
    },
    /// A read of what an item says. A demand that comes while the same read waits or runs shares its outcome.
    Fetch(Fetched),
    /// What the user did with an item on screen, or with the window.
    Screen(ScreenMove),
    /// Open PR numbers displayed on a screen of `repository`, so refreshes can probe their mergeability
    /// within a bounded cap even outside the user's tracked set (#1213).
    DisplayedPullRequests {
        repository: RepositoryName,
        surface: DisplayedSurface,
        numbers: Vec<u32>,
    },
    /// The per-file patch-ids the Mirror worker read, or the commits it can't read, for the store to keep.
    Patched(RepositoryName, PatchReads),
    /// The GitHub thread saved facts of a Repository that can change what the rules want of the Mirror, and
    /// of the items the change names. The session works the wants out and keeps the checks, as it does after
    /// a mark, so one thread writes what the rules make of the facts. Then it hands the worker those items'
    /// heads.
    Saved(Change),
    /// A fetch of an Issue or a PR the database lacks, which answers what it found (#981).
    FetchUnstored {
        item: Item,
        reply: Sender<ItemFetch>,
    },
    /// The user typed `text` in the Inbox's search box, which GitHub answers (#465).
    Search(InboxSearchAsk),
    /// The Inbox shows placeholders `numbers`, which the user scrolled to, so the session fetches their
    /// facts in batches of `PLACEHOLDER_BATCH` (#466). The answer names the numbers the core handled, so the
    /// window can ask again for the rest.
    FillPlaceholders {
        repository: RepositoryName,
        numbers: Vec<u32>,
        reply: Sender<Result<Vec<u32>, Error>>,
    },
    /// "Show muted" on the Inbox of `repository` turned to `show` (#825), which answers once the store has
    /// kept it, or why it couldn't. The window then asks for the Inbox again.
    ShowMuted {
        repository: RepositoryName,
        show: ShowMuted,
        reply: Sender<Result<(), Error>>,
    },
    /// Undoes the last successful Archive or Mute in `repository`, if one is held (#1071). When
    /// `expected_id` is given, only that specific entry may be undone.
    Undo {
        repository: RepositoryName,
        expected_id: Option<u32>,
        reply: Sender<Result<UndoOutcome, Error>>,
    },
    /// Clears any held undo entry, as when switching Repositories (#1071).
    ClearUndo,
}

/// What Undo did for the current Repository (#1071).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UndoOutcome {
    /// Restored the item's local state from before `action`.
    Undone { action: UndoAction, key: ItemKey },
    /// Refused because a newer local change conflicted with what Undo would restore.
    Refused { reason: String },
    /// No undo entry was held for this Repository.
    Nothing,
}

/// What a fetch of an Issue or a PR the database lacks found (#981). GitHub shares one number space between
/// Issues and PRs, so the number turns out to be either.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ItemFetch {
    /// An Issue, which the database now holds.
    Issue,
    /// A PR, which the database now holds.
    PullRequest,
    /// Nothing the database now holds, for this reason.
    Unfetched { why: ItemUnfetched },
}

/// Why a fetch of an Issue or a PR the database lacks brought nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ItemUnfetched {
    /// GitHub has no Issue or PR with that number in the Repository.
    Missing,
    /// The token can't see the item, or its Repository.
    Hidden,
    /// GitHub can't be asked now, as when the computer is offline, Tsugiki has no token or the hour's points
    /// ran out, and the status bar says why.
    Offline,
    /// Anything else, such as an answer Tsugiki couldn't read or a database it couldn't write. The log says.
    Other,
}

/// A job the core queued, which brings the data an answer waits for. Only `Fetching` makes one, as it queues
/// the job, so an answer that says its data is on the way can't be built while nothing brings it (ADR 0023).
/// It has no `Clone`, so each answer holds a job of its own.
#[derive(Debug, PartialEq, Eq)]
#[must_use]
pub struct Queued(());

/// Keeps the per-file patch-ids read of commits in a Repository, and the commits that can't be read, as
/// `Fetching::patch_ids_keeper` gives it.
pub type KeepPatchIds = Box<dyn FnMut(&RepositoryName, PatchReads) + Send>;

/// Asks GitHub and the Mirrors for data, from any thread. Each call returns at once, but for `check` and
/// `check_clone`. A check waits for what the GitHub thread is doing first, which at the start can be `gh` or
/// a slow request, so don't call it from the thread that draws the window.
#[derive(Clone)]
pub struct Fetching {
    session: Sender<SessionMessage>,
    mirrors: MirrorRequests,
    headless: Headless,
    review_lines: Option<ReviewLines>,
    unsent_marker: Option<UnsentWriter>,
    #[cfg(test)]
    after_prepare: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// The reason the session's last read of a PR's Conversation since launch left the PR with no head.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoHead {
    /// GitHub answered, and the Conversation named no head commit.
    Unnamed,
    /// The read failed, and no read until the next one the session makes would bring the head.
    Unread(ItemUnread),
}

/// The PRs whose Conversation, as the session last read it since launch, left them with no head, and whose
/// Conversation no demand has asked to read since. The session adds a PR when its read names no head or
/// fails, and a demand for the Conversation takes the PR off, so the read it asks for decides again. Each
/// method takes the lock for one action, and no guard leaves the type. Nothing in it can panic while it holds
/// the lock, so it reads through a poisoned one.
#[derive(Clone, Default)]
pub(crate) struct Headless(Arc<Mutex<Vec<(Item, NoHead)>>>);

impl Headless {
    /// The session's read of PR `item`'s Conversation left it with no head, as `why` says, in place of what
    /// the read before said.
    pub(crate) fn note(&self, item: &Item, why: NoHead) {
        let mut items = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        items.retain(|(headless, _)| !headless.is(item));
        items.push((item.clone(), why));
    }

    /// PR `item` has a head, or the read of its Conversation that a demand asked for decides it.
    pub(crate) fn forget(&self, item: &Item) {
        let mut items = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        items.retain(|(headless, _)| !headless.is(item));
    }

    fn why(&self, item: &Item) -> Option<NoHead> {
        let items = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        (items.iter()).find_map(|(headless, why)| headless.is(item).then_some(*why))
    }
}

impl Fetching {
    /// A handle on the session's queue, which `session` sends to, and on the Mirror worker's, with the PRs
    /// whose Conversation the session read named no head.
    pub(crate) fn new(
        session: Sender<SessionMessage>,
        mirrors: MirrorRequests,
        headless: Headless,
    ) -> Self {
        Self {
            session,
            mirrors,
            headless,
            review_lines: None,
            unsent_marker: None,
            #[cfg(test)]
            after_prepare: None,
        }
    }

    /// Runs `hook` after a new review thread is prepared and before it is queued, so a test can move the
    /// stored head between the two without racing the session's start-up ask.
    #[cfg(test)]
    pub(crate) fn after_prepare(mut self, hook: impl Fn() + Send + Sync + 'static) -> Self {
        self.after_prepare = Some(Arc::new(hook));
        self
    }

    /// Adds the Store and Mirror folders that map a new review thread's line to a newer head and check its
    /// returned placement (#401).
    pub(crate) fn with_review_lines(
        mut self,
        folders: Option<Folders>,
        reader: StoreReader,
    ) -> Self {
        self.review_lines = Some(ReviewLines::new(folders, reader));
        self
    }

    /// Adds the Unsent writer that marks a changed line's text as waiting for placement (#420). Without
    /// it a send that strands its text still refuses the same way, and nothing marks it.
    pub(crate) fn with_unsent_marking(mut self, writer: UnsentWriter) -> Self {
        self.unsent_marker = Some(writer);
        self
    }

    /// Marks a new review thread's Unsent text at `revision` as waiting for placement (#420), when the
    /// writer is wired. Best effort: the refusal stands either way, so a stopped store only loses the
    /// stranded composer.
    pub(crate) fn mark_stranded(&self, key: &UnsentKey, revision: UnsentRevision) {
        if let Some(writer) = &self.unsent_marker {
            #[expect(
                clippy::let_underscore_must_use,
                reason = "the refusal answers the send either way; a stopped store only loses the mark"
            )]
            let _ = writer.mark_needs_placement(key.clone(), revision);
        }
    }

    /// The PRs whose Conversation the session read named no head, which the session adds to and takes from.
    pub(crate) fn headless(&self) -> Headless {
        self.headless.clone()
    }

    /// Tells the session to finish.
    pub(crate) fn stop_session(&self) {
        self.to_session(SessionMessage::Stop);
    }

    /// The user opened `repository`: the session loads the user's work and its Filters. A session with no
    /// token or no database has already shown why on the status bar, so this reports no failure.
    pub fn sync(&self, repository: RepositoryName) {
        self.to_session(SessionMessage::Sync { repository });
    }

    /// The user asked to refresh the open Repository now. A sync already under way covers this.
    pub fn refresh(&self) {
        self.to_session(SessionMessage::Refresh);
    }

    /// The user saved the Filter that searches `query` in `repository` (#471): the session runs its first
    /// whole search at once, ahead of the sync's next step. A sync already queued was built before the Filter
    /// existed, so it wouldn't search it.
    pub fn search_filter(&self, repository: RepositoryName, query: FilterQuery) {
        self.to_session(SessionMessage::FilterSearch { repository, query });
    }

    /// The settings owner saved a Repository's settings otherwise, and its view already says so. The Mirror
    /// worker and the read ahead follow the move of Reach from the settings the save replaced, whether or
    /// not the session has opened the Repository since launch. Which Repository is open stays, and no
    /// refresh starts.
    pub fn settings_changed(&self, save: SettingsSave) {
        self.to_session(SessionMessage::SettingsChanged(save));
    }

    /// An Issue on screen: the session reads what it says now. Only Mark Seen moves Last seen, so opening
    /// the Issue or reading it again leaves it alone.
    pub fn fetch_issue(&self, repository: RepositoryName, number: u32) {
        let item = Item { repository, number };
        self.to_session(SessionMessage::Fetch(Fetched::Issue(item)));
    }

    /// A PR on screen: the session reads its Conversation now. Like `fetch_issue`, this leaves Last seen
    /// alone. Whether the PR has a head waits for this read, whatever the last one named.
    pub fn fetch_pull_request(&self, repository: RepositoryName, number: u32) {
        let item = Item { repository, number };
        self.headless.forget(&item);
        self.to_session(SessionMessage::Fetch(Fetched::PullRequest(item)));
    }

    /// The user did `moved` with an item on screen, or with the window: the session reads each item the user
    /// can see from GitHub again a minute after its last read.
    pub(crate) fn screen_moved(&self, moved: ScreenMove) {
        self.to_session(SessionMessage::Screen(moved));
    }

    /// Records the open PR rows displayed on `surface` of `repository` so refreshes can probe
    /// their mergeability within a bounded cap (#1213).
    pub(crate) fn displayed_pull_requests(
        &self,
        repository: RepositoryName,
        surface: DisplayedSurface,
        numbers: Vec<u32>,
    ) {
        self.to_session(SessionMessage::DisplayedPullRequests {
            repository,
            surface,
            numbers,
        });
    }

    /// The reason the session's last read of PR `number`'s Conversation since launch left it with no head,
    /// or nothing when it found the head, or a demand has asked for another read since. A Conversation saved
    /// by an older Tsugiki, which kept no head, hasn't been read yet.
    pub(crate) fn why_no_head(&self, repository: &RepositoryName, number: u32) -> Option<NoHead> {
        self.headless.why(&Item {
            repository: repository.clone(),
            number,
        })
    }

    /// PR `number`'s Conversation named no head, its read failed, or the facts hold no such PR, so nothing
    /// will answer the Mirror worker's await of its head.
    pub(crate) fn no_head(&self, repository: RepositoryName, number: u32) {
        self.mirrors.no_head(repository, number);
    }

    /// The GitHub thread saved facts of `change`'s Repository that can change what the rules want of the
    /// Mirror, and of the items it names.
    pub(crate) fn facts_saved(&self, change: Change) {
        self.to_session(SessionMessage::Saved(change));
    }

    /// Mark Seen on what `mark` names, as the window drew it. A session that can't ask GitHub still records
    /// it.
    pub fn mark_seen(&self, repository: RepositoryName, mark: SeenMark, asked: Option<Asked>) {
        let seen = Marked::Seen { repository, mark };
        self.to_session(SessionMessage::Mark {
            marked: seen,
            asked,
        });
    }

    /// Mark Unseen on what `unseen` names, from now. It unarchives the item that holds it, when the window
    /// draws that Archived (#491).
    pub fn mark_unseen(&self, repository: RepositoryName, unseen: Unseen, asked: Option<Asked>) {
        let at = OffsetDateTime::now_utc();
        let unseen = Marked::Unseen {
            repository,
            number: unseen.number,
            archived: unseen.archived,
            at,
        };
        self.to_session(SessionMessage::Mark {
            marked: unseen,
            asked,
        });
    }

    /// Archive on the item `hiding` names: Mark Seen as the window drew it, and the item put away now, until
    /// something new Needs attention there.
    pub fn archive(&self, repository: RepositoryName, hiding: Hiding, asked: Option<Asked>) {
        let archived = Marked::archived(repository, hiding.key, hiding.mark, PutAway::Now);
        self.to_session(SessionMessage::Mark {
            marked: archived,
            asked,
        });
    }

    /// Mark Seen on the item `hiding` names, which the window draws Archived: Archive that keeps the item
    /// Archived in its place in the Archived view (#491).
    pub fn keep_archived(&self, repository: RepositoryName, hiding: Hiding, asked: Option<Asked>) {
        let archived = Marked::archived(repository, hiding.key, hiding.mark, PutAway::AsBefore);
        self.to_session(SessionMessage::Mark {
            marked: archived,
            asked,
        });
    }

    /// Unarchives the item `key` names.
    pub fn unarchive(&self, repository: RepositoryName, key: ItemKey, asked: Option<Asked>) {
        let unarchived = Marked::Unarchived { repository, key };
        self.to_session(SessionMessage::Mark {
            marked: unarchived,
            asked,
        });
    }

    /// Mute on the item `hiding` names: Mark Seen as the window drew it, and the item hidden until the user
    /// unmutes it (#492).
    pub fn mute(&self, repository: RepositoryName, hiding: Hiding, asked: Option<Asked>) {
        let at = OffsetDateTime::now_utc();
        let muted = Marked::Muted {
            repository,
            key: hiding.key,
            mark: hiding.mark,
            at,
        };
        self.to_session(SessionMessage::Mark {
            marked: muted,
            asked,
        });
    }

    /// Unmutes the item `key` names.
    pub fn unmute(&self, repository: RepositoryName, key: ItemKey) {
        self.to_session(SessionMessage::Mark {
            marked: Marked::Unmuted { repository, key },
            asked: None,
        });
    }

    /// Mute author on `author` in `repository` (#494): their items count as Muted, and the session marks
    /// their open items seen in the background, finding them under the Repository's settings.
    pub fn mute_author(&self, repository: RepositoryName, author: Login, asked: Option<Asked>) {
        let muted = Marked::AuthorMuted {
            repository,
            author,
            at: OffsetDateTime::now_utc(),
        };
        self.to_session(SessionMessage::Mark {
            marked: muted,
            asked,
        });
    }

    /// Unmutes `author` in `repository`.
    pub fn unmute_author(&self, repository: RepositoryName, author: Login) {
        let unmuted = Marked::AuthorUnmuted { repository, author };
        self.to_session(SessionMessage::Mark {
            marked: unmuted,
            asked: None,
        });
    }

    /// Pins Issue `number` of `repository` (#488): it stays on the Workbench until the user unpins it.
    pub fn pin(&self, repository: RepositoryName, number: u32, asked: Option<Asked>) {
        let pinned = Marked::Pinned { repository, number };
        self.to_session(SessionMessage::Mark {
            marked: pinned,
            asked,
        });
    }

    /// Unpins Issue `number` of `repository` (#488).
    pub fn unpin(&self, repository: RepositoryName, number: u32, asked: Option<Asked>) {
        let unpinned = Marked::Unpinned { repository, number };
        self.to_session(SessionMessage::Mark {
            marked: unpinned,
            asked,
        });
    }

    /// Turns "Show muted" on the Inbox of `repository` to `show` (#825), and waits for the session to save
    /// it. A session that has stopped, or has no database, answers that it isn't connected.
    pub fn switch_show_muted(
        &self,
        repository: RepositoryName,
        show: ShowMuted,
    ) -> Result<(), Error> {
        answered(&self.session, |reply| SessionMessage::ShowMuted {
            repository,
            show,
            reply,
        })
    }

    /// Undoes the last successful Archive or Mute in `repository`, waiting for the session (#1071).
    pub fn undo(
        &self,
        repository: RepositoryName,
        expected_id: Option<u32>,
    ) -> Result<UndoOutcome, Error> {
        answered(&self.session, |reply| SessionMessage::Undo {
            repository,
            expected_id,
            reply,
        })
    }

    /// Clears any held undo entry (#1071).
    pub fn clear_undo(&self) {
        self.to_session(SessionMessage::ClearUndo);
    }

    /// The user typed the Inbox search `text` in `repository`: the session asks GitHub for its results ahead
    /// of the sync's next step. The `changed` event follows a saved answer (#465), and the reply tells
    /// the caller of a failure (#1109).
    pub fn search(&self, repository: RepositoryName, text: String) -> Result<(), Error> {
        answered(&self.session, |reply| {
            SessionMessage::Search(InboxSearchAsk {
                repository,
                text,
                reply,
            })
        })
    }

    /// The Inbox shows placeholders `numbers` of `repository`, which the user scrolled to: the session
    /// fetches what they say from GitHub, a batch of `PLACEHOLDER_BATCH` at a time, saves them in the cache,
    /// and the `changed` event follows (#466). A number it handles is asked for once, and one it couldn't
    /// handle comes back for the window to ask again. Placeholders the user never scrolled to cost no
    /// request. A session that has stopped answers that it isn't connected; one with no token answers none.
    pub fn fill_placeholders(
        &self,
        repository: RepositoryName,
        numbers: Vec<u32>,
    ) -> Result<Vec<u32>, Error> {
        answered(&self.session, |reply| SessionMessage::FillPlaceholders {
            repository,
            numbers,
            reply,
        })
    }

    #[cfg(test)]
    pub(crate) fn post_comment(
        &self,
        repository: RepositoryName,
        number: u32,
        body: String,
    ) -> Result<(), Error> {
        self.send_comment(
            (repository, number),
            (
                body,
                UnsentRevision::new(1),
                OffsetDateTime::now_utc(),
                None,
            ),
            None,
        )
    }

    pub(crate) fn send_comment(
        &self,
        item: (RepositoryName, u32),
        (body, revision, sent_at, close): (
            String,
            UnsentRevision,
            OffsetDateTime,
            Option<CloseAction>,
        ),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        self.write_item(
            item,
            (
                WriteAction::Comment {
                    body,
                    revision,
                    close,
                },
                sent_at,
            ),
            checking,
        )
    }

    pub(crate) fn change_thread(
        &self,
        item: (RepositoryName, u32),
        (thread, action, sent_at): (ThreadId, ThreadAction, OffsetDateTime),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        self.write_item(
            item,
            (WriteAction::Thread { thread, action }, sent_at),
            checking,
        )
    }

    pub(crate) fn change_viewed(
        &self,
        item: (RepositoryName, u32),
        (path, action, sent_at): (String, ViewedAction, OffsetDateTime),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        self.write_item(
            item,
            (WriteAction::Viewed { path, action }, sent_at),
            checking,
        )
    }

    pub(crate) fn send_review_thread(
        &self,
        item: (RepositoryName, u32),
        (target, body, revision, mode, sent_at): (
            NewThreadTarget,
            String,
            UnsentRevision,
            SendMode,
            OffsetDateTime,
        ),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        let item_for_mapping = Item {
            repository: item.0.clone(),
            number: item.1,
        };
        let prepared = match review_lines::prepare(
            self.review_lines.as_ref(),
            &self.mirrors,
            &item_for_mapping,
            target.clone(),
        ) {
            Ok(prepared) => {
                #[cfg(test)]
                if let Some(hook) = &self.after_prepare {
                    hook();
                }
                prepared
            }
            Err(refusal) => {
                if refusal.strands() {
                    self.mark_stranded(
                        &UnsentKey::new_thread(item.0.clone(), item.1, target),
                        revision,
                    );
                }
                return Err(refusal.error());
            }
        };
        self.write_item(
            item,
            (
                WriteAction::NewThread {
                    prepared: Box::new(prepared),
                    body,
                    revision,
                    mode,
                },
                sent_at,
            ),
            checking,
        )
    }

    /// Refuses a new review thread whose selected head moved in the Store since `Fetching` prepared it
    /// (#401). A head that moved is a changed refusal (#1331), and the caller strands the Unsent text
    /// at its old anchor (#420) before this answers, as `send_review_thread` strands a mapped refusal.
    #[expect(
        clippy::too_many_arguments,
        reason = "the item, its anchor and mapped target, and the Unsent revision a moved head strands"
    )]
    pub(crate) fn check_review_thread_head(
        &self,
        item: &Item,
        anchor: &NewThreadTarget,
        revision: UnsentRevision,
        target: &NewThreadTarget,
    ) -> Result<(), Error> {
        match review_lines::check_head(self.review_lines.as_ref(), item, target) {
            Ok(()) => Ok(()),
            Err(refusal) => {
                if refusal.strands() {
                    self.mark_stranded(
                        &UnsentKey::new_thread(
                            item.repository.clone(),
                            item.number,
                            anchor.clone(),
                        ),
                        revision,
                    );
                }
                Err(refusal.error())
            }
        }
    }

    /// The line check to save on a new review thread after GitHub accepted it (#401).
    #[expect(
        clippy::too_many_arguments,
        reason = "the returned placement and the handles that check and announce it"
    )]
    pub(crate) fn check_returned_review_thread(
        &self,
        item: &Item,
        target: &NewThreadTarget,
        target_branch: Option<&str>,
        returned_head: &crate::facts::CommitSha,
        placed: &ThreadLine,
        store: &StoreHandle,
        changes: Announced<Change>,
    ) -> ReturnedPlacement {
        review_lines::check_returned(
            self.review_lines.as_ref(),
            &self.mirrors,
            item,
            target,
            target_branch,
            returned_head,
            placed,
            store,
            changes,
        )
    }

    pub(crate) fn send_review_reply(
        &self,
        item: (RepositoryName, u32),
        (thread, body, revision, mode, sent_at): (
            ThreadId,
            String,
            UnsentRevision,
            SendMode,
            OffsetDateTime,
        ),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        self.write_item(
            item,
            (
                WriteAction::Reply {
                    thread,
                    body,
                    revision,
                    mode,
                },
                sent_at,
            ),
            checking,
        )
    }

    /// Submits on PR `item` as `event` with an optional summary `body`: the Pending review `target`
    /// names, or a new Review (#402, #1308). `revision` is the Submit summary's Unsent revision, or
    /// nothing when no summary was sent.
    pub(crate) fn submit_review(
        &self,
        item: (RepositoryName, u32),
        (target, event, body, revision, sent_at): (
            SubmitTarget,
            SubmitEvent,
            Option<String>,
            Option<UnsentRevision>,
            OffsetDateTime,
        ),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        self.write_item(
            item,
            (
                WriteAction::Submit {
                    target,
                    event,
                    body,
                    revision,
                },
                sent_at,
            ),
            checking,
        )
    }

    /// Discards the Pending review `review` the user saw on PR `item` (#416).
    pub(crate) fn discard_review(
        &self,
        item: (RepositoryName, u32),
        (review, sent_at): (NodeId, OffsetDateTime),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        self.write_item(item, (WriteAction::Discard { review }, sent_at), checking)
    }

    pub(crate) fn delete_draft(
        &self,
        item: (RepositoryName, u32),
        (draft, original_body, sent_at): (DraftId, String, OffsetDateTime),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        self.write_item(
            item,
            (
                WriteAction::DeleteDraft {
                    draft,
                    original_body,
                },
                sent_at,
            ),
            checking,
        )
    }

    /// Edits draft comment `draft` on PR `item` (#417).
    pub(crate) fn edit_review_comment(
        &self,
        item: (RepositoryName, u32),
        (draft, original_body, body, revision, sent_at): (
            DraftId,
            String,
            String,
            UnsentRevision,
            OffsetDateTime,
        ),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        self.write_item(
            item,
            (
                WriteAction::EditDraft {
                    draft,
                    original_body,
                    body,
                    revision,
                },
                sent_at,
            ),
            checking,
        )
    }

    /// Edits posted Conversation comment `comment` on item `item` (#1327).
    pub(crate) fn edit_posted_comment(
        &self,
        item: (RepositoryName, u32),
        (comment, original_body, body, revision, sent_at): (
            PostedId,
            String,
            String,
            UnsentRevision,
            OffsetDateTime,
        ),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        self.write_item(
            item,
            (
                WriteAction::EditPosted {
                    comment,
                    original_body,
                    body,
                    revision,
                },
                sent_at,
            ),
            checking,
        )
    }

    /// Edits submitted review comment `comment` on PR `item` (#1327).
    pub(crate) fn edit_submitted_comment(
        &self,
        item: (RepositoryName, u32),
        (comment, original_body, body, revision, sent_at): (
            PostedId,
            String,
            String,
            UnsentRevision,
            OffsetDateTime,
        ),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        self.write_item(
            item,
            (
                WriteAction::EditSubmitted {
                    comment,
                    original_body,
                    body,
                    revision,
                },
                sent_at,
            ),
            checking,
        )
    }

    /// Edits item `item`'s title and body at once (#1328).
    pub(crate) fn edit_item(
        &self,
        item: (RepositoryName, u32),
        (original_title, original_body, title, body, title_revision, body_revision, sent_at): (
            String,
            String,
            String,
            String,
            UnsentRevision,
            UnsentRevision,
            OffsetDateTime,
        ),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        self.write_item(
            item,
            (
                WriteAction::EditItem {
                    original_title,
                    original_body,
                    title,
                    body,
                    title_revision,
                    body_revision,
                },
                sent_at,
            ),
            checking,
        )
    }

    pub(crate) fn write_item(
        &self,
        (repository, number): (RepositoryName, u32),
        (action, sent_at): (WriteAction, OffsetDateTime),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        let (reply, answer) = mpsc::channel();
        self.session
            .send(SessionMessage::Write(WriteAsk {
                item: Item { repository, number },
                action,
                sent_at,
                wait: WriteWait {
                    reply,
                    checking: CheckingWrite(checking),
                },
            }))
            .map_err(|_closed| Error::new(ErrorKind::Offline, NOT_CONNECTED))?;
        // Once the session took the request, a lost reply cannot prove GitHub did not accept the write.
        answer
            .recv()
            .unwrap_or_else(|_| Err(Error::write_outcome_unknown()))
    }

    /// Fetches Issue or PR `number` of `repository`, which the database lacks, and waits for the answer.
    /// The GitHub thread takes it between two sync steps, ahead of the sync's queued work, saves what it
    /// found, and says which kind it was. A session with no token or no database answers
    /// `ItemUnfetched::Offline`, and has already shown why on the status bar. So does one offline or below
    /// the rate limit's floor, at once, without waiting for the request under way.
    pub fn fetch_unstored(&self, repository: RepositoryName, number: u32) -> ItemFetch {
        let answer = self.fetch_unstored_later(Item { repository, number });
        answer.recv().unwrap_or(ItemFetch::Unfetched {
            why: ItemUnfetched::Offline,
        })
    }

    /// Asks the session for `item`, which the database lacks, without waiting: the answer comes on the
    /// receiver. A session that has stopped drops the message with its reply, so the receiver gets none.
    pub(crate) fn fetch_unstored_later(&self, item: Item) -> Receiver<ItemFetch> {
        let (reply, answer) = mpsc::channel();
        self.to_session(SessionMessage::FetchUnstored { item, reply });
        answer
    }

    /// Asks GitHub what adding `name` would load. A session with no token or no database answers with an
    /// error, and has already shown why on the status bar.
    pub fn check(&self, name: RepositoryName) -> Result<RepositoryCheck, Error> {
        answered(&self.session, |reply| SessionMessage::Check { name, reply })
    }

    /// What keeps the per-file patch-ids the Mirror worker read of commits in a Repository, and the commits
    /// it can't read. Each call returns at once, and the window then hears that the PRs whose reviewed
    /// commit or head they are changed. It needs only the database, so a session that can't reach GitHub
    /// keeps them too.
    pub(crate) fn patch_ids_keeper(&self) -> KeepPatchIds {
        let session = self.session.clone();
        Box::new(move |repository, patches| {
            let patched = SessionMessage::Patched(repository.clone(), patches);
            tell(&session, patched);
        })
    }

    /// Has the Mirror worker hand the patch-ids it reads to the session from now on.
    pub(crate) fn hand_patch_ids_to_session(&self) {
        self.mirrors.hand_patches_to(self.patch_ids_keeper());
    }

    /// Clones `repository`'s mirror after the ones already waiting, unless it has one. With no `source`, the
    /// clone waits until the user says where it gets its objects, or a request with one comes.
    pub fn clone_mirror(&self, repository: RepositoryName, source: Option<MirrorSource>) {
        self.mirrors.clone_mirror(repository, source);
    }

    /// The user wants `repository`'s mirror: its clone goes before the ones waiting, after the one under way.
    pub fn clone_mirror_next(&self, repository: RepositoryName, source: Option<MirrorSource>) {
        self.mirrors.clone_mirror_next(repository, source);
    }

    /// Says whether the clone in `folder` can lend its objects to `repository`'s mirror. It runs git commands
    /// that only read the clone, and waits for them.
    pub fn check_clone(
        &self,
        folder: &Path,
        repository: &RepositoryName,
    ) -> Result<(), CloneRefusal> {
        self.mirrors.check_clone(folder, repository)
    }

    /// Whether `repository`'s clone waits for the user to say where its mirror gets its objects.
    #[must_use]
    pub fn mirror_asks(&self, repository: &RepositoryName) -> bool {
        self.mirrors.asks(repository)
    }

    /// The Mirror worker looks at git and the disk again, and tries each clone that waits for them or failed.
    pub fn check_mirrors_again(&self) {
        self.mirrors.check_again();
    }

    /// The user opened PR `number`, whose head the Mirror holds as `head` says. Its ref stays until the next
    /// launch. A missing head goes ahead of the heads the rules want, and an unknown one does too once a
    /// sync step saves it.
    pub fn pull_request_opened(&self, repository: RepositoryName, number: u32, head: HeadInMirror) {
        match head {
            HeadInMirror::Unknown => self.mirrors.await_head(repository, number),
            HeadInMirror::Missing(head) => self.mirrors.fetch_first(repository, head),
            HeadInMirror::Held => self.mirrors.opened(repository, number),
        }
    }

    /// A screen waits for `repository`'s Mirror: its clone goes on, or takes its turn after the ones waiting.
    /// A clone under way, waiting or failed stays as it is.
    pub fn clone_shown(&self, repository: RepositoryName) -> Queued {
        self.mirrors.clone_mirror(repository, None);
        Queued(())
    }

    /// A screen waits for the head of PR `number`, which Tsugiki doesn't know: the session reads the PR's
    /// Conversation, which names it, or this shares a read of it already waiting or under way. The Mirror
    /// worker keeps the PR's ref, and fetches the head first once the session saves it.
    pub fn find_head(&self, repository: RepositoryName, number: u32) -> Queued {
        self.mirrors.await_head(repository.clone(), number);
        self.fetch_pull_request(repository, number);
        Queued(())
    }

    /// A screen waits for `head`, of a PR the user opened, which `repository`'s Mirror lacks. It goes ahead
    /// of the heads the rules want, and the PR's ref stays until the next launch.
    pub fn fetch_head(&self, repository: RepositoryName, head: PrHead) -> Queued {
        self.mirrors.fetch_first(repository, head);
        Queued(())
    }

    /// The window accepted the diff between the ends in `at`, so `repository`'s **Lookup checkout** moves
    /// there, ahead of the Mirror worker's other work. A newer move replaces one still waiting.
    pub fn look_up(&self, repository: RepositoryName, at: LookupAt) {
        self.mirrors.look_up(repository, at);
    }

    /// What the rules want of `repository`'s Mirror now, which replaces what they wanted before.
    pub(crate) fn want(&self, repository: &RepositoryName, want: MirrorWant) {
        let MirrorWant {
            heads,
            reviewed,
            patches,
        } = want;
        self.mirrors.fetch_heads(repository.clone(), heads);
        if let Some(reviewed) = reviewed {
            self.mirrors.keep_reviewed(repository.clone(), reviewed);
        }
        self.mirrors.read_patch_ids(repository.clone(), patches);
    }

    /// A sync step saved `heads` of `repository`'s PRs, so the head of a PR the user opened before its
    /// head was known goes first.
    pub(crate) fn heads_saved(&self, repository: &RepositoryName, heads: Vec<PrHead>) {
        self.mirrors.heads_saved(repository.clone(), heads);
    }

    fn to_session(&self, message: SessionMessage) {
        tell(&self.session, message);
    }
}

/// Sends the session `message`.
fn tell(session: &Sender<SessionMessage>, message: SessionMessage) {
    #[expect(
        clippy::let_underscore_must_use,
        reason = "this fails only once the session has stopped, or has shown on the status bar why it can't \
                  ask GitHub, and then nothing is left to hear the message"
    )]
    let _ = session.send(message);
}

#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod tests;
