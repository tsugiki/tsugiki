//! App-wide status, owned by the core (ADR 0008). For now: the connection, who is signed in, problems, the
//! syncs' work, the hour's points and the request to GitHub in flight.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;
use specta::Type;
use time::OffsetDateTime;

use crate::error::Error;
use crate::github::in_flight::AnnounceInFlight;
use crate::github::points::HourPoints;
use crate::latest::{self, LatestReader, LatestWriter};
use crate::login::Login;
use crate::repository::RepositoryName;

/// Who Tsugiki asks GitHub as, and whether it can: what reads of the token and GitHub's answers say. A
/// problem the session reports never changes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Account {
    /// Nobody is known yet, and GitHub hasn't answered.
    #[default]
    Connecting,
    /// GitHub hasn't answered yet, and this is who was signed in last time.
    ConnectingAs { last_login: Login },
    /// GitHub confirmed this login just now.
    Online { login: Login },
    /// Nobody is known, and GitHub can't be reached.
    Offline,
    /// GitHub can't be reached, and this is who was signed in last time.
    OfflineAs { last_login: Login },
    /// Nobody is known, and GitHub, which couldn't be reached, is being asked again. A status bar the
    /// settings hide still shows it, as it showed being offline.
    Reconnecting,
    /// GitHub, which couldn't be reached, is being asked again, and this is who was signed in last time.
    ReconnectingAs { last_login: Login },
    /// A read of the token found none, so Tsugiki asks GitHub nothing until one does, and the status bar
    /// offers Try again, which reads it at once. `message` says what happened, what Tsugiki does next and
    /// what the user can do.
    NoToken { message: String },
    /// GitHub refused the token, in `message`'s words.
    Refused { message: String },
    /// Nobody is known, and GitHub answered without saying who is signed in, such as with an answer Tsugiki
    /// couldn't parse. The problem beside it says what went wrong, and the next status check asks again.
    Unconfirmed,
    /// GitHub answered without saying who is signed in, and this is who was signed in last time.
    UnconfirmedAs { last_login: Login },
    /// Tsugiki asks GitHub nothing more this run: its database didn't open, or a thread of the session
    /// stopped. The problem beside it says why, and the status bar shows it alone (#1070).
    Stopped,
}

impl Account {
    /// Whether it says GitHub can't be reached, or hasn't answered since it couldn't be, so git stays held
    /// back while Tsugiki asks again. A rate limit is a problem of the API's alone.
    pub(crate) fn is_offline(&self) -> bool {
        match self {
            Self::Offline
            | Self::OfflineAs { .. }
            | Self::Reconnecting
            | Self::ReconnectingAs { .. } => true,
            Self::Connecting
            | Self::ConnectingAs { .. }
            | Self::Online { .. }
            | Self::NoToken { .. }
            | Self::Refused { .. }
            | Self::Unconfirmed
            | Self::UnconfirmedAs { .. }
            | Self::Stopped => false,
        }
    }

    /// What it says while GitHub is asked again after it couldn't be reached, keeping who was signed in last
    /// time. Any other account stays until the answer.
    fn asking_again(&self) -> Option<Self> {
        match self {
            Self::Offline => Some(Self::Reconnecting),
            Self::OfflineAs { last_login } => Some(Self::ReconnectingAs {
                last_login: last_login.clone(),
            }),
            Self::Connecting
            | Self::ConnectingAs { .. }
            | Self::Reconnecting
            | Self::ReconnectingAs { .. }
            | Self::Online { .. }
            | Self::NoToken { .. }
            | Self::Refused { .. }
            | Self::Unconfirmed
            | Self::UnconfirmedAs { .. }
            | Self::Stopped => None,
        }
    }

    /// What it said before a click on Refresh asked GitHub again, for an answer that says nothing of the
    /// account: offline again, so the next click asks again too. Any other account is as it was.
    pub(crate) fn before_asking_again(&self) -> Self {
        match self {
            Self::Reconnecting => Self::Offline,
            Self::ReconnectingAs { last_login } => Self::OfflineAs {
                last_login: last_login.clone(),
            },
            Self::Connecting
            | Self::ConnectingAs { .. }
            | Self::Online { .. }
            | Self::Offline
            | Self::OfflineAs { .. }
            | Self::NoToken { .. }
            | Self::Refused { .. }
            | Self::Unconfirmed
            | Self::UnconfirmedAs { .. }
            | Self::Stopped => self.clone(),
        }
    }
}

