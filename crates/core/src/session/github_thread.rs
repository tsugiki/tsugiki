//! The GitHub thread: the one owner of GitHub access. It holds the token, the client, GitHub's clock, the
//! hour's points and the rate limit's gate, and sends one request at a time (ADR 0015). It runs the syncs,
//! the reads of what's on screen and the user's demands on GitHub, which the session passes it, and writes
//! the status, the sync's activity, the hour's points and the last syncs. The session reads the status, the
//! gate's hold and the user's refreshes done as copies, so it answers at once what needs no request while a
//! request is out.

use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use time::OffsetDateTime;

use crate::error::{Error, ErrorKind};
use crate::facts::CommitSha;
use crate::facts::issue_content::IssueContent;
use crate::facts::pull_request_content::{
    AcceptedReviewWrite, NewThreadTarget, PullRequestContent, ReviewId, ReviewRef, SendMode,
    Submission, ThreadAction, ThreadId, ThreadState, Viewed, ViewedAction,
};
use crate::facts::pull_requests::{
    LatestReview, MergeObservation, NodeId, ReviewState, SubmitEvent, SubmitTarget,
};
use crate::facts::unsent::{
    CloseAction, DraftId, PendingClosePhase, PendingCommentCheck, PendingCommentClose,
    PendingWriteTarget, PostedId, UnsentKey, UnsentPlace, UnsentRevision,
};
use crate::fetching::{
    DisplayedSurface, Fetched, Fetching, Headless, InboxSearchAsk, Item, ItemFetch, ItemUnfetched,
    NoHead, PLACEHOLDER_BATCH, ScreenMove, WriteAction, WriteAsk, WriteWait,
};
use crate::filters::FilterQuery;
use crate::github::close::{Close, CloseFacts};
use crate::github::in_flight::{self, AnnounceInFlight, Asking};
use crate::github::issue_content::CommentMatch;
use crate::github::item::Numbered;
use crate::github::pull_request_content::{
    ChecksRead, ReadBackReviewComment, ReviewReplyMatch, ReviewThreadMatch, ViewedRead, ViewedStep,
    ViewedWalk, normalized_markdown,
};
use crate::github::{GitHub, GitHubAccess};
use crate::latest::{self, LatestReader, LatestWriter};
use crate::login::Login;
use crate::repository::RepositoryName;
use crate::repository_settings::RepositoryCheck;
use crate::settings::SettingsView;
use crate::status::{
    Account, Change, FailedRead, ItemUnread, LastSync, ReadFailure, RefreshSchedule, RefreshState,
    Status, StatusBoard,
};
use crate::store::{CloseRowUpdate, ConversationSaved, HeadKept, Snapshot, Store, StoreReader};
use crate::sync::{OpenRefresh, Progress, Syncs};
use crate::token::TokenReads;

use super::on_screen::OnScreen;
use super::read_only::{ThreadParts, WriteJudge};
use super::{Intervals, stopped_checking, unstored, write};

/// What the GitHub thread is asked. The session passes it each demand on GitHub, and the Mirror worker asks
/// it a Repository's size. It takes each between two sync steps, so the user's demands go ahead of the sync's
/// tiers.
pub(super) enum GitHubMessage {
    Stop,
    /// The session's thread stopped for good, for this reason, so the GitHub thread says Tsugiki asks GitHub
    /// nothing more, and stops too (#1070).
    Stopped(Error),
    /// Add repository's check.
    Check {
        name: RepositoryName,
        reply: Sender<Result<RepositoryCheck, Error>>,
    },
    /// The user opened this Repository, whose settings the syncs read from the settings owner's view.
    Sync {
        repository: RepositoryName,
    },
    /// The user asked to refresh the open Repository now.
    Refresh,
    Write(WriteAsk, StoreReader),
    /// The user saved the Filter that searches `query` in `repository`, whose first whole search runs ahead
    /// of the sync's next step (#471).
    FilterSearch {
        repository: RepositoryName,
        query: FilterQuery,
    },
    /// A read of what an item says. A demand that comes while the same read waits or runs shares its outcome.
    Fetch(Fetched),
    /// What the user did with an item on screen, or with the window.
    Screen(ScreenMove),
    /// Open PR numbers displayed on a screen of `repository` (#1213).
    DisplayedPullRequests {
        repository: RepositoryName,
        surface: DisplayedSurface,
        numbers: Vec<u32>,
    },
    /// A fetch of an Issue or a PR the database lacks, which answers what it found (#981).
    FetchUnstored {
        item: Item,
        reply: Sender<ItemFetch>,
    },
    /// The user typed `text` in the Inbox's search box, which GitHub answers (#465).
    Search(InboxSearchAsk),
    /// The Inbox shows placeholders `numbers`, which the user scrolled to, so GitHub answers what they say
    /// (#466). The reply names the numbers the thread handled, so the window can ask for the rest.
    FillPlaceholders {
        repository: RepositoryName,
        numbers: Vec<u32>,
        reply: Sender<Result<Vec<u32>, Error>>,
    },
    /// The size of a Repository on GitHub, which the Mirror worker asks before a clone.
    Size {
        repository: RepositoryName,
        reply: Sender<Result<u64, Error>>,
    },
    /// The store couldn't keep what the session saved, which the status bar says.
    Problem(Error),
}

/// What brings on a read of the token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TokenRead {
    /// The GitHub thread starts.
    Start,
    /// The status check's interval passed since a read that found none.
    Due,
    /// The user clicked Refresh after a read that found none.
    Clicked,
}

/// GitHub access with no token yet, which reads the token again when asked, what hears of each read while
/// it is out, until the client takes it, the queue whose clicks a read covers, and the reads so far, so
/// the log says once why each minute's read finds none.
pub(super) struct Unconnected<'a> {
    access: GitHubAccess,
    announce: RefCell<AnnounceInFlight>,
    refreshes: &'a Refreshes,
    reads: TokenReads,
}

/// Connects at the thread's start, as [`Unconnected::connect`] says.
#[must_use = "without the client, nothing asks GitHub"]
pub(super) fn connect<'a>(
    board: &mut StatusBoard,
    store: &Store,
    access: GitHubAccess,
    refreshes: &'a Refreshes,
) -> Result<GitHub, Unconnected<'a>> {
    let announce = board.in_flight().unwrap_or_else(|| Box::new(|_| {}));
    let unconnected = Unconnected {
        access,
        announce: RefCell::new(announce),
        refreshes,
        reads: TokenReads::default(),
    };
    unconnected.connect(board, store, TokenRead::Start)
}

impl Unconnected<'_> {
    /// Reads the token (from gh only when `GH_TOKEN` is unset), asks GitHub who it belongs to, and shows the
    /// result on `board`. Returns the client when there is a token, even offline, since GitHub may come
    /// back, and else itself, to read again later, with the problem on `board`. At the start and on a click,
    /// the status bar says "Connecting…" meanwhile, with who was signed in last time. A read that finds no
    /// token covers each click that came while it was out.
    fn connect(
        mut self,
        board: &mut StatusBoard,
        store: &Store,
        read: TokenRead,
    ) -> Result<GitHub, Self> {
        let refreshes = self.refreshes;
        match read {
            TokenRead::Start | TokenRead::Clicked => board.account(connecting(store)),
            // The status bar keeps saying why there is no token, so it doesn't change each minute.
            TokenRead::Due => {}
        }
        let from = self.access.token_from;
        let reads = &mut self.reads;
        let token = in_flight::announced(&self.announce, Asking::Token, || reads.read(from));
        // Before the board hears the answer, so a click once the status bar says it asks again (#987). A
        // click that came while a read that found a token was out asks GitHub, as it would have before.
        if token.is_err() {
            refreshes.clicks_covered();
        }
        if read == TokenRead::Clicked {
            refreshes.refresh_done();
        }
        match token {
            Ok(token) => {
                let mut github = GitHub::new(self.access.transport, token);
                github.announce_in_flight(self.announce.into_inner());
                refresh(board, store, &github);
                Ok(github)
            }
            // A finished read, so it takes away the problem beside the account, as a status check does.
            Err(problem) => {
                board.set(Status::from(Account::NoToken {
                    message: problem.message,
                }));
                Err(self)
            }
        }
    }
}

/// What the account says while Tsugiki connects: who was signed in last time, if the store says. The last
/// login only fills the status bar for a moment, so a failed read doesn't stop Tsugiki connecting. `refresh`
/// uses the store next, and shows the problem if the store is still failing.
fn connecting(store: &Store) -> Account {
    match store.last_login() {
        Ok(Some(last_login)) => Account::ConnectingAs { last_login },
        Ok(None) | Err(_) => Account::Connecting,
    }
}

/// The news for the window that a read of what `item` says failed, and `why`.
fn failed(item: &Item, why: ReadFailure) -> FailedRead {
    FailedRead {
        repository: item.repository.clone(),
        number: item.number,
        why,
    }
}

/// When to ask GitHub again, the queue the GitHub thread takes its messages from, and how many of the user's
/// refreshes it has done, which the session reads as a copy.
pub(super) struct Refreshes {
    pub(super) intervals: Intervals,
    pub(super) incoming: Receiver<GitHubMessage>,
    /// The messages taken off `incoming` while merging demands, which go first, in the order they came.
    pub(super) backlog: RefCell<VecDeque<GitHubMessage>>,
    /// The handle the thread hands the rules' wants to the Mirror worker through.
    pub(super) fetching: Fetching,
    /// The PRs whose Conversation named no head or failed to read, which `fetching` shares.
    pub(super) headless: Headless,
    /// The Issues and PRs on screen, each read again after its last read.
    pub(super) on_screen: RefCell<OnScreen>,
    /// The settings owner's view, which the syncs read each Repository's settings from.
    pub(super) settings: LatestReader<SettingsView>,
    /// The Inbox placeholders the thread has answered since launch, by Repository: each waits for no request
    /// again, whether GitHub had an item for it or not (#466).
    pub(super) filled: RefCell<HashSet<(RepositoryName, u32)>>,
    /// How many of the user's refreshes it has done, and the copy the session counts those it passed on
    /// against.
    #[expect(
        clippy::struct_field_names,
        reason = "`refreshes_done` counts the refreshes done, beside the copy the session reads them from"
    )]
    pub(super) refreshes_done: Cell<u64>,
    pub(super) done_copy: RefCell<LatestWriter<u64>>,
    /// Each PR whose first page of Viewed files named more pages, which the thread reads one page a turn
    /// (#582).
    pub(super) pending_viewed: RefCell<VecDeque<ViewedJob>>,
}

/// A stop already waiting in `Refreshes`' backlog: the plain `Stop`, or the thread's own `Stopped` with
/// the problem that stopped it.
enum PendingStop {
    Stop,
    Stopped(Error),
}

/// A PR whose Viewed files are still being read, with the walk that reads its next page.
#[derive(Debug)]
pub(super) struct ViewedJob {
    item: Item,
    walk: ViewedWalk,
}

/// The current automatic Workbench refresh window for the open Repository, sharing the monotonic deadline
/// the scheduler sleeps on with the status bar (#1214).
#[derive(Debug, Clone, Copy)]
pub(super) struct RefreshWindow {
    pub(super) started: Instant,
    pub(super) due: Instant,
}

impl RefreshWindow {
    pub(super) fn starting_at(now: Instant, interval: Duration) -> Self {
        Self {
            started: now,
            due: now + interval,
        }
    }

    pub(super) fn starting_now(interval: Duration) -> Self {
        Self::starting_at(Instant::now(), interval)
    }
}

/// When the next of each kind of question is due.
#[derive(Debug, Clone, Copy)]
pub(super) struct Due {
    pub(super) status: Instant,
    pub(super) repository: RefreshWindow,
}

impl Due {
    pub(super) fn starting_at(now: Instant, intervals: Intervals) -> Self {
        Self {
            status: now + intervals.status,
            repository: RefreshWindow::starting_at(now, intervals.repository),
        }
    }
}

/// The GitHub thread's next move.
///
/// `Write` stays first: rustc gives the first variant whose arm doesn't return a counter expression
/// derived by subtracting the other arms, and a panic in a test that unwinds through `run_watch` makes
/// that subtraction negative. `Write` runs in enough tests to stay positive; `Refresh` did not.
#[derive(Debug)]
pub(super) enum Turn {
    Write(WriteAsk, StoreReader),
    /// Time to ask who is signed in.
    Refresh,
    /// Time to refresh the open Repository.
    RefreshRepository,
    /// The user asked to refresh the open Repository.
    RefreshNow,
    /// The window opened this Repository, so it needs to know when its last sync was.
    Opened(RepositoryName),
    /// An Issue or a PR on screen needs its conversation read from GitHub.
    Fetch(Fetched),
    /// A PR's Viewed snapshot named more pages, and the thread reads its next page (#582).
    ViewedPage(ViewedJob),
    /// The user asked for an Issue or a PR the database lacks, and waits for what the fetch found.
    FetchUnstored(Item, Sender<ItemFetch>),
    /// The user typed a search in the Inbox's box, which GitHub answers (#465).
    Search(InboxSearchAsk),
    /// The Inbox shows placeholders `numbers`, which the user scrolled to, so GitHub answers what they say
    /// (#466). The reply names the numbers the thread handled, so the window can ask for the rest.
    FillPlaceholders {
        repository: RepositoryName,
        numbers: Vec<u32>,
        reply: Sender<Result<Vec<u32>, Error>>,
    },
    /// The session couldn't keep what it saved.
    Problem(Error),
    /// Time to see whether the hour's points have reset, so the window stops showing the old hour's count.
    CheckHour,
    /// Add repository's check or the Mirror worker's size check went to GitHub, so the window hears the
    /// hour's points it cost, and the time they come back if the rate limit refused it. The turn sets no
    /// timer back, so a check puts off nothing.
    Asked,
    SyncStep,
    Stop,
    /// The session's thread stopped for good, for this reason, so the thread stops too.
    Stopped(Error),
}

impl Refreshes {
    /// The thread's state, and the copy of how many of the user's refreshes it has done, which the session
    /// reads.
    pub(super) fn new(
        intervals: Intervals,
        incoming: Receiver<GitHubMessage>,
        fetching: Fetching,
        settings: LatestReader<SettingsView>,
    ) -> (Self, LatestReader<u64>) {
        let (done_copy, copy) = latest::channel(0);
        let refreshes = Self {
            intervals,
            incoming,
            backlog: RefCell::new(VecDeque::new()),
            headless: fetching.headless(),
            fetching,
            on_screen: RefCell::new(OnScreen::new(intervals.on_screen)),
            settings,
            filled: RefCell::new(HashSet::new()),
            refreshes_done: Cell::new(0),
            done_copy: RefCell::new(done_copy),
            pending_viewed: RefCell::new(VecDeque::new()),
        };
        (refreshes, copy)
    }

    /// Queues `walk`, the next pages of PR `item`'s Viewed snapshot, replacing any walk of the same PR that
    /// an earlier read left.
    fn queue_viewed(&self, item: Item, walk: ViewedWalk) {
        let mut pending = self.pending_viewed.borrow_mut();
        pending.retain(|job| !job.item.is(&item));
        pending.push_back(ViewedJob { item, walk });
    }

    /// Drops any pending walk of PR `item`, which a complete or newer read replaced.
    fn forget_viewed(&self, item: &Item) {
        self.pending_viewed
            .borrow_mut()
            .retain(|job| !job.item.is(item));
    }

    /// Whether the Inbox's placeholder `number` of `repository` has already been answered, so no request is
    /// needed for it again (#466).
    fn was_filled(&self, repository: &RepositoryName, number: u32) -> bool {
        (self.filled.borrow()).contains(&(repository.clone(), number))
    }

    /// Keeps that the Inbox's placeholders `numbers` of `repository` have been answered (#466), so scrolling
    /// back over them asks GitHub nothing.
    fn mark_filled(&self, repository: &RepositoryName, numbers: &[u32]) {
        let mut filled = self.filled.borrow_mut();
        for number in numbers {
            let _ = filled.insert((repository.clone(), *number));
        }
    }

    /// The Repositories the settings list, in their order.
    fn listed(&self) -> Vec<RepositoryName> {
        self.settings.read(|view| {
            let repositories = &view.loaded.settings.repositories;
            repositories
                .iter()
                .map(|repository| repository.name.clone())
                .collect()
        })
    }

    /// A refresh the user asked for is done, so the session passes the next one on.
    fn refresh_done(&self) {
        let done = self.refreshes_done.get() + 1;
        self.refreshes_done.set(done);
        self.done_copy.borrow_mut().set(&done);
    }

    /// Returns whether a stop has already arrived so recovery loops exit without starting more network work
    /// (#397). Leaves other queued messages in order.
    fn pending_stop(&self) -> Option<PendingStop> {
        let mut backlog = self.backlog.borrow_mut();
        backlog.extend(self.incoming.try_iter());
        let index = backlog.iter().position(|message| {
            matches!(message, GitHubMessage::Stop | GitHubMessage::Stopped(_))
        })?;
        let message = backlog.remove(index)?;
        if let GitHubMessage::Stopped(problem) = message {
            Some(PendingStop::Stopped(problem))
        } else {
            Some(PendingStop::Stop)
        }
    }

    /// The next message, from the backlog first, waiting up to `wait` for one.
    pub(super) fn next_message(&self, wait: Duration) -> Result<GitHubMessage, RecvTimeoutError> {
        let first = self.backlog.borrow_mut().pop_front();
        first.map_or_else(|| self.incoming.recv_timeout(wait), Ok)
    }

    /// Pulls the oldest waiting write ahead of reads and sync work. At a wake, include the message
    /// that woke the thread and any others already waiting, while keeping their order within each class.
    fn next_turn_message(&self, wait: Duration) -> Result<GitHubMessage, RecvTimeoutError> {
        let mut backlog = self.backlog.borrow_mut();
        if backlog.is_empty() {
            backlog.push_back(self.incoming.recv_timeout(wait)?);
        }
        backlog.extend(self.incoming.try_iter());
        let first = backlog
            .iter()
            .take_while(|message| {
                !matches!(message, GitHubMessage::Stop | GitHubMessage::Stopped(_))
            })
            .position(|message| matches!(message, GitHubMessage::Write(..)));
        first
            .and_then(|index| backlog.remove(index))
            .or_else(|| backlog.pop_front())
            .ok_or(RecvTimeoutError::Disconnected)
    }

    /// The read `fetched` ended, so each demand for the same read that came while it waited or ran shares
    /// its outcome and leaves the queue. A demand that comes after this starts a read of its own.
    pub(super) fn merge(&self, fetched: &Fetched) {
        let mut backlog = self.backlog.borrow_mut();
        backlog.extend(self.incoming.try_iter());
        backlog
            .retain(|message| !matches!(message, GitHubMessage::Fetch(other) if other.is(fetched)));
    }

    /// Whether a search for `repository` that isn't `text` waits to run, so the answer to `text` is out of
    /// date and changes nothing (#465).
    pub(super) fn newer_search(&self, repository: &RepositoryName, text: &str) -> bool {
        let mut backlog = self.backlog.borrow_mut();
        backlog.extend(self.incoming.try_iter());
        backlog.iter().any(|message| {
            let GitHubMessage::Search(asked) = message else {
                return false;
            };
            asked.repository.is_same(repository) && asked.text != text
        })
    }

    /// Tells the window that the read of `fetched` failed for `why`. For a PR, it first tells the Files tab,
    /// which asks again once the window hears and finds why, and ends the Mirror worker's await of the head,
    /// which no read answers until the next.
    pub(super) fn read_failed(&self, board: &mut StatusBoard, fetched: &Fetched, why: ItemUnread) {
        let item = fetched.item();
        if let Fetched::PullRequest(_) = fetched {
            self.headless.note(item, NoHead::Unread(why));
            (self.fetching).no_head(item.repository.clone(), item.number);
        }
        board.failed_read(&failed(item, why.into()));
    }

    /// A read of the token found none, so each click that came while it was out is done with it, as a read
    /// at once would only find none again, or wait on `gh` as long. The session passes a click on while none
    /// it passed is left, so one can come during a read at the start or the status check's.
    fn clicks_covered(&self) {
        let mut backlog = self.backlog.borrow_mut();
        backlog.extend(self.incoming.try_iter());
        backlog.retain(|message| {
            let click = matches!(message, GitHubMessage::Refresh);
            if click {
                self.refresh_done();
            }
            !click
        });
    }

