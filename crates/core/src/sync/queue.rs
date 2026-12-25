//! The queue of syncs: which runs next, when it can run and when it gives up (ADR 0015).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::{Duration, Instant};

use time::OffsetDateTime;

use super::issues::fetch_issue_batch;
use super::{DisplayedProbe, Link, Step, StepDeps, UserWorkSync};
use crate::error::{Error, ErrorKind};
use crate::filters::FilterQuery;
use crate::github::GitHub;
use crate::github::in_flight::Asking;
use crate::latest::LatestReader;
use crate::repository::RepositoryName;
use crate::repository_settings::RepositorySettings;
use crate::settings::SettingsView;
use crate::status::{ActiveElapsed, Change, LastSync, OpenSync, SyncActivity, SyncPart};
use crate::store::Store;

/// A sync's step can fail this many times in a row for any reason but the network or the rate limit, with
/// one try at each refresh. GitHub's own outages give the same errors as a Repository that has gone, so this
/// lets one pass before the sync leaves the queue. Asking for that Repository again, or restarting, tries
/// again. The timer also tries a Repository that has finished a sync, since a refresh costs a few points. A
/// first sync costs thousands, so it waits for the user.
const TRIES: u8 = 10;

/// State of the open Repository's Workbench refresh in the sync queue (#1214).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenRefresh {
    /// Queued in the sync queue and waiting for its turn or retry.
    Queued,
    /// Running its refresh steps, with its monotonic active timer (#1215).
    Running(ActiveElapsed),
}

/// What a step of the queue did that the rest of the app can see.
#[derive(Debug, PartialEq, Eq)]
pub enum Progress {
    /// Stored facts changed.
    Changed(Change),
    /// The open Repository's sync finished.
    Finished(LastSync),
    /// What the Repository's page in Settings shows of its syncs changed, and nothing its other screens show:
    /// a sync saved a new count of its open items, or the sync of a Repository not open finished (#534).
    Recorded(RepositoryName),
}

/// A step that failed: the problem, for the status bar, and the work that failed.
#[derive(Debug)]
pub struct StepFailure {
    /// It names the Repository when that isn't the open one, unless it speaks for all of GitHub.
    pub problem: Error,
    turn: Turn,
}

/// Why every step waits, and until when.
#[derive(Clone, Copy)]
enum Hold {
    /// Until the next look at GitHub after a failure. The user can ask sooner.
    Retry(Instant),
    /// Until GitHub's points come back, which asking sooner would only waste. The status bar shows the time.
    Points(Instant, OffsetDateTime),
}

impl Hold {
    fn until(self) -> Instant {
        match self {
            Self::Retry(at) | Self::Points(at, _) => at,
        }
    }
}

/// A sync in the queue, with what its own failures have done to it.
struct Queued {
    sync: UserWorkSync,
    /// The time its next step can run, after a failure that spoke for its Repository alone.
    held_until: Option<Instant>,
    /// Its failures in a row that count towards [`TRIES`].
    failures: u8,
}

impl Queued {
    fn new(sync: UserWorkSync) -> Self {
        Self {
            sync,
            held_until: None,
            failures: 0,
        }
    }

    fn is_ready(&self, now: Instant) -> bool {
        self.held_until.is_none_or(|at| at <= now)
    }
}

/// The read of the whole tree of an Issue the user opened.
struct OpenedTree {
    number: u32,
    sync: UserWorkSync,
    failures: u8,
}

/// The fetch of the Issues of a Repository saved before Tsugiki kept states (#231). It runs once a launch,
/// after the Repository's first sync finishes, in the steps no sync is ready for.
struct StateFill {
    repository: RepositoryName,
    /// The Issues still to fetch, lowest number first. Nothing, until the store says which they are.
    numbers: Option<Vec<u32>>,
}

/// The read of the whole search of a Filter the user just saved (#471). It goes ahead of `queue` for its few
/// requests, as an opened Issue's tree does.
struct FilterSearch {
    sync: UserWorkSync,
    /// The current step has used its retry for a failure of this search alone.
    retried_step: bool,
}

/// The work that takes a step.
#[derive(Debug)]
enum Turn {
    /// The first of the opened Issues' trees.
    Tree,
    /// The whole search of a Filter the user just saved.
    Filter,
    /// The first of the fetches of Issues with no state.
    Fill,
    /// The queued sync of this Repository.
    Sync(RepositoryName),
}

/// What a step that didn't finish its sync saved.
enum Stepped {
    Nothing,
    /// Stored facts, with the Issues and PRs they touched.
    Facts(Vec<u32>),
    /// A new count of the open items, and nothing else.
    Count,
}

/// The step as [`Stepped`], or nothing for one that finished its sync.
fn unfinished(step: Step) -> Option<Stepped> {
    Some(match step {
        Step::Finished => return None,
        Step::Moved | Step::Searched => Stepped::Nothing,
        Step::Saved { touched } => Stepped::Facts(touched),
        Step::Recounted => Stepped::Count,
    })
}