/// The app's state, shown in the status bar: the account, and a problem after it, each a part of its own,
/// so a problem can't hide who is signed in or why there is no token (#1062).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Type)]
pub struct Status {
    pub account: Account,
    /// Something else that stops Tsugiki reading, such as a store write that failed. Each finished status
    /// check or read of the token clears it or sets a new one.
    pub problem: Option<Error>,
}

impl From<Account> for Status {
    /// The account with no problem beside it.
    fn from(account: Account) -> Self {
        Self {
            account,
            problem: None,
        }
    }
}

/// What a sync changed in a Repository's stored facts (ADR 0008).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct Change {
    pub repository: RepositoryName,
    /// The Issues and PRs it touched. A change to something else about the Repository names none.
    pub items: Vec<u32>,
}

/// The reason a read of what an Issue or a PR says didn't bring it from GitHub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ReadFailure {
    /// Tsugiki has no token, so it asks GitHub nothing until a read of the token finds one, and the status
    /// bar says why.
    NoToken,
    /// GitHub can't be asked anything now, and the status bar says why. A read after GitHub answers again
    /// brings it.
    #[serde(rename = "waits_on_github")]
    WaitsOnGitHub,
    /// GitHub has no such item, or the token can't see it.
    #[serde(rename = "not_on_github")]
    NotOnGitHub,
    /// Anything else that went wrong with this one read, such as an answer Tsugiki couldn't parse. The log
    /// says what it was.
    Other,
}

/// The reason a read of what an Issue or a PR says failed for this item, which the session's next read of
/// it may mend: a `ReadFailure` less `WaitsOnGitHub`, which speaks for all of GitHub. A PR's Files tab that
/// waits for the head the Conversation names shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ItemUnread {
    /// Tsugiki has no token, so no read brings the item until a read of the token finds one.
    NoToken,
    /// GitHub has no such item, or the token can't see it.
    #[serde(rename = "not_on_github")]
    NotOnGitHub,
    /// Anything else that went wrong with this one read. The log says what it was.
    Other,
}

impl From<ItemUnread> for ReadFailure {
    fn from(why: ItemUnread) -> Self {
        match why {
            ItemUnread::NoToken => Self::NoToken,
            ItemUnread::NotOnGitHub => Self::NotOnGitHub,
            ItemUnread::Other => Self::Other,
        }
    }
}

/// A read of an Issue or a PR on screen that failed, so the window can say why it shows nothing new.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct FailedRead {
    pub repository: RepositoryName,
    pub number: u32,
    pub why: ReadFailure,
}

/// When the open Repository last finished a sync.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct LastSync {
    pub repository: RepositoryName,
    /// Nothing, until its first sync finishes.
    #[serde(with = "time::serde::rfc3339::option")]
    #[specta(type = Option<String>)]
    pub at: Option<OffsetDateTime>,
}

/// The part of a sync under way, in the order a first sync runs them (ADR 0015).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum SyncPart {
    YourWork,
    /// The trees of the user's own Issues, and of any Issue they open.
    Trees,
    Window,
    /// A small Repository's open items that last changed before the window.
    OlderOpen,
    /// A refresh, or a sync that hasn't asked the store yet which it is. The status bar only mentions this
    /// when it has to wait.
    Refresh,
}

/// A first sync's progress through its queue. It learns of more PRs as it reads, so `prs_known` grows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub struct LoadProgress {
    pub issues_read: u32,
    /// Nothing, until the first page of Issues says.
    pub issues_total: Option<u32>,
    pub prs_fetched: u32,
    pub prs_known: u32,
}

/// Scope of a first-sync remaining-time estimate (#1215).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum EstimateScope {
    /// The recent Issue list of a first sync's window, while PR loading still has work.
    RecentIssues,
}

/// Remaining-time estimate for a first-sync phase's stable work unit (#1215).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub struct PhaseEstimate {
    pub scope: EstimateScope,
    /// Estimated remaining active milliseconds for `scope`.
    #[specta(type = specta_typescript::Number)]
    pub remaining_ms: u64,
}

/// Monotonic active timer for a running sync, excluding any paused intervals (#1215).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveElapsed {
    /// Active time accumulated before the current running segment.
    pub prior: Duration,
    /// Monotonic instant when the current running segment began.
    pub since: Instant,
}

impl ActiveElapsed {
    /// Total active duration elapsed by `now`.
    pub fn elapsed_at(self, now: Instant) -> Duration {
        self.prior + now.saturating_duration_since(self.since)
    }