    /// Waits for the next read of the token, after one that found none: once the status check's interval
    /// has passed, or at once on the user's click. Meanwhile a check dropped here tells the one asking that
    /// GitHub can't be asked, and a read says why. The Repositories the window opens wait in `syncs` for a
    /// token, and the items on screen in `on_screen`, as the status bar shows each one's last sync. The
    /// session saves the marks and the rest that needs no GitHub, as it does with a token. Nothing, once the
    /// session stops the thread.
    pub(super) fn wait_for_token(
        &self,
        board: &mut StatusBoard,
        store: &Store,
        syncs: &mut Syncs,
    ) -> Option<TokenRead> {
        let due = Instant::now() + self.intervals.status;
        loop {
            match self.next_message(due.saturating_duration_since(Instant::now())) {
                Ok(GitHubMessage::Stop) | Err(RecvTimeoutError::Disconnected) => return None,
                Ok(GitHubMessage::Stopped(problem)) => {
                    board.stopped(problem);
                    return None;
                }
                Err(RecvTimeoutError::Timeout) => return Some(TokenRead::Due),
                Ok(GitHubMessage::Refresh) => return Some(TokenRead::Clicked),
                Ok(GitHubMessage::Fetch(fetched)) => {
                    self.read_failed(board, &fetched, ItemUnread::NoToken);
                }
                // The account goes on saying there is no token, with Try again (#1062).
                Ok(GitHubMessage::Problem(problem)) => board.problem(problem),
                Ok(GitHubMessage::Sync { repository }) => {
                    syncs.add(repository.clone());
                    show_last_sync(board, store, repository);
                }
                Ok(GitHubMessage::FilterSearch { repository, query }) => {
                    syncs.search_filter(&repository, query);
                }
                Ok(GitHubMessage::Screen(moved)) => {
                    record_screen_move(syncs, &moved);
                    self.on_screen.borrow_mut().moved(moved, Instant::now());
                }
                Ok(GitHubMessage::DisplayedPullRequests {
                    repository,
                    surface,
                    numbers,
                }) => record_displayed(syncs, &repository, surface, numbers),
                // Each dropped reply answers its caller that GitHub can't be asked.
                Ok(
                    GitHubMessage::Check { .. }
                    | GitHubMessage::FetchUnstored { .. }
                    | GitHubMessage::Size { .. },
                ) => {}
                Ok(GitHubMessage::Write(ask, _)) => answer(
                    &ask.wait.reply,
                    Err(Error::new(ErrorKind::NoToken, no_token_write(&ask.action))),
                ),
                Ok(GitHubMessage::Search(ask)) => answer(
                    &ask.reply,
                    Err(Error::new(
                        ErrorKind::NoToken,
                        "Tsugiki needs a GitHub token to search the Inbox.",
                    )),
                ),
                // A fill while there is no token asks nothing, and the window may ask again once there is.
                Ok(GitHubMessage::FillPlaceholders { reply, .. }) => {
                    #[expect(
                        clippy::let_underscore_must_use,
                        reason = "this fails only if the caller has gone, and nobody then asks for the rest"
                    )]
                    let _ = reply.send(Ok(Vec::new()));
                }
            }
        }
    }

    /// Waits for the next refresh or the next step of a sync, answering what's asked meanwhile, so a step
    /// doesn't keep anyone waiting for longer than one request.
    pub(super) fn next_turn(&self, github: &GitHub, syncs: &mut Syncs, due: Due) -> Turn {
        let next_refresh = due.status.min(due.repository.due);
        loop {
            let hour_check = hour_check(github);
            let reread = self.on_screen.borrow().wake();
            let viewed = (!self.pending_viewed.borrow().is_empty()).then(Instant::now);
            let wake = [syncs.ready_at(), hour_check, reread, viewed]
                .into_iter()
                .flatten()
                .fold(next_refresh, Ord::min);
            match self.next_turn_message(wake.saturating_duration_since(Instant::now())) {
                Ok(GitHubMessage::Sync { repository }) => {
                    syncs.add(repository.clone());
                    return Turn::Opened(repository);
                }
                Ok(GitHubMessage::Refresh) => return Turn::RefreshNow,
                Ok(GitHubMessage::Write(ask, reader)) => return Turn::Write(ask, reader),
                Ok(GitHubMessage::Fetch(fetched)) => return Turn::Fetch(fetched),
                Ok(GitHubMessage::FetchUnstored { item, reply }) => {
                    return Turn::FetchUnstored(item, reply);
                }
                Ok(GitHubMessage::Search(ask)) => return Turn::Search(ask),
                Ok(GitHubMessage::FillPlaceholders {
                    repository,
                    numbers,
                    reply,
                }) => {
                    return Turn::FillPlaceholders {
                        repository,
                        numbers,
                        reply,
                    };
                }
                Ok(GitHubMessage::FilterSearch { repository, query }) => {
                    syncs.search_filter(&repository, query);
                }
                Ok(GitHubMessage::Problem(problem)) => return Turn::Problem(problem),
                Ok(GitHubMessage::Screen(moved)) => {
                    record_screen_move(syncs, &moved);
                    self.on_screen.borrow_mut().moved(moved, Instant::now());
                }
                Ok(GitHubMessage::DisplayedPullRequests {
                    repository,
                    surface,
                    numbers,
                }) => record_displayed(syncs, &repository, surface, numbers),
                Ok(GitHubMessage::Check { name, reply }) => {
                    answer(&reply, check_repository(github, &name));
                    return Turn::Asked;
                }
                Ok(GitHubMessage::Size { repository, reply }) => {
                    answer(&reply, repository_size(github, &repository));
                    return Turn::Asked;
                }
                Ok(GitHubMessage::Stop) | Err(RecvTimeoutError::Disconnected) => {
                    return Turn::Stop;
                }
                Ok(GitHubMessage::Stopped(problem)) => return Turn::Stopped(problem),
                Err(RecvTimeoutError::Timeout) => return self.timed_turn(due, hour_check),
            }
        }
    }

    /// The turn whose time came: asking who is signed in first, as only that brings the thread back online,
    /// then reading again an item on screen whose minute came round, refreshing the open Repository,
    /// checking the hour's points, and else the next sync step.
    fn timed_turn(&self, due: Due, hour_check: Option<Instant>) -> Turn {
        let now = Instant::now();
        if now >= due.status {
            return Turn::Refresh;
        }
        let reread = self.on_screen.borrow().due(now);
        if let Some(read) = reread {
            // Whether the PR has a head waits for this read, as it does for a demand's.
            if let Fetched::PullRequest(item) = &read {
                self.headless.forget(item);
            }
            return Turn::Fetch(read);
        }
        if let Some(job) = self.pending_viewed.borrow_mut().pop_front() {
            return Turn::ViewedPage(job);
        }
        if now >= due.repository.due {
            return Turn::RefreshRepository;
        }
        if hour_check.is_some_and(|at| now >= at) {
            return Turn::CheckHour;
        }
        Turn::SyncStep
    }
}

/// The refusal a write meets while there is no token, naming what it wanted to do.
fn no_token_write(action: &WriteAction) -> &'static str {
    match action {
        WriteAction::Comment { .. } => "Tsugiki needs a GitHub token to send a comment.",
        WriteAction::Close(_) => "Tsugiki needs a GitHub token to close an item.",
        WriteAction::Thread { .. } => "Tsugiki needs a GitHub token to change a review thread.",
        WriteAction::Viewed { .. } => {
            "Tsugiki needs a GitHub token to change a file's Viewed mark."
        }
        WriteAction::NewThread { .. } | WriteAction::Reply { .. } => {
            "Tsugiki needs a GitHub token to send a review comment."
        }
        WriteAction::Submit { .. } => "Tsugiki needs a GitHub token to submit a review.",
        WriteAction::Discard { .. } => "Tsugiki needs a GitHub token to discard a pending review.",
        WriteAction::DeleteDraft { .. } => "Tsugiki needs a GitHub token to delete a draft.",
        WriteAction::EditDraft { .. } => "Tsugiki needs a GitHub token to edit a draft comment.",
        WriteAction::EditPosted { .. } | WriteAction::EditSubmitted { .. } => {
            "Tsugiki needs a GitHub token to edit a comment."
        }
        WriteAction::EditItem { .. } => {
            "Tsugiki needs a GitHub token to edit an item's title or description."
        }
    }
}

/// Whether the window may ask `github` about `name`'s Repository now, and the check's answer.
fn check_repository(github: &GitHub, name: &RepositoryName) -> Result<RepositoryCheck, Error> {
    let today = github.clock().now().date();
    let asked = Asking::Check {
        repository: name.clone(),
    };
    github
        .asking(asked, || github.check_repository(name, today))
        .map(RepositoryCheck::new)
}

/// The size `github` reports for `repository`, asked as a `Size` demand.
fn repository_size(github: &GitHub, repository: &RepositoryName) -> Result<u64, Error> {
    let asked = Asking::Size {
        repository: repository.clone(),
    };
    github.asking(asked, || github.repository_size(repository))
}

/// Sends a check's answer to the one who asked.
fn answer<T>(reply: &Sender<Result<T, Error>>, answered: Result<T, Error>) {
    #[expect(
        clippy::let_underscore_must_use,
        reason = "this fails only if the caller has gone, and it waits for this answer"
    )]
    let _ = reply.send(answered);
}

/// The longest the thread waits before it reads GitHub's clock again while the window shows the hour's
/// points. A Mac's `Instant` stops while it sleeps and the wall clock doesn't, so a wait for the reset alone
/// could leave the old hour's count up long after it.
pub(super) const HOUR_CHECK: Duration = Duration::from_secs(60);

/// The instant to see whether the hour's points have reset by GitHub's clock, while the window shows them,
/// or whether the rate limit's gate has opened, while it holds: at the reset or the gate's opening, or
/// [`HOUR_CHECK`] from now if that's sooner. The hour's count then ends, and the next hour's waits for
/// GitHub's next answer. The window hears that the gate opened.
pub(super) fn hour_check(github: &GitHub) -> Option<Instant> {
    let gate_left = github
        .points_back()
        .map(|at| Duration::try_from(at - OffsetDateTime::now_utc()).unwrap_or(Duration::ZERO));
    let left = github.hour_left().into_iter().chain(gate_left).min()?;
    Some(Instant::now() + left.min(HOUR_CHECK))
}

/// Runs the GitHub thread until the session stops it. Nothing else would show a panic in here: the last
/// status would stay up and look current, so this replaces it with a problem, and the account says Tsugiki
/// asks GitHub nothing more (#1070).
pub(super) fn run_thread(
    mut board: StatusBoard,
    (store, reader): (&Store, &StoreReader),
    access: GitHubAccess,
    refreshes: &Refreshes,
) {
    let ran = catch_unwind(AssertUnwindSafe(|| {
        watch(&mut board, (store, reader), access, refreshes);
    }));
    if ran.is_err() {
        board.stopped(stopped_checking());
    }
}

/// The client and syncs of a GitHub thread whose token is ready.
struct Connected {
    github: GitHub,
    syncs: Syncs,
}

/// Connects, and while a read of the token finds none, answers what the thread is asked that GitHub can't
/// be asked, and reads the token again at the status check's interval and on the user's click. Gives the
/// client and the syncs of the Repositories the window opened meanwhile, or nothing once the session stops
/// the thread.
fn until_connected(
    board: &mut StatusBoard,
    store: &Store,
    access: GitHubAccess,
    refreshes: &Refreshes,
) -> Option<Connected> {
    let mut syncs = Syncs::new(refreshes.settings.clone());
    let mut connected = connect(board, store, access, refreshes);
    loop {
        match connected {
            Ok(github) => return Some(Connected { github, syncs }),
            Err(unconnected) => {
                let read = refreshes.wait_for_token(board, store, &mut syncs)?;
                // The window still says each item on screen needs a token, so it reads them now.
                connected = unconnected.connect(board, store, read).inspect(|_| {
                    refreshes.on_screen.borrow_mut().all_due(Instant::now());
                });
            }
        }
    }
}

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

struct PendingWrite {
    item: Item,
    sent_at: OffsetDateTime,
    /// Present for a send started in this run; absent for a persisted check recovered after restart (#394).
    wait: Option<WriteWait>,
    read_back: ReadBack,
}

enum ReadBack {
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
    Close {
        subject: NodeId,
        close: Close,
        /// Present when this close belongs to a Comment and close flow (#397).
        comment_close: Option<CloseAction>,
    },
    /// A review thread whose resolve or unresolve may have reached GitHub (#399). A read-back that does
    /// not find the desired resolution finds the original one, since a thread is either resolved or open.
    Thread {
        thread: ThreadId,
        action: ThreadAction,
        /// Whether the write has already been sent a second time after a read-back confirmed the original
        /// state.
        retried: bool,
    },
    /// A file's Viewed mark whose change may have reached GitHub (#583).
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
    /// matches that exact review's state; the mutation goes out once.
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

struct PendingFollowUpClose {
    item: Item,
    action: CloseAction,
    sent_at: OffsetDateTime,
}

/// The parts, `WriteContext`, and store reader every checker of an active write takes.
struct ActiveWrite<'a> {
    parts: ThreadParts<'a>,
    context: &'a WriteContext<'a>,
    reader: &'a StoreReader,
}

enum CheckOutcome {
    Done {
        result: Result<(), Error>,
        follow_up: Option<PendingFollowUpClose>,
    },
    /// The read-back confirmed the original state, and the retry's outcome is unknown. Read back once more,
    /// and stop retrying when that finds the original state still there.
    Again(ReadBack),
}

