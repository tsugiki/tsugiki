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
    MergeObservation, NodeId, ReviewState, SubmitEvent, SubmitTarget,
};
use crate::facts::unsent::{
    CloseAction, DraftId, PendingClosePhase, PendingCommentCheck, PendingCommentClose,
    PendingWriteTarget, PostedId, UnsentKey, UnsentPlace, UnsentRevision,
};
use crate::fetching::{
    DisplayedSurface, Fetched, Fetching, Headless, InboxSearchAsk, Item, ItemFetch, ItemUnfetched,
    NoHead, PLACEHOLDER_BATCH, ScreenMove, WriteAction, WriteAsk,
};
use crate::filters::FilterQuery;
use crate::github::close::{Close, CloseFacts};
use crate::github::in_flight::{self, AnnounceInFlight, Asking};
use crate::github::item::Numbered;
use crate::github::pull_request_content::{
    ChecksRead, ReadBackReviewComment, ViewedRead, ViewedStep, ViewedWalk, normalized_markdown,
};
use crate::github::{GitHub, GitHubAccess};
use crate::latest::{self, LatestReader, LatestWriter};
use crate::login::Login;
use crate::repository::RepositoryName;
use crate::repository_settings::RepositoryCheck;
use crate::settings::SettingsView;
use crate::status::{
    Account, Announced, Change, FailedRead, ItemUnread, LastSync, ReadFailure, RefreshSchedule,
    RefreshState, Status, StatusBoard,
};
use crate::store::{CloseRowUpdate, ConversationSaved, HeadKept, Snapshot, Store, StoreReader};
use crate::sync::{OpenRefresh, Progress, Syncs};
use crate::token::TokenReads;

use super::on_screen::OnScreen;
use super::read_only::{ThreadParts, WriteJudge};
use super::{Intervals, stopped_checking, unstored, write};

mod read_back;

use read_back::{PendingWrite, ReadBack, ReadBackQueue, keep_submitted};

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
pub(super) fn answer<T>(reply: &Sender<Result<T, Error>>, answered: Result<T, Error>) {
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

pub(super) struct WriteContext<'a> {
    pub(super) refreshes: &'a Refreshes,
    pub(super) syncs: &'a mut Syncs,
    pub(super) status_due: Instant,
}