    /// Captures the timer as monotonic milliseconds since `epoch`, for the window.
    pub fn snapshot(self, epoch: Instant) -> ActiveElapsedSnapshot {
        ActiveElapsedSnapshot {
            prior_ms: duration_ms(self.prior),
            since_ms: duration_ms(self.since.saturating_duration_since(epoch)),
        }
    }
}

/// Wire snapshot of [`ActiveElapsed`] sent to the window (#1215).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub struct ActiveElapsedSnapshot {
    #[specta(type = specta_typescript::Number)]
    pub prior_ms: u64,
    #[specta(type = specta_typescript::Number)]
    pub since_ms: u64,
}

/// The work under way in the queue of syncs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncActivity {
    /// The open Repository's sync, or the tree of an Issue the user opened in it, while there is one.
    pub open: Option<OpenSync>,
    /// The time GitHub's points come back, while the syncs wait for them.
    pub paused_until: Option<OffsetDateTime>,
    /// The other Repositories with a sync queued, by name. They take turns with the open one (ADR 0015).
    pub elsewhere: Vec<RepositoryName>,
}

impl SyncActivity {
    /// Captures the sync activity with monotonic timestamps relative to `epoch`, for the window.
    pub fn snapshot(&self, epoch: Instant) -> SyncActivitySnapshot {
        SyncActivitySnapshot {
            open: self.open.as_ref().map(|open| open.snapshot(epoch)),
            paused_until: self.paused_until,
            elsewhere: self.elsewhere.clone(),
        }
    }
}

/// How far the open Repository's sync has got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenSync {
    pub repository: RepositoryName,
    pub part: SyncPart,
    /// The pages a first sync has read.
    pub pages: u32,
    /// Its progress through the queue, once it gets there.
    pub load: Option<LoadProgress>,
    /// Active elapsed timer while a first sync is running, or nothing while queued or paused (#1215).
    pub elapsed: Option<ActiveElapsed>,
    /// Remaining-time estimate for the current phase while enough samples exist and the sync is running.
    pub estimate: Option<PhaseEstimate>,
}

impl OpenSync {
    fn snapshot(&self, epoch: Instant) -> OpenSyncSnapshot {
        OpenSyncSnapshot {
            repository: self.repository.clone(),
            part: self.part,
            pages: self.pages,
            load: self.load,
            elapsed: self.elapsed.map(|elapsed| elapsed.snapshot(epoch)),
            estimate: self.estimate,
        }
    }
}

/// Wire snapshot of [`SyncActivity`] sent to the window (#1215).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct SyncActivitySnapshot {
    /// The open Repository's sync, or the tree of an Issue the user opened in it, while there is one.
    pub open: Option<OpenSyncSnapshot>,
    /// The time GitHub's points come back, while the syncs wait for them.
    #[serde(with = "time::serde::rfc3339::option")]
    #[specta(type = Option<String>)]
    pub paused_until: Option<OffsetDateTime>,
    /// The other Repositories with a sync queued, by name. They take turns with the open one (ADR 0015).
    pub elsewhere: Vec<RepositoryName>,
}

/// Wire snapshot of [`OpenSync`] sent to the window (#1215).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct OpenSyncSnapshot {
    pub repository: RepositoryName,
    pub part: SyncPart,
    /// The pages a first sync has read.
    pub pages: u32,
    /// Its progress through the queue, once it gets there.
    pub load: Option<LoadProgress>,
    /// Active elapsed timer while a first sync is running, or nothing while queued or paused (#1215).
    pub elapsed: Option<ActiveElapsedSnapshot>,
    /// Remaining-time estimate for the current phase while enough samples exist and the sync is running.
    pub estimate: Option<PhaseEstimate>,
}

type AnnounceActivity = Box<dyn FnMut(Option<&SyncActivity>) + Send>;

type AnnouncePoints = Box<dyn FnMut(Option<&HourPoints>) + Send>;

/// The time GitHub's points come back, by this computer's clock, while the rate limit's gate holds every
/// request to GitHub (ADR 0015). Quick open offers the browser in place of a fetch until then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub struct PointsBack {
    #[serde(with = "time::serde::rfc3339")]
    #[specta(type = String)]
    pub at: OffsetDateTime,
}

type AnnouncePointsBack = Box<dyn FnMut(Option<&PointsBack>) + Send>;

/// The open Repository's scheduled automatic Workbench refresh, owned by the GitHub thread (#1214).
/// Keeps the scheduler's monotonic deadline so the status bar counts down on the same clock across macOS
/// sleep and wall-clock drift.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefreshSchedule {
    pub repository: RepositoryName,
    pub state: RefreshState,
}