impl PendingWrite {
    #[expect(
        clippy::too_many_lines,
        reason = "each ReadBack kind settles through its own checker here, so a new kind's dispatch is reviewed in one place"
    )]
    fn check(&self, active: ActiveWrite<'_>) -> Result<CheckOutcome, Error> {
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
        let ThreadParts {
            board,
            store,
            github,
        } = active.parts;
        let context = active.context;
        let reader = active.reader;
        if let Some((review, state, requests, latest)) = verdict {
            let read_it = || github.pull_request_content(&item.repository, item.number);
            let read = github.asking(submit_request(item), read_it)?;
            let parts = (&read, reader, item, (requests, latest));
            let confirmed = (review, state, account);
            let submitted = match submitted_from_read(parts, confirmed) {
                Ok(submitted) => submitted,
                Err(problem) if final_read_back(&problem) => {
                    // No stored facts to save through will not come from retrying: settle
                    // the check, unlocking the summary, as a final read-back does.
                    settle_unmatched_submit(board, store, item, revision);
                    board.changed(&written_item(item));
                    return Ok(CheckOutcome::Done {
                        result: Err(problem),
                        follow_up: None,
                    });
                }
                Err(problem) => return Err(problem),
            };
            let place = UnsentPlace::SubmitSummary {
                number: item.number,
            };
            let result = keep_submitted(
                ThreadParts {
                    board,
                    store,
                    github,
                },
                context,
                item,
                (submitted, &place, revision, self.sent_at, false),
            );
            Ok(CheckOutcome::Done {
                result,
                follow_up: None,
            })
        } else {
            settle_unmatched_submit(board, store, item, revision);
            board.changed(&written_item(item));
            Ok(CheckOutcome::Done {
                result: Err(Error::new(ErrorKind::WriteRefused, "Not sent")),
                follow_up: None,
            })
        }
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
        let ThreadParts {
            board,
            store,
            github,
        } = active.parts;
        let item = &self.item;
        let found = github.find_posted_comment(
            subject,
            CommentMatch {
                body,
                since: *since,
                account: account.as_ref(),
            },
        )?;
        Ok(if let Some(comment) = found {
            let result = keep_comment(
                board,
                store,
                item,
                (comment, *revision, self.sent_at, close.cloned()),
            );
            let follow_up = if result.is_ok() && self.wait.is_none() {
                close.cloned().map(|action| PendingFollowUpClose {
                    item: item.clone(),
                    action,
                    sent_at: self.sent_at,
                })
            } else {
                None
            };
            CheckOutcome::Done { result, follow_up }
        } else {
            let key = UnsentKey::conversation(item.repository.clone(), item.number);
            report_store_error(board, store.finish_unmatched_comment_check(key, *revision));
            board.changed(&written_item(item));
            CheckOutcome::Done {
                result: Err(Error::new(ErrorKind::WriteRefused, "Not sent")),
                follow_up: None,
            }
        })
    }

    /// Settles a recovered `NewThread` write's read-back.
    #[expect(
        clippy::too_many_lines,
        reason = "finding the thread, checking its returned placement, saving it, and starting that check are one ordered settlement"
    )]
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
        let ThreadParts {
            board,
            store,
            github,
        } = active.parts;
        let context = active.context;
        let item = &self.item;
        let found = github.asking(thread_request(item), || {
            github.find_posted_review_thread(
                subject,
                ReviewThreadMatch {
                    body,
                    since: *since,
                    account: account.as_ref(),
                    target,
                },
            )
        });
        let found = found?;
        if let Some(mut accepted) = found {
            let mut pending_check = None;
            if let AcceptedReviewWrite::NewThread { thread, head, .. } = &mut accepted {
                let placement = context.refreshes.fetching.check_returned_review_thread(
                    item,
                    target,
                    target_branch,
                    head,
                    thread,
                    &store.handle(),
                    board.changes(),
                );
                thread.line_check = placement.line_check;
                pending_check = Some(placement);
            }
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
                item,
                (accepted, &place, *revision, self.sent_at),
            );
            if result.is_ok()
                && let Some(placement) = pending_check
            {
                placement.start_pending_check();
            }
            Ok(CheckOutcome::Done {
                result,
                follow_up: None,
            })
        } else {
            let key = UnsentKey::new_thread(item.repository.clone(), item.number, anchor.clone());
            report_store_error(board, store.finish_unmatched_comment_check(key, *revision));
            board.changed(&written_item(item));
            Ok(CheckOutcome::Done {
                result: Err(Error::new(ErrorKind::WriteRefused, "Not sent")),
                follow_up: None,
            })
        }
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
        let ThreadParts {
            board,
            store,
            github,
        } = active.parts;
        let context = active.context;
        let item = &self.item;
        let found = github.asking(thread_request(item), || {
            github.find_posted_review_reply(
                thread,
                ReviewReplyMatch {
                    body,
                    since: *since,
                    account: account.as_ref(),
                    review,
                },
            )
        });
        let found = found?;
        if let Some(accepted) = found {
            let place = UnsentPlace::Reply {
                number: item.number,
                thread: thread.clone(),
            };
            let result = keep_review_write(
                ThreadParts {
                    board,
                    store,
                    github,
                },
                context,
                item,
                (accepted, &place, *revision, self.sent_at),
            );
            Ok(CheckOutcome::Done {
                result,
                follow_up: None,
            })
        } else {
            let key = UnsentKey::reply(item.repository.clone(), item.number, thread.clone());
            report_store_error(board, store.finish_unmatched_comment_check(key, *revision));
            board.changed(&written_item(item));
            Ok(CheckOutcome::Done {
                result: Err(Error::new(ErrorKind::WriteRefused, "Not sent")),
                follow_up: None,
            })
        }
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
        let ThreadParts {
            board,
            store,
            github,
        } = active.parts;
        let context = active.context;
        let reader = active.reader;
        let item = &self.item;
        let found = github.asking(thread_request(item), || {
            github.find_commented_review_thread(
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
        let found = found?;
        let Some((mut thread, review, head)) = found else {
            let key = UnsentKey::new_thread(item.repository.clone(), item.number, anchor.clone());
            report_store_error(board, store.finish_unmatched_comment_check(key, *revision));
            board.changed(&written_item(item));
            return Ok(CheckOutcome::Done {
                result: Err(Error::new(ErrorKind::WriteRefused, "Not sent")),
                follow_up: None,
            });
        };
        let placement = context.refreshes.fetching.check_returned_review_thread(
            item,
            target,
            target_branch,
            &head,
            &thread,
            &store.handle(),
            board.changes(),
        );
        thread.line_check = placement.line_check;
        // The found Review's own read-back names the PR's current review requests and latest
        // reviews, as a Submit read-back's verdict does (#402): the thread search named none, and
        // empty ones would wipe a request someone made while the check waited. A Review GitHub no
        // longer returns confirms nothing, so the check settles unmatched rather than saving it.
        let found_review =
            github.asking(submit_request(item), || github.read_back_review(&review.id))?;
        let Some(back) = found_review.filter(|back| back.state != ReviewState::Pending) else {
            let key = UnsentKey::new_thread(item.repository.clone(), item.number, anchor.clone());
            report_store_error(board, store.finish_unmatched_comment_check(key, *revision));
            board.changed(&written_item(item));
            return Ok(CheckOutcome::Done {
                result: Err(Error::new(ErrorKind::WriteRefused, "Not sent")),
                follow_up: None,
            });
        };
        let read_it = || github.pull_request_content(&item.repository, item.number);
        let read = github.asking(submit_request(item), read_it)?;
        let parts = (
            &read,
            reader,
            item,
            (back.review_requests, back.latest_reviews),
        );
        let confirmed = (review.id.clone(), review.state, account.as_ref());
        let mut submitted = match submitted_from_read(parts, confirmed) {
            Ok(submitted) => submitted,
            Err(problem) if final_read_back(&problem) => {
                let key =
                    UnsentKey::new_thread(item.repository.clone(), item.number, anchor.clone());
                report_store_error(board, store.finish_unmatched_comment_check(key, *revision));
                board.changed(&written_item(item));
                return Ok(CheckOutcome::Done {
                    result: Err(problem),
                    follow_up: None,
                });
            }
            Err(problem) => return Err(problem),
        };
        // The thread the read-back found stands under the confirmed Review, at the head the PR read
        // names, as a confirmed send's thread does (#419).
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
            item,
            (accepted, &place, *revision, self.sent_at),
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
        let ThreadParts {
            board,
            store,
            github,
        } = active.parts;
        let context = active.context;
        let item = &self.item;
        let found = github.asking(thread_request(item), || {
            github.find_posted_review_reply(
                thread,
                ReviewReplyMatch {
                    body,
                    since: *since,
                    account: account.as_ref(),
                    review: None,
                },
            )
        });
        let found = found?;
        if let Some(accepted) = found {
            let into_pending = matches!(
                &accepted,
                AcceptedReviewWrite::Reply {
                    review: ReviewRef {
                        state: ReviewState::Pending,
                        ..
                    },
                    ..
                }
            );
            let place = UnsentPlace::Reply {
                number: item.number,
                thread: thread.clone(),
            };
            let result = keep_review_write(
                ThreadParts {
                    board,
                    store,
                    github,
                },
                context,
                item,
                (accepted, &place, *revision, self.sent_at),
            );
            Ok(CheckOutcome::Done {
                result: match result {
                    Ok(()) if into_pending => Err(reply_went_into_pending()),
                    other => other,
                },
                follow_up: None,
            })
        } else {
            let key = UnsentKey::reply(item.repository.clone(), item.number, thread.clone());
            report_store_error(board, store.finish_unmatched_comment_check(key, *revision));
            board.changed(&written_item(item));
            Ok(CheckOutcome::Done {
                result: Err(Error::new(ErrorKind::WriteRefused, "Not sent")),
                follow_up: None,
            })
        }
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
        let ThreadParts {
            board,
            store,
            github,
        } = active.parts;
        let item = &self.item;
        let found = github.asking(thread_request(item), || github.read_back_thread(thread));
        let state = match found {
            Ok(state) => state,
            Err(problem) if final_read_back(&problem) => {
                return Ok(CheckOutcome::Done {
                    result: Err(problem),
                    follow_up: None,
                });
            }
            Err(problem) => return Err(problem),
        };
        let desired = action.resolution();
        if state.resolution == desired {
            let result = keep_thread(board, store, (item, &state, self.sent_at));
            return Ok(CheckOutcome::Done {
                result,
                follow_up: None,
            });
        }
        if retried {
            let message = match action {
                ThreadAction::Resolve => {
                    "GitHub reports that this review thread is still unresolved."
                }
                ThreadAction::Unresolve => {
                    "GitHub reports that this review thread is still resolved."
                }
            };
            return Ok(CheckOutcome::Done {
                result: Err(Error::new(ErrorKind::WriteRefused, message)),
                follow_up: None,
            });
        }
        Ok(self.retry_thread(
            ActiveWrite {
                parts: ThreadParts {
                    board,
                    store,
                    github,
                },
                context: active.context,
                reader: active.reader,
            },
            (thread, action),
        ))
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
            Err(write::SendFailure::Unconfirmed { .. }) => CheckOutcome::Again(ReadBack::Thread {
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

    /// Settles a recovered `Viewed` write's read-back.
    #[expect(
        clippy::too_many_lines,
        reason = "the read-back's early exits, the head check, and keeping or retrying the mark are one settlement in order"
    )]
    fn check_viewed(
        &self,
        active: ActiveWrite<'_>,
        (path, action, retried, snapshot_head): (&str, &ViewedAction, bool, &CommitSha),
    ) -> Result<CheckOutcome, Error> {
        let ThreadParts {
            board,
            store,
            github,
        } = active.parts;
        let context = active.context;
        let item = &self.item;
        let found = github.asking(viewed_request(item), || {
            github.read_back_file_viewed(&item.repository, item.number, path)
        });
        let (head, state) = match found {
            Ok(found) => found,
            Err(problem) if final_read_back(&problem) => {
                board.problem(problem.clone());
                return Ok(CheckOutcome::Done {
                    result: Err(problem),
                    follow_up: None,
                });
            }
            Err(problem) => return Err(problem),
        };
        if head != *snapshot_head {
            let problem = Error::new(
                ErrorKind::Conflict,
                "GitHub's PR head changed before Tsugiki saved the Viewed mark. Refresh the PR \
                 and check the file again.",
            );
            board.problem(problem.clone());
            return Ok(CheckOutcome::Done {
                result: Err(problem),
                follow_up: None,
            });
        }
        let desired = action.state();
        if state == desired {
            let result = keep_viewed(
                board,
                store,
                context.refreshes,
                (item, path, snapshot_head, state),
            );
            return Ok(CheckOutcome::Done {
                result,
                follow_up: None,
            });
        }
        if retried {
            let message = match action {
                ViewedAction::Mark => "GitHub reports that this file is still not marked Viewed.",
                ViewedAction::Unmark => "GitHub reports that this file is still marked Viewed.",
            };
            let problem = Error::new(ErrorKind::WriteRefused, message);
            board.problem(problem.clone());
            return Ok(CheckOutcome::Done {
                result: Err(problem),
                follow_up: None,
            });
        }
        Ok(self.retry_viewed(
            ActiveWrite {
                parts: ThreadParts {
                    board,
                    store,
                    github,
                },
                context: active.context,
                reader: active.reader,
            },
            (path, action, snapshot_head),
        ))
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
            Err(write::SendFailure::Unconfirmed { .. }) => CheckOutcome::Again(ReadBack::Viewed {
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
    #[expect(
        clippy::too_many_lines,
        reason = "the read-back, its refusal settlement, and the verdict against the pending draft are one check; splitting would thread the store, board, and place through new parameters"
    )]
    fn check_draft_edit(
        &self,
        active: ActiveWrite<'_>,
        (revision, draft, review, body): (&UnsentRevision, &DraftId, &NodeId, &str),
    ) -> Result<CheckOutcome, Error> {
        let ThreadParts {
            board,
            store,
            github,
        } = active.parts;
        let context = active.context;
        let item = &self.item;
        let found = github.asking(thread_request(item), || {
            github.read_back_review_comment(draft)
        });
        let verdict = match found {
            Ok(verdict) => verdict,
            Err(problem) if final_read_back(&problem) => {
                return Ok(CheckOutcome::Done {
                    result: Err(problem),
                    follow_up: None,
                });
            }
            Err(problem) => return Err(problem),
        };
        let place = UnsentPlace::DraftEdit {
            draft: draft.clone(),
        };
        let refuse = |board: &mut StatusBoard, message: &str| {
            report_store_error(
                board,
                store.finish_unmatched_comment_check(
                    UnsentKey {
                        repository: item.repository.clone(),
                        place: place.clone(),
                    },
                    *revision,
                ),
            );
            context
                .refreshes
                .fetching
                .fetch_pull_request(item.repository.clone(), item.number);
            board.changed(&written_item(item));
            Ok(CheckOutcome::Done {
                result: Err(Error::new(ErrorKind::WriteRefused, message)),
                follow_up: None,
            })
        };
        match verdict {
            Some(ReadBackReviewComment {
                comment,
                review: Some(review_ref),
            }) if comment.submission == Submission::Pending
                && comment.draft.as_ref() == Some(draft)
                && &review_ref.id == review
                && review_ref.state == ReviewState::Pending =>
            {
                if normalized_markdown(&comment.body) != normalized_markdown(body) {
                    return refuse(
                        board,
                        "GitHub has a different text for this draft. Your edit was not saved.",
                    );
                }
                let accepted = AcceptedReviewWrite::Edit {
                    comment,
                    review: review_ref,
                };
                let result = keep_review_write(
                    ThreadParts {
                        board,
                        store,
                        github,
                    },
                    context,
                    item,
                    (accepted, &place, *revision, self.sent_at),
                );
                Ok(CheckOutcome::Done {
                    result,
                    follow_up: None,
                })
            }
            _ => refuse(
                board,
                "This draft is no longer in your Pending review. Your edit was not saved.",
            ),
        }
    }

    /// Settles a recovered `PostedEdit` write's read-back (#1327).
    #[expect(
        clippy::too_many_lines,
        reason = "the read-back, its refusal settlement, and the verdict against the sent body are one check; splitting would thread the store, board, and place through new parameters"
    )]
    fn check_posted_edit(
        &self,
        active: ActiveWrite<'_>,
        (revision, comment_id, body): (&UnsentRevision, &PostedId, &str),
    ) -> Result<CheckOutcome, Error> {
        let ThreadParts {
            board,
            store,
            github,
        } = active.parts;
        let context = active.context;
        let reader = active.reader;
        let item = &self.item;
        let found = github.asking(comment_request(item), || {
            github.read_back_issue_comment(comment_id)
        });
        let verdict = match found {
            Ok(verdict) => verdict,
            Err(problem) if final_read_back(&problem) => {
                return Ok(CheckOutcome::Done {
                    result: Err(problem),
                    follow_up: None,
                });
            }
            Err(problem) => return Err(problem),
        };
        let place = UnsentPlace::PostedEdit {
            comment: comment_id.clone(),
        };
        let refuse = |board: &mut StatusBoard, message: &str| {
            report_store_error(
                board,
                store.finish_unmatched_comment_check(
                    UnsentKey {
                        repository: item.repository.clone(),
                        place: place.clone(),
                    },
                    *revision,
                ),
            );
            refresh_item(&context.refreshes.fetching, reader, item);
            board.changed(&written_item(item));
            Ok(CheckOutcome::Done {
                result: Err(Error::new(ErrorKind::WriteRefused, message)),
                follow_up: None,
            })
        };
        match verdict {
            Some(comment) if normalized_markdown(&comment.body) == normalized_markdown(body) => {
                let saved = write::save_posted_edit(
                    store,
                    item,
                    comment,
                    (&place, *revision, self.sent_at),
                );
                if let Err(problem) = &saved {
                    board.problem(problem.clone());
                } else {
                    board.changed(&written_item(item));
                }
                Ok(CheckOutcome::Done {
                    result: saved,
                    follow_up: None,
                })
            }
            Some(_) => refuse(
                board,
                "GitHub has a different text for this comment. Your edit was not saved.",
            ),
            None => refuse(
                board,
                "This comment is no longer in the Conversation. Your edit was not saved.",
            ),
        }
    }

    /// Settles a recovered `SubmittedEdit` write's read-back (#1327).
    #[expect(
        clippy::too_many_lines,
        reason = "the read-back, its refusal settlement, and the verdict against the sent body are one check; splitting would thread the store, board, and place through new parameters"
    )]
    fn check_submitted_edit(
        &self,
        active: ActiveWrite<'_>,
        (revision, comment_id, body): (&UnsentRevision, &PostedId, &str),
    ) -> Result<CheckOutcome, Error> {
        let ThreadParts {
            board,
            store,
            github,
        } = active.parts;
        let context = active.context;
        let item = &self.item;
        let found = github.asking(thread_request(item), || {
            github.read_back_submitted_comment(comment_id)
        });
        let verdict = match found {
            Ok(verdict) => verdict,
            Err(problem) if final_read_back(&problem) => {
                return Ok(CheckOutcome::Done {
                    result: Err(problem),
                    follow_up: None,
                });
            }
            Err(problem) => return Err(problem),
        };
        let place = UnsentPlace::SubmittedEdit {
            comment: comment_id.clone(),
        };
        let refuse = |board: &mut StatusBoard, message: &str| {
            report_store_error(
                board,
                store.finish_unmatched_comment_check(
                    UnsentKey {
                        repository: item.repository.clone(),
                        place: place.clone(),
                    },
                    *revision,
                ),
            );
            context
                .refreshes
                .fetching
                .fetch_pull_request(item.repository.clone(), item.number);
            board.changed(&written_item(item));
            Ok(CheckOutcome::Done {
                result: Err(Error::new(ErrorKind::WriteRefused, message)),
                follow_up: None,
            })
        };
        match verdict {
            Some(comment)
                if comment.submission == Submission::Submitted
                    && comment.posted.as_ref() == Some(comment_id)
                    && normalized_markdown(&comment.body) == normalized_markdown(body) =>
            {
                let accepted = AcceptedReviewWrite::SubmittedEdit { comment };
                let result = keep_review_write(
                    ThreadParts {
                        board,
                        store,
                        github,
                    },
                    context,
                    item,
                    (accepted, &place, *revision, self.sent_at),
                );
                Ok(CheckOutcome::Done {
                    result,
                    follow_up: None,
                })
            }
            Some(_) => refuse(
                board,
                "GitHub has a different text for this comment. Your edit was not saved.",
            ),
            None => refuse(
                board,
                "This comment is no longer in the PR. Your edit was not saved.",
            ),
        }
    }

    /// Settles a recovered `ItemEdit` write's read-back (#1328).
    #[expect(
        clippy::too_many_lines,
        reason = "the read-back, its refusal settlement for both places, and the verdict against the sent pair are one check; splitting would thread the store, board, and places through new parameters"
    )]
    fn check_item_edit(
        &self,
        active: ActiveWrite<'_>,
        (title_revision, body_revision, title, body): (
            &UnsentRevision,
            &UnsentRevision,
            &str,
            &str,
        ),
    ) -> Result<CheckOutcome, Error> {
        let ThreadParts {
            board,
            store,
            github,
        } = active.parts;
        let context = active.context;
        let reader = active.reader;
        let item = &self.item;
        let title_place = UnsentPlace::ItemTitle {
            number: item.number,
        };
        let body_place = UnsentPlace::ItemBody {
            number: item.number,
        };
        let number = item.number;
        let read = move |snapshot: &Snapshot<'_>| snapshot.issue_content(number);
        let subject = reader.read_snapshot(&item.repository, read)?;
        let Some(subject) = subject.and_then(|content| content.id) else {
            let settled = store.finish_unmatched_item_edit(
                &item.repository,
                &title_place,
                *title_revision,
                &body_place,
                *body_revision,
            );
            if let Err(problem) = settled {
                board.problem(problem);
            }
            return Ok(CheckOutcome::Done {
                result: Err(Error::new(
                    ErrorKind::WriteRefused,
                    "This item is no longer in Tsugiki. Your edit was not saved.",
                )),
                follow_up: None,
            });
        };
        let found = github.asking(comment_request(item), || github.read_back_item(&subject));
        let verdict = match found {
            Ok(verdict) => verdict,
            Err(problem) if final_read_back(&problem) => {
                return Ok(CheckOutcome::Done {
                    result: Err(problem),
                    follow_up: None,
                });
            }
            Err(problem) => return Err(problem),
        };
        let refuse = |board: &mut StatusBoard, message: &str| {
            report_store_error(
                board,
                store.finish_unmatched_item_edit(
                    &item.repository,
                    &title_place,
                    *title_revision,
                    &body_place,
                    *body_revision,
                ),
            );
            refresh_item(&context.refreshes.fetching, reader, item);
            board.changed(&written_item(item));
            Ok(CheckOutcome::Done {
                result: Err(Error::new(ErrorKind::WriteRefused, message)),
                follow_up: None,
            })
        };
        match verdict {
            Some(edited)
                if normalized_markdown(&edited.title) == normalized_markdown(title)
                    && normalized_markdown(&edited.body) == normalized_markdown(body) =>
            {
                let saved = write::save_item_edit(
                    store,
                    item,
                    edited,
                    &title_place,
                    *title_revision,
                    &body_place,
                    *body_revision,
                    self.sent_at,
                );
                if let Err(problem) = &saved {
                    board.problem(problem.clone());
                } else {
                    board.changed(&written_item(item));
                }
                Ok(CheckOutcome::Done {
                    result: saved,
                    follow_up: None,
                })
            }
            Some(_) => refuse(
                board,
                "GitHub has a different title or description for this item. Your edit was not saved.",
            ),
            None => refuse(
                board,
                "This item is no longer on GitHub. Your edit was not saved.",
            ),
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
        let ThreadParts {
            board,
            store,
            github,
        } = active.parts;
        let context = active.context;
        let item = &self.item;
        let found = github.asking(discard_request(item), || github.read_back_review(review));
        let verdict = match found {
            Ok(verdict) => verdict,
            Err(problem) if final_read_back(&problem) => {
                return Ok(CheckOutcome::Done {
                    result: Err(problem),
                    follow_up: None,
                });
            }
            Err(problem) => return Err(problem),
        };
        match verdict {
            None => {
                let result = write::save_discarded(store, item, review, self.sent_at);
                if result.is_ok() {
                    board.changed(&written_item(item));
                }
                Ok(CheckOutcome::Done {
                    result,
                    follow_up: None,
                })
            }
            Some(back) if back.state == ReviewState::Pending => Ok(CheckOutcome::Done {
                result: Err(Error::new(
                    ErrorKind::WriteRefused,
                    "GitHub still has your Pending review. Discard was not confirmed.",
                )),
                follow_up: None,
            }),
            Some(_) => {
                context
                    .refreshes
                    .fetching
                    .fetch_pull_request(item.repository.clone(), item.number);
                Ok(CheckOutcome::Done {
                    result: Err(Error::new(
                        ErrorKind::WriteRefused,
                        "Your Pending review was submitted on GitHub.",
                    )),
                    follow_up: None,
                })
            }
        }
    }

    fn checking(&mut self) {
        if let Some(wait) = &mut self.wait
            && let Some(tell) = wait.checking.0.take()
        {
            tell();
        }
    }

    fn finish(self, result: Result<(), Error>) {
        if let Some(wait) = self.wait {
            answer(&wait.reply, result);
        }
    }
}