/// Whether an Inbox read replaced the visible list or appended an older batch (#1213).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InboxDisplay {
    Replace,
    Append,
}

/// Open PR numbers displayed on screens of the open Repository (#1213).
/// Keeps all deduplicated numbers so refresh can drop already-tracked PRs before applying its probe cap.
#[derive(Default)]
struct DisplayedPrs {
    list: Vec<u32>,
    issues: BTreeMap<u32, Vec<u32>>,
    probe_cursor: usize,
}

impl DisplayedPrs {
    fn clear(&mut self) {
        self.list.clear();
        self.issues.clear();
        self.probe_cursor = 0;
    }

    fn set_list(&mut self, numbers: Vec<u32>) {
        self.list = unique_numbers(numbers);
    }

    fn set_inbox(&mut self, mode: InboxDisplay, numbers: Vec<u32>) {
        match mode {
            InboxDisplay::Append => {
                let mut seen: BTreeSet<u32> = self.list.iter().copied().collect();
                push_unique(&mut self.list, &mut seen, &numbers);
            }
            InboxDisplay::Replace => {
                self.list = unique_numbers(numbers);
            }
        }
    }

    fn set_issue(&mut self, issue: u32, numbers: Vec<u32>) {
        let _ = self.issues.insert(issue, unique_numbers(numbers));
    }

    fn closed_issue(&mut self, issue: u32) {
        let _ = self.issues.remove(&issue);
    }

    /// Deduplicated open PR numbers across open Issue views first, then the active list.
    fn numbers(&self) -> Vec<u32> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for numbers in self.issues.values() {
            push_unique(&mut out, &mut seen, numbers);
        }
        push_unique(&mut out, &mut seen, &self.list);
        out
    }
}

fn push_unique(target: &mut Vec<u32>, seen: &mut BTreeSet<u32>, source: &[u32]) {
    for &number in source {
        if seen.insert(number) {
            target.push(number);
        }
    }
}

fn unique_numbers(numbers: Vec<u32>) -> Vec<u32> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    push_unique(&mut out, &mut seen, &numbers);
    out
}

/// The syncs still to run, one step at a time. Repositories take turns, so a big first sync doesn't keep
/// the others waiting (ADR 0015). The open Repository has every other step, because the window shows it,
/// and the others take theirs in the order they were asked for, the latest first.
pub struct Syncs {
    queue: VecDeque<Queued>,
    /// The whole searches of the Filters the user just saved, which go ahead of `queue` for their few
    /// requests, as `trees` do (#471).
    searches: VecDeque<FilterSearch>,
    /// The searches of a Repository that isn't open any more, waiting for it to open again (#471). The status
    /// bar can't show them meanwhile, and the open Repository's sync mustn't wait behind them.
    parked: VecDeque<FilterSearch>,
    /// The trees of Issues the user opened with no first sync's queue to put them in. Each goes ahead of
    /// `queue` for its few requests, and leaves no trace of a sync behind it.
    trees: VecDeque<OpenedTree>,
    /// The settings owner's view, which each step reads its Repository's settings from.
    settings: LatestReader<SettingsView>,
    /// The Repositories opened since launch, which alone sync, so the session hands the Mirror worker the
    /// wants of their saved facts.
    repositories_opened: Vec<RepositoryName>,
    /// The Issues of `open` the user has opened since it opened. Each reads its tree once, because the
    /// session reads an Issue on screen again about once a minute.
    opened: BTreeSet<u32>,
    /// A wait for all of GitHub, which holds back every step.
    not_before: Option<Hold>,
    /// The open Repository's sync took the last step, so another Repository's takes the next.
    open_went_last: bool,
    /// The Repository the window has open, which alone keeps refreshing.
    open: Option<RepositoryName>,
    /// The fetches of Issues with no state still to run, each behind the syncs that are ready.
    fills: VecDeque<StateFill>,
    /// The Repositories whose fetch of Issues with no state has been queued since launch. An Issue GitHub no
    /// longer has keeps no state, so each launch asks for it once.
    fills_queued: Vec<RepositoryName>,
    /// Bounded open PR numbers displayed in the open Repository, to probe during refreshes (#1213).
    displayed: DisplayedPrs,
}

impl Syncs {
    /// No syncs yet, which read each Repository's settings from the settings owner's `settings`.
    pub fn new(settings: LatestReader<SettingsView>) -> Self {
        Self {
            queue: VecDeque::new(),
            searches: VecDeque::new(),
            parked: VecDeque::new(),
            trees: VecDeque::new(),
            settings,
            repositories_opened: Vec::new(),
            opened: BTreeSet::new(),
            not_before: None,
            open_went_last: false,
            open: None,
            fills: VecDeque::new(),
            fills_queued: Vec::new(),
            displayed: DisplayedPrs::default(),
        }
    }