impl RefreshSchedule {
    /// Captures the schedule as monotonic milliseconds since `epoch`, for the window.
    pub fn snapshot(&self, epoch: Instant) -> RefreshScheduleSnapshot {
        RefreshScheduleSnapshot {
            repository: self.repository.clone(),
            state: self.state.snapshot(epoch),
        }
    }
}

/// Monotonic state of the open Repository's automatic Workbench refresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshState {
    /// Counting down from `started` until the scheduler's monotonic `due` deadline.
    Scheduled { started: Instant, due: Instant },
    /// A Workbench refresh for the open Repository is queued and waiting to run.
    Queued,
    /// A Workbench refresh for the open Repository is running, with its monotonic active timer (#1215).
    Running(ActiveElapsed),
}

impl RefreshState {
    fn snapshot(self, epoch: Instant) -> RefreshStateSnapshot {
        match self {
            Self::Scheduled { started, due } => RefreshStateSnapshot::Scheduled {
                started_ms: duration_ms(started.saturating_duration_since(epoch)),
                due_ms: duration_ms(due.saturating_duration_since(epoch)),
            },
            Self::Queued => RefreshStateSnapshot::Queued,
            Self::Running(elapsed) => {
                let elapsed = elapsed.snapshot(epoch);
                RefreshStateSnapshot::Running {
                    prior_ms: elapsed.prior_ms,
                    since_ms: elapsed.since_ms,
                }
            }
        }
    }
}

/// Wire snapshot of [`RefreshSchedule`] sent to the window (#1214).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct RefreshScheduleSnapshot {
    pub repository: RepositoryName,
    pub state: RefreshStateSnapshot,
}

/// Wire snapshot of [`RefreshState`] sent to the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RefreshStateSnapshot {
    /// Counting down from `started_ms` to `due_ms`, in monotonic milliseconds since app start.
    Scheduled {
        #[specta(type = specta_typescript::Number)]
        started_ms: u64,
        #[specta(type = specta_typescript::Number)]
        due_ms: u64,
    },
    /// A Workbench refresh for the open Repository is queued and waiting to run.
    Queued,
    /// A Workbench refresh for the open Repository is running, with its monotonic active timer (#1215).
    Running {
        #[specta(type = specta_typescript::Number)]
        prior_ms: u64,
        #[specta(type = specta_typescript::Number)]
        since_ms: u64,
    },
}

fn duration_ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

type AnnounceRefreshSchedule = Box<dyn FnMut(Option<&RefreshSchedule>) + Send>;

/// Tells the window of each `T` as it happens, from whichever thread announces it: the GitHub thread for
/// what GitHub answered, the session for what the user marked (ADR 0008), and the session for what an action
/// did to the list the window showed (#1052).
pub(crate) struct Announced<T>(Arc<dyn Fn(&T) + Send + Sync>);

impl<T> Announced<T> {
    pub(crate) fn announce(&self, value: &T) {
        (self.0)(value);
    }
}

impl<T> Clone for Announced<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

/// What the status bar shows of whether GitHub can be asked now, as a copy the board keeps for the session,
/// which answers at once what it can't ask.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Shown {
    pub(crate) account: Account,
    pub(crate) points_back: Option<PointsBack>,
}

impl Shown {
    /// Whether a request now would only wait for its failure: GitHub can't be reached, or the rate limit's
    /// gate holds every request until the reset.
    pub(crate) fn refuses_requests(&self) -> bool {
        self.account.is_offline() || self.points_back.is_some()
    }
}

/// Holds the status and announces each change, so the app can pass it on as an event. It also announces when
/// a Repository's stored facts change, so an open screen can ask again, when a sync of the open
/// Repository finishes, and when any Repository's last sync or count of open items changes (ADR 0008). The
/// GitHub thread owns it, so nothing here needs a lock, and the session tells the window of its own changes
/// through a clone of `changes`.
pub struct StatusBoard {
    current: Status,
    announce: Box<dyn FnMut(&Status) + Send>,
    announce_change: Announced<Change>,
    announce_failed_read: Box<dyn FnMut(&FailedRead) + Send>,
    announce_last_sync: Box<dyn FnMut(&LastSync) + Send>,
    announce_repository_sync: Box<dyn FnMut(&RepositoryName) + Send>,
    sync_activity: Option<SyncActivity>,
    announce_sync_activity: AnnounceActivity,
    hour_points: Option<HourPoints>,
    announce_hour_points: AnnouncePoints,
    points_back: Option<PointsBack>,
    announce_points_back: AnnouncePointsBack,
    refresh_schedule: Option<RefreshSchedule>,
    announce_refresh_schedule: AnnounceRefreshSchedule,
    /// The copy of the status and the gate's hold, once someone asked for it.
    shown: Option<LatestWriter<Shown>>,
    /// Hears of the request to GitHub in flight, until the GitHub client takes it.
    announce_in_flight: Option<AnnounceInFlight>,
}