#[derive(Default)]
struct ReadBackQueue {
    writes: VecDeque<PendingWrite>,
    follow_ups: VecDeque<PendingFollowUpClose>,
    retry_at: Option<Instant>,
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
    fn load_persisted(store: &Store, board: &mut StatusBoard) -> Self {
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

    fn write(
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
    fn run_next(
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
    fn continue_next_close(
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
    fn stop_if_requested(&self, board: &mut StatusBoard, refreshes: &Refreshes) -> bool {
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

struct WriteContext<'a> {
    refreshes: &'a Refreshes,
    syncs: &'a mut Syncs,
    status_due: Instant,
}

fn report_store_error(board: &mut StatusBoard, result: Result<(), Error>) {
    if let Err(problem) = result {
        board.problem(problem);
    }
}

fn sending_account(board: &StatusBoard, store: &Store) -> Option<Login> {
    if let Account::Online { login } = &board.status().account {
        return Some(login.clone());
    }
    store.last_login().ok().flatten()
}

fn whole_second_since(began: OffsetDateTime, github_sent_at: OffsetDateTime) -> OffsetDateTime {
    // GitHub reports creation times at whole-second precision.
    let began = began.max(github_sent_at);
    began.replace_nanosecond(0).unwrap_or(began)
}

fn error_resets_at(problem: &Error) -> Option<OffsetDateTime> {
    if let ErrorKind::RateLimited {
        resets_at: Some(seconds),
    } = problem.kind
    {
        OffsetDateTime::from_unix_timestamp(i64::from(seconds)).ok()
    } else {
        None
    }
}

fn keep_comment(
    board: &mut StatusBoard,
    store: &Store,
    item: &Item,
    (comment, revision, seen_at, close): (
        crate::facts::issue_content::IssueComment,
        UnsentRevision,
        OffsetDateTime,
        Option<CloseAction>,
    ),
) -> Result<(), Error> {
    write::save_comment(store, item, comment, (Some(revision), seen_at, close))?;
    board.changed(&written_item(item));
    Ok(())
}

fn written_item(item: &Item) -> Change {
    Change {
        repository: item.repository.clone(),
        items: vec![item.number],
    }
}

fn keep_close(
    board: &mut StatusBoard,
    store: &Store,
    context: &WriteContext<'_>,
    (item, observed, seen_at, close_row): (
        &Item,
        CloseFacts,
        Option<OffsetDateTime>,
        CloseRowUpdate,
    ),
) -> Result<(), Error> {
    let repository = &item.repository;
    if !observed.is(repository, item.number) {
        return Err(Error::new(
            ErrorKind::WriteOutcomeUnknown,
            "GitHub returned a different item.",
        ));
    }
    let closed = match observed {
        CloseFacts::Issue {
            facts, activity, ..
        } => crate::store::ClosedItem::Issue(facts, activity),
        CloseFacts::PullRequest {
            facts, activity, ..
        } => crate::store::ClosedItem::PullRequest(facts, activity),
    };
    let saved = store.save_close_result(repository, closed, (seen_at, close_row));
    if let Err(problem) = saved {
        return Err(Error::new(
            ErrorKind::WriteOutcomeUnknown,
            &format!(
                "GitHub answered the close check, but Tsugiki couldn't save the result. {}",
                problem.message
            ),
        ));
    }
    let settings = context
        .refreshes
        .settings
        .read(|view| view.repository(repository.clone()));
    if let Err(problem) = crate::sync::archive_closings(store, (repository, &settings)) {
        board.problem(problem);
    }
    let change = written_item(item);
    hand_over_heads(&context.refreshes.fetching, context.syncs, &change);
    board.changed(&change);
    Ok(())
}

fn close_request(item: &Item) -> Asking {
    Asking::Close {
        repository: item.repository.clone(),
        number: item.number,
    }
}

fn thread_request(item: &Item) -> Asking {
    Asking::Thread {
        repository: item.repository.clone(),
        number: item.number,
    }
}

fn comment_request(item: &Item) -> Asking {
    Asking::Comment {
        repository: item.repository.clone(),
        number: item.number,
    }
}

/// Refreshes `item`'s read from GitHub, as a PR or as an Issue according to which the store holds
/// (#1327). A posted edit settles on either kind.
fn refresh_item(fetching: &Fetching, reader: &StoreReader, item: &Item) {
    let number = item.number;
    let read = move |snapshot: &Snapshot<'_>| {
        snapshot
            .pull_requests_numbered(&std::collections::BTreeSet::from([number]))
            .map(|held| !held.is_empty())
    };
    match reader.read_snapshot(&item.repository, read) {
        Ok(true) => fetching.fetch_pull_request(item.repository.clone(), item.number),
        _ => fetching.fetch_issue(item.repository.clone(), item.number),
    }
}

fn viewed_request(item: &Item) -> Asking {
    Asking::Viewed {
        repository: item.repository.clone(),
        number: item.number,
    }
}

fn submit_request(item: &Item) -> Asking {
    Asking::Submit {
        repository: item.repository.clone(),
        number: item.number,
    }
}

fn discard_request(item: &Item) -> Asking {
    Asking::Discard {
        repository: item.repository.clone(),
        number: item.number,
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

fn keep_thread(
    board: &mut StatusBoard,
    store: &Store,
    (item, state, seen_at): (&Item, &ThreadState, OffsetDateTime),
) -> Result<(), Error> {
    write::save_thread(store, item, state, seen_at)?;
    board.changed(&written_item(item));
    Ok(())
}

fn keep_viewed(
    board: &mut StatusBoard,
    store: &Store,
    refreshes: &Refreshes,
    (item, path, head, state): (&Item, &str, &CommitSha, Viewed),
) -> Result<(), Error> {
    refreshes.forget_viewed(item);
    let saved = write::save_viewed(store, item, (path, head, state));
    if let Err(problem) = saved {
        board.problem(problem.clone());
        return Err(problem);
    }
    board.changed(&written_item(item));
    Ok(())
}

fn keep_review_write(
    ThreadParts {
        board,
        store,
        github,
    }: ThreadParts<'_>,
    context: &WriteContext<'_>,
    item: &Item,
    (accepted, place, revision, seen_at): (
        AcceptedReviewWrite,
        &UnsentPlace,
        UnsentRevision,
        OffsetDateTime,
    ),
) -> Result<(), Error> {
    let saved = write::save_review_write(store, item, accepted, (place, revision, seen_at))?;
    let read = Reading {
        github,
        queue: context.refreshes,
        syncs: &*context.syncs,
    };
    hand_over_head(&read, item, &saved);
    board.changed(&written_item(item));
    Ok(())
}

/// The error a Comment now reply that GitHub put into a Pending review opened meanwhile reports
/// (#419): the reply is saved there, and the review stands for the user to submit or discard.
fn reply_went_into_pending() -> Error {
    Error::new(
        ErrorKind::Conflict,
        "Your reply went into your Pending review. Submit it from the review bar when you're ready.",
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
fn stand_latest_review(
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
fn keep_submitted(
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

#[expect(
    clippy::too_many_lines,
    reason = "committing the sending record, posting the thread, and settling its outcome are one send; splitting would thread the record and its closures through new parameters"
)]
fn send_new_thread(
    ThreadParts {
        board,
        store,
        github,
    }: ThreadParts<'_>,
    context: &WriteContext<'_>,
    reader: &StoreReader,
    (item, prepared, body, revision, sent_at): (
        &Item,
        &crate::fetching::PreparedNewThread,
        String,
        UnsentRevision,
        OffsetDateTime,
    ),
) -> Result<Option<ReadBack>, Error> {
    let account = sending_account(board, store);
    let github_sent_at = github.clock().at(sent_at);
    let anchor = prepared.anchor.clone();
    let target = prepared.target.clone();
    let target_branch = prepared.target_branch.clone();
    let key = UnsentKey::new_thread(item.repository.clone(), item.number, anchor.clone());
    let body_for_sending = body.clone();
    let mut env = write::WriteEnv {
        github,
        settings: &context.refreshes.settings,
        store,
        reader,
        board,
    };
    let before_send = |subject: &NodeId, began: OffsetDateTime| {
        context
            .refreshes
            .fetching
            .check_review_thread_head(item, &target)?;
        let sending = PendingCommentCheck {
            key: key.clone(),
            revision,
            subject: subject.clone(),
            account: account.clone(),
            since: whole_second_since(began, github_sent_at),
            sent_at,
            body: body_for_sending.clone(),
            close: None,
            target: PendingWriteTarget::NewThread {
                target: target.clone(),
                target_branch: target_branch.clone(),
            },
        };
        store.save_pending_comment_check(&sending)
    };
    let on_refused = |board: &mut StatusBoard, _: &Error| {
        report_store_error(board, store.clear_sending_comment(key.clone(), revision));
    };
    match write::post_review_thread(&mut env, (item, &target, &body), before_send, on_refused) {
        Ok(accepted) => accept_new_thread(
            ThreadParts {
                board: env.board,
                store,
                github,
            },
            context,
            item,
            (
                accepted,
                anchor,
                &target,
                target_branch.as_deref(),
                revision,
                sent_at,
            ),
        ),
        Err(write::SendFailure::Unconfirmed { subject, began }) => {
            env.board.changed(&written_item(item));
            Ok(Some(ReadBack::NewThread {
                revision,
                subject,
                account,
                since: whole_second_since(began, github_sent_at),
                body,
                anchor: prepared.anchor.clone(),
                target,
                target_branch,
            }))
        }
        Err(write::SendFailure::BeforeSend(problem) | write::SendFailure::Refused(problem)) => {
            Err(problem)
        }
    }
}

/// Saves a new thread GitHub accepted, checking its returned placement first and starting the pending
/// check once saved.
fn accept_new_thread(
    parts: ThreadParts<'_>,
    context: &WriteContext<'_>,
    item: &Item,
    (mut accepted, anchor, target, target_branch, revision, sent_at): (
        AcceptedReviewWrite,
        NewThreadTarget,
        &NewThreadTarget,
        Option<&str>,
        UnsentRevision,
        OffsetDateTime,
    ),
) -> Result<Option<ReadBack>, Error> {
    let ThreadParts {
        board,
        store,
        github,
    } = parts;
    let mut pending_check = None;
    if let AcceptedReviewWrite::NewThread { thread, head, .. } = &mut accepted {
        let placement = context.refreshes.fetching.check_returned_review_thread(
            item,
            target,
            target_branch,
            head,
            thread,
            &store.handle(),
            board.changes(),
        );
        thread.line_check = placement.line_check;
        pending_check = Some(placement);
    }
    let place = UnsentPlace::NewThread {
        number: item.number,
        target: anchor,
    };
    let saved = keep_review_write(
        ThreadParts {
            board,
            store,
            github,
        },
        context,
        item,
        (accepted, &place, revision, sent_at),
    );
    if saved.is_ok()
        && let Some(placement) = pending_check
    {
        placement.start_pending_check();
    }
    saved.map(|()| None)
}

/// The baseline a Comment now thread records for its read-back (#419): the sending account's latest
/// submitted Review, from a stored read that shows no Pending review and no kept draft. A stored
/// Pending review refreshing the composer to Add to review is what stops the send, so no mutation
/// goes out under a Pending review the user now has. When the account had no submitted Review then,
/// the baseline is the newest Review of any author in the read (nothing, when it holds none), so
/// the read-back requires a Review newer than everything known at send time in every case: a
/// same-author comment posted on github.com seconds earlier, at or after the send's `since`, must
/// not confirm a send that never landed.
fn comment_now_baseline(
    board: &mut StatusBoard,
    (reader, item, account): (&StoreReader, &Item, Option<&Login>),
) -> Result<Option<ReviewId>, Error> {
    let number = item.number;
    let read = move |snapshot: &Snapshot<'_>| snapshot.pull_request_content(number);
    let content = reader.read_snapshot(&item.repository, read)?;
    let Some(content) = content else {
        return Err(Error::new(
            ErrorKind::Conflict,
            "Tsugiki hasn't read this PR's Pending review from GitHub yet. Open the PR \
             again, and send once it has.",
        ));
    };
    if content.pending_review_id.is_some() {
        board.changed(&written_item(item));
        return Err(Error::new(
            ErrorKind::Conflict,
            "You now have a Pending review on GitHub. Add this comment to that review.",
        ));
    }
    match direct_baseline(&content, account) {
        DirectBaseline::Known(Some(baseline)) if !pending_draft_kept(&content) => {
            Ok(Some(baseline))
        }
        DirectBaseline::Known(None) if !pending_draft_kept(&content) => {
            let newest = content
                .reviews
                .iter()
                .rev()
                .find_map(|review| review.id)
                .unwrap_or(ReviewId::new(0));
            Ok(Some(newest))
        }
        DirectBaseline::Known(_) | DirectBaseline::Unknown => Err(Error::new(
            ErrorKind::Conflict,
            "Tsugiki hasn't read this PR's Pending review from GitHub yet. Open the \
             PR again, and send once it has.",
        )),
    }
}

/// Sends a Comment now thread (#419): the pending-review gate, the sending record, the one mutation,
/// and settling its outcome are one send. The commit the mapped target counts in goes as `commitOID`.
#[expect(
    clippy::too_many_lines,
    reason = "the pending-review gate, the sending record, the send, and settling its outcome are one send in order"
)]
fn send_comment_now_thread(
    ThreadParts {
        board,
        store,
        github,
    }: ThreadParts<'_>,
    context: &WriteContext<'_>,
    reader: &StoreReader,
    (item, prepared, body, revision, sent_at): (
        &Item,
        &crate::fetching::PreparedNewThread,
        String,
        UnsentRevision,
        OffsetDateTime,
    ),
) -> Result<Option<ReadBack>, Error> {
    let target = prepared.target.clone();
    let commit_oid = match &target {
        NewThreadTarget::Line { head, .. } => head.clone(),
        NewThreadTarget::File { .. } => {
            return Err(Error::new(
                ErrorKind::QueryRefused,
                "A whole-file comment needs a Pending review.",
            ));
        }
    };
    let account = sending_account(board, store);
    let baseline = comment_now_baseline(board, (reader, item, account.as_ref()))?;
    let github_sent_at = github.clock().at(sent_at);
    let anchor = prepared.anchor.clone();
    let target_branch = prepared.target_branch.clone();
    let key = UnsentKey::new_thread(item.repository.clone(), item.number, anchor.clone());
    let body_for_sending = body.clone();
    let mut env = write::WriteEnv {
        github,
        settings: &context.refreshes.settings,
        store,
        reader,
        board,
    };
    let before_send = |subject: &NodeId, began: OffsetDateTime| {
        context
            .refreshes
            .fetching
            .check_review_thread_head(item, &target)?;
        let sending = PendingCommentCheck {
            key: key.clone(),
            revision,
            subject: subject.clone(),
            account: account.clone(),
            since: whole_second_since(began, github_sent_at),
            sent_at,
            body: body_for_sending.clone(),
            close: None,
            target: PendingWriteTarget::CommentNowThread {
                target: target.clone(),
                target_branch: target_branch.clone(),
                baseline,
            },
        };
        store.save_pending_comment_check(&sending)
    };
    let on_refused = |board: &mut StatusBoard, _: &Error| {
        report_store_error(board, store.clear_sending_comment(key.clone(), revision));
    };
    match write::post_comment_now_thread(
        &mut env,
        (item, &commit_oid, &target, &body),
        before_send,
        on_refused,
    ) {
        Ok(accepted) => accept_comment_now_thread(
            ThreadParts {
                board: env.board,
                store,
                github,
            },
            context,
            item,
            (
                accepted,
                anchor,
                &target,
                target_branch.as_deref(),
                revision,
                sent_at,
            ),
        ),
        Err(write::SendFailure::Unconfirmed { subject, began }) => {
            env.board.changed(&written_item(item));
            Ok(Some(ReadBack::CommentNowThread {
                revision,
                subject,
                account,
                since: whole_second_since(began, github_sent_at),
                body,
                anchor: prepared.anchor.clone(),
                target,
                target_branch,
                baseline,
            }))
        }
        Err(write::SendFailure::BeforeSend(problem) | write::SendFailure::Refused(problem)) => {
            Err(problem)
        }
    }
}

/// Saves a Comment now thread GitHub accepted, checking its returned placement first and starting the
/// pending check once saved, and queues one read of the PR so the thread takes its real ID (#419).
fn accept_comment_now_thread(
    parts: ThreadParts<'_>,
    context: &WriteContext<'_>,
    item: &Item,
    (mut accepted, anchor, target, target_branch, revision, sent_at): (
        AcceptedReviewWrite,
        NewThreadTarget,
        &NewThreadTarget,
        Option<&str>,
        UnsentRevision,
        OffsetDateTime,
    ),
) -> Result<Option<ReadBack>, Error> {
    let ThreadParts {
        board,
        store,
        github,
    } = parts;
    let mut pending_check = None;
    if let AcceptedReviewWrite::Commented { thread, submitted } = &mut accepted
        && let Some(head) = &submitted.facts.head
    {
        let placement = context.refreshes.fetching.check_returned_review_thread(
            item,
            target,
            target_branch,
            head,
            thread,
            &store.handle(),
            board.changes(),
        );
        thread.line_check = placement.line_check;
        pending_check = Some(placement);
    }
    let place = UnsentPlace::NewThread {
        number: item.number,
        target: anchor,
    };
    let saved = keep_review_write(
        ThreadParts {
            board,
            store,
            github,
        },
        context,
        item,
        (accepted, &place, revision, sent_at),
    );
    if saved.is_ok() {
        context
            .refreshes
            .fetching
            .fetch_pull_request(item.repository.clone(), item.number);
        if let Some(placement) = pending_check {
            placement.start_pending_check();
        }
    }
    saved.map(|()| None)
}

/// Sends a Comment now reply (#419): the thread check, the sending record, the reply with no review
/// named, and settling its outcome are one send. A reply GitHub puts into a Pending review opened
/// meanwhile saves there, and the caller says where it went, leaving the review to submit.
#[expect(
    clippy::too_many_lines,
    reason = "checking the thread is held, committing the sending record, posting the reply, and settling its outcome are one send in order"
)]
fn send_comment_now_reply(
    ThreadParts {
        board,
        store,
        github,
    }: ThreadParts<'_>,
    context: &WriteContext<'_>,
    reader: &StoreReader,
    (item, thread, body, revision, sent_at): (
        &Item,
        ThreadId,
        String,
        UnsentRevision,
        OffsetDateTime,
    ),
) -> Result<Option<ReadBack>, Error> {
    let account = sending_account(board, store);
    let github_sent_at = github.clock().at(sent_at);
    let key = UnsentKey::reply(item.repository.clone(), item.number, thread.clone());
    let body_for_sending = body.clone();
    let thread_for_sending = thread.clone();
    let mut env = write::WriteEnv {
        github,
        settings: &context.refreshes.settings,
        store,
        reader,
        board,
    };
    let _ = write::thread_state(reader, item, &thread)?;
    let before_send = |subject: &NodeId, began: OffsetDateTime| {
        let sending = PendingCommentCheck {
            key: key.clone(),
            revision,
            subject: subject.clone(),
            account: account.clone(),
            since: whole_second_since(began, github_sent_at),
            sent_at,
            body: body_for_sending.clone(),
            close: None,
            target: PendingWriteTarget::CommentNowReply {
                thread: thread_for_sending.clone(),
            },
        };
        store.save_pending_comment_check(&sending)
    };
    let on_refused = |board: &mut StatusBoard, _: &Error| {
        report_store_error(board, store.clear_sending_comment(key.clone(), revision));
    };
    match write::post_review_reply(
        &mut env,
        (item, None, &thread, &body),
        before_send,
        on_refused,
    ) {
        Ok(accepted) => {
            let into_pending = matches!(
                &accepted,
                AcceptedReviewWrite::Reply {
                    review: ReviewRef {
                        state: ReviewState::Pending,
                        ..
                    },
                    ..
                }
            );
            let place = UnsentPlace::Reply {
                number: item.number,
                thread,
            };
            let saved = keep_review_write(
                ThreadParts {
                    board: env.board,
                    store,
                    github,
                },
                context,
                item,
                (accepted, &place, revision, sent_at),
            );
            match saved {
                Ok(()) if into_pending => Err(reply_went_into_pending()),
                other => other.map(|()| None),
            }
        }
        Err(write::SendFailure::Unconfirmed { subject: _, began }) => {
            env.board.changed(&written_item(item));
            Ok(Some(ReadBack::CommentNowReply {
                revision,
                account,
                since: whole_second_since(began, github_sent_at),
                body,
                thread,
            }))
        }
        Err(write::SendFailure::BeforeSend(problem) | write::SendFailure::Refused(problem)) => {
            Err(problem)
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "checking the thread is held, finding or starting its Pending review, committing the sending record, and settling the send are one send in order"
)]
fn send_review_reply(
    ThreadParts {
        board,
        store,
        github,
    }: ThreadParts<'_>,
    context: &WriteContext<'_>,
    reader: &StoreReader,
    (item, thread, body, revision, sent_at): (
        &Item,
        ThreadId,
        String,
        UnsentRevision,
        OffsetDateTime,
    ),
) -> Result<Option<ReadBack>, Error> {
    let account = sending_account(board, store);
    let github_sent_at = github.clock().at(sent_at);
    let key = UnsentKey::reply(item.repository.clone(), item.number, thread.clone());
    let body_for_sending = body.clone();
    let thread_for_sending = thread.clone();
    let mut env = write::WriteEnv {
        github,
        settings: &context.refreshes.settings,
        store,
        reader,
        board,
    };
    // A thread the store doesn't hold refuses before any request goes, so a reply can't start a Pending
    // review it can't use (#409).
    let _ = write::thread_state(reader, item, &thread)?;
    let (review, saved_review) = review_for_reply(&mut env, item)?;
    let saved_review = if saved_review {
        ReviewSaved::Saved
    } else {
        ReviewSaved::Unsaved
    };
    let before_send = |subject: &NodeId, began: OffsetDateTime| {
        let sending = PendingCommentCheck {
            key: key.clone(),
            revision,
            subject: subject.clone(),
            account: account.clone(),
            since: whole_second_since(began, github_sent_at),
            sent_at,
            body: body_for_sending.clone(),
            close: None,
            target: PendingWriteTarget::Reply {
                thread: thread_for_sending.clone(),
                review: Some(review.clone()),
            },
        };
        store.save_pending_comment_check(&sending)
    };
    let on_refused = |board: &mut StatusBoard, _: &Error| {
        report_store_error(board, store.clear_sending_comment(key.clone(), revision));
    };
    match write::post_review_reply(
        &mut env,
        (item, Some(&review), &thread, &body),
        before_send,
        on_refused,
    ) {
        Ok(accepted) => {
            let place = UnsentPlace::Reply {
                number: item.number,
                thread,
            };
            keep_review_write(
                ThreadParts {
                    board: env.board,
                    store,
                    github,
                },
                context,
                item,
                (accepted, &place, revision, sent_at),
            )
            .map(|()| None)
        }
        Err(write::SendFailure::Unconfirmed { subject: _, began }) => {
            env.board.changed(&written_item(item));
            Ok(Some(ReadBack::Reply {
                revision,
                account,
                since: whole_second_since(began, github_sent_at),
                body,
                thread,
                review: Some(review),
            }))
        }
        Err(write::SendFailure::BeforeSend(problem)) => {
            if saved_review.as_bool() {
                env.board.changed(&written_item(item));
            }
            Err(problem)
        }
        Err(write::SendFailure::Refused(problem)) => {
            // GitHub may refuse because the review stopped being Pending between its write and this
            // reply, or because the thread is gone. Reconcile the stored ID with GitHub's Pending review,
            // keeping any newer ID a read saved meanwhile, and leave the reply unsent (#409). Refresh the
            // PR's content whenever reconciliation clears or replaces the ID, since cached drafts would
            // otherwise still look like an open review.
            let (reconciled, refresh_review) = reconcile_refused_reply(
                ThreadParts {
                    board: env.board,
                    store,
                    github,
                },
                (item, &review, saved_review, &problem),
            );
            if reconciled {
                env.board.changed(&written_item(item));
            }
            if refresh_review {
                context
                    .refreshes
                    .fetching
                    .fetch_pull_request(item.repository.clone(), item.number);
            }
            Err(problem)
        }
    }
}

/// Whether a refused reply saved the Pending review, so reconciliation keeps an already-changed ID
/// changed: the caller already knew it changed, and nothing here un-knows it.
#[derive(Clone, Copy, PartialEq)]
enum ReviewSaved {
    Saved,
    Unsaved,
}

impl ReviewSaved {
    fn as_bool(self) -> bool {
        self == Self::Saved
    }
}

/// Reconciles the stored Pending review ID for `item` with GitHub's after a refused reply (#409): saves
/// the current one when it replaces `review`, clears it when GitHub has none, and keeps any newer ID a
/// read saved meanwhile. Gives whether the ID changed, and whether the PR's content should refresh:
/// `reconciled` is what the caller already knew changed, kept when nothing here changes it.
fn reconcile_pending_review(
    parts: ThreadParts<'_>,
    (item, review): (&Item, &NodeId),
    reconciled: ReviewSaved,
) -> (bool, bool) {
    let ThreadParts {
        board,
        store,
        github,
    } = parts;
    let found = github.asking(thread_request(item), || {
        github.find_pending_review(&item.repository, item.number)
    });
    let Ok(found) = found else {
        return (reconciled.as_bool(), false);
    };
    match found {
        Some(current) if current != *review => {
            report_store_error(board, write::save_pending_review(store, item, &current));
            (true, true)
        }
        Some(_) => (reconciled.as_bool(), false),
        None => {
            let cleared = clear_pending_review(board, store, item, review);
            (reconciled.as_bool() | cleared, cleared)
        }
    }
}

/// Reconciles the stored Pending review ID after a refused reply reads as gone or refused (#409):
/// says whether the ID changed, and whether the PR's content should refresh. A refusal that isn't
/// GitHub saying the review is gone or refused reconciles nothing, and `saved_review` stands.
fn reconcile_refused_reply(
    parts: ThreadParts<'_>,
    (item, review, saved_review, problem): (&Item, &NodeId, ReviewSaved, &Error),
) -> (bool, bool) {
    if problem.kind != ErrorKind::NotFound && problem.kind != ErrorKind::QueryRefused {
        return (saved_review.as_bool(), false);
    }
    reconcile_pending_review(parts, (item, review), saved_review)
}

/// The Pending review a reply on `item` goes into, starting one when needed (#409). Gives whether this call
/// saved the review, so a later failure still tells the window it changed.
fn review_for_reply(env: &mut write::WriteEnv<'_>, item: &Item) -> Result<(NodeId, bool), Error> {
    if let Some(review) = env
        .reader
        .pending_review_id(&item.repository, item.number)?
    {
        return Ok((review, false));
    }
    let store = env.store;
    let github = env.github;
    let head = env
        .reader
        .pull_request_head(&item.repository, item.number)?
        .and_then(|held| held.head);
    let find_pending = || {
        github.asking(thread_request(item), || {
            github.find_pending_review(&item.repository, item.number)
        })
    };
    // A previous start may have reached GitHub with an unknown outcome. Check for its Pending review before
    // starting another (#409).
    let resolved = if env
        .reader
        .pending_review_start_unknown(&item.repository, item.number)?
    {
        if let Some(review) = find_pending()? {
            Some(review)
        } else {
            store.clear_pending_review_start_unknown((&item.repository, item.number))?;
            None
        }
    } else {
        None
    };
    let review = match resolved {
        Some(review) => review,
        None => start_pending_review(env, item, head.as_ref(), &find_pending)?,
    };
    write::save_pending_review(store, item, &review)?;
    Ok((review, true))
}

/// Starts a Pending review on `item` for a reply, checking GitHub for one a previous start may have
/// reached before trying again, and never returning without its ID (#409).
fn start_pending_review(
    env: &mut write::WriteEnv<'_>,
    item: &Item,
    head: Option<&crate::facts::CommitSha>,
    find_pending: &dyn Fn() -> Result<Option<NodeId>, Error>,
) -> Result<NodeId, Error> {
    let store = env.store;
    let mut attempts = 0;
    loop {
        attempts += 1;
        match write::start_pending_review(env, item, head, |_, _| {}) {
            Ok(review) => break Ok(review.id),
            Err(write::SendFailure::Unconfirmed { .. }) => {
                // Creation may have reached GitHub. Check for the viewer's Pending review
                // before trying again, and never send the reply without its ID (#409).
                if let Some(review) = find_pending()? {
                    break Ok(review);
                }
                if attempts >= 2 {
                    break Err(Error::new(
                        ErrorKind::WriteRefused,
                        "Tsugiki couldn't confirm whether GitHub started your review. Try again.",
                    ));
                }
            }
            Err(write::SendFailure::BeforeSend(problem)) => break Err(problem),
            Err(write::SendFailure::Refused(problem)) => {
                // A known refusal started nothing, so forget the unresolved start before
                // joining any Pending review GitHub names; otherwise the refusal stands
                // (#409).
                report_store_error(
                    env.board,
                    store.clear_pending_review_start_unknown((&item.repository, item.number)),
                );
                // GitHub may refuse a start because the viewer already has a Pending review
                // begun elsewhere. Join the one it names; otherwise the refusal stands (#409).
                if problem.kind == ErrorKind::QueryRefused
                    && let Ok(Some(review)) = find_pending()
                {
                    break Ok(review);
                }
                break Err(problem);
            }
        }
    }
}

/// Clears the stored Pending review ID when it is still `review`, and reports why the Store couldn't
/// write (#409).
fn clear_pending_review(
    board: &mut StatusBoard,
    store: &Store,
    item: &Item,
    review: &NodeId,
) -> bool {
    match store.clear_pending_review_id((&item.repository, item.number), review) {
        Ok(cleared) => cleared,
        Err(problem) => {
            report_store_error(board, Err(problem));
            false
        }
    }
}

/// Sends a Submit on `item` (#402, #1308): of the Pending review `target` names, or of a new Review
/// when the store reports none open. A refresh may have replaced the named review since the form
/// showed it, or revealed one before a direct send; the store's kept Pending review ID must still
/// match in the first case and be absent in the second, or nothing goes, so the user decides on the
/// review the form now shows. Even a bare Submit commits a Sending record before transport, under
/// revision 0 when it sent no summary text, so a quit or crash still resumes the check and the
/// command stays in Checking until the read gives a verdict. Revision 0 never overwrites a stored
/// draft: the store keeps the newer body and revision, and the accepted clear only touches the
/// revision it sent.
#[expect(
    clippy::too_many_lines,
    reason = "the baseline gate, the sending record, the submit, and settling its outcome are one send in order"
)]
fn send_submit(
    ThreadParts {
        board,
        store,
        github,
    }: ThreadParts<'_>,
    context: &WriteContext<'_>,
    reader: &StoreReader,
    (item, target, event, body, revision, sent_at): (
        &Item,
        SubmitTarget,
        SubmitEvent,
        Option<String>,
        Option<UnsentRevision>,
        OffsetDateTime,
    ),
) -> Result<Option<ReadBack>, Error> {
    let account = sending_account(board, store);
    let baseline = submit_baseline(board, (reader, item, &target, account.as_ref()))?;
    let github_sent_at = github.clock().at(sent_at);
    let key = UnsentKey {
        repository: item.repository.clone(),
        place: UnsentPlace::SubmitSummary {
            number: item.number,
        },
    };
    let body_for_sending = body.clone();
    let record_target = match &target {
        SubmitTarget::Pending { review } => PendingWriteTarget::Submit {
            review: review.clone(),
            event,
        },
        SubmitTarget::New => PendingWriteTarget::SubmitNew { baseline, event },
    };
    let mut env = write::WriteEnv {
        github,
        settings: &context.refreshes.settings,
        store,
        reader,
        board,
    };
    // A bare Submit (no summary text, no revision from the window) still commits its Sending record
    // before transport, under revision 0, so a restart resumes the check instead of losing the
    // verdict (#402). Revision 0 is below every real Unsent revision, so it never replaces a stored
    // draft, and the clears below only touch the revision sent.
    let sending_revision = revision.unwrap_or_else(|| UnsentRevision::new(0));
    let before_send = |subject: &NodeId, began: OffsetDateTime| {
        let sending = PendingCommentCheck {
            key: key.clone(),
            revision: sending_revision,
            subject: subject.clone(),
            account: account.clone(),
            since: whole_second_since(began, github_sent_at),
            sent_at,
            body: body_for_sending.clone().unwrap_or_default(),
            close: None,
            target: record_target.clone(),
        };
        store.save_pending_comment_check(&sending)
    };
    let on_refused = |board: &mut StatusBoard, _: &Error| {
        report_store_error(
            board,
            store.clear_sending_comment(key.clone(), sending_revision),
        );
    };
    match write::submit_review(
        &mut env,
        (item, &target, event, body.as_deref()),
        before_send,
        on_refused,
    ) {
        Ok(submitted) => {
            let place = UnsentPlace::SubmitSummary {
                number: item.number,
            };
            keep_submitted(
                ThreadParts {
                    board: env.board,
                    store,
                    github,
                },
                context,
                item,
                (submitted, &place, Some(sending_revision), sent_at, true),
            )
            .map(|()| None)
        }
        Err(write::SendFailure::Unconfirmed { .. }) => {
            env.board.changed(&written_item(item));
            Ok(Some(submit_read_back(
                &target,
                (sending_revision, baseline, event, account, body.as_deref()),
            )))
        }
        Err(write::SendFailure::BeforeSend(problem) | write::SendFailure::Refused(problem)) => {
            if problem.kind == ErrorKind::NotFound && matches!(target, SubmitTarget::Pending { .. })
            {
                // `NOT_FOUND`: the review was submitted or discarded on github.com. Read the PR again
                // ahead of the sync, so the cached Pending review goes; the summary stays Unsent.
                context
                    .refreshes
                    .fetching
                    .fetch_pull_request(item.repository.clone(), item.number);
                return Err(Error::new(
                    ErrorKind::NotFound,
                    "Your Pending review was submitted or discarded on GitHub.",
                ));
            }
            Err(problem)
        }
    }
}

/// The read-back an unconfirmed Submit resumes with: the review it named, or the baseline it sent
/// against for a new one (#402, #1308).
fn submit_read_back(
    target: &SubmitTarget,
    (revision, baseline, event, account, body): (
        UnsentRevision,
        Option<ReviewId>,
        SubmitEvent,
        Option<Login>,
        Option<&str>,
    ),
) -> ReadBack {
    match target {
        SubmitTarget::Pending { review } => ReadBack::Submit {
            revision: Some(revision),
            review: review.clone(),
            event,
            account,
        },
        SubmitTarget::New => ReadBack::SubmitNew {
            revision: Some(revision),
            baseline,
            event,
            account,
            body: body.unwrap_or_default().to_owned(),
        },
    }
}

/// The baseline a Submit on `item` records for its read-back (#402, #1308): nothing for a Pending
/// review whose stored ID still matches `target`, and the account's latest submitted Review for a
/// direct Submit whose read shows no Pending review and no kept draft.
fn submit_baseline(
    board: &mut StatusBoard,
    (reader, item, target, account): (&StoreReader, &Item, &SubmitTarget, Option<&Login>),
) -> Result<Option<ReviewId>, Error> {
    match target {
        SubmitTarget::Pending { review } => {
            let shown = write::pending_review_id(reader, item)?;
            if &shown != review {
                return Err(Error::new(
                    ErrorKind::Conflict,
                    "Your Pending review has changed on GitHub. Reopen the PR, and submit the \
                     review it shows now.",
                ));
            }
            Ok(None)
        }
        SubmitTarget::New => {
            // A direct Submit needs a read that reports no Pending review. No kept Conversation, a
            // Pending review kept without its ID, or no baseline the read-back can trust stops it
            // before transport, so an unseen or unread Pending review can't be submitted over (#1308).
            let number = item.number;
            let read = move |snapshot: &Snapshot<'_>| snapshot.pull_request_content(number);
            let content = reader.read_snapshot(&item.repository, read)?;
            let Some(content) = content else {
                return Err(Error::new(
                    ErrorKind::Conflict,
                    "Tsugiki hasn't read this PR's Pending review from GitHub yet. Open the PR \
                     again, and submit once it has.",
                ));
            };
            if content.pending_review_id.is_some() {
                board.changed(&written_item(item));
                return Err(Error::new(
                    ErrorKind::Conflict,
                    "You now have a Pending review on GitHub. Reopen the PR, and submit the \
                     review it shows now.",
                ));
            }
            match direct_baseline(&content, account) {
                DirectBaseline::Known(baseline) if !pending_draft_kept(&content) => Ok(baseline),
                DirectBaseline::Known(_) | DirectBaseline::Unknown => Err(Error::new(
                    ErrorKind::Conflict,
                    "Tsugiki hasn't read this PR's Pending review from GitHub yet. Open the \
                     PR again, and submit once it has.",
                )),
            }
        }
    }
}

/// Whether `content` keeps a Pending draft, whose Pending review has no ID to name (#1308). Mirrors
/// the PR view's Pending review: drafts in the Pending threads, or pending comments in a Review's
/// threads, mean one is open though its ID wasn't kept.
fn pending_draft_kept(content: &PullRequestContent) -> bool {
    content
        .pending
        .iter()
        .chain(content.reviews.iter().flat_map(|review| &review.threads))
        .flat_map(|thread| &thread.comments)
        .any(|comment| comment.submission == Submission::Pending)
}

/// What a direct Submit records as its read-back baseline (#1308): the ID of `account`'s latest
/// submitted Review in `content`, or nothing when they have none there. Unknown when the account
/// is unknown, or their latest submitted Review's ID wasn't kept: read-back after an unknown
/// baseline could credit an older matching Review, so the send stops instead.
enum DirectBaseline {
    Known(Option<ReviewId>),
    Unknown,
}

fn direct_baseline(content: &PullRequestContent, account: Option<&Login>) -> DirectBaseline {
    let Some(account) = account else {
        return DirectBaseline::Unknown;
    };
    let latest = content.reviews.iter().rev().find(|review| {
        review.author.as_ref() == Some(account) && review.state != ReviewState::Pending
    });
    match latest {
        None => DirectBaseline::Known(None),
        Some(review) => match review.id {
            Some(id) => DirectBaseline::Known(Some(id)),
            None => DirectBaseline::Unknown,
        },
    }
}

/// Sends a delete of Pending review `review` the user saw on `item` (#416). A refresh may have
/// replaced it since the confirmation showed it; the store's kept Pending review ID must still match,
/// or nothing goes: discarding the replacement would delete drafts the user never saw. An answer
/// whose outcome GitHub leaves unknown, or a `NOT_FOUND`, reads the exact review back instead of
/// sending again.
fn send_discard(
    ThreadParts {
        board,
        store,
        github,
    }: ThreadParts<'_>,
    context: &WriteContext<'_>,
    reader: &StoreReader,
    (item, review, sent_at): (&Item, &NodeId, OffsetDateTime),
) -> Result<Option<ReadBack>, Error> {
    let shown = write::pending_review_id(reader, item)?;
    if &shown != review {
        return Err(Error::new(
            ErrorKind::Conflict,
            "Your Pending review has changed on GitHub. Reopen the PR, and discard the review it \
             shows now.",
        ));
    }
    let mut env = write::WriteEnv {
        github,
        settings: &context.refreshes.settings,
        store,
        reader,
        board,
    };
    let on_refused = |_: &mut StatusBoard, _: &Error| {};
    match write::discard_review(&mut env, (item, review), on_refused) {
        Ok(()) => {
            write::save_discarded(store, item, review, sent_at)?;
            board.changed(&written_item(item));
            Ok(None)
        }
        Err(write::SendFailure::Unconfirmed { .. }) => Ok(Some(ReadBack::Discard {
            review: review.clone(),
        })),
        Err(write::SendFailure::Refused(problem)) if problem.kind == ErrorKind::NotFound => {
            Ok(Some(ReadBack::Discard {
                review: review.clone(),
            }))
        }
        Err(write::SendFailure::BeforeSend(problem) | write::SendFailure::Refused(problem)) => {
            Err(problem)
        }
    }
}

fn send_delete_draft(
    mut env: write::WriteEnv<'_>,
    item: &Item,
    (draft, original, sent_at): (DraftId, &str, OffsetDateTime),
) -> Result<Option<ReadBack>, Error> {
    let review = write::pending_draft(env.reader, item, &draft, original)?;
    // The mutation can delete a submitted comment too. Check the draft on GitHub just before sending.
    let read = || env.github.read_back_review_comment(&draft);
    let current = env.github.asking(thread_request(item), read)?;
    if !matches!(current, Some(ReadBackReviewComment { comment, review: Some(parent) })
        if comment.submission == Submission::Pending && parent.state == ReviewState::Pending
        && parent.id == review && normalized_markdown(&comment.body) == normalized_markdown(original))
    {
        return Err(Error::new(
            ErrorKind::Conflict,
            "The draft changed or is no longer pending. Reopen the PR to see it.",
        ));
    }
    let key = UnsentKey {
        repository: item.repository.clone(),
        place: UnsentPlace::DraftDelete {
            number: item.number,
            draft: draft.clone(),
        },
    };
    let store = env.store;
    let revision = UnsentRevision::new(0);
    let before_send = |subject: &NodeId, since| {
        store.save_pending_comment_check(&PendingCommentCheck {
            key: key.clone(),
            revision,
            subject: subject.clone(),
            account: None,
            since,
            sent_at,
            body: original.to_owned(),
            close: None,
            target: PendingWriteTarget::DraftDelete {
                review: review.clone(),
            },
        })
    };
    let refused = |board: &mut StatusBoard, _: &Error| {
        report_store_error(board, store.clear_sending_comment(key.clone(), revision));
    };
    let subject = write::delete_draft(&mut env, (item, &draft), before_send, refused)
        .map_err(write::SendFailure::problem)?;
    Ok(Some(ReadBack::DraftDelete {
        draft,
        review,
        subject,
    }))
}

/// Sends an edit of draft comment `draft` on `item` from `original_body` to `body` (#417). The cached
/// draft must still be Pending in the same review and still hold `original_body`; otherwise nothing goes
/// and the edit stays Unsent. An answer whose outcome GitHub leaves unknown reads the exact draft back
/// instead of sending again.
#[expect(
    clippy::too_many_lines,
    reason = "checking the cached draft, committing its sending record, posting the edit, and settling its outcome are one send"
)]
fn send_edit_draft(
    ThreadParts {
        board,
        store,
        github,
    }: ThreadParts<'_>,
    context: &WriteContext<'_>,
    reader: &StoreReader,
    (item, draft, original_body, body, revision, sent_at): (
        &Item,
        DraftId,
        String,
        String,
        UnsentRevision,
        OffsetDateTime,
    ),
) -> Result<Option<ReadBack>, Error> {
    let review = write::pending_draft(reader, item, &draft, &original_body)?;
    let account = sending_account(board, store);
    let github_sent_at = github.clock().at(sent_at);
    let key = UnsentKey {
        repository: item.repository.clone(),
        place: UnsentPlace::DraftEdit {
            draft: draft.clone(),
        },
    };
    let body_for_sending = body.clone();
    let draft_for_sending = draft.clone();
    let review_for_sending = review.clone();
    let mut env = write::WriteEnv {
        github,
        settings: &context.refreshes.settings,
        store,
        reader,
        board,
    };
    let before_send = |subject: &NodeId, began: OffsetDateTime| {
        let sending = PendingCommentCheck {
            key: key.clone(),
            revision,
            subject: subject.clone(),
            account: account.clone(),
            since: whole_second_since(began, github_sent_at),
            sent_at,
            body: body_for_sending.clone(),
            close: None,
            target: PendingWriteTarget::DraftEdit {
                draft: draft_for_sending.clone(),
                review: review_for_sending.clone(),
            },
        };
        store.save_pending_comment_check(&sending)
    };
    let on_refused = |board: &mut StatusBoard, _: &Error| {
        report_store_error(board, store.clear_sending_comment(key.clone(), revision));
    };
    match write::update_review_comment(
        &mut env,
        (item, &review, &draft, &body),
        before_send,
        on_refused,
    ) {
        Ok(accepted) => {
            let place = UnsentPlace::DraftEdit { draft };
            keep_review_write(
                ThreadParts {
                    board: env.board,
                    store,
                    github,
                },
                context,
                item,
                (accepted, &place, revision, sent_at),
            )
            .map(|()| None)
        }
        Err(write::SendFailure::Unconfirmed { .. }) => {
            env.board.changed(&written_item(item));
            Ok(Some(ReadBack::DraftEdit {
                revision,
                draft,
                review,
                body,
            }))
        }
        Err(write::SendFailure::Refused(problem)) if problem.kind == ErrorKind::NotFound => {
            context
                .refreshes
                .fetching
                .fetch_pull_request(item.repository.clone(), item.number);
            Err(Error::new(
                ErrorKind::NotFound,
                "This draft is no longer in your Pending review. Your edit was not saved.",
            ))
        }
        Err(write::SendFailure::BeforeSend(problem) | write::SendFailure::Refused(problem)) => {
            Err(problem)
        }
    }
}

/// Sends an edit of posted Conversation comment `comment` on `item` from `original_body` to `body`
/// (#1327). The cached comment must still hold `original_body`; otherwise nothing goes and the edit stays
/// Unsent. An answer whose outcome GitHub leaves unknown reads the exact comment back instead of sending
/// again.
#[expect(
    clippy::too_many_lines,
    reason = "checking the cached comment, committing its sending record, posting the edit, and settling its outcome are one send"
)]
fn send_edit_posted(
    ThreadParts {
        board,
        store,
        github,
    }: ThreadParts<'_>,
    context: &WriteContext<'_>,
    reader: &StoreReader,
    (item, comment, original_body, body, revision, sent_at): (
        &Item,
        PostedId,
        String,
        String,
        UnsentRevision,
        OffsetDateTime,
    ),
) -> Result<Option<ReadBack>, Error> {
    write::posted_comment(reader, item, &comment, &original_body)?;
    let account = sending_account(board, store);
    let github_sent_at = github.clock().at(sent_at);
    let key = UnsentKey {
        repository: item.repository.clone(),
        place: UnsentPlace::PostedEdit {
            comment: comment.clone(),
        },
    };
    let body_for_sending = body.clone();
    let comment_for_sending = comment.clone();
    let mut env = write::WriteEnv {
        github,
        settings: &context.refreshes.settings,
        store,
        reader,
        board,
    };
    let before_send = |subject: &NodeId, began: OffsetDateTime| {
        let sending = PendingCommentCheck {
            key: key.clone(),
            revision,
            subject: subject.clone(),
            account: account.clone(),
            since: whole_second_since(began, github_sent_at),
            sent_at,
            body: body_for_sending.clone(),
            close: None,
            target: PendingWriteTarget::PostedEdit {
                comment: comment_for_sending.clone(),
            },
        };
        store.save_pending_comment_check(&sending)
    };
    let on_refused = |board: &mut StatusBoard, _: &Error| {
        report_store_error(board, store.clear_sending_comment(key.clone(), revision));
    };
    match write::update_issue_comment(&mut env, (item, &comment, &body), before_send, on_refused) {
        Ok(accepted) => {
            let place = UnsentPlace::PostedEdit { comment };
            write::save_posted_edit(env.store, item, accepted, (&place, revision, sent_at))
                .inspect_err(|problem| env.board.problem(problem.clone()))
                .map(|()| {
                    env.board.changed(&written_item(item));
                    None
                })
        }
        Err(write::SendFailure::Unconfirmed { .. }) => {
            env.board.changed(&written_item(item));
            Ok(Some(ReadBack::PostedEdit {
                revision,
                comment,
                body,
            }))
        }
        Err(write::SendFailure::Refused(problem)) if problem.kind == ErrorKind::NotFound => {
            refresh_item(&context.refreshes.fetching, reader, item);
            Err(Error::new(
                ErrorKind::NotFound,
                "This comment is no longer in the Conversation. Your edit was not saved.",
            ))
        }
        Err(write::SendFailure::BeforeSend(problem) | write::SendFailure::Refused(problem)) => {
            Err(problem)
        }
    }
}