    /// Opens `repository` and gives its sync the next step, carrying on from where it got if one is already
    /// queued. A new sync searches the Filters the settings owner's view lists now.
    pub fn add(&mut self, repository: RepositoryName) {
        if !self.is_open(&repository) {
            self.opened.clear();
            self.trees.clear();
            self.displayed.clear();
            // A saved Filter's search belongs to the Repository it was saved in, so it waits, set aside,
            // while another Repository is open. It comes back ahead of the queue when its own opens again
            // (#471).
            self.parked.extend(
                (self.searches.drain(..))
                    .filter(|search| !search.sync.repository.is_same(&repository)),
            );
            let mut parked = VecDeque::new();
            while let Some(search) = self.parked.pop_front() {
                if search.sync.repository.is_same(&repository) {
                    self.searches.push_back(search);
                } else {
                    parked.push_back(search);
                }
            }
            self.parked = parked;
        }
        if !self.was_opened(&repository) {
            self.repositories_opened.push(repository.clone());
        }
        let queued = self.take(&repository);
        let sync = match queued {
            Some(queued) => queued.sync,
            None => UserWorkSync::new(&self.settings_of(&repository)),
        };
        self.queue.push_front(Queued::new(sync));
        self.open = Some(repository);
        self.open_went_last = false;
    }

    /// Whether `repository` was opened since launch, so the window lists its items.
    pub fn was_opened(&self, repository: &RepositoryName) -> bool {
        (self.repositories_opened.iter()).any(|opened| opened.is_same(repository))
    }

    /// Queues the timer's refresh of the open Repository, unless a sync of it is under way or waiting. A
    /// store that can't answer queues nothing, because the sync couldn't save, and the status says why.
    pub fn refresh_open(&mut self, store: &Store) {
        let Some(open) = self.open_settings() else {
            return;
        };
        let has_synced = matches!(store.sync_state(&open.name), Ok(Some(_)));
        if has_synced && self.position(&open.name).is_none() {
            let sync = UserWorkSync::new(&open);
            self.queue.push_back(Queued::new(sync));
        }
    }

    /// Answers the user's click: the open Repository takes the next step, and stops waiting for the next
    /// look at GitHub. A wait for GitHub's points stays.
    pub fn refresh_now(&mut self) {
        self.put_open_first();
        if let Some(Hold::Retry(_)) = self.not_before {
            self.not_before = None;
        }
    }

    /// Answers the user's click while GitHub can't be reached: the open Repository takes the next step once
    /// the wait for the next look at GitHub ends.
    pub fn put_open_first(&mut self) {
        if let Some(open) = self.open.clone() {
            self.add(open);
        }
    }

    /// Queues the whole first search of the Filter that searches `query`, which the user just saved (#471).
    /// It goes ahead of the queue, whose sync was built before the Filter existed and so wouldn't search it.
    /// Only the open Repository's Filters come from the window, so any other queues nothing.
    pub fn search_filter(&mut self, repository: &RepositoryName, query: FilterQuery) {
        if !self.is_open(repository) {
            return;
        }
        let settings = self.settings_of(repository);
        self.searches.push_back(FilterSearch {
            sync: UserWorkSync::filter_of(&settings, query),
            retried_step: false,
        });
    }

    /// The work going on, for the status bar. The other Repositories go by name, so their turns don't
    /// change it.
    pub fn activity(&self) -> Option<SyncActivity> {
        let open = match (self.searches.front(), self.trees.front()) {
            (Some(search), _) => Some((&search.sync, search.sync.part())),
            (None, Some(tree)) => Some((&tree.sync, SyncPart::Trees)),
            (None, None) => self
                .queue
                .iter()
                .find(|queued| self.is_open(&queued.sync.repository))
                .map(|queued| (&queued.sync, queued.sync.part())),
        };
        if open.is_none() && self.queue.is_empty() {
            return None;
        }
        let mut elsewhere: Vec<RepositoryName> = self
            .queue
            .iter()
            .map(|queued| &queued.sync.repository)
            .filter(|repository| !self.is_open(repository))
            .cloned()
            .collect();
        elsewhere.sort_by_key(|repository| repository.to_string().to_ascii_lowercase());
        let paused_until = match self.not_before {
            Some(Hold::Points(_, until)) => Some(until),
            Some(Hold::Retry(_)) | None => None,
        };
        Some(SyncActivity {
            open: open.map(|(sync, part)| {
                let first_sync = sync.first_sync();
                OpenSync {
                    repository: sync.repository.clone(),
                    part,
                    pages: first_sync.map_or(0, |first_sync| first_sync.pages),
                    load: sync.load_progress(),
                    elapsed: first_sync.and_then(|_| sync.active_elapsed()),
                    estimate: first_sync.and_then(|_| sync.phase_estimate()),
                }
            }),
            paused_until,
            elsewhere,
        })
    }