impl StatusBoard {
    pub fn new(announce: Box<dyn FnMut(&Status) + Send>) -> Self {
        Self {
            current: Status::default(),
            announce,
            announce_change: Announced(Arc::new(|_| {})),
            announce_failed_read: Box::new(|_| {}),
            announce_last_sync: Box::new(|_| {}),
            announce_repository_sync: Box::new(|_| {}),
            sync_activity: None,
            announce_sync_activity: Box::new(|_| {}),
            hour_points: None,
            announce_hour_points: Box::new(|_| {}),
            points_back: None,
            announce_points_back: Box::new(|_| {}),
            refresh_schedule: None,
            announce_refresh_schedule: Box::new(|_| {}),
            shown: None,
            announce_in_flight: None,
        }
    }

    /// Also tells `announce` of each request to GitHub as it goes, and nothing once it ends.
    #[must_use]
    pub fn with_in_flight(mut self, announce: AnnounceInFlight) -> Self {
        self.announce_in_flight = Some(announce);
        self
    }

    /// Hands the GitHub client what hears of the request in flight, as only the client knows when one
    /// starts and ends while the GitHub thread waits for it. Nothing, once it has.
    pub(crate) fn in_flight(&mut self) -> Option<AnnounceInFlight> {
        self.announce_in_flight.take()
    }

    /// Also tells `announce` when a Repository's stored facts change.
    #[must_use]
    pub fn with_changes(mut self, announce: Box<dyn Fn(&Change) + Send + Sync>) -> Self {
        self.announce_change = Announced(Arc::from(announce));
        self
    }

    /// Also tells `announce` when a read of an Issue or a PR on screen fails.
    #[must_use]
    pub fn with_failed_reads(mut self, announce: Box<dyn FnMut(&FailedRead) + Send>) -> Self {
        self.announce_failed_read = announce;
        self
    }

    /// Also tells `announce` what the open Repository's last sync was.
    #[must_use]
    pub fn with_last_syncs(mut self, announce: Box<dyn FnMut(&LastSync) + Send>) -> Self {
        self.announce_last_sync = announce;
        self
    }

    /// Also tells `announce` of each Repository, open or not, whose last sync or count of open items
    /// changed, which its page in Settings shows (#534).
    #[must_use]
    pub fn with_repository_syncs(
        mut self,
        announce: Box<dyn FnMut(&RepositoryName) + Send>,
    ) -> Self {
        self.announce_repository_sync = announce;
        self
    }

    /// Also tells `announce` what the queue of syncs is doing, each time that changes.
    #[must_use]
    pub fn with_sync_activity(mut self, announce: AnnounceActivity) -> Self {
        self.announce_sync_activity = announce;
        self
    }

    /// Also tells `announce` the hour's points, each time an answer from GitHub changes them, and nothing
    /// once the hour resets.
    #[must_use]
    pub fn with_hour_points(mut self, announce: AnnouncePoints) -> Self {
        self.announce_hour_points = announce;
        self
    }

    /// Announces `points` if they changed, going back to nothing when the hour resets. Before GitHub's first
    /// answer that counts them, nothing is no change.
    pub(crate) fn hour_points(&mut self, points: Option<HourPoints>) {
        if self.hour_points != points {
            self.hour_points = points;
            (self.announce_hour_points)(self.hour_points.as_ref());
        }
    }

    /// Also tells `announce` the time GitHub's points come back, each time the rate limit's gate starts
    /// holding or moves that time, and nothing once it opens.
    #[must_use]
    pub fn with_points_back(mut self, announce: AnnouncePointsBack) -> Self {
        self.announce_points_back = announce;
        self
    }

    /// Announces the time GitHub's points come back, `at` by this computer's clock, if it changed, or
    /// nothing once the gate opens.
    pub(crate) fn points_back(&mut self, at: Option<OffsetDateTime>) {
        let back = at.map(|at| PointsBack { at });
        if self.points_back != back {
            self.points_back = back;
            // The copy first, so the session reads the gate no later than the window hears it.
            self.copy_shown();
            (self.announce_points_back)(self.points_back.as_ref());
        }
    }