/// Sends an edit of submitted review comment `comment` on PR `item` from `original_body` to `body`
/// (#1327). The cached comment must still be submitted and hold `original_body`; otherwise nothing goes
/// and the edit stays Unsent. An answer whose outcome GitHub leaves unknown reads the exact comment back
/// instead of sending again.
#[expect(
    clippy::too_many_lines,
    reason = "checking the cached comment, committing its sending record, posting the edit, and settling its outcome are one send"
)]
fn send_edit_submitted(
    ThreadParts {
        board,
        store,
        github,
    }: ThreadParts<'_>,
    context: &WriteContext<'_>,
    reader: &StoreReader,
    (item, comment, original_body, body, revision, sent_at): (
        &Item,
        PostedId,
        String,
        String,
        UnsentRevision,
        OffsetDateTime,
    ),
) -> Result<Option<ReadBack>, Error> {
    write::submitted_comment(reader, item, &comment, &original_body)?;
    let account = sending_account(board, store);
    let github_sent_at = github.clock().at(sent_at);
    let key = UnsentKey {
        repository: item.repository.clone(),
        place: UnsentPlace::SubmittedEdit {
            comment: comment.clone(),
        },
    };
    let body_for_sending = body.clone();
    let comment_for_sending = comment.clone();
    let mut env = write::WriteEnv {
        github,
        settings: &context.refreshes.settings,
        store,
        reader,
        board,
    };
    let before_send = |subject: &NodeId, began: OffsetDateTime| {
        let sending = PendingCommentCheck {
            key: key.clone(),
            revision,
            subject: subject.clone(),
            account: account.clone(),
            since: whole_second_since(began, github_sent_at),
            sent_at,
            body: body_for_sending.clone(),
            close: None,
            target: PendingWriteTarget::SubmittedEdit {
                comment: comment_for_sending.clone(),
            },
        };
        store.save_pending_comment_check(&sending)
    };
    let on_refused = |board: &mut StatusBoard, _: &Error| {
        report_store_error(board, store.clear_sending_comment(key.clone(), revision));
    };
    match write::update_submitted_review_comment(
        &mut env,
        (item, &comment, &body),
        before_send,
        on_refused,
    ) {
        Ok(accepted) => {
            let place = UnsentPlace::SubmittedEdit { comment };
            keep_review_write(
                ThreadParts {
                    board: env.board,
                    store,
                    github,
                },
                context,
                item,
                (accepted, &place, revision, sent_at),
            )
            .map(|()| None)
        }
        Err(write::SendFailure::Unconfirmed { .. }) => {
            env.board.changed(&written_item(item));
            Ok(Some(ReadBack::SubmittedEdit {
                revision,
                comment,
                body,
            }))
        }
        Err(write::SendFailure::Refused(problem)) if problem.kind == ErrorKind::NotFound => {
            context
                .refreshes
                .fetching
                .fetch_pull_request(item.repository.clone(), item.number);
            Err(Error::new(
                ErrorKind::NotFound,
                "This comment is no longer in the PR. Your edit was not saved.",
            ))
        }
        Err(write::SendFailure::BeforeSend(problem) | write::SendFailure::Refused(problem)) => {
            Err(problem)
        }
    }
}