    /// Records open PRs shown in a Workbench, Filter, Built-in or Pinned view (#1213).
    pub fn set_displayed_workbench(&mut self, repository: &RepositoryName, numbers: Vec<u32>) {
        if self.is_open(repository) {
            self.displayed.set_list(numbers);
        }
    }

    /// Records open PRs shown in the Inbox (#1213).
    pub fn set_displayed_inbox(
        &mut self,
        repository: &RepositoryName,
        mode: InboxDisplay,
        numbers: Vec<u32>,
    ) {
        if self.is_open(repository) {
            self.displayed.set_inbox(mode, numbers);
        }
    }

    /// Records open PRs shown in Issue `issue`'s PR tree (#1213).
    pub fn set_displayed_issue(
        &mut self,
        repository: &RepositoryName,
        issue: u32,
        numbers: Vec<u32>,
    ) {
        if self.is_open(repository) {
            self.displayed.set_issue(issue, numbers);
        }
    }

    /// Forgets the PR tree of Issue `issue` once its Issue view closes (#1213).
    pub fn closed_issue(&mut self, repository: &RepositoryName, issue: u32) {
        if self.is_open(repository) {
            self.displayed.closed_issue(issue);
        }
    }

    /// Forgets all displayed open PR sets, as when the window reloads (#1213).
    pub fn clear_displayed(&mut self) {
        self.displayed.clear();
    }

    /// Tells the syncs the user opened Issue `number` of the open Repository. A first sync's queue moves its
    /// tree up. With no queue the tree gets its own read, because the PRs older than the window aren't in
    /// yet.
    pub fn open_issue(&mut self, repository: &RepositoryName, number: u32) {
        if !self.is_open(repository) || !self.opened.insert(number) {
            return;
        }
        let queued = self
            .queued_mut(repository)
            .is_some_and(|queued| queued.sync.open_issue(number));
        if queued {
            return;
        }
        let open = self.settings_of(repository);
        self.trees.push_back(OpenedTree {
            number,
            sync: UserWorkSync::tree_of(&open, number),
            failures: 0,
        });
    }

    /// The settings of `repository` in the settings owner's view now, or the defaults for one they don't
    /// list, as a hand edit can take a Repository out while its sync runs.
    fn settings_of(&self, repository: &RepositoryName) -> RepositorySettings {
        (self.settings).read(|view| view.repository(repository.clone()))
    }

    fn open_settings(&self) -> Option<RepositorySettings> {
        Some(self.settings_of(self.open.as_ref()?))
    }

    /// The Repository the window has open, if any.
    pub fn open_repository(&self) -> Option<&RepositoryName> {
        self.open.as_ref()
    }

    /// Whether `repository` is the Repository the window has open.
    pub fn is_open(&self, repository: &RepositoryName) -> bool {
        self.open
            .as_ref()
            .is_some_and(|open| open.is_same(repository))
    }

    /// Whether the queue is paused waiting for GitHub's rate-limit points.
    pub fn is_paused(&self) -> bool {
        matches!(self.not_before, Some(Hold::Points(..)))
    }

    /// State of the open Repository's Workbench refresh in the queue, or nothing when none is queued or its
    /// first sync is running (#1214).
    pub fn open_refresh(&self) -> Option<OpenRefresh> {
        let open = self.open.as_ref()?;
        let queued = self
            .queue
            .iter()
            .find(|queued| queued.sync.repository.is_same(open))
            .filter(|queued| queued.sync.first_sync().is_none())?;
        if queued.held_until.is_some()
            || self.not_before.is_some()
            || !queued.sync.has_started()
            || !self.trees.is_empty()
            || !self.searches.is_empty()
        {
            return Some(OpenRefresh::Queued);
        }
        Some(match queued.sync.active_elapsed() {
            Some(elapsed) => OpenRefresh::Running(elapsed),
            None => OpenRefresh::Queued,
        })
    }

    /// Starts or resumes the active timer of the sync that the next [`Self::step`] will run, clearing any
    /// expired queue-wide hold so the status board can announce resumed work before the GitHub request
    /// blocks (#1215).
    pub fn begin_step(&mut self, now: Instant) {
        if self.not_before.is_some_and(|hold| hold.until() <= now) {
            self.not_before = None;
        }
        let ready = self.queue.iter().any(|queued| queued.is_ready(now));
        if !self.searches.is_empty() || !self.trees.is_empty() || (!ready && !self.fills.is_empty())
        {
            return;
        }
        if let Some(at) = self.next_sync()
            && let Some(queued) = self.queue.get_mut(at)
        {
            queued.sync.start_or_resume(now);
        }
    }

    /// Freezes active timers and suppresses phase estimates for all queued syncs while paused (#1215).
    pub fn pause_all(&mut self, now: Instant) {
        for queued in &mut self.queue {
            queued.sync.pause(now);
        }
    }