    /// Also tells `announce` of the open Repository's automatic Workbench refresh schedule whenever it
    /// changes, or nothing when no refresh is scheduled (#1214).
    #[must_use]
    pub fn with_refresh_schedule(mut self, announce: AnnounceRefreshSchedule) -> Self {
        self.announce_refresh_schedule = announce;
        self
    }

    /// Announces `schedule` if it changed, or nothing when no automatic Workbench refresh is scheduled.
    pub(crate) fn refresh_schedule(&mut self, schedule: Option<RefreshSchedule>) {
        if self.refresh_schedule != schedule {
            self.refresh_schedule = schedule;
            (self.announce_refresh_schedule)(self.refresh_schedule.as_ref());
        }
    }

    /// A copy of the status and the gate's hold, which the board keeps up to date from now on.
    pub(crate) fn shown(&mut self) -> LatestReader<Shown> {
        let (mut writer, reader) = latest::channel(Shown::default());
        writer.set(&self.now_shown());
        self.shown = Some(writer);
        reader
    }

    fn now_shown(&self) -> Shown {
        Shown {
            account: self.current.account.clone(),
            points_back: self.points_back,
        }
    }

    fn copy_shown(&mut self) {
        let now = self.now_shown();
        if let Some(shown) = &mut self.shown {
            shown.set(&now);
        }
    }

    /// The way to tell the window of a change from another thread.
    pub(crate) fn changes(&self) -> Announced<Change> {
        self.announce_change.clone()
    }

    pub(crate) fn sync_activity(&mut self, activity: Option<SyncActivity>) {
        if self.sync_activity != activity {
            self.sync_activity = activity;
            (self.announce_sync_activity)(self.sync_activity.as_ref());
        }
    }

    pub(crate) fn changed(&mut self, change: &Change) {
        self.announce_change.announce(change);
    }

    pub(crate) fn failed_read(&mut self, failed: &FailedRead) {
        (self.announce_failed_read)(failed);
    }

    pub(crate) fn last_sync(&mut self, last_sync: &LastSync) {
        (self.announce_last_sync)(last_sync);
    }

    pub(crate) fn repository_sync_changed(&mut self, repository: &RepositoryName) {
        (self.announce_repository_sync)(repository);
    }

    /// Whether the account says GitHub can't be reached, or hasn't answered since it couldn't be.
    pub(crate) fn is_offline(&self) -> bool {
        self.current.account.is_offline()
    }

    /// The status the status bar shows now.
    pub(crate) fn status(&self) -> &Status {
        &self.current
    }

    /// Says "Connecting…" while GitHub is asked again, if the account says it can't be reached, so a click
    /// on Refresh shows it was heard. Returns whether it did.
    #[must_use = "only an account that said offline is asked again"]
    pub(crate) fn asking_again(&mut self) -> bool {
        match self.current.account.asking_again() {
            Some(asking) => {
                self.account(asking);
                true
            }
            None => false,
        }
    }

    /// Changes the account, and keeps the problem beside it.
    pub(crate) fn account(&mut self, account: Account) {
        self.set(Status {
            account,
            problem: self.current.problem.clone(),
        });
    }

    /// Shows `problem` after the account, which stays as it is.
    pub(crate) fn problem(&mut self, problem: Error) {
        self.set(Status {
            account: self.current.account.clone(),
            problem: Some(problem),
        });
    }

    /// Says Tsugiki asks GitHub nothing more this run, and `problem` why, after a start that failed for good
    /// or a thread that stopped (#1070).
    pub(crate) fn stopped(&mut self, problem: Error) {
        self.refresh_schedule(None);
        self.set(Status {
            account: Account::Stopped,
            problem: Some(problem),
        });
    }

    /// A board that discards status announcements, for test and fixture helpers.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn quiet() -> Self {
        Self::new(Box::new(|_| {}))
    }

    /// Shows `status`, the account and the problem both, as a finished status check or read of the token
    /// says them.
    pub(crate) fn set(&mut self, status: Status) {
        if self.current != status {
            if let Some(problem) = &status.problem
                && self.current.problem.as_ref() != Some(problem)
            {
                log::error!("The status bar says: {}", problem.message);
            }
            self.current = status;
            // The copy first, so the session reads the status no later than the window hears it.
            self.copy_shown();
            (self.announce)(&self.current);
        }
    }
}

#[cfg(test)]
pub(crate) mod testing;

#[cfg(test)]
mod tests;