/// Sends an edit of item `item`'s title and body at once (#1328). The cached item must still hold the
/// text the edit began with; otherwise nothing goes and the edit stays Unsent. Each part goes only when
/// it changed. An answer whose outcome GitHub leaves unknown reads the item back by its node ID instead
/// of sending again.
#[expect(
    clippy::too_many_lines,
    reason = "checking the cached item, committing its sending record, posting the edit, and settling its outcome are one send"
)]
fn send_edit_item(
    ThreadParts {
        board,
        store,
        github,
    }: ThreadParts<'_>,
    context: &WriteContext<'_>,
    reader: &StoreReader,
    (item, original_title, original_body, title, body, title_revision, body_revision, sent_at): (
        &Item,
        String,
        String,
        String,
        String,
        UnsentRevision,
        UnsentRevision,
        OffsetDateTime,
    ),
) -> Result<Option<ReadBack>, Error> {
    write::item_title_body(reader, item, &original_title, &original_body)?;
    let account = sending_account(board, store);
    let github_sent_at = github.clock().at(sent_at);
    let title_place = UnsentPlace::ItemTitle {
        number: item.number,
    };
    let body_place = UnsentPlace::ItemBody {
        number: item.number,
    };
    let key = UnsentKey {
        repository: item.repository.clone(),
        place: body_place.clone(),
    };
    let (title_for_sending, body_for_sending) = (title.clone(), body.clone());
    let mut env = write::WriteEnv {
        github,
        settings: &context.refreshes.settings,
        store,
        reader,
        board,
    };
    let before_send = |subject: &NodeId, began: OffsetDateTime| {
        let sending = PendingCommentCheck {
            key: key.clone(),
            revision: body_revision,
            subject: subject.clone(),
            account: account.clone(),
            since: whole_second_since(began, github_sent_at),
            sent_at,
            body: body_for_sending.clone(),
            close: None,
            target: PendingWriteTarget::ItemEdit {
                title: title_for_sending.clone(),
                body: body_for_sending.clone(),
                title_revision,
                body_revision,
            },
        };
        store.save_pending_comment_check(&sending)
    };
    let on_refused = |board: &mut StatusBoard, _: &Error| {
        report_store_error(
            board,
            store.clear_sending_comment(key.clone(), body_revision),
        );
    };
    let changed_title = (title != original_title).then_some(title.as_str());
    let changed_body = if normalized_markdown(&body) == normalized_markdown(&original_body) {
        None
    } else {
        Some(body.as_str())
    };
    match write::update_item_with(
        &mut env,
        (item, changed_title, changed_body),
        (title.as_str(), body.as_str()),
        before_send,
        on_refused,
    ) {
        Ok(accepted) => write::save_item_edit(
            env.store,
            item,
            accepted,
            &title_place,
            title_revision,
            &body_place,
            body_revision,
            sent_at,
        )
        .inspect_err(|problem| env.board.problem(problem.clone()))
        .map(|()| {
            env.board.changed(&written_item(item));
            None
        }),
        Err(write::SendFailure::Unconfirmed { .. }) => {
            env.board.changed(&written_item(item));
            Ok(Some(ReadBack::ItemEdit {
                title_revision,
                body_revision,
                title,
                body,
            }))
        }
        Err(write::SendFailure::Refused(problem)) if problem.kind == ErrorKind::NotFound => {
            refresh_item(&context.refreshes.fetching, reader, item);
            Err(Error::new(
                ErrorKind::NotFound,
                "This item is no longer on GitHub. Your edit was not saved.",
            ))
        }
        Err(write::SendFailure::BeforeSend(problem) | write::SendFailure::Refused(problem)) => {
            Err(problem)
        }
    }
}

fn send_thread(
    ThreadParts {
        board,
        store,
        github,
    }: ThreadParts<'_>,
    context: &WriteContext<'_>,
    reader: &StoreReader,
    (item, thread, action, sent_at): (&Item, &ThreadId, ThreadAction, OffsetDateTime),
) -> Result<Option<ReadBack>, Error> {
    let mut env = write::WriteEnv {
        github,
        settings: &context.refreshes.settings,
        store,
        reader,
        board,
    };
    match write::change_thread(&mut env, item, thread, action) {
        Ok(state) => keep_thread(env.board, store, (item, &state, sent_at)).map(|()| None),
        Err(write::SendFailure::Unconfirmed { .. }) => Ok(Some(ReadBack::Thread {
            thread: thread.clone(),
            action,
            retried: false,
        })),
        Err(write::SendFailure::BeforeSend(problem) | write::SendFailure::Refused(problem)) => {
            Err(problem)
        }
    }
}

fn send_viewed(
    ThreadParts {
        board,
        store,
        github,
    }: ThreadParts<'_>,
    context: &WriteContext<'_>,
    reader: &StoreReader,
    (item, path, action): (&Item, &str, ViewedAction),
) -> Result<Option<ReadBack>, Error> {
    let snapshot_head = match write::viewed_state(reader, item, path) {
        Ok((head, _)) => head,
        Err(problem) => {
            board.problem(problem.clone());
            return Err(problem);
        }
    };
    let mut env = write::WriteEnv {
        github,
        settings: &context.refreshes.settings,
        store,
        reader,
        board,
    };
    match write::change_viewed(&mut env, item, (path, &snapshot_head, action)) {
        Ok(state) => keep_viewed(
            env.board,
            store,
            context.refreshes,
            (item, path, &snapshot_head, state),
        )
        .map(|()| None),
        Err(write::SendFailure::Unconfirmed { .. }) => Ok(Some(ReadBack::Viewed {
            path: path.to_owned(),
            action,
            retried: false,
            snapshot_head,
        })),
        Err(write::SendFailure::BeforeSend(problem) | write::SendFailure::Refused(problem)) => {
            env.board.problem(problem.clone());
            Err(problem)
        }
    }
}

/// Whether a close belongs to a Comment and close follow-up whose failure a restart must resume as
/// Failed, rather than a close asked for on its own. Named so a call never passes a bare `true` or
/// `false` for it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CloseTracked {
    /// The close is tracked: its Checking and Failed records are kept.
    Tracked,
    /// The close is untracked: nothing is recorded for a restart to resume.
    Untracked,
}

impl CloseTracked {
    /// Whether the close is tracked.
    fn is_tracked(self) -> bool {
        self == Self::Tracked
    }

    /// The close action a tracked read-back carries, and nothing for an untracked one.
    fn comment_close(self, action: &CloseAction) -> Option<CloseAction> {
        (self.is_tracked()).then(|| action.clone())
    }
}

fn send_close_action(
    ThreadParts {
        board,
        store,
        github,
    }: ThreadParts<'_>,
    context: &WriteContext<'_>,
    reader: &StoreReader,
    (item, action, sent_at, tracked_comment_close): (
        &Item,
        CloseAction,
        OffsetDateTime,
        CloseTracked,
    ),
) -> Result<Option<ReadBack>, Error> {
    let record_failure = |board: &mut StatusBoard, problem: &Error| {
        record_close_failure(
            board,
            store,
            (item, &action, sent_at, tracked_comment_close, problem),
        );
    };
    github.asking(close_request(item), || {
        send_close_action_inner(
            ThreadParts {
                board,
                store,
                github,
            },
            context,
            reader,
            (item, &action, sent_at, tracked_comment_close),
            &record_failure,
        )
    })
}

/// Sends one close inside the write gate: resolves it, commits the Checking record, sends it, and
/// settles the outcome, recording a tracked comment close's failure as it goes.
#[expect(
    clippy::too_many_arguments,
    reason = "the close, its item and time, and the failure recorder name one send"
)]
fn send_close_action_inner(
    parts: ThreadParts<'_>,
    context: &WriteContext<'_>,
    reader: &StoreReader,
    (item, action, sent_at, tracked_comment_close): (
        &Item,
        &CloseAction,
        OffsetDateTime,
        CloseTracked,
    ),
    record_failure: &dyn Fn(&mut StatusBoard, &Error),
) -> Result<Option<ReadBack>, Error> {
    let ThreadParts {
        board,
        store,
        github,
    } = parts;
    let mut env = write::WriteEnv {
        github,
        settings: &context.refreshes.settings,
        store,
        reader,
        board,
    };
    let close = match write::resolve_close(&env, (item, action.clone())) {
        Ok(close) => close,
        Err(problem) => {
            record_failure(env.board, &problem);
            return Err(problem);
        }
    };
    let mut store_commit_failed = false;
    let before_send = checking_close(
        store,
        (item, action, sent_at, &close, tracked_comment_close),
        &mut store_commit_failed,
    );
    match write::close_item(&mut env, (item, &close), before_send, |board, problem| {
        record_failure(board, problem);
    }) {
        Ok(observed) => keep_close(
            env.board,
            store,
            context,
            (item, observed, Some(sent_at), CloseRowUpdate::Clear),
        )
        .map(|()| None),
        Err(write::SendFailure::Unconfirmed { subject, .. }) => {
            if tracked_comment_close.is_tracked() {
                env.board.changed(&written_item(item));
            }
            Ok(Some(ReadBack::Close {
                subject,
                close,
                comment_close: tracked_comment_close.comment_close(action),
            }))
        }
        Err(write::SendFailure::BeforeSend(problem)) => {
            if !store_commit_failed {
                record_failure(env.board, &problem);
            }
            Err(problem)
        }
        Err(write::SendFailure::Refused(problem)) => Err(problem),
    }
}

/// Records a tracked comment close's failure as Failed, so a restart resumes it as a failed close
/// rather than losing why it didn't close.
fn record_close_failure(
    board: &mut StatusBoard,
    store: &Store,
    (item, action, sent_at, tracked, problem): (
        &Item,
        &CloseAction,
        OffsetDateTime,
        CloseTracked,
        &Error,
    ),
) {
    if !tracked.is_tracked() {
        return;
    }
    let failed = PendingCommentClose {
        repository: item.repository.clone(),
        number: item.number,
        action: action.clone(),
        sent_at,
        phase: PendingClosePhase::Failed {
            message: problem.message.clone(),
            resets_at: error_resets_at(problem),
        },
    };
    report_store_error(board, store.save_pending_comment_close(&failed));
    board.changed(&written_item(item));
}

/// The `before_send` a Comment and close commits as Checking, or nothing when no close is tracked. A
/// failed commit sets `failed`, so the send's own failure isn't recorded twice.
fn checking_close<'a>(
    store: &'a Store,
    (item, action, sent_at, close, tracked): (
        &'a Item,
        &'a CloseAction,
        OffsetDateTime,
        &'a Close,
        CloseTracked,
    ),
    failed: &'a mut bool,
) -> impl FnMut(&NodeId) -> Result<(), Error> + 'a {
    move |subject: &NodeId| {
        if !tracked.is_tracked() {
            return Ok(());
        }
        let checking = PendingCommentClose {
            repository: item.repository.clone(),
            number: item.number,
            action: action.clone(),
            sent_at,
            phase: PendingClosePhase::Checking {
                subject: subject.clone(),
                target: close.to_resolved(),
            },
        };
        store
            .save_pending_comment_close(&checking)
            .inspect_err(|_| {
                *failed = true;
            })
    }
}