    /// Active elapsed timer of the open Repository's queued sync, if it has started and is not paused.
    pub fn open_elapsed(&self) -> Option<ActiveElapsed> {
        let open = self.open.as_ref()?;
        self.queue
            .iter()
            .find(|queued| queued.sync.repository.is_same(open))
            .and_then(|queued| queued.sync.active_elapsed())
    }

    /// Whether the next call to [`Self::step`] will run a step of the open Repository's refresh.
    pub fn will_step_open_refresh(&self) -> bool {
        let now = Instant::now();
        let ready = self.queue.iter().any(|queued| queued.is_ready(now));
        self.searches.is_empty()
            && self.trees.is_empty()
            && (ready || self.fills.is_empty())
            && self
                .next_sync()
                .and_then(|at| self.queue.get(at))
                .is_some_and(|queued| {
                    self.is_open(&queued.sync.repository) && queued.sync.first_sync().is_none()
                })
    }

    fn position(&self, repository: &RepositoryName) -> Option<usize> {
        self.queue
            .iter()
            .position(|queued| queued.sync.repository.is_same(repository))
    }

    fn queued_mut(&mut self, repository: &RepositoryName) -> Option<&mut Queued> {
        self.queue
            .iter_mut()
            .find(|queued| queued.sync.repository.is_same(repository))
    }

    /// Takes `repository`'s sync out of the queue.
    fn take(&mut self, repository: &RepositoryName) -> Option<Queued> {
        self.queue.remove(self.position(repository)?)
    }

    /// The place of the sync that takes the next step. Of the syncs that aren't held back, the open
    /// Repository's and the first of the others take turns. With every sync held back, the one free soonest
    /// goes.
    fn next_sync(&self) -> Option<usize> {
        let now = Instant::now();
        let ready = |open: bool| {
            self.queue.iter().find(|queued| {
                self.is_open(&queued.sync.repository) == open && queued.is_ready(now)
            })
        };
        let next = match (ready(true), ready(false)) {
            (Some(_), Some(other)) if self.open_went_last => other,
            (Some(ready), _) | (None, Some(ready)) => ready,
            (None, None) => self.queue.iter().min_by_key(|queued| queued.held_until)?,
        };
        self.position(&next.sync.repository)
    }

    /// The place and the sync that take the next step, taken out of the queue.
    fn take_next(&mut self) -> Option<(usize, Queued)> {
        let at = self.next_sync()?;
        let queued = self.queue.remove(at)?;
        Some((at, queued))
    }

    /// The time the next step can run, if there is one.
    pub fn ready_at(&self) -> Option<Instant> {
        let free = if self.searches.is_empty() && self.trees.is_empty() && self.fills.is_empty() {
            self.queue
                .iter()
                .map(|queued| queued.held_until.unwrap_or_else(Instant::now))
                .min()?
        } else {
            Instant::now()
        };
        Some(self.not_before.map_or(free, |hold| hold.until().max(free)))
    }

    /// Holds every step back until `at`.
    pub fn wait_until(&mut self, at: Instant) {
        self.not_before = Some(Hold::Retry(at));
    }

    /// Holds back the work whose step failed: all of it if the problem speaks for all of GitHub, or else that
    /// sync alone, so the other Repositories carry on. It waits until `next_refresh`, or for the rate limit
    /// until GitHub's points come back. A saved Filter's own failure uses the next sync turn for its retry.
    /// A sync that keeps failing leaves the queue, and this answers with the news of any step it saved before
    /// its place failed to save, which the retry would have told.
    #[must_use = "a given-up sync's news has to reach the window, which no retry will tell"]
    pub fn after_failure(
        &mut self,
        failure: &StepFailure,
        next_refresh: Instant,
    ) -> Option<Progress> {
        let problem = &failure.problem;
        let hold = hold_after(problem, next_refresh);
        let given_up = if counts_toward_tries(problem.kind) {
            self.count_failure(&failure.turn, problem)
        } else {
            None
        };
        match &failure.turn {
            Turn::Sync(repository) if !problem.kind.speaks_for_all_of_github() => {
                if let Some(queued) = self.queued_mut(repository) {
                    queued.held_until = Some(hold.until());
                    queued.sync.pause(Instant::now());
                }
            }
            // A Filter retries its own failure on the next sync turn, without holding any work.
            Turn::Filter if !problem.kind.speaks_for_all_of_github() => {}
            Turn::Sync(_) | Turn::Tree | Turn::Filter | Turn::Fill => {
                self.not_before = Some(hold);
                self.pause_all(Instant::now());
            }
        }
        given_up
    }

    /// Holds every step back after fetching an opened Issue failed, if `problem` speaks for all of GitHub. An
    /// Issue's own trouble holds back no sync.
    pub fn after_fetch_failure(&mut self, problem: &Error, next_refresh: Instant) {
        if problem.kind.speaks_for_all_of_github() {
            self.not_before = Some(hold_after(problem, next_refresh));
            self.pause_all(Instant::now());
        }
    }