pub(super) fn report_store_error(board: &mut StatusBoard, result: Result<(), Error>) {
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

pub(super) fn keep_comment(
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

pub(super) fn written_item(item: &Item) -> Change {
    Change {
        repository: item.repository.clone(),
        items: vec![item.number],
    }
}

pub(super) fn keep_close(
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

pub(super) fn close_request(item: &Item) -> Asking {
    Asking::Close {
        repository: item.repository.clone(),
        number: item.number,
    }
}

pub(super) fn thread_request(item: &Item) -> Asking {
    Asking::Thread {
        repository: item.repository.clone(),
        number: item.number,
    }
}

pub(super) fn comment_request(item: &Item) -> Asking {
    Asking::Comment {
        repository: item.repository.clone(),
        number: item.number,
    }
}

/// Refreshes `item`'s read from GitHub, as a PR or as an Issue according to which the store holds
/// (#1327). A posted edit settles on either kind.
pub(super) fn refresh_item(fetching: &Fetching, reader: &StoreReader, item: &Item) {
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

pub(super) fn viewed_request(item: &Item) -> Asking {
    Asking::Viewed {
        repository: item.repository.clone(),
        number: item.number,
    }
}

pub(super) fn submit_request(item: &Item) -> Asking {
    Asking::Submit {
        repository: item.repository.clone(),
        number: item.number,
    }
}

pub(super) fn discard_request(item: &Item) -> Asking {
    Asking::Discard {
        repository: item.repository.clone(),
        number: item.number,
    }
}

pub(super) fn keep_thread(
    board: &mut StatusBoard,
    store: &Store,
    (item, state, seen_at): (&Item, &ThreadState, OffsetDateTime),
) -> Result<(), Error> {
    write::save_thread(store, item, state, seen_at)?;
    board.changed(&written_item(item));
    Ok(())
}

pub(super) fn keep_viewed(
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

pub(super) fn keep_review_write(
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

/// How an unconfirmed send settles: whether it announces `item`'s change before its read-back runs (#1355).
/// Every kind announces then one way or the other, so a checker locks its composer at once and a view of
/// the item rereads the store; a kind that can't say so names why beside its `ReadBack` instead.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AnnounceOnUnconfirmed {
    /// Announce only when the kind settles nothing for an Unconfirmed the read-back must explain, named in
    /// the kind's `ReadBack` doc comment (for example Thread and Viewed, which hold the displayed state at
    /// its last confirmed value until a check settles it).
    Quiet,
    /// Announce on an Unconfirmed too, so the locked composer and the read-back show at once.
    Announce,
}

/// Runs one write's send and settles its outcome, once for every kind (#1355). `send` is the kind's
/// transport in `write.rs` (`post`, `change`, `update` and their kin), which goes through `send_with`:
/// the writable and closed-item checks, the write gate, the Sending record committed in `before_send`,
/// the spaced transport and its refusal handling. On `Ok`, `on_confirmed` saves GitHub's answer through
/// the kind's `keep_*` (which announces the change) and the send settles at `None`. On `Unconfirmed`,
/// `on_unconfirmed` builds the kind's `ReadBack`, and `announce` is the one policy for telling the
/// window then: a kind that must stay quiet names why in its `ReadBack`'s doc comment. `BeforeSend` and
/// `Refused` go to `on_refused`, which propagates the problem unless the kind settles that refusal
/// itself (a `NOT_FOUND` that reads back, a close that records its failure), and keeps naming it there.
///
/// The sender takes `&mut WriteEnv`, so a confirmed answer reaches `on_confirmed` with the board
/// `send_with` borrowed: every `keep_*` builds its `ThreadParts` from `env` here, once.
#[expect(
    clippy::too_many_arguments,
    reason = "the send, the three settlements and the announce policy name one send; threading them through a struct would scatter one settlement"
)]
fn run_write<Accepted>(
    env: &mut write::WriteEnv<'_>,
    item: &Item,
    announce: AnnounceOnUnconfirmed,
    send: impl FnOnce(&mut write::WriteEnv<'_>) -> Result<Accepted, write::SendFailure>,
    on_confirmed: impl FnOnce(&mut write::WriteEnv<'_>, Accepted) -> Result<(), Error>,
    on_unconfirmed: impl FnOnce(write::Unconfirmed) -> ReadBack,
    on_refused: impl FnOnce(
        &mut write::WriteEnv<'_>,
        write::SendFailure,
    ) -> Result<Option<ReadBack>, Error>,
) -> Result<Option<ReadBack>, Error> {
    match send(env) {
        Ok(accepted) => on_confirmed(env, accepted).map(|()| None),
        Err(write::SendFailure::Unconfirmed(unconfirmed)) => {
            announce.apply(env.board, item);
            Ok(Some(on_unconfirmed(unconfirmed)))
        }
        Err(failure) => on_refused(env, failure),
    }
}

impl AnnounceOnUnconfirmed {
    fn apply(self, board: &mut StatusBoard, item: &Item) {
        if self == Self::Announce {
            board.changed(&written_item(item));
        }
    }
}

/// Saves a Comment now reply GitHub accepted, on the send's own answer or on the read-back that finds
/// it, so both settle through one place (#1355). A reply GitHub put into a Pending review opened
/// meanwhile still saved, and the caller says where it went.
pub(super) fn keep_reply(
    parts: ThreadParts<'_>,
    context: &WriteContext<'_>,
    item: &Item,
    (accepted, thread, revision, seen_at): (
        AcceptedReviewWrite,
        &ThreadId,
        UnsentRevision,
        OffsetDateTime,
    ),
) -> Result<(), Error> {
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
    let saved = keep_review_write(parts, context, item, (accepted, &place, revision, seen_at));
    match saved {
        Ok(()) if into_pending => Err(reply_went_into_pending()),
        other => other,
    }
}

/// The error a Comment now reply that GitHub put into a Pending review opened meanwhile reports
/// (#419): the reply is saved there, and the review stands for the user to submit or discard.
pub(super) fn reply_went_into_pending() -> Error {
    Error::new(
        ErrorKind::Conflict,
        "Your reply went into your Pending review. Submit it from the review bar when you're ready.",
    )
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
            .check_review_thread_head(item, &anchor, revision, &target)?;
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
    run_write(
        &mut env,
        item,
        AnnounceOnUnconfirmed::Announce,
        |env| write::post_review_thread(env, (item, &target, &body), before_send, on_refused),
        |env, accepted| {
            accept_new_thread(
                ThreadParts {
                    board: env.board,
                    store,
                    github,
                },
                context,
                item,
                (
                    accepted,
                    anchor.clone(),
                    &target,
                    target_branch.as_deref(),
                    revision,
                    sent_at,
                ),
            )
            .map(|_| ())
        },
        |write::Unconfirmed { subject, began }| ReadBack::NewThread {
            revision,
            subject,
            account: account.clone(),
            since: whole_second_since(began, github_sent_at),
            body: body.clone(),
            anchor: prepared.anchor.clone(),
            target: target.clone(),
            target_branch: target_branch.clone(),
        },
        |_, failure| Err(failure.problem()),
    )
}

/// Checks a new thread's returned placement (#401) and the pending check to start once it is saved:
/// the fetching check, the thread's mark, and the placement, in one place both halves use.
pub(super) fn returned_placement(
    fetching: &Fetching,
    (item, target, target_branch, head, thread): (
        &Item,
        &NewThreadTarget,
        Option<&str>,
        &CommitSha,
        &mut crate::facts::pull_request_content::ThreadLine,
    ),
    store: &Store,
    changes: Announced<Change>,
) -> crate::fetching::ReturnedPlacement {
    let placement = fetching.check_returned_review_thread(
        item,
        target,
        target_branch,
        head,
        thread,
        &store.handle(),
        changes,
    );
    thread.line_check = placement.line_check;
    placement
}

/// Saves a new thread GitHub accepted, checking its returned placement first, saving through the
/// accepted review-write path, and starting the pending check once saved: the one place the send
/// and the read-back both settle a confirmed new thread (#401, #732).
pub(super) fn save_new_thread(
    parts: ThreadParts<'_>,
    context: &WriteContext<'_>,
    item: &Item,
    (mut accepted, target, target_branch, place, revision, seen_at): (
        AcceptedReviewWrite,
        &NewThreadTarget,
        Option<&str>,
        &UnsentPlace,
        UnsentRevision,
        OffsetDateTime,
    ),
) -> Result<(), Error> {
    let ThreadParts {
        board,
        store,
        github,
    } = parts;
    let mut pending_check = None;
    if let AcceptedReviewWrite::NewThread { thread, head, .. } = &mut accepted {
        pending_check = Some(returned_placement(
            &context.refreshes.fetching,
            (item, target, target_branch, head, thread),
            store,
            board.changes(),
        ));
    }
    let saved = keep_review_write(
        ThreadParts {
            board,
            store,
            github,
        },
        context,
        item,
        (accepted, place, revision, seen_at),
    );
    if saved.is_ok()
        && let Some(placement) = pending_check
    {
        placement.start_pending_check();
    }
    saved
}

/// Saves a new thread GitHub accepted, checking its returned placement first and starting the pending
/// check once saved.
fn accept_new_thread(
    parts: ThreadParts<'_>,
    context: &WriteContext<'_>,
    item: &Item,
    (accepted, anchor, target, target_branch, revision, sent_at): (
        AcceptedReviewWrite,
        NewThreadTarget,
        &NewThreadTarget,
        Option<&str>,
        UnsentRevision,
        OffsetDateTime,
    ),
) -> Result<Option<ReadBack>, Error> {
    let place = UnsentPlace::NewThread {
        number: item.number,
        target: anchor,
    };
    save_new_thread(
        parts,
        context,
        item,
        (accepted, target, target_branch, &place, revision, sent_at),
    )
    .map(|()| None)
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
            .check_review_thread_head(item, &anchor, revision, &target)?;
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
    run_write(
        &mut env,
        item,
        AnnounceOnUnconfirmed::Announce,
        |env| {
            write::post_comment_now_thread(
                env,
                (item, &commit_oid, &target, &body),
                before_send,
                on_refused,
            )
        },
        |env, accepted| {
            accept_comment_now_thread(
                ThreadParts {
                    board: env.board,
                    store,
                    github,
                },
                context,
                item,
                (
                    accepted,
                    anchor.clone(),
                    &target,
                    target_branch.as_deref(),
                    revision,
                    sent_at,
                ),
            )
            .map(|_| ())
        },
        |write::Unconfirmed { subject, began }| ReadBack::CommentNowThread {
            revision,
            subject,
            account: account.clone(),
            since: whole_second_since(began, github_sent_at),
            body: body.clone(),
            anchor: prepared.anchor.clone(),
            target: target.clone(),
            target_branch: target_branch.clone(),
            baseline,
        },
        |_, failure| Err(failure.problem()),
    )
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
        pending_check = Some(returned_placement(
            &context.refreshes.fetching,
            (item, target, target_branch, head, thread),
            store,
            board.changes(),
        ));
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
    run_write(
        &mut env,
        item,
        AnnounceOnUnconfirmed::Announce,
        |env| write::post_review_reply(env, (item, None, &thread, &body), before_send, on_refused),
        |env, accepted| {
            keep_reply(
                ThreadParts {
                    board: env.board,
                    store,
                    github,
                },
                context,
                item,
                (accepted, &thread, revision, sent_at),
            )
        },
        |write::Unconfirmed { began, .. }| ReadBack::CommentNowReply {
            revision,
            account: account.clone(),
            since: whole_second_since(began, github_sent_at),
            body: body.clone(),
            thread: thread.clone(),
        },
        |_, failure| Err(failure.problem()),
    )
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
    run_write(
        &mut env,
        item,
        AnnounceOnUnconfirmed::Announce,
        |env| {
            write::post_review_reply(
                env,
                (item, Some(&review), &thread, &body),
                before_send,
                on_refused,
            )
        },
        |env, accepted| {
            let place = UnsentPlace::Reply {
                number: item.number,
                thread: thread.clone(),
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
        },
        |write::Unconfirmed { began, .. }| ReadBack::Reply {
            revision,
            account: account.clone(),
            since: whole_second_since(began, github_sent_at),
            body: body.clone(),
            thread: thread.clone(),
            review: Some(review.clone()),
        },
        |env, failure| match failure {
            write::SendFailure::BeforeSend(problem) => {
                if saved_review.as_bool() {
                    env.board.changed(&written_item(item));
                }
                Err(problem)
            }
            write::SendFailure::Refused(problem) => {
                // GitHub may refuse because the review stopped being Pending between its write and this
                // reply, or because the thread is gone. Reconcile the stored ID with GitHub's Pending
                // review, keeping any newer ID a read saved meanwhile, and leave the reply unsent (#409).
                // Refresh the PR's content whenever reconciliation clears or replaces the ID, since
                // cached drafts would otherwise still look like an open review.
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
            failure @ write::SendFailure::Unconfirmed(_) => Err(failure.problem()),
        },
    )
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
    run_write(
        &mut env,
        item,
        AnnounceOnUnconfirmed::Announce,
        |env| {
            write::submit_review(
                env,
                (item, &target, event, body.as_deref()),
                before_send,
                on_refused,
            )
        },
        |env, submitted| {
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
        },
        |_| {
            submit_read_back(
                &target,
                (
                    sending_revision,
                    baseline,
                    event,
                    account.clone(),
                    body.as_deref(),
                ),
            )
        },
        |_, failure| match failure {
            write::SendFailure::BeforeSend(problem) | write::SendFailure::Refused(problem)
                if problem.kind == ErrorKind::NotFound
                    && matches!(target, SubmitTarget::Pending { .. }) =>
            {
                // `NOT_FOUND`: the review was submitted or discarded on github.com. Read the PR again
                // ahead of the sync, so the cached Pending review goes; the summary stays Unsent.
                context
                    .refreshes
                    .fetching
                    .fetch_pull_request(item.repository.clone(), item.number);
                Err(Error::new(
                    ErrorKind::NotFound,
                    "Your Pending review was submitted or discarded on GitHub.",
                ))
            }
            write::SendFailure::BeforeSend(problem) | write::SendFailure::Refused(problem) => {
                Err(problem)
            }
            failure @ write::SendFailure::Unconfirmed(_) => Err(failure.problem()),
        },
    )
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
    // Quiet on Unconfirmed, as Discard names no Sending record to unlock and its read-back verdict
    // announces on a confirmed save (#1355).
    run_write(
        &mut env,
        item,
        AnnounceOnUnconfirmed::Quiet,
        |env| write::discard_review(env, (item, review), on_refused),
        |env, ()| {
            write::save_discarded(store, item, review, sent_at)?;
            env.board.changed(&written_item(item));
            Ok(())
        },
        |_| ReadBack::Discard {
            review: review.clone(),
        },
        |_, failure| match failure {
            write::SendFailure::Refused(problem) if problem.kind == ErrorKind::NotFound => {
                // `NOT_FOUND` deletes nothing to confirm, so it reads the exact review back too (#416).
                Ok(Some(ReadBack::Discard {
                    review: review.clone(),
                }))
            }
            write::SendFailure::BeforeSend(problem) | write::SendFailure::Refused(problem) => {
                Err(problem)
            }
            failure @ write::SendFailure::Unconfirmed(_) => Err(failure.problem()),
        },
    )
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
    run_write(
        &mut env,
        item,
        AnnounceOnUnconfirmed::Announce,
        |env| {
            write::update_review_comment(
                env,
                (item, &review, &draft, &body),
                before_send,
                on_refused,
            )
        },
        |env, accepted| {
            let place = UnsentPlace::DraftEdit {
                draft: draft.clone(),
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
        },
        |_| ReadBack::DraftEdit {
            revision,
            draft: draft.clone(),
            review: review.clone(),
            body: body.clone(),
        },
        |_, failure| match failure {
            write::SendFailure::Refused(problem) if problem.kind == ErrorKind::NotFound => {
                context
                    .refreshes
                    .fetching
                    .fetch_pull_request(item.repository.clone(), item.number);
                Err(Error::new(
                    ErrorKind::NotFound,
                    "This draft is no longer in your Pending review. Your edit was not saved.",
                ))
            }
            write::SendFailure::BeforeSend(problem) | write::SendFailure::Refused(problem) => {
                Err(problem)
            }
            failure @ write::SendFailure::Unconfirmed(_) => Err(failure.problem()),
        },
    )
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
    run_write(
        &mut env,
        item,
        AnnounceOnUnconfirmed::Announce,
        |env| write::update_issue_comment(env, (item, &comment, &body), before_send, on_refused),
        |env, accepted| {
            let place = UnsentPlace::PostedEdit {
                comment: comment.clone(),
            };
            write::save_posted_edit(env.store, item, accepted, (&place, revision, sent_at))
                .inspect_err(|problem| env.board.problem(problem.clone()))
                .map(|()| env.board.changed(&written_item(item)))
        },
        |_| ReadBack::PostedEdit {
            revision,
            comment: comment.clone(),
            body: body.clone(),
        },
        |_, failure| match failure {
            write::SendFailure::Refused(problem) if problem.kind == ErrorKind::NotFound => {
                refresh_item(&context.refreshes.fetching, reader, item);
                Err(Error::new(
                    ErrorKind::NotFound,
                    "This comment is no longer in the Conversation. Your edit was not saved.",
                ))
            }
            write::SendFailure::BeforeSend(problem) | write::SendFailure::Refused(problem) => {
                Err(problem)
            }
            failure @ write::SendFailure::Unconfirmed(_) => Err(failure.problem()),
        },
    )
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
    run_write(
        &mut env,
        item,
        AnnounceOnUnconfirmed::Announce,
        |env| {
            write::update_submitted_review_comment(
                env,
                (item, &comment, &body),
                before_send,
                on_refused,
            )
        },
        |env, accepted| {
            let place = UnsentPlace::SubmittedEdit {
                comment: comment.clone(),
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
        },
        |_| ReadBack::SubmittedEdit {
            revision,
            comment: comment.clone(),
            body: body.clone(),
        },
        |_, failure| match failure {
            write::SendFailure::Refused(problem) if problem.kind == ErrorKind::NotFound => {
                context
                    .refreshes
                    .fetching
                    .fetch_pull_request(item.repository.clone(), item.number);
                Err(Error::new(
                    ErrorKind::NotFound,
                    "This comment is no longer in the PR. Your edit was not saved.",
                ))
            }
            write::SendFailure::BeforeSend(problem) | write::SendFailure::Refused(problem) => {
                Err(problem)
            }
            failure @ write::SendFailure::Unconfirmed(_) => Err(failure.problem()),
        },
    )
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
    run_write(
        &mut env,
        item,
        AnnounceOnUnconfirmed::Announce,
        |env| {
            write::update_item_with(
                env,
                (item, changed_title, changed_body),
                (title.as_str(), body.as_str()),
                before_send,
                on_refused,
            )
        },
        |env, accepted| {
            write::save_item_edit(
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
            .map(|()| env.board.changed(&written_item(item)))
        },
        |_| ReadBack::ItemEdit {
            title_revision,
            body_revision,
            title: title.clone(),
            body: body.clone(),
        },
        |_, failure| match failure {
            write::SendFailure::Refused(problem) if problem.kind == ErrorKind::NotFound => {
                refresh_item(&context.refreshes.fetching, reader, item);
                Err(Error::new(
                    ErrorKind::NotFound,
                    "This item is no longer on GitHub. Your edit was not saved.",
                ))
            }
            write::SendFailure::BeforeSend(problem) | write::SendFailure::Refused(problem) => {
                Err(problem)
            }
            failure @ write::SendFailure::Unconfirmed(_) => Err(failure.problem()),
        },
    )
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
    // Quiet on Unconfirmed, as `ReadBack::Thread` says: the displayed resolution stays at its last
    // confirmed value, and the check's keep announces when it settles (#1355).
    run_write(
        &mut env,
        item,
        AnnounceOnUnconfirmed::Quiet,
        |env| write::change_thread(env, item, thread, action),
        |env, state| keep_thread(env.board, store, (item, &state, sent_at)),
        |_| ReadBack::Thread {
            thread: thread.clone(),
            action,
            retried: false,
        },
        |_, failure| Err(failure.problem()),
    )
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
    // Quiet on Unconfirmed, as `ReadBack::Viewed` says: the displayed mark stays at its last
    // confirmed value, and the check's keep announces when it settles (#1355).
    run_write(
        &mut env,
        item,
        AnnounceOnUnconfirmed::Quiet,
        |env| write::change_viewed(env, item, (path, &snapshot_head, action)),
        |env, state| {
            keep_viewed(
                env.board,
                store,
                context.refreshes,
                (item, path, &snapshot_head, state),
            )
        },
        |_| ReadBack::Viewed {
            path: path.to_owned(),
            action,
            retried: false,
            snapshot_head: snapshot_head.clone(),
        },
        |env, failure| {
            let problem = failure.problem();
            env.board.problem(problem.clone());
            Err(problem)
        },
    )
}

/// Whether a close belongs to a Comment and close follow-up whose failure a restart must resume as
/// Failed, rather than a close asked for on its own. Named so a call never passes a bare `true` or
/// `false` for it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CloseTracked {
    /// The close is tracked: its Checking and Failed records are kept.
    Tracked,
    /// The close is untracked: nothing is recorded for a restart to resume.
    Untracked,
}

impl CloseTracked {
    /// Whether the close is tracked.
    pub(super) fn is_tracked(self) -> bool {
        self == Self::Tracked
    }

    /// The close action a tracked read-back carries, and nothing for an untracked one.
    pub(super) fn comment_close(self, action: &CloseAction) -> Option<CloseAction> {
        (self.is_tracked()).then(|| action.clone())
    }

    /// How an unconfirmed close announces (#1355): a tracked close announces, so its locked composer
    /// shows at once; an untracked one stays quiet, as it names no Sending record to unlock.
    pub(super) fn announce_on_unconfirmed(self) -> AnnounceOnUnconfirmed {
        if self.is_tracked() {
            AnnounceOnUnconfirmed::Announce
        } else {
            AnnounceOnUnconfirmed::Quiet
        }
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
    let store_commit_failed = std::cell::Cell::new(false);
    let before_send = checking_close(
        store,
        (item, action, sent_at, &close, tracked_comment_close),
        &store_commit_failed,
    );
    // An untracked close has no Sending record or composer to unlock, and its `ReadBack::Close`
    // carries no comment close to offer Retry close for (#1355).
    let announce = tracked_comment_close.announce_on_unconfirmed();
    run_write(
        &mut env,
        item,
        announce,
        |env| {
            write::close_item(env, (item, &close), before_send, |board, problem| {
                record_failure(board, problem);
            })
        },
        |env, observed| {
            keep_close(
                env.board,
                store,
                context,
                (item, observed, Some(sent_at), CloseRowUpdate::Clear),
            )
        },
        |write::Unconfirmed { subject, .. }| ReadBack::Close {
            subject,
            // `Close` is not `Clone`, and only its resolved target reaches the read-back.
            close: Close::from_resolved(&close.to_resolved()),
            comment_close: tracked_comment_close.comment_close(action),
        },
        |env, failure| match failure {
            write::SendFailure::BeforeSend(problem) => {
                if !store_commit_failed.get() {
                    record_failure(env.board, &problem);
                }
                Err(problem)
            }
            write::SendFailure::Refused(problem) => Err(problem),
            failure @ write::SendFailure::Unconfirmed(_) => Err(failure.problem()),
        },
    )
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
    failed: &'a std::cell::Cell<bool>,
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
                failed.set(true);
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
    let close_for_sending = close.clone();
    let before_send = |subject: &NodeId, began: OffsetDateTime| {
        if let Some(action) = &close_for_sending {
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
            close: close_for_sending.clone(),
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
    run_write(
        &mut env,
        item,
        AnnounceOnUnconfirmed::Announce,
        |env| write::post_comment(env, (item, &body), before_send, on_refused),
        |env, comment| {
            keep_comment(
                env.board,
                store,
                item,
                (comment, revision, sent_at, close.clone()),
            )
        },
        |write::Unconfirmed { subject, began }| ReadBack::Comment {
            revision,
            subject,
            account: account.clone(),
            since: whole_second_since(began, github_sent_at),
            body: body.clone(),
            close: close.clone(),
        },
        |_, failure| Err(failure.problem()),
    )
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
pub(super) fn hand_over_head(read: &Reading<'_>, item: &Item, saved: &ConversationSaved) {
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