/// Sends a comment on `item`, with its sending record committed before transport and its read-back
/// returned when GitHub leaves the outcome unknown.
fn send_comment(
    ThreadParts {
        board,
        store,
        github,
    }: ThreadParts<'_>,
    settings: &LatestReader<SettingsView>,
    reader: &StoreReader,
    (item, body, revision, close, sent_at): (
        &Item,
        String,
        UnsentRevision,
        Option<CloseAction>,
        OffsetDateTime,
    ),
) -> Result<Option<ReadBack>, Error> {
    let account = sending_account(board, store);
    let github_sent_at = github.clock().at(sent_at);
    let key = UnsentKey::conversation(item.repository.clone(), item.number);
    let before_send = |subject: &NodeId, began: OffsetDateTime| {
        if let Some(action) = &close {
            write::validate_local_close(reader, item, action)?;
        }
        let since = whole_second_since(began, github_sent_at);
        let sending = PendingCommentCheck {
            key: key.clone(),
            revision,
            subject: subject.clone(),
            account: account.clone(),
            since,
            sent_at,
            body: body.clone(),
            close: close.clone(),
            target: PendingWriteTarget::Conversation,
        };
        store.save_pending_comment_check(&sending)
    };
    let mut env = write::WriteEnv {
        github,
        settings,
        store,
        reader,
        board,
    };
    let on_refused = |board: &mut StatusBoard, _: &Error| {
        report_store_error(board, store.clear_sending_comment(key.clone(), revision));
    };
    match write::post_comment(&mut env, (item, &body), before_send, on_refused) {
        Ok(comment) => {
            keep_comment(env.board, store, item, (comment, revision, sent_at, close)).map(|()| None)
        }
        Err(write::SendFailure::Unconfirmed { subject, began }) => {
            let since = whole_second_since(began, github_sent_at);
            env.board.changed(&written_item(item));
            Ok(Some(ReadBack::Comment {
                revision,
                subject,
                account,
                since,
                body,
                close,
            }))
        }
        Err(write::SendFailure::BeforeSend(problem) | write::SendFailure::Refused(problem)) => {
            Err(problem)
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "each asked write action sends through its own sender here, so a new action's send is reviewed in one place"
)]
fn send_write(
    ThreadParts {
        board,
        store,
        github,
    }: ThreadParts<'_>,
    context: WriteContext<'_>,
    request: (&StoreReader, WriteAsk),
) -> Option<PendingWrite> {
    let (
        reader,
        WriteAsk {
            item,
            action,
            sent_at,
            wait,
        },
    ) = request;
    let settings = &context.refreshes.settings;
    let result = match action {
        WriteAction::Comment {
            body,
            revision,
            close,
        } => send_comment(
            ThreadParts {
                board,
                store,
                github,
            },
            settings,
            reader,
            (&item, body, revision, close, sent_at),
        ),
        WriteAction::Close(action) => {
            let tracked_comment_close = if matches!(
                store.pending_comment_close(&item.repository, item.number),
                Ok(Some(saved)) if saved.action == action
            ) {
                CloseTracked::Tracked
            } else {
                CloseTracked::Untracked
            };
            send_close_action(
                ThreadParts {
                    board,
                    store,
                    github,
                },
                &context,
                reader,
                (&item, action, sent_at, tracked_comment_close),
            )
        }
        WriteAction::Thread { thread, action } => send_thread(
            ThreadParts {
                board,
                store,
                github,
            },
            &context,
            reader,
            (&item, &thread, action, sent_at),
        ),
        WriteAction::Viewed { path, action } => send_viewed(
            ThreadParts {
                board,
                store,
                github,
            },
            &context,
            reader,
            (&item, &path, action),
        ),
        WriteAction::NewThread {
            prepared,
            body,
            revision,
            mode,
        } => match mode {
            SendMode::PendingReview => send_new_thread(
                ThreadParts {
                    board,
                    store,
                    github,
                },
                &context,
                reader,
                (&item, &prepared, body, revision, sent_at),
            ),
            SendMode::CommentNow => send_comment_now_thread(
                ThreadParts {
                    board,
                    store,
                    github,
                },
                &context,
                reader,
                (&item, &prepared, body, revision, sent_at),
            ),
        },
        WriteAction::Reply {
            thread,
            body,
            revision,
            mode,
        } => match mode {
            SendMode::PendingReview => send_review_reply(
                ThreadParts {
                    board,
                    store,
                    github,
                },
                &context,
                reader,
                (&item, thread, body, revision, sent_at),
            ),
            SendMode::CommentNow => send_comment_now_reply(
                ThreadParts {
                    board,
                    store,
                    github,
                },
                &context,
                reader,
                (&item, thread, body, revision, sent_at),
            ),
        },
        WriteAction::Submit {
            target,
            event,
            body,
            revision,
        } => send_submit(
            ThreadParts {
                board,
                store,
                github,
            },
            &context,
            reader,
            (&item, target, event, body, revision, sent_at),
        ),
        WriteAction::Discard { review } => send_discard(
            ThreadParts {
                board,
                store,
                github,
            },
            &context,
            reader,
            (&item, &review, sent_at),
        ),
        WriteAction::DeleteDraft {
            draft,
            original_body,
        } => {
            let env = write::WriteEnv {
                github,
                settings: &context.refreshes.settings,
                store,
                reader,
                board,
            };
            send_delete_draft(env, &item, (draft, &original_body, sent_at))
        }
        WriteAction::EditDraft {
            draft,
            original_body,
            body,
            revision,
        } => send_edit_draft(
            ThreadParts {
                board,
                store,
                github,
            },
            &context,
            reader,
            (&item, draft, original_body, body, revision, sent_at),
        ),
        WriteAction::EditPosted {
            comment,
            original_body,
            body,
            revision,
        } => send_edit_posted(
            ThreadParts {
                board,
                store,
                github,
            },
            &context,
            reader,
            (&item, comment, original_body, body, revision, sent_at),
        ),
        WriteAction::EditItem {
            original_title,
            original_body,
            title,
            body,
            title_revision,
            body_revision,
        } => send_edit_item(
            ThreadParts {
                board,
                store,
                github,
            },
            &context,
            reader,
            (
                &item,
                original_title,
                original_body,
                title,
                body,
                title_revision,
                body_revision,
                sent_at,
            ),
        ),
        WriteAction::EditSubmitted {
            comment,
            original_body,
            body,
            revision,
        } => send_edit_submitted(
            ThreadParts {
                board,
                store,
                github,
            },
            &context,
            reader,
            (&item, comment, original_body, body, revision, sent_at),
        ),
    };
    match result {
        Ok(Some(read_back)) => {
            return Some(PendingWrite {
                item,
                sent_at,
                wait: Some(wait),
                read_back,
            });
        }
        Ok(None) => answer(&wait.reply, Ok(())),
        Err(problem) => {
            if problem.kind.speaks_for_all_of_github() {
                context
                    .syncs
                    .after_fetch_failure(&problem, context.status_due);
                tell_problem(board, problem.clone(), store);
            }
            answer(&wait.reply, Err(problem));
        }
    }
    None
}

/// Connects, then refreshes and runs the syncs the app asks for, until the session stops it. With no token
/// `board` shows why, and the thread reads it again as `until_connected` says.
pub(super) fn watch(
    board: &mut StatusBoard,
    (store, reader): (&Store, &StoreReader),
    access: GitHubAccess,
    refreshes: &Refreshes,
) {
    let Some(connected) = until_connected(board, store, access, refreshes) else {
        return;
    };
    run_watch(board, (store, reader), refreshes, connected);
}

/// Runs a connected GitHub thread's turns until the session stops it. Split from `watch` so the loop
/// has no early return before it: with both in one function, rustc's coverage counters for the
/// `Turn::Refresh` arm went negative for a run that stopped before the loop.
#[expect(
    clippy::too_many_lines,
    reason = "each turn the loop takes settles in place, so the order a turn's news reaches the board, syncs, and readers stays visible in one place"
)]
fn run_watch(
    board: &mut StatusBoard,
    (store, reader): (&Store, &StoreReader),
    refreshes: &Refreshes,
    connected: Connected,
) {
    let Connected { github, mut syncs } = connected;
    board.hour_points(github.hour_points());
    board.points_back(github.points_back());
    let intervals = refreshes.intervals;
    // A visibility GitHub couldn't answer waits as long as the next status check, which shows it back.
    let mut writes = WriteJudge::new(intervals.status);
    let mut due = Due::starting_at(Instant::now(), intervals);
    let mut schedule = RefreshTracker::for_open(store, &syncs, intervals.repository);
    let mut pending = ReadBackQueue::load_persisted(store, board);
    schedule.publish(
        ThreadParts {
            board,
            store,
            github: &github,
        },
        &syncs,
        due.repository,
    );
    loop {
        if pending.stop_if_requested(board, refreshes) {
            return;
        }
        if pending.run_next(
            ThreadParts {
                board,
                store,
                github: &github,
            },
            WriteContext {
                refreshes,
                syncs: &mut syncs,
                status_due: due.status,
            },
            reader,
        ) {
            continue;
        }
        writes.follow(
            ThreadParts {
                board,
                store,
                github: &github,
            },
            &refreshes.listed(),
        );
        match refreshes.next_turn(&github, &mut syncs, due) {
            Turn::Stop => return,
            Turn::Stopped(problem) => {
                board.stopped(problem);
                return;
            }
            Turn::Refresh => {
                refresh(board, store, &github);
                due.status = Instant::now() + intervals.status;
            }
            Turn::RefreshRepository => {
                syncs.refresh_open(store);
                due.repository = RefreshWindow::starting_now(intervals.repository);
            }
            // Only asking who is signed in sets the status back online, so offline a click asks that first,
            // and the status bar says "Connecting…" until GitHub answers. While GitHub stays away, the syncs
            // keep waiting for the next status check. While the rate limit's gate holds, it asks nothing.
            Turn::RefreshNow => refresh_now(
                board,
                store,
                &github,
                refreshes,
                &mut syncs,
                &mut due,
                intervals,
                &mut pending,
            ),
            Turn::Write(ask, reader) => pending.write(
                ThreadParts {
                    board,
                    store,
                    github: &github,
                },
                WriteContext {
                    refreshes,
                    syncs: &mut syncs,
                    status_due: due.status,
                },
                (&reader, ask),
            ),
            Turn::Opened(repository) => {
                schedule.opened(board, store, repository);
                due.repository = RefreshWindow::starting_now(intervals.repository);
            }
            Turn::Problem(problem) => board.problem(problem),
            // The board hears of it below, as after each turn.
            Turn::CheckHour | Turn::Asked => {}
            Turn::Fetch(fetched) => {
                fetched_turn(
                    ThreadParts {
                        board,
                        store,
                        github: &github,
                    },
                    refreshes,
                    (&mut syncs, &due),
                    (&fetched, &github),
                );
            }
            Turn::ViewedPage(job) => {
                viewed_turn(
                    ThreadParts {
                        board,
                        store,
                        github: &github,
                    },
                    refreshes,
                    (&mut syncs, &due),
                    (job, &github),
                );
            }
            Turn::FetchUnstored(item, reply) => {
                fetch_unstored_turn(
                    ThreadParts {
                        board,
                        store,
                        github: &github,
                    },
                    refreshes,
                    (&mut syncs, &due),
                    (item, reply, &github),
                );
            }
            // GitHub's answer to a search typed in the Inbox (#465).
            Turn::Search(request) => answer(
                &request.reply,
                searched(Searching {
                    board: &mut *board,
                    store,
                    github: &github,
                    queue: refreshes,
                    syncs: &mut syncs,
                    due: &due,
                    request: &request,
                }),
            ),
            // What the placeholders an Inbox search left say (#466).
            Turn::FillPlaceholders {
                repository,
                numbers,
                reply,
            } => {
                let Filled { handled, problem } = {
                    let read = Reading {
                        github: &github,
                        queue: refreshes,
                        syncs: &syncs,
                    };
                    fill_placeholders(
                        board,
                        store,
                        &read,
                        Placeholders {
                            repository: &repository,
                            numbers: &numbers,
                        },
                    )
                };
                #[expect(
                    clippy::let_underscore_must_use,
                    reason = "this fails only if the caller has gone, and nobody then asks for the rest"
                )]
                let _ = reply.send(Ok(handled));
                if let Some(problem) = problem {
                    syncs.after_fetch_failure(&problem, due.status);
                    tell_problem(board, problem, store);
                }
            }
            // A Workbench lists nothing until Tsugiki knows who the user is, and no event tells the window
            // when it learns that. So a sync waits for it, and its first save then shows the rows.
            Turn::SyncStep if !matches!(store.last_login(), Ok(Some(_))) => {
                syncs.wait_until(due.status);
            }
            Turn::SyncStep => {
                syncs.begin_step(Instant::now());
                board.sync_activity(syncs.activity());
                schedule.starting_step(
                    ThreadParts {
                        board,
                        store,
                        github: &github,
                    },
                    &syncs,
                );
                match syncs.step(&github, store) {
                    Ok(progress) => {
                        schedule.after_step(&syncs, progress.as_ref(), &mut due.repository);
                        tell_progress(board, &refreshes.fetching, &syncs, progress);
                    }
                    // The next refresh shows whether GitHub is back, and the sync carries on from there.
                    Err(failure) => {
                        let given_up = syncs.after_failure(&failure, due.status);
                        tell_progress(board, &refreshes.fetching, &syncs, given_up);
                        tell_problem(board, failure.problem, store);
                    }
                }
            }
        }
        pause_if_blocked(board, &github, &mut syncs);
        board.sync_activity(syncs.activity());
        // Whichever turn asked GitHub, a sync, a read of what's on screen or the status, counts.
        board.hour_points(github.hour_points());
        board.points_back(github.points_back());
        schedule.publish(
            ThreadParts {
                board,
                store,
                github: &github,
            },
            &syncs,
            due.repository,
        );
    }
}

/// One `Fetch` turn: opens its Issue, reads its conversation, and stamps the read so a failed read waits
/// its minute.
fn fetched_turn(
    parts: ThreadParts<'_>,
    refreshes: &Refreshes,
    (syncs, due): (&mut Syncs, &Due),
    (fetched, github): (&Fetched, &GitHub),
) {
    let ThreadParts {
        board,
        store,
        github: _,
    } = parts;
    if let Fetched::Issue(item) = fetched {
        syncs.open_issue(&item.repository, item.number);
    }
    let read = Reading {
        github,
        queue: refreshes,
        syncs,
    };
    if let Err(problem) = read_conversation(board, store, &read, fetched) {
        syncs.after_fetch_failure(&problem, due.status);
        tell_problem(board, problem, store);
    }
    // A failed read waits its minute too, or the thread would ask GitHub again at once.
    (refreshes.on_screen.borrow_mut()).read(fetched.item(), Instant::now());
}

/// One `ViewedPage` turn: reads the page and tells the board when it fails.
fn viewed_turn(
    parts: ThreadParts<'_>,
    refreshes: &Refreshes,
    (syncs, due): (&mut Syncs, &Due),
    (job, github): (ViewedJob, &GitHub),
) {
    let ThreadParts {
        board,
        store,
        github: _,
    } = parts;
    let read = Reading {
        github,
        queue: refreshes,
        syncs,
    };
    if let Err(problem) = read_viewed_page(board, store, &read, job) {
        syncs.after_fetch_failure(&problem, due.status);
        tell_problem(board, problem, store);
    }
}

/// One `FetchUnstored` turn: fetches the item, answers whoever asked, and pauses the syncs on failure.
fn fetch_unstored_turn(
    parts: ThreadParts<'_>,
    refreshes: &Refreshes,
    (syncs, due): (&mut Syncs, &Due),
    (item, reply, github): (Item, Sender<ItemFetch>, &GitHub),
) {
    let ThreadParts {
        board,
        store,
        github: _,
    } = parts;
    let read = Reading {
        github,
        queue: refreshes,
        syncs,
    };
    let answer = fetch_unstored(board, store, &read, &item);
    if let Err(problem) = &answer {
        syncs.after_fetch_failure(problem, due.status);
    }
    let answer = answer.unwrap_or_else(|problem| {
        tell_problem(board, problem, store);
        ItemFetch::Unfetched {
            why: ItemUnfetched::Offline,
        }
    });
    #[expect(
        clippy::let_underscore_must_use,
        reason = "this fails only if the caller has gone, and nobody then shows the answer"
    )]
    let _ = reply.send(answer);
}

/// Handles a click's `RefreshNow`: asks who is signed in first while the gate holds nothing, puts the
/// open Repository first while offline, and otherwise refreshes every sync now. The session drops a
/// click until this is done, so `refresh_done` runs before the window hears the answer: a click once
/// the status says offline again asks again (#987).
#[expect(
    clippy::too_many_arguments,
    reason = "the click's parts, its due times, and the pending writes it may retry name one turn"
)]
fn refresh_now(
    board: &mut StatusBoard,
    store: &Store,
    github: &GitHub,
    refreshes: &Refreshes,
    syncs: &mut Syncs,
    due: &mut Due,
    intervals: crate::session::Intervals,
    pending: &mut ReadBackQueue,
) {
    let asked = (github.points_back().is_none() && board.asking_again())
        .then(|| asked_who(store, github, &board.status().account));
    let offline = asked
        .as_ref()
        .map_or_else(|| board.is_offline(), |asked| asked.account.is_offline());
    if asked.is_some() && !offline {
        due.status = Instant::now() + intervals.status;
    }
    if offline {
        syncs.put_open_first();
    } else {
        pending.retry_at = None;
        syncs.refresh_now();
    }
    due.repository = RefreshWindow::starting_now(intervals.repository);
    refreshes.refresh_done();
    if let Some(answer) = asked {
        board.set(answer);
    }
}

/// Freezes queued sync timers while GitHub is Offline, rate-limited, or otherwise unable to sync (#1215).
fn pause_if_blocked(board: &StatusBoard, github: &GitHub, syncs: &mut Syncs) {
    if !can_schedule_refresh(&board.status().account)
        || github.points_back().is_some()
        || syncs.is_paused()
    {
        syncs.pause_all(Instant::now());
    }
}

/// Whether automatic Workbench refreshes can run under `account`: not while Offline, reconnecting, waiting
/// for a token, refused, connecting or stopped (#1214).
fn can_schedule_refresh(account: &Account) -> bool {
    !account.is_offline()
        && !matches!(
            account,
            Account::Connecting
                | Account::ConnectingAs { .. }
                | Account::NoToken { .. }
                | Account::Refused { .. }
                | Account::Stopped
        )
}

/// Tracks whether the open Repository has finished a sync and publishes its automatic Workbench refresh
/// schedule on the status board (#1214).
struct RefreshTracker {
    has_synced: bool,
    interval: Duration,
}

impl RefreshTracker {
    fn for_open(store: &Store, syncs: &Syncs, interval: Duration) -> Self {
        let has_synced = syncs
            .open_repository()
            .is_some_and(|repository| matches!(store.sync_state(repository), Ok(Some(_))));
        Self {
            has_synced,
            interval,
        }
    }

    fn opened(&mut self, board: &mut StatusBoard, store: &Store, repository: RepositoryName) {
        self.has_synced = announce_last_sync(board, store, repository);
    }

    fn after_step(
        &mut self,
        syncs: &Syncs,
        progress: Option<&Progress>,
        window: &mut RefreshWindow,
    ) {
        if let Some(Progress::Finished(last_sync)) = progress
            && syncs.is_open(&last_sync.repository)
        {
            self.has_synced = true;
            *window = RefreshWindow::starting_now(self.interval);
        }
    }

    fn starting_step(&self, parts: ThreadParts<'_>, syncs: &Syncs) {
        if self.can_publish(parts.board, parts.github, syncs)
            && syncs.will_step_open_refresh()
            && let Some(repository) = syncs.open_repository()
            && let Some(elapsed) = syncs.open_elapsed()
        {
            parts.board.refresh_schedule(Some(RefreshSchedule {
                repository: repository.clone(),
                state: RefreshState::Running(elapsed),
            }));
        }
    }

    fn publish(&self, parts: ThreadParts<'_>, syncs: &Syncs, window: RefreshWindow) {
        let schedule = self
            .can_publish(parts.board, parts.github, syncs)
            .then(|| {
                let repository = syncs.open_repository()?.clone();
                let state = match syncs.open_refresh() {
                    Some(OpenRefresh::Queued) => RefreshState::Queued,
                    Some(OpenRefresh::Running(elapsed)) => RefreshState::Running(elapsed),
                    None => RefreshState::Scheduled {
                        started: window.started,
                        due: window.due,
                    },
                };
                Some(RefreshSchedule { repository, state })
            })
            .flatten();
        parts.board.refresh_schedule(schedule);
    }

    fn can_publish(&self, board: &StatusBoard, github: &GitHub, syncs: &Syncs) -> bool {
        self.has_synced
            && can_schedule_refresh(&board.status().account)
            && github.points_back().is_none()
            && !syncs.is_paused()
    }
}

/// What an answer to a typed Inbox search needs (#465).
struct Searching<'a> {
    board: &'a mut StatusBoard,
    store: &'a Store,
    github: &'a GitHub,
    queue: &'a Refreshes,
    syncs: &'a mut Syncs,
    due: &'a Due,
    request: &'a InboxSearchAsk,
}

/// Runs the typed Inbox search and lets the window know when its rows change or the search fails.
fn searched(parts: Searching<'_>) -> Result<(), Error> {
    let Searching {
        board,
        store,
        github,
        queue,
        syncs,
        due,
        request,
    } = parts;
    match keep_search(github, store, queue, request) {
        Ok(change) => {
            if let Some(change) = change {
                board.changed(&change);
            }
            Ok(())
        }
        Err(problem) => {
            if problem.kind.speaks_for_all_of_github() {
                syncs.after_fetch_failure(&problem, due.status);
                tell_problem(board, problem.clone(), store);
            } else {
                log::warn!(
                    "GitHub wouldn't answer the Inbox search in {}: {}",
                    request.repository,
                    problem.message
                );
            }
            Err(problem)
        }
    }
}

/// GitHub's answer to the Inbox search `search` kept for the Inbox, and the change the window hears so it
/// reads the rows again (#465). Nothing when a newer query waits, whose answer alone counts.
fn keep_search(
    github: &GitHub,
    store: &Store,
    queue: &Refreshes,
    search: &InboxSearchAsk,
) -> Result<Option<Change>, Error> {
    let asked = Asking::Search {
        repository: search.repository.clone(),
    };
    let answer = github.asking(asked, || {
        github.search_inbox(&search.repository, &search.text)
    })?;
    if queue.newer_search(&search.repository, &search.text) {
        return Ok(None);
    }
    store.save_inbox_search(&search.repository, &search.text, answer)?;
    Ok(Some(Change {
        repository: search.repository.clone(),
        items: Vec::new(),
    }))
}

/// The placeholders an Inbox shows, which the user scrolled to, and the Repository they are in (#466).
pub(super) struct Placeholders<'a> {
    pub(super) repository: &'a RepositoryName,
    pub(super) numbers: &'a [u32],
}