    /// Counts a failure of `turn`'s work towards [`TRIES`], and gives up on a sync that reaches it. Answers
    /// with the news of the step that sync saved before its place failed to save, if it holds one.
    fn count_failure(&mut self, turn: &Turn, problem: &Error) -> Option<Progress> {
        match turn {
            // A fill costs a request a try, and waits for the next refresh like the rest.
            Turn::Fill => None,
            // A search keeps no place and handles its own retry in its step.
            Turn::Filter => None,
            // A tree keeps no place, so it holds no step whose place failed to save.
            Turn::Tree => {
                let gave_up = self.trees.front_mut().is_some_and(|tree| {
                    tree.failures += 1;
                    tree.failures >= TRIES
                });
                if gave_up && let Some(tree) = self.trees.pop_front() {
                    self.give_up_on(&tree, problem);
                }
                None
            }
            Turn::Sync(repository) => {
                let queued = self.queued_mut(repository)?;
                queued.failures += 1;
                if queued.failures < TRIES {
                    return None;
                }
                let queued = self.take(repository)?;
                log::error!(
                    "Tsugiki gave up syncing {}: {}",
                    queued.sync.repository,
                    problem.message
                );
                news(queued.sync.repository, unfinished(queued.sync.unsaved?)?)
            }
        }
    }

    /// Forgets that `tree`'s Issue was opened, so opening it asks again, as does the session's read of an
    /// Issue on screen about once a minute.
    fn give_up_on(&mut self, tree: &OpenedTree, problem: &Error) {
        let number = tree.number;
        self.opened.retain(|opened| *opened != number);
        log::warn!(
            "Tsugiki couldn't read the tree of Issue #{number}: {}",
            problem.message
        );
    }

    /// Runs one step of the work whose turn it is. Answers with what changed for the rest of the app, if
    /// anything did.
    ///
    /// # Errors
    ///
    /// Returns a [`StepFailure`] when the current turn's work fails. An opened Issue's tree and a state fill
    /// report only failures that speak for all of GitHub; a saved Filter's search and a queued sync report
    /// any failure, including one from saving a sync's results. One exception: a saved Filter's search's
    /// save of the pin trees it read is logged and dropped, because the queue drops the search.
    pub fn step(
        &mut self,
        github: &GitHub,
        store: &Store,
    ) -> Result<Option<Progress>, StepFailure> {
        self.step_with_clock(github, store, &mut Instant::now)
    }

    /// Runs one step using `now` for the sync's active elapsed clock, so tests can drive pace calculation
    /// with a controlled clock (#1215).
    pub(super) fn step_with_clock<F: FnMut() -> Instant>(
        &mut self,
        github: &GitHub,
        store: &Store,
        now: &mut F,
    ) -> Result<Option<Progress>, StepFailure> {
        let mut deps = StepDeps { github, store, now };
        // A Filter the user just saved searches first, then an opened Issue's tree, then a fill when no sync
        // is ready.
        if let Some(search) = self.searches.pop_front() {
            return self.step_search(search, &mut deps);
        }
        if let Some(tree) = self.trees.pop_front() {
            return self.step_tree(tree, &mut deps);
        }
        let current = (deps.now)();
        if !self.queue.iter().any(|queued| queued.is_ready(current))
            && let Some(fill) = self.fills.pop_front()
        {
            return self.step_fill(fill, deps.github, deps.store);
        }
        let Some(taken) = self.take_next() else {
            return Ok(None);
        };
        self.step_sync(taken, &mut deps)
    }

    /// Runs a step of `tree`, which goes back to the front of the trees until it finishes.
    fn step_tree<F: FnMut() -> Instant>(
        &mut self,
        mut tree: OpenedTree,
        deps: &mut StepDeps<'_, F>,
    ) -> Result<Option<Progress>, StepFailure> {
        self.not_before = None;
        let settings = self.settings_of(&tree.sync.repository);
        let mut unused_cursor = 0;
        let step = match tree.sync.step(
            deps,
            (
                &settings,
                DisplayedProbe {
                    numbers: &[],
                    cursor: &mut unused_cursor,
                },
            ),
        ) {
            Ok(step) => step,
            // One Issue's trouble mustn't stand in the way of the syncs behind it.
            Err(problem) if !problem.kind.speaks_for_all_of_github() => {
                self.give_up_on(&tree, &problem);
                return Ok(None);
            }
            Err(problem) => {
                self.trees.push_front(tree);
                return Err(StepFailure {
                    problem,
                    turn: Turn::Tree,
                });
            }
        };
        tree.failures = 0;
        let repository = tree.sync.repository.clone();
        // A tree isn't a whole sync, so it doesn't move the time of the last one.
        let Some(stepped) = unfinished(step) else {
            return Ok(None);
        };
        self.trees.push_front(tree);
        Ok(self.after_step(repository, stepped, deps.github))
    }

    /// Runs a step of `search`, the whole search of a Filter the user just saved, which goes back to the
    /// front until it finishes (#471). It is not a sync of the Repository, so it moves neither the time of
    /// the last one nor any other Filter's results. A failure of its own gets one retry on the next sync
    /// turn, ahead of other searches and syncs. A global failure holds back the sync queue.
    fn step_search<F: FnMut() -> Instant>(
        &mut self,
        mut search: FilterSearch,
        deps: &mut StepDeps<'_, F>,
    ) -> Result<Option<Progress>, StepFailure> {
        self.not_before = None;
        let settings = self.settings_of(&search.sync.repository);
        let mut unused_cursor = 0;
        let step = match search.sync.step(
            deps,
            (
                &settings,
                DisplayedProbe {
                    numbers: &[],
                    cursor: &mut unused_cursor,
                },
            ),
        ) {
            Ok(step) => step,
            Err(problem) => {
                if problem.kind.speaks_for_all_of_github() {
                    self.searches.push_front(search);
                } else if !search.retried_step {
                    search.retried_step = true;
                    self.searches.push_front(search);
                }
                return Err(StepFailure {
                    problem,
                    turn: Turn::Filter,
                });
            }
        };
        search.retried_step = false;
        let repository = search.sync.repository.clone();
        let Some(stepped) = unfinished(step) else {
            // The queue drops a search once its steps end, so no `finish` marks read the pin trees it read.
            // A store that won't take them leaves them for the next sync, as a tree's trouble ends the tree.
            if let Err(problem) = search.sync.mark_pin_trees_read(deps.store) {
                log::warn!(
                    "Tsugiki couldn't save the trees the saved Filter's search read: {}",
                    problem.message
                );
            }
            return Ok(None);
        };
        self.searches.push_front(search);
        Ok(self.after_step(repository, stepped, deps.github))
    }

    /// Runs a step of the sync `queued`, taken from place `at`, which then goes to the back of the queue,
    /// behind the others'. A step that fails puts it back in its place.
    fn step_sync<F: FnMut() -> Instant>(
        &mut self,
        (at, mut queued): (usize, Queued),
        deps: &mut StepDeps<'_, F>,
    ) -> Result<Option<Progress>, StepFailure> {
        self.not_before = None;
        let is_open = self.is_open(&queued.sync.repository);
        queued.held_until = None;
        queued.sync.start_or_resume((deps.now)());
        let settings = self.settings_of(&queued.sync.repository);
        let (displayed, mut unused_cursor) = if is_open {
            (self.displayed.numbers(), 0)
        } else {
            (Vec::new(), 0)
        };
        let cursor = if is_open {
            &mut self.displayed.probe_cursor
        } else {
            &mut unused_cursor
        };
        let stepped = queued.sync.step(
            deps,
            (
                &settings,
                DisplayedProbe {
                    numbers: &displayed,
                    cursor,
                },
            ),
        );
        let stepped = match stepped.map(unfinished) {
            Ok(Some(stepped)) => stepped,
            Ok(None) => match queued.sync.finish(deps.store) {
                Ok(finished) => {
                    if let Some(summary) = queued.sync.slow_refresh_summary((deps.now)()) {
                        log::info!("{summary}");
                    }
                    self.queue_fill(&finished.repository);
                    self.open_went_last = is_open;
                    return Ok(Some(if is_open {
                        Progress::Finished(finished)
                    } else {
                        Progress::Recorded(finished.repository)
                    }));
                }
                Err(problem) => return Err(self.put_back(at, queued, problem)),
            },
            Err(problem) => return Err(self.put_back(at, queued, problem)),
        };
        self.open_went_last = is_open;
        queued.failures = 0;
        let repository = queued.sync.repository.clone();
        self.queue.push_back(queued);
        Ok(self.after_step(repository, stepped, deps.github))
    }

    /// Puts back a sync whose step failed, at `at`. The status bar shows the problem beside the open
    /// Repository, so it names another Repository's, unless the problem speaks for all of GitHub.
    fn put_back(&mut self, at: usize, queued: Queued, problem: Error) -> StepFailure {
        let repository = queued.sync.repository.clone();
        self.queue.insert(at, queued);
        let problem = if self.is_open(&repository) || problem.kind.speaks_for_all_of_github() {
            problem
        } else {
            Error {
                kind: problem.kind,
                message: format!("{repository}: {}", problem.message),
            }
        };
        StepFailure {
            problem,
            turn: Turn::Sync(repository),
        }
    }

    /// Queues the fetch of `repository`'s Issues with no state, unless one was queued since launch.
    fn queue_fill(&mut self, repository: &RepositoryName) {
        if self
            .fills_queued
            .iter()
            .any(|queued| queued.is_same(repository))
        {
            return;
        }
        self.fills_queued.push(repository.clone());
        self.fills.push_back(StateFill {
            repository: repository.clone(),
            numbers: None,
        });
    }