/// What a fill did: the numbers it handled, which the window then keeps quiet, and the problem that stopped
/// it, if one did (#466).
pub(super) struct Filled {
    pub(super) handled: Vec<u32>,
    pub(super) problem: Option<Error>,
}

/// Fetches what the placeholders `numbers` of `repository` say, a batch of `PLACEHOLDER_BATCH` at a time,
/// and saves them in the cache (#466). The Inbox reads them on the next `changed`, and they stay after the
/// search is cleared. A batch GitHub shrank after a 502 leaves the rest to the next batch here, so a fill
/// covers every number it was given. A number GitHub has nothing under, or refuses alone, counts as handled
/// and keeps its placeholder until a later search, and says so in the log alone. A number the store already
/// holds, or this thread answered before, costs no request.
pub(super) fn fill_placeholders(
    board: &mut StatusBoard,
    store: &Store,
    read: &Reading<'_>,
    placeholders: Placeholders<'_>,
) -> Filled {
    let Placeholders {
        repository,
        numbers,
    } = placeholders;
    let (mut handled, mut remaining): (Vec<u32>, Vec<u32>) =
        (numbers.iter().copied()).partition(|number| read.queue.was_filled(repository, *number));
    match store.numbers_lacking(repository, &remaining) {
        Ok(lacking) => {
            let lacking: HashSet<u32> = lacking.into_iter().collect();
            handled.extend(
                (remaining.iter())
                    .copied()
                    .filter(|number| !lacking.contains(number)),
            );
            read.queue.mark_filled(repository, &handled);
            remaining.retain(|number| lacking.contains(number));
        }
        Err(problem) => log::warn!(
            "Tsugiki couldn't check whether {} holds the Inbox's placeholders: {}",
            repository,
            problem.message
        ),
    }
    while !remaining.is_empty() {
        let batch = match read
            .github
            .fetch_items(repository, &remaining, PLACEHOLDER_BATCH)
        {
            Ok(batch) => batch,
            Err(problem) => {
                return Filled {
                    handled,
                    problem: Some(problem),
                };
            }
        };
        let asked = batch.asked_for.min(remaining.len());
        let asked_numbers: Vec<u32> = remaining.drain(..asked).collect();
        if let Err(problem) = save_batch(
            board,
            store,
            read,
            (repository, &asked_numbers, batch.items),
        ) {
            return Filled {
                handled,
                problem: Some(problem),
            };
        }
        // Each number the batch asked for is answered, with an item or with nothing, so it asks nothing
        // again this session.
        read.queue.mark_filled(repository, &asked_numbers);
        handled.extend(asked_numbers);
    }
    Filled {
        handled,
        problem: None,
    }
}

/// Saves one fetched batch of placeholders for `repository`, telling the window and the Mirror worker
/// what it touched. `asked_numbers` names what the batch asked for, in order.
fn save_batch(
    board: &mut StatusBoard,
    store: &Store,
    read: &Reading<'_>,
    (repository, asked_numbers, items): (&RepositoryName, &[u32], Vec<Numbered>),
) -> Result<(), Error> {
    let mut issues = Vec::new();
    let mut issue_activity = Vec::new();
    let mut pull_requests = Vec::new();
    for (number, numbered) in asked_numbers.iter().zip(items) {
        match numbered {
            Numbered::Issue(facts, activity) => {
                issues.push(facts);
                issue_activity.push(activity);
            }
            Numbered::PullRequest(facts, activity) => {
                pull_requests.push((*facts, activity));
            }
            Numbered::Missing => {
                log::warn!("GitHub has no #{number} of {repository}, which a search found");
            }
            // `fetch_items` logged what GitHub refused.
            Numbered::Hidden => {}
        }
    }
    let mut touched: Vec<u32> = issues.iter().map(|issue| issue.number).collect();
    touched.extend(pull_requests.iter().map(|(facts, _)| facts.number));
    if touched.is_empty() {
        return Ok(());
    }
    store.save_fetched_items(repository, (issues, issue_activity), pull_requests)?;
    let change = Change {
        repository: repository.clone(),
        items: touched,
    };
    hand_over_heads(&read.queue.fetching, read.syncs, &change);
    board.changed(&change);
    Ok(())
}

/// Tells the window and the Mirror worker what the sync queue's `progress` says, if anything. A step's news
/// comes this way, and so does that of a step a given-up sync saved before its place failed to save.
fn tell_progress(
    board: &mut StatusBoard,
    fetching: &Fetching,
    syncs: &Syncs,
    progress: Option<Progress>,
) {
    match progress {
        Some(Progress::Changed(change)) => {
            if !change.items.is_empty() {
                hand_over_heads(fetching, syncs, &change);
            }
            board.changed(&change);
        }
        Some(Progress::Finished(last_sync)) => {
            board.repository_sync_changed(&last_sync.repository);
            board.last_sync(&last_sync);
        }
        Some(Progress::Recorded(repository)) => board.repository_sync_changed(&repository),
        None => {}
    }
}

/// Has the session hand the Mirror worker what the rules want of the Repository whose facts were `saved`,
/// then the heads saved, if the window opened it since launch. Only those Repositories sync.
fn hand_over_heads(fetching: &Fetching, syncs: &Syncs, saved: &Change) {
    if syncs.was_opened(&saved.repository) {
        fetching.facts_saved(saved.clone());
    }
}

/// An Issue's or a PR's content, as GitHub answered.
enum Content {
    Issue(IssueContent),
    /// A PR's, GitHub's `updatedAt` for it at the read, its commit pair / `mergeable` observation, its
    /// head's checks when the read asked for them, and what it learned of its Viewed files.
    PullRequest(
        Box<(
            PullRequestContent,
            OffsetDateTime,
            MergeObservation,
            ChecksRead,
            ViewedRead,
        )>,
    ),
}

fn record_displayed(
    syncs: &mut Syncs,
    repository: &RepositoryName,
    surface: DisplayedSurface,
    numbers: Vec<u32>,
) {
    use crate::sync::InboxDisplay;

    match surface {
        DisplayedSurface::Workbench => {
            syncs.set_displayed_workbench(repository, numbers);
        }
        DisplayedSurface::Inbox { append } => {
            let mode = if append {
                InboxDisplay::Append
            } else {
                InboxDisplay::Replace
            };
            syncs.set_displayed_inbox(repository, mode, numbers);
        }
        DisplayedSurface::Issue(issue) => {
            syncs.set_displayed_issue(repository, issue, numbers);
        }
    }
}

fn record_screen_move(syncs: &mut Syncs, moved: &ScreenMove) {
    match moved {
        ScreenMove::Closed(item) => syncs.closed_issue(&item.repository, item.number),
        ScreenMove::WindowLoaded => syncs.clear_displayed(),
        ScreenMove::Opened(_)
        | ScreenMove::Hid(_)
        | ScreenMove::Showed(_)
        | ScreenMove::WindowHid
        | ScreenMove::WindowShowed => {}
    }
}

/// What a read of a conversation asks: GitHub, the thread's queue, whose demands for the same read share
/// it, and the Mirror worker with the syncs, which say whose wants a PR's Conversation can change.
pub(super) struct Reading<'a> {
    pub(super) github: &'a GitHub,
    pub(super) queue: &'a Refreshes,
    pub(super) syncs: &'a Syncs,
}

/// Fetches `item`, which the database lacks, as the user asked (#981), and says what came of it: the kind it
/// saved, which it tells the window and the Mirror worker of, or why nothing came. A failure that speaks for
/// all of GitHub comes back for the caller to show. The window offers no fetch while offline or while the
/// rate limit's gate holds, and the session answers one that raced the status or the gate. One that raced
/// them here asks nothing, as a request then would only keep the user waiting for its failure.
fn fetch_unstored(
    board: &mut StatusBoard,
    store: &Store,
    read: &Reading<'_>,
    item: &Item,
) -> Result<ItemFetch, Error> {
    if board.is_offline() || read.github.points_back().is_some() {
        return Ok(ItemFetch::Unfetched {
            why: ItemUnfetched::Offline,
        });
    }
    Ok(match unstored::fetch(board, store, read.github, item)? {
        Ok(saved) => {
            hand_over_heads(&read.queue.fetching, read.syncs, &saved.change);
            board.changed(&saved.change);
            saved.kind
        }
        Err(why) => ItemFetch::Unfetched { why },
    })
}

/// Reads what an Issue or a PR says from GitHub, keeps it, and tells the window. The demands for the same
/// read that came before GitHub answered share its answer, its failure too.
///
/// GitHub numbers Issues and PRs from one sequence, so they share where they are kept. If the read fails,
/// the view goes on showing what was last read, and the window hears why, as do the Mirror worker and the
/// Files tab of a PR, which may wait for the head the Conversation names. An error returned here speaks
/// for all of GitHub, so the status bar and the syncs need to hear it. Any other trouble is this one item's,
/// and goes to the log.
pub(super) fn read_conversation(
    board: &mut StatusBoard,
    store: &Store,
    read: &Reading<'_>,
    fetched: &Fetched,
) -> Result<(), Error> {
    let answered = ask_github(board, read.github, fetched);
    read.queue.merge(fetched);
    let item = fetched.item();
    let content = match answered? {
        Ok(content) => content,
        Err(why) => {
            read.queue.read_failed(board, fetched, why);
            return Ok(());
        }
    };
    let change = match keep_conversation(board, store, item, content) {
        Kept::Failed => return Ok(()),
        Kept::Issue(change) => change,
        Kept::PullRequest(change, saved, partial) => {
            match partial {
                Some(walk) => read.queue.queue_viewed(item.clone(), walk),
                None => read.queue.forget_viewed(item),
            }
            hand_over_head(read, item, &saved);
            change
        }
    };
    board.changed(&change);
    Ok(())
}

/// Reads PR `job.item`'s next page of Viewed files (#582). A page that fails leaves the last complete
/// snapshot readable. A head that moved starts the walk over at the new head.
fn read_viewed_page(
    board: &mut StatusBoard,
    store: &Store,
    read: &Reading<'_>,
    job: ViewedJob,
) -> Result<(), Error> {
    let ViewedJob { item, walk } = job;
    let Some(step) = walk.read_next(read.github, &item.repository, item.number)? else {
        return Ok(());
    };
    match step {
        ViewedStep::More(walk) => read.queue.queue_viewed(item, walk),
        ViewedStep::Done(snapshot) => {
            match store.save_pull_request_viewed(&item.repository, item.number, snapshot) {
                Ok(()) => board.changed(&Change {
                    repository: item.repository,
                    items: vec![item.number],
                }),
                Err(problem) => board.problem(problem),
            }
        }
    }
    Ok(())
}

/// Tells the Mirror worker and the Files tab what keeping PR `item`'s Conversation did, as `saved` says.
///
/// The Conversation names the PR's head, and the worker hears the head the facts keep is saved: the newer
/// read's, the list's or this one's. A PR the user opened before Tsugiki knew its head gets it first, and a
/// PR pushed to since the last list read gets the newer head before the next. The demands were merged
/// before this, so the worker hears each await their screens sent before the head that answers it. A
/// Conversation that names no head, or a PR the facts don't hold, ends the await. A head that moved, or a
/// Review of the user's that covers another commit, changes what the rules want, so the session hands the
/// worker their wants again, once it takes the message this sends it.
fn hand_over_head(read: &Reading<'_>, item: &Item, saved: &ConversationSaved) {
    let fetching = &read.queue.fetching;
    let repository = &item.repository;
    let wants_again = (matches!(saved.head, HeadKept::Moved(_)) || saved.reviewed_moved)
        && read.syncs.was_opened(repository);
    let kept_head = matches!(saved.head, HeadKept::Moved(_) | HeadKept::Had(_));
    if wants_again {
        // The session hands over the wants again, then the head the facts now keep, if there is one.
        let items = kept_head.then_some(item.number).into_iter().collect();
        fetching.facts_saved(Change {
            repository: repository.clone(),
            items,
        });
    }
    match &saved.head {
        HeadKept::Moved(head) | HeadKept::Had(head) => {
            if !wants_again {
                fetching.heads_saved(repository, vec![head.clone()]);
            }
            read.queue.headless.forget(item);
        }
        HeadKept::Unnamed => {
            fetching.no_head(repository.clone(), item.number);
            read.queue.headless.note(item, NoHead::Unnamed);
        }
        HeadKept::NoFacts => {
            fetching.no_head(repository.clone(), item.number);
            read.queue.headless.forget(item);
        }
    }
}

/// What a read of a conversation kept: the change the window hears, and for a PR what keeping it did
/// beside it, with any Viewed walk its first page left to finish.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Kept {
    Issue(Change),
    PullRequest(Change, ConversationSaved, Option<ViewedWalk>),
    /// The store couldn't keep it, which the status bar shows.
    Failed,
}

/// What an Issue or a PR says, as GitHub answered `fetched`, or why the read failed for this item alone, as
/// `read_conversation` says. The status bar hears a failure that speaks for all of GitHub, and this logs
/// the others, which the caller tells the window of.
fn ask_github(
    board: &mut StatusBoard,
    github: &GitHub,
    fetched: &Fetched,
) -> Result<Result<Content, ItemUnread>, Error> {
    let item = fetched.item();
    let asked = Asking::Read {
        repository: item.repository.clone(),
        number: item.number,
    };
    let (noun, read) = github.asking(asked, || match fetched {
        Fetched::Issue(_) => {
            let read = github.issue_content(&item.repository, item.number);
            ("Issue", read.map(Content::Issue))
        }
        Fetched::PullRequest(_) => {
            let read = github.pull_request_content(&item.repository, item.number);
            let read = read.map(|read| {
                Content::PullRequest(Box::new((
                    read.content,
                    read.updated_at,
                    read.merge,
                    read.checks,
                    read.viewed,
                )))
            });
            ("PR", read)
        }
    });
    let content = match read {
        Ok(content) => content,
        Err(problem) if problem.kind.speaks_for_all_of_github() => {
            board.failed_read(&failed(item, ReadFailure::WaitsOnGitHub));
            return Err(problem);
        }
        Err(problem) => {
            let why = if matches!(problem.kind, ErrorKind::NotFound) {
                ItemUnread::NotOnGitHub
            } else {
                ItemUnread::Other
            };
            log::warn!(
                "Tsugiki couldn't read {noun} #{} in {}: {}",
                item.number,
                item.repository,
                problem.message
            );
            return Ok(Err(why));
        }
    };
    Ok(Ok(content))
}

/// Keeps `content`, what `item` says, and gives what that kept, or why the store can't keep it, which the
/// status bar shows.
fn keep_conversation(
    board: &mut StatusBoard,
    store: &Store,
    item: &Item,
    content: Content,
) -> Kept {
    let Item { repository, number } = item;
    let change = Change {
        repository: repository.clone(),
        items: vec![*number],
    };
    let kept = match content {
        Content::Issue(content) => {
            (store.save_issue_content(repository, *number, content)).map(|()| Kept::Issue(change))
        }
        Content::PullRequest(read) => {
            let (content, updated_at, merge, checks, viewed) = *read;
            store
                .save_pull_request_read(repository, *number, (content, updated_at, merge))
                .and_then(|saved| {
                    let saved_checks = match checks {
                        ChecksRead::Known(checks) => {
                            store.save_pull_request_checks(repository, *number, checks)
                        }
                        ChecksRead::Unavailable => {
                            store.forget_pull_request_checks(repository, *number)
                        }
                        ChecksRead::NotAsked => Ok(()),
                    };
                    let saved_viewed = match viewed {
                        ViewedRead::Complete(snapshot) => {
                            store.save_pull_request_viewed(repository, *number, snapshot)?;
                            None
                        }
                        ViewedRead::Partial(walk) => Some(walk),
                        ViewedRead::Unknown => None,
                    };
                    saved_checks.map(|()| Kept::PullRequest(change, saved, saved_viewed))
                })
        }
    };
    match kept {
        Ok(kept) => kept,
        Err(problem) => {
            board.problem(problem);
            Kept::Failed
        }
    }
}

/// Tells the window when `repository` last finished a sync, so the status bar can say.
pub(super) fn show_last_sync(board: &mut StatusBoard, store: &Store, repository: RepositoryName) {
    let _has_synced = announce_last_sync(board, store, repository);
}

/// Tells the window when `repository` last finished a sync, and returns whether the store holds a finished
/// sync for it.
fn announce_last_sync(board: &mut StatusBoard, store: &Store, repository: RepositoryName) -> bool {
    match store.sync_state(&repository) {
        Ok(state) => {
            let has_synced = state.is_some();
            board.last_sync(&LastSync {
                repository,
                at: state.map(|state| state.finished_at),
            });
            has_synced
        }
        Err(problem) => {
            board.problem(problem);
            false
        }
    }
}

/// Asks GitHub again, so `board` follows the network going and coming back. While the rate limit's gate
/// holds, it asks nothing and the status stays as it is. A finished check sets the account and replaces the
/// problem beside it, or takes it away.
pub(super) fn refresh(board: &mut StatusBoard, store: &Store, github: &GitHub) {
    if github.points_back().is_none() {
        let asked = asked_who(store, github, &board.status().account);
        board.set(asked);
    }
}

/// Asks GitHub who is signed in, and says what the status bar says after its answer, from the `account` it
/// says now.
fn asked_who(store: &Store, github: &GitHub, account: &Account) -> Status {
    match github.asking(Asking::Status, || github.viewer()) {
        Ok(viewer) => {
            let problem = store.remember_login(&viewer.login).err();
            let account = Account::Online {
                login: viewer.login,
            };
            Status { account, problem }
        }
        Err(problem) => status_after(problem, store, account),
    }
}

/// Sets the status bar's words after a job's request failed. The rate limit leaves them as they are: the
/// gate holds every request until the reset, and the status bar says when the sync goes on. Only the
/// question of who is signed in shows GitHub's refusal, as it asks nothing while the gate holds. A job isn't
/// a status check, so a failure that only changes the account keeps the problem beside it.
pub(super) fn tell_problem(board: &mut StatusBoard, problem: Error, store: &Store) {
    if !matches!(problem.kind, ErrorKind::RateLimited { .. }) {
        let Status { account, problem } = status_after(problem, store, &board.status().account);
        let problem = problem.or_else(|| board.status().problem.clone());
        board.set(Status { account, problem });
    }
}

/// The status bar's words after GitHub didn't answer as it should, from the `account` it says now. Being
/// offline and the token's problems are the account's, and any other failure is a problem beside it. A
/// failure GitHub answered, a refused query included, also leaves who is signed in unconfirmed. A
/// certificate this computer's clock doesn't accept stops the request before GitHub answers, so it says
/// nothing of the account, which stays as it was before any click on Refresh asked again.
fn status_after(problem: Error, store: &Store, account: &Account) -> Status {
    match problem.kind {
        ErrorKind::Offline => match store.last_login() {
            Ok(Some(last_login)) => Status::from(Account::OfflineAs { last_login }),
            Ok(None) => Status::from(Account::Offline),
            Err(problem) => Status {
                account: Account::Offline,
                problem: Some(problem),
            },
        },
        ErrorKind::NoToken => Status::from(Account::NoToken {
            message: problem.message,
        }),
        ErrorKind::Unauthorized => Status::from(Account::Refused {
            message: problem.message,
        }),
        ErrorKind::CertificateDates => Status {
            account: account.before_asking_again(),
            problem: Some(problem),
        },
        ErrorKind::QueryRefused
        | ErrorKind::WriteRefused
        | ErrorKind::WriteOutcomeUnknown
        | ErrorKind::RateLimited { .. }
        | ErrorKind::NotFound
        | ErrorKind::Conflict
        | ErrorKind::Internal => Status {
            account: unconfirmed(account, store),
            problem: Some(problem),
        },
    }
}

/// The account after GitHub answered without saying who is signed in: it isn't offline, nor did it refuse
/// the token, but who is signed in waits for the next status check, so the status bar shows the last login,
/// if the store says, without "Connecting…". A login GitHub confirmed stays, and so does an account already
/// unconfirmed and a session that stopped.
fn unconfirmed(account: &Account, store: &Store) -> Account {
    match account {
        Account::Online { .. }
        | Account::Unconfirmed
        | Account::UnconfirmedAs { .. }
        | Account::Stopped => account.clone(),
        Account::Connecting
        | Account::ConnectingAs { .. }
        | Account::Offline
        | Account::OfflineAs { .. }
        | Account::Reconnecting
        | Account::ReconnectingAs { .. }
        | Account::NoToken { .. }
        | Account::Refused { .. } => match store.last_login() {
            Ok(Some(last_login)) => Account::UnconfirmedAs { last_login },
            Ok(None) | Err(_) => Account::Unconfirmed,
        },
    }
}

#[cfg(test)]
mod tests;