    /// Runs a step of `fill`, which goes back to the front of the fills until it has no Issue left.
    fn step_fill(
        &mut self,
        mut fill: StateFill,
        github: &GitHub,
        store: &Store,
    ) -> Result<Option<Progress>, StepFailure> {
        self.not_before = None;
        let stepped = match fill_step(&mut fill, github, store) {
            Ok(stepped) => stepped,
            // The Issues' own trouble mustn't stand in the way of the syncs, so it waits for the next launch.
            Err(problem) if !problem.kind.speaks_for_all_of_github() => {
                log::warn!(
                    "Tsugiki couldn't fetch the states of {}'s Issues: {}",
                    fill.repository,
                    problem.message
                );
                return Ok(None);
            }
            Err(problem) => {
                self.fills.push_front(fill);
                return Err(StepFailure {
                    problem,
                    turn: Turn::Fill,
                });
            }
        };
        let repository = fill.repository.clone();
        if !fill.numbers.as_ref().is_some_and(Vec::is_empty) {
            self.fills.push_front(fill);
        }
        Ok(self.after_step(repository, stepped, github))
    }

    /// Passes on what a step saved, and holds every step back while the rate limit's gate holds, until
    /// GitHub's points come back.
    fn after_step(
        &mut self,
        repository: RepositoryName,
        stepped: Stepped,
        github: &GitHub,
    ) -> Option<Progress> {
        self.not_before = github.points_back().map(instant_of).map(points_hold);
        if self.not_before.is_some() {
            self.pause_all(Instant::now());
        }
        news(repository, stepped)
    }
}

/// The news for the rest of the app of what a step of `repository`'s work saved, if it saved anything.
fn news(repository: RepositoryName, stepped: Stepped) -> Option<Progress> {
    match stepped {
        Stepped::Nothing => None,
        Stepped::Facts(items) => Some(Progress::Changed(Change { repository, items })),
        Stepped::Count => Some(Progress::Recorded(repository)),
    }
}

/// One step of `fill`: the store's list of the Issues with no state, or GitHub's answer for the next batch.
fn fill_step(fill: &mut StateFill, github: &GitHub, store: &Store) -> Result<Stepped, Error> {
    let Some(numbers) = &mut fill.numbers else {
        fill.numbers = Some(store.issues_without_state(&fill.repository)?);
        return Ok(Stepped::Nothing);
    };
    let link = Link {
        github,
        store,
        repository: &fill.repository,
        filters: &[],
        keep_filters: Vec::new(),
        window_since: None,
    };
    let asked = Asking::Sync {
        repository: fill.repository.clone(),
    };
    let saved = github.asking(asked, || fetch_issue_batch(&link, numbers))?;
    let touched = Some(saved.touched).filter(|touched| !touched.is_empty());
    Ok(touched.map_or(Stepped::Nothing, Stepped::Facts))
}

/// The wait after `problem`: for the rate limit, until GitHub's points come back, as its gate says, and
/// else, or for a reset that has passed, until `next_refresh`.
fn hold_after(problem: &Error, next_refresh: Instant) -> Hold {
    match problem.kind {
        ErrorKind::RateLimited { resets_at } => {
            let back = resets_at
                .and_then(|at| OffsetDateTime::from_unix_timestamp(i64::from(at)).ok())
                .filter(|at| *at > OffsetDateTime::now_utc());
            points_hold(back.map_or(next_refresh, instant_of))
        }
        ErrorKind::Offline
        | ErrorKind::CertificateDates
        | ErrorKind::NoToken
        | ErrorKind::Unauthorized
        | ErrorKind::WriteRefused
        | ErrorKind::WriteOutcomeUnknown
        | ErrorKind::NotFound
        | ErrorKind::Conflict
        | ErrorKind::QueryRefused
        | ErrorKind::Internal => Hold::Retry(next_refresh),
    }
}

/// A failure of this kind counts towards [`TRIES`]. The network and the rate limit come back by themselves,
/// and fixing the clock is up to the user, and the next try after it goes through.
fn counts_toward_tries(kind: ErrorKind) -> bool {
    match kind {
        ErrorKind::RateLimited { .. } | ErrorKind::Offline | ErrorKind::CertificateDates => false,
        ErrorKind::NoToken
        | ErrorKind::Unauthorized
        | ErrorKind::WriteRefused
        | ErrorKind::WriteOutcomeUnknown
        | ErrorKind::NotFound
        | ErrorKind::Conflict
        | ErrorKind::QueryRefused
        | ErrorKind::Internal => true,
    }
}

/// A wait for GitHub's points until `at`.
fn points_hold(at: Instant) -> Hold {
    let wait = at.saturating_duration_since(Instant::now());
    Hold::Points(at, OffsetDateTime::now_utc() + wait)
}

/// The instant this computer's clock reaches `at`, which the gate holds no more than an hour away.
fn instant_of(at: OffsetDateTime) -> Instant {
    Instant::now() + Duration::try_from(at - OffsetDateTime::now_utc()).unwrap_or(Duration::ZERO)
}

#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;
