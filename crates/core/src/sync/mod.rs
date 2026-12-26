//! A first sync: the user's own work and each Filter, found by search and fetched in batches, then the trees
//! of the Issues they reach, then the rest of the window as one queue (ADR 0011, ADR 0015). It saves its
//! place after each step, so it comes back to the next page. A Repository that has finished one refreshes
//! instead, which `refresh` handles. One `step` is one request, so the session can answer what else it's
//! asked between them. `github` does the asking, and this decides what to ask for, how much at a time and
//! when to pause.

mod batches;
mod filters;
mod issues;
mod loading;
mod origins;
mod pace;
mod queue;
mod refresh;
mod refresh_log;
mod searches;
mod trees;

pub use queue::{InboxDisplay, OpenRefresh, Progress, Syncs};
pub use searches::WORK_SEARCHES;

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};

use crate::error::{Error, ErrorKind};
use crate::facts::issues::ListedPr;
use crate::facts::pull_requests::{NodeId, PullRequestFacts};
use crate::filters::FilterQuery;
use crate::github::GitHub;
use crate::github::in_flight;
use crate::github::pull_request_content::ViewedWalk;
use crate::github::pull_requests::PrFetch;
use crate::links::{possible_numbers, possible_origin};
use crate::login::Login;
use crate::repository::{RepositoryName, WINDOW_DAYS};
use crate::repository_settings::RepositorySettings;
use crate::status::{ActiveElapsed, LastSync, LoadProgress, PhaseEstimate, SyncPart};
use crate::store::{ChangeCheck, FirstSyncPlace, Judged, Opened, PinId, Store, SyncState};
use crate::work::{archived_by_closing, opened_on};
use batches::fetch;
use filters::{FilterWalk, walk_filters};
use issues::{fetch_issues, fetch_named_issues};
use loading::{Loading, load};
use origins::fetch_origin;
use pace::{StepRecord, SyncPace, UnitProgress};
use refresh::{Changed, Poll, Probing};
use refresh_log::{RefreshPhase, RefreshTiming};
use searches::search;
use trees::read_cross_references;

/// The number of IDs one search page asks for (ADR 0015).
pub const SEARCH_PAGE: usize = 50;
/// The number of PRs one fetch asks for: fewer than a search's, because CI rollups are slow (ADR 0015).
pub const FETCH_BATCH: usize = 25;

/// Services and monotonic clock passed into a single sync step.
pub(super) struct StepDeps<'a, F> {
    pub(super) github: &'a GitHub,
    pub(super) store: &'a Store,
    pub(super) now: &'a mut F,
}

/// Open PR numbers displayed on screens of the open Repository, paired with the rotation cursor that shares
/// the per-refresh probe budget across large lists (#1213).
pub(super) struct DisplayedProbe<'a> {
    pub(super) numbers: &'a [u32],
    pub(super) cursor: &'a mut usize,
}

/// The distinct searches of `repository`'s Filters, each once, in the file's order.
fn filter_queries(repository: &RepositorySettings) -> Vec<FilterQuery> {
    let mut queries: Vec<FilterQuery> = Vec::new();
    for filter in &repository.filters {
        if !queries.contains(&filter.query) {
            queries.push(filter.query.clone());
        }
    }
    queries
}

/// The progress of one Repository's sync.
struct UserWorkSync {
    repository: RepositoryName,
    /// The search of each Filter as the sync started, each once. Which PRs are in Reach comes from the
    /// settings owner's view at each step, which a switch can change while the sync runs.
    filters: Vec<FilterQuery>,
    phase: Phase,
    /// The PRs this run has asked GitHub for, so it asks for each once.
    fetched: BTreeSet<u32>,
    /// The pins whose Issues' trees this run reads, which it marks read as it finishes (#488).
    pin_trees: BTreeMap<u32, PinId>,
    /// The time this sync began by GitHub's clock: what changes after this waits for the next one. Its first
    /// step sets it, or a saved first sync's place.
    started_at: OffsetDateTime,
    /// How the next refresh can learn that nothing changed, as far as this one knows.
    check: ChangeCheck,
    /// A refresh until the store says the Repository never finished a sync, which makes it a first sync.
    kind: Kind,
    /// A step that worked and whose place couldn't be saved, which the next try reports once it can, or the
    /// queue when it gives up on the sync (#1046).
    unsaved: Option<Step>,
    /// Active elapsed timer and per-phase pace samples for this sync (#1215).
    pace: SyncPace,
    /// Per-phase elapsed time and GitHub requests, for a slow refresh's summary (#1281).
    timing: RefreshTiming,
}

enum Phase {
    /// The store hasn't said yet whether this Repository has finished a sync.
    Starting,
    /// A refresh asks whether anything moved.
    CheckingList(Poll),
    /// A refresh lists what moved.
    Polling(Poll),
    FetchingChanged(Changed),
    Probing(Probing),
    Resumable(Resumable),
    /// A refresh that would finish fetches the Issues that the PRs Tsugiki holds name and it lacks (#980).
    FetchingLackingIssues(Asked),
    /// A refresh that would finish reads the Conversations the rules want read ahead, lowest number first
    /// (#157).
    ReadingAhead(Ahead),
}

/// The Issues a refresh has asked GitHub for because the PRs Tsugiki holds name them. This is the queue's
/// bookkeeping, as `Ahead` is, and the next refresh starts it again.
#[derive(Default)]
struct Asked {
    /// The numbers GitHub answered or refused. The store keeps most of them as an Issue or as one that
    /// will never name an Issue, so it doesn't lack them again, and this keeps the rest, such as one GitHub
    /// doesn't find or refused, from being asked for again and again in one refresh.
    numbers: BTreeSet<u32>,
}

/// The reading ahead a refresh has done.
#[derive(Default)]
struct Ahead {
    /// The PRs this refresh has asked GitHub for, so it asks for each once, whatever the rules want next.
    /// That's the queue's bookkeeping, not a rule: it keeps a PR whose Conversation GitHub wouldn't give
    /// from being asked for again and again.
    tried: BTreeSet<u32>,
    /// A PR whose first page of Viewed files named more pages, with the walk that reads them one step at a
    /// time (#582).
    viewed: Option<(u32, ViewedWalk)>,
}

/// The phases a first sync goes through, and so the ones it can stop in and come back to (ADR 0015). A
/// refresh passes through some of them too, but it redoes itself from the store instead.
#[derive(Serialize, Deserialize)]
enum Resumable {
    Searching {
        /// The first of `WORK_SEARCHES` still to read.
        next_search: usize,
        cursor: Option<String>,
        found: Vec<NodeId>,
    },
    SearchingFilters(FilterWalk),
    Fetching(Batches),
    /// The Origin PRs named by the PRs just fetched. `leads.origins` holds only those still to ask for.
    FetchingOrigins {
        why: PrFetch,
        leads: Leads,
    },
    /// A PR shows as a Standalone PR until the batch with its Issue is saved.
    FetchingIssues {
        numbers: Vec<u32>,
        shown: Vec<u32>,
    },
    /// A first sync's window and trees, as one queue.
    Loading(Loading),
    ReadingCrossReferences(Reading),
    /// The Issues a tree's PRs name that Tsugiki lacks.
    FetchingNamedIssues(Vec<u32>),
}

impl From<Resumable> for Phase {
    fn from(place: Resumable) -> Self {
        Self::Resumable(place)
    }
}

/// The facts a first sync's place depends on. If one has changed the sync starts over: `@me` finds another
/// user's work, a Filter's searches have moved on, or another version may read the same place differently.
#[derive(PartialEq, Eq, Serialize, Deserialize)]
struct PlaceOwner {
    version: String,
    login: Option<Login>,
    filters: Vec<FilterQuery>,
}

impl PlaceOwner {
    fn now(store: &Store, filters: &[FilterQuery]) -> Result<Self, Error> {
        Ok(Self {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            login: store.last_login()?,
            filters: filters.to_vec(),
        })
    }
}

/// What a sync is for, which decides what it does beside its phases.
enum Kind {
    /// A sync after the first, which keeps no place to come back to and reads ahead before it finishes. A
    /// sync is one until the store says the Repository has never finished a sync.
    Refresh,
    /// A first sync, with its own state.
    First(FirstSync),
    /// The read of the tree of an Issue the user opened, and nothing else.
    Tree,
}

/// A first sync's own state, which a refresh doesn't have.
struct FirstSync {
    owner: PlaceOwner,
    /// The pages it has read.
    pages: u32,
}

/// A first sync's place, as the store keeps it.
#[derive(Serialize)]
struct PlaceToSave<'a> {
    owner: &'a PlaceOwner,
    place: &'a Resumable,
    fetched: &'a BTreeSet<u32>,
    pin_trees: &'a BTreeMap<u32, PinId>,
    started_at: OffsetDateTime,
    pages: u32,
}

/// `PlaceToSave` as it reads back.
#[derive(Deserialize)]
struct SavedPlace {
    owner: PlaceOwner,
    place: Resumable,
    fetched: BTreeSet<u32>,
    /// None in a place an older Tsugiki saved.
    #[serde(default)]
    pin_trees: BTreeMap<u32, PinId>,
    started_at: OffsetDateTime,
    pages: u32,
}

fn place_problem(problem: serde_json::Error) -> Error {
    Error::new(
        ErrorKind::Internal,
        &format!("Tsugiki can't read where its first sync got to: {problem}"),
    )
}

/// The place this Repository's first sync got to, if it stopped partway and that place can still be read.
fn saved_place(store: &Store, repository: &RepositoryName) -> Result<Option<SavedPlace>, Error> {
    let Some(place) = store.first_sync_place(repository)? else {
        return Ok(None);
    };
    match serde_json::from_str(place.as_str()).map_err(place_problem) {
        Ok(saved) => Ok(Some(saved)),
        Err(problem) => {
            log::warn!(
                "{repository} starts its first sync over: {}",
                problem.message
            );
            Ok(None)
        }
    }
}

/// The PRs left to fetch by ID.
#[derive(Serialize, Deserialize)]
struct Batches {
    ids: Vec<NodeId>,
    why: PrFetch,
    leads: Leads,
}

/// Each shown Issue's cross-references. A tree fills in only when its PRs are saved, in the next phase, so an
/// Issue's rows appear batch by batch.
#[derive(Default, Serialize, Deserialize)]
struct Reading {
    issues: Vec<u32>,
    cursor: Option<String>,
    listed: Vec<ListedPr>,
}

/// The numbers the PRs fetched so far point at.
#[derive(Default, Serialize, Deserialize)]
struct Leads {
    /// The numbers they could name as Issues.
    named: BTreeSet<u32>,
    /// The numbers they could name as Origin PRs.
    origins: BTreeSet<u32>,
    /// The Issues a Filter found that Tsugiki has as they are now. Each still needs its tree read.
    held_issues: BTreeSet<u32>,
}

/// The result of one step.
enum Step {
    /// It asked GitHub for nothing and changed nothing a screen shows: it moved on to the next phase, or
    /// found the count of open items it was to save already saved.
    Moved,
    /// It asked GitHub, and the store didn't change.
    Searched,
    /// The store changed, and a screen showing it needs to ask again. `touched` names the Issues and PRs.
    Saved {
        touched: Vec<u32>,
    },
    /// It saved a new count of the open Issues and PRs and nothing else, which no screen of the Repository
    /// shows, only its page in Settings (#534).
    Recounted,
    Finished,
}

impl Step {
    /// A refresh often finds its answers match what Tsugiki holds, and then no screen needs to ask again.
    fn saved_if_any(touched: Vec<u32>) -> Self {
        if touched.is_empty() {
            Self::Searched
        } else {
            Self::Saved { touched }
        }
    }
}

/// Archives each item of `repository` whose closing `step` saved (#820), under its `settings`, as
/// `archived_by_closing` judges it, and forgets the closings. Only a step that saved can have closed one. A
/// Pinned issue's closing stays for its unpin (#488).
/// A failure leaves the closings to the next step that saves.
pub(crate) fn archive_closings(
    store: &Store,
    (repository, settings): (&RepositoryName, &RepositorySettings),
) -> Result<(), Error> {
    let closings = store.closings(repository)?;
    if closings.is_empty() {
        return Ok(());
    }
    let facts = store.work_facts(repository)?;
    let archived = archived_by_closing(facts, settings, &closings);
    let judged = Judged { archived, closings };
    store.archive_closed(repository, judged, OffsetDateTime::now_utc())
}

/// Brings back to the Inbox each Archived Issue of `repository` that a PR `step` saved opened on (#823),
/// under its `settings`, as `opened_on` judges it, and forgets the openings. Only a step that saved can have
/// seen a PR open. A failure leaves the openings to the next step that saves.
fn bring_back_opened_on(
    store: &Store,
    (repository, settings): (&RepositoryName, &RepositorySettings),
    step: &Step,
) -> Result<(), Error> {
    if !matches!(step, Step::Saved { .. }) {
        return Ok(());
    }
    let openings = store.openings(repository)?;
    if openings.is_empty() {
        return Ok(());
    }
    let facts = store.work_facts(repository)?;
    let issues = opened_on(&facts, settings, &openings);
    store.bring_back(repository, Opened { issues, openings })
}

/// The clients and the Repository a sync's phases work with.
struct Link<'a> {
    github: &'a GitHub,
    store: &'a Store,
    repository: &'a RepositoryName,
    filters: &'a [FilterQuery],
    /// The Filters whose results the store keeps: the Repository's as they are now, so a Filter saved while
    /// the sync runs keeps the results of its first search (#471).
    keep_filters: Vec<FilterQuery>,
    /// The start of a first sync's window. A refresh has no window.
    window_since: Option<OffsetDateTime>,
}

/// A step's result, and the phase to move to.
type Moved = (Step, Option<Phase>);

/// The outcome of one call of a phase's work.
enum PhaseOutcome {
    /// The phase moved straight on to another, whose work runs in the same turn.
    More,
    /// The step finished, with this phase's work done.
    Step(Step),
}

impl UserWorkSync {
    fn new(repository: &RepositorySettings) -> Self {
        Self {
            repository: repository.name.clone(),
            filters: filter_queries(repository),
            phase: Phase::Starting,
            fetched: BTreeSet::new(),
            pin_trees: BTreeMap::new(),
            started_at: OffsetDateTime::now_utc(),
            check: ChangeCheck::Skipped,
            kind: Kind::Refresh,
            unsaved: None,
            pace: SyncPace::default(),
            timing: RefreshTiming::default(),
        }
    }

    /// A read of the whole tree of Issue `number`, and nothing else.
    fn tree_of(repository: &RepositorySettings, number: u32) -> Self {
        let mut sync = Self::new(repository);
        sync.phase = Resumable::ReadingCrossReferences(Reading {
            issues: vec![number],
            ..Reading::default()
        })
        .into();
        sync.kind = Kind::Tree;
        sync
    }

    /// The whole first search of the Filter that searches `query`, and what it finds (#471). It runs as a
    /// tree does: the queue drops it once its steps end, so it moves neither the Repository's last sync nor
    /// the other Filters' results.
    fn filter_of(repository: &RepositorySettings, query: FilterQuery) -> Self {
        let mut sync = Self::new(repository);
        sync.filters = vec![query.clone()];
        sync.phase = Resumable::SearchingFilters(FilterWalk::new(&[query], Vec::new())).into();
        sync.kind = Kind::Tree;
        sync
    }

    /// A first sync's own state, if this is one.
    fn first_sync(&self) -> Option<&FirstSync> {
        match &self.kind {
            Kind::First(first_sync) => Some(first_sync),
            Kind::Refresh | Kind::Tree => None,
        }
    }

    /// Whether this sync has started past its initial queued state.
    fn has_started(&self) -> bool {
        !matches!(self.phase, Phase::Starting)
    }

    /// Starts the sync's active timer on first work or resumes it after a pause (#1215).
    fn start_or_resume(&mut self, now: Instant) {
        self.pace.start_or_resume(now);
    }

    /// Freezes the sync's active timer while paused (#1215).
    fn pause(&mut self, now: Instant) {
        self.pace.pause(now);
    }

    /// Active elapsed timer while running, or nothing while queued or paused (#1215).
    fn active_elapsed(&self) -> Option<ActiveElapsed> {
        self.pace.active_elapsed()
    }

    /// Remaining-time estimate for the current phase while running with enough samples (#1215).
    fn phase_estimate(&self) -> Option<PhaseEstimate> {
        self.pace.estimate()
    }

    /// Recent Issues read so far in `Loading`, or 0 outside it.
    fn window_issues_read(&self) -> u32 {
        match &self.phase {
            Phase::Resumable(Resumable::Loading(loading)) => loading.window_issues_read(),
            Phase::Starting
            | Phase::CheckingList(_)
            | Phase::Polling(_)
            | Phase::FetchingChanged(_)
            | Phase::Probing(_)
            | Phase::Resumable(_)
            | Phase::FetchingLackingIssues(_)
            | Phase::ReadingAhead(_) => 0,
        }
    }

    /// Stable work-unit progress for the current phase, if any (#1215).
    fn unit_progress(&self) -> Option<UnitProgress> {
        match &self.phase {
            Phase::Resumable(Resumable::Loading(loading)) => loading.recent_issues_unit(),
            Phase::Starting
            | Phase::CheckingList(_)
            | Phase::Polling(_)
            | Phase::FetchingChanged(_)
            | Phase::Probing(_)
            | Phase::Resumable(_)
            | Phase::FetchingLackingIssues(_)
            | Phase::ReadingAhead(_) => None,
        }
    }

    /// Runs one step, then saves a first sync's place, so quitting, a crash or going offline comes back to
    /// the next page. A save that fails keeps the step, whose news still counts, for the next try to report.
    /// `settings` are the Repository's as they are now, which say which PRs a refresh reads ahead.
    /// `displayed` names the open PRs shown on screen for this Repository and the rotation cursor across
    /// refreshes.
    fn step<F: FnMut() -> Instant>(
        &mut self,
        deps: &mut StepDeps<'_, F>,
        (settings, displayed): (&RepositorySettings, DisplayedProbe<'_>),
    ) -> Result<Step, Error> {
        let step = match self.unsaved.take() {
            Some(step) => step,
            None => self.advance(deps, (settings, displayed))?,
        };
        // The window must hear of what the step saved, and the closings wait for the next step that saves.
        if matches!(step, Step::Saved { .. })
            && let Err(problem) = archive_closings(deps.store, (&self.repository, settings))
        {
            log::warn!(
                "Tsugiki couldn't archive what closed in {}: {}",
                self.repository,
                problem.message
            );
        }
        if let Err(problem) = bring_back_opened_on(deps.store, (&self.repository, settings), &step)
        {
            log::warn!(
                "Tsugiki couldn't bring back the Issues a PR opened on in {}: {}",
                self.repository,
                problem.message
            );
        }
        match self.save_place(deps.store) {
            Ok(()) => Ok(step),
            Err(problem) => {
                self.unsaved = Some(step);
                Err(problem)
            }
        }
    }

    fn save_place(&self, store: &Store) -> Result<(), Error> {
        let (Some(first_sync), Phase::Resumable(place)) = (self.first_sync(), &self.phase) else {
            return Ok(());
        };
        let saved = PlaceToSave {
            owner: &first_sync.owner,
            place,
            fetched: &self.fetched,
            pin_trees: &self.pin_trees,
            started_at: self.started_at,
            pages: first_sync.pages,
        };
        let text = serde_json::to_string(&saved).map_err(place_problem)?;
        store.save_first_sync_place(&self.repository, FirstSyncPlace::new(text))
    }

    /// Takes up a first sync where it stopped, or starts one.
    fn start_first_sync(&mut self, store: &Store) -> Result<(), Error> {
        let owner = PlaceOwner::now(store, &self.filters)?;
        let saved = saved_place(store, &self.repository)?;
        let Some(saved) = saved.filter(|saved| saved.owner == owner) else {
            self.kind = Kind::First(FirstSync { owner, pages: 0 });
            self.phase = Resumable::Searching {
                next_search: 0,
                cursor: None,
                found: Vec::new(),
            }
            .into();
            return Ok(());
        };
        self.kind = Kind::First(FirstSync {
            owner,
            pages: saved.pages,
        });
        self.phase = saved.place.into();
        self.fetched = saved.fetched;
        self.pin_trees = saved.pin_trees;
        self.started_at = saved.started_at;
        Ok(())
    }

    /// The part of a sync this is, for the status bar.
    fn part(&self) -> SyncPart {
        match (&self.phase, self.first_sync()) {
            (Phase::Resumable(Resumable::Loading(loading)), Some(_)) => {
                if loading.trees_come_first() {
                    SyncPart::Trees
                } else if loading.reads_older_open_items() {
                    SyncPart::OlderOpen
                } else {
                    SyncPart::Window
                }
            }
            (_, Some(_)) => SyncPart::YourWork,
            (_, None) => SyncPart::Refresh,
        }
    }

    /// The progress of a first sync's queue, for the status bar.
    fn load_progress(&self) -> Option<LoadProgress> {
        match &self.phase {
            Phase::Resumable(Resumable::Loading(loading)) => Some(loading.progress(&self.fetched)),
            Phase::Starting
            | Phase::CheckingList(_)
            | Phase::Polling(_)
            | Phase::FetchingChanged(_)
            | Phase::Probing(_)
            | Phase::Resumable(_)
            | Phase::FetchingLackingIssues(_)
            | Phase::ReadingAhead(_) => None,
        }
    }

    /// Puts Issue `number`'s tree first, if this sync is at the point of loading trees, and says if it was.
    fn open_issue(&mut self, number: u32) -> bool {
        if let Phase::Resumable(Resumable::Loading(loading)) = &mut self.phase {
            loading.open_issue(number);
            self.pace.sync_part(self.part());
            true
        } else {
            false
        }
    }

    /// What this sync's requests ask GitHub, as the status bar names them. The kind moves from a refresh to
    /// a first sync once the store says the Repository has never finished one.
    fn asked(&self) -> in_flight::Asking {
        let repository = self.repository.clone();
        match self.kind {
            Kind::Refresh => in_flight::Asking::Refresh { repository },
            Kind::First(_) | Kind::Tree => in_flight::Asking::Sync { repository },
        }
    }

    /// The phase whose work a summary records, if the sync is past `Starting` and in a phase a refresh
    /// counts.
    #[expect(
        clippy::match_same_arms,
        reason = "each phase names its refresh phase in lifecycle order, so `Starting` stays first though it counts as none, as `Searching` and `Loading` do"
    )]
    fn refresh_phase(&self) -> Option<RefreshPhase> {
        match &self.phase {
            Phase::Starting => None,
            Phase::CheckingList(_) | Phase::Polling(_) => Some(RefreshPhase::Poll),
            Phase::FetchingChanged(_) => Some(RefreshPhase::FetchChanged),
            Phase::Probing(_) => Some(RefreshPhase::Probes),
            Phase::FetchingLackingIssues(_) => Some(RefreshPhase::LackingIssues),
            Phase::ReadingAhead(_) => Some(RefreshPhase::ReadAhead),
            Phase::Resumable(Resumable::SearchingFilters(_)) => Some(RefreshPhase::Filters),
            Phase::Resumable(Resumable::Fetching(_)) => Some(RefreshPhase::Fetch),
            Phase::Resumable(Resumable::FetchingOrigins { .. }) => Some(RefreshPhase::Origins),
            Phase::Resumable(Resumable::FetchingIssues { .. }) => Some(RefreshPhase::Issues),
            Phase::Resumable(Resumable::ReadingCrossReferences(_)) => Some(RefreshPhase::Trees),
            Phase::Resumable(Resumable::FetchingNamedIssues(_)) => Some(RefreshPhase::NamedIssues),
            Phase::Resumable(Resumable::Searching { .. } | Resumable::Loading(_)) => None,
        }
    }

    /// Makes one request, or moves on to the next phase, as `advance_phase` says, telling GitHub's client
    /// what the request asks.
    fn advance<F: FnMut() -> Instant>(
        &mut self,
        deps: &mut StepDeps<'_, F>,
        (settings, mut displayed): (&RepositorySettings, DisplayedProbe<'_>),
    ) -> Result<Step, Error> {
        let mut phase = self.refresh_phase();
        // Starting asks only the store which phase comes next, and makes no request to GitHub.
        if matches!(self.phase, Phase::Starting) {
            let _starting = self.advance_phase(deps, (settings, &mut displayed))?;
            phase = self.refresh_phase();
        }
        let start_active_now = (deps.now)();
        let start_active = self.pace.elapsed_at(start_active_now);
        let step_part = self.part();
        let before_completed = self.window_issues_read();
        let mut before = start_active_now;
        loop {
            let requests_before = deps.github.requests_sent();
            let outcome = deps.github.asking(self.asked(), || {
                self.advance_phase(deps, (settings, &mut displayed))
            });
            let after = (deps.now)();
            let requests = deps.github.requests_sent().saturating_sub(requests_before);
            if let Some(phase) = phase
                && matches!(self.kind, Kind::Refresh)
            {
                self.timing
                    .record(phase, after.saturating_duration_since(before), requests);
            }
            match outcome? {
                PhaseOutcome::More => {
                    before = after;
                    phase = self.refresh_phase();
                }
                PhaseOutcome::Step(step) => {
                    self.pace.record_step(StepRecord {
                        now: after,
                        start_active,
                        before_completed,
                        step_part,
                        after_part: self.part(),
                        unit: self.unit_progress(),
                    });
                    return Ok(step);
                }
            }
        }
    }

    /// Makes one request, or moves on to the next phase. A failure leaves the place it had, so the same step
    /// can run again. `More` says the phase moved on to another whose work runs in the same turn; each phase
    /// is measured once before following that transition.
    #[expect(
        clippy::too_many_lines,
        reason = "one dispatch table holds every Phase variant's work together, so a new phase is \
                  checked against the whole dispatch at once"
    )]
    fn advance_phase<F: FnMut() -> Instant>(
        &mut self,
        deps: &mut StepDeps<'_, F>,
        (settings, displayed): (&RepositorySettings, &mut DisplayedProbe<'_>),
    ) -> Result<PhaseOutcome, Error> {
        let link = Link {
            github: deps.github,
            store: deps.store,
            repository: &self.repository,
            filters: &self.filters,
            keep_filters: filter_queries(settings),
            window_since: self
                .first_sync()
                .map(|_| self.started_at - Duration::days(WINDOW_DAYS.into())),
        };
        let fetched = &mut self.fetched;
        let (step, next) = match &mut self.phase {
            // Asking the store is no request to GitHub, so this goes straight on to the first one.
            Phase::Starting => {
                self.started_at = deps.github.clock().now();
                match refresh::first_phase(&link, &mut self.check)? {
                    Some((phase, rebuild_filters)) => {
                        self.phase = phase;
                        self.timing.set_rebuild_filters(rebuild_filters);
                    }
                    None => self.start_first_sync(deps.store)?,
                }
                self.pace.sync_part(self.part());
                return Ok(PhaseOutcome::More);
            }
            Phase::CheckingList(poll) => refresh::check_list(&link, poll, &mut self.check)?,
            Phase::Polling(poll) => refresh::poll(&link, poll, &mut self.check)?,
            Phase::FetchingChanged(changed) => {
                refresh::fetch_changed(&link, changed, fetched, displayed)?
            }
            Phase::Probing(probing) => refresh::probe(&link, probing)?,
            Phase::FetchingLackingIssues(asked) => {
                refresh::fetch_lacking_issues(&link, asked, settings.conventions)?
            }
            Phase::ReadingAhead(ahead) => refresh::read_ahead(&link, ahead, settings)?,
            Phase::Resumable(Resumable::Searching {
                next_search,
                cursor,
                found,
            }) => search(&link, next_search, cursor, found)?,
            Phase::Resumable(Resumable::SearchingFilters(walk)) => {
                walk_filters(&link, walk, &mut self.pin_trees)?
            }
            Phase::Resumable(Resumable::Fetching(batches)) => fetch(&link, batches, fetched)?,
            Phase::Resumable(Resumable::FetchingOrigins { why, leads }) => {
                fetch_origin(&link, *why, leads, fetched)?
            }
            Phase::Resumable(Resumable::FetchingIssues { numbers, shown }) => {
                fetch_issues(&link, numbers, shown)?
            }
            Phase::Resumable(Resumable::Loading(loading)) => load(&link, loading, fetched)?,
            Phase::Resumable(Resumable::ReadingCrossReferences(reading)) => {
                read_cross_references(&link, reading, fetched)?
            }
            Phase::Resumable(Resumable::FetchingNamedIssues(numbers)) => {
                fetch_named_issues(&link, numbers)?
            }
        };
        if let Some(next) = next {
            self.phase = next;
        }
        if let (Step::Finished, Kind::Refresh) = (&step, &self.kind) {
            // A refresh's last two phases follow its others, each once. Asking the store and the rules is no
            // request to GitHub, so this goes straight on to the first request of the next.
            let next = match self.phase {
                Phase::ReadingAhead(_) => None,
                Phase::FetchingLackingIssues(_) => Some(Phase::ReadingAhead(Ahead::default())),
                Phase::Starting
                | Phase::CheckingList(_)
                | Phase::Polling(_)
                | Phase::FetchingChanged(_)
                | Phase::Probing(_)
                | Phase::Resumable(_) => Some(Phase::FetchingLackingIssues(Asked::default())),
            };
            if let Some(next) = next {
                self.phase = next;
                return Ok(PhaseOutcome::More);
            }
        }
        if let (Kind::First(first_sync), Step::Searched | Step::Saved { .. } | Step::Recounted) =
            (&mut self.kind, &step)
        {
            first_sync.pages += 1;
        }
        Ok(PhaseOutcome::Step(step))
    }

    /// Marks read the trees of the pins this sync read (#488), so a later sync doesn't read them again.
    fn mark_pin_trees_read(&self, store: &Store) -> Result<(), Error> {
        if self.pin_trees.is_empty() {
            return Ok(());
        }
        store.read_pin_trees(&self.repository, self.pin_trees.clone())
    }

    /// The log line for a slow refresh that finished with `now` active, or nothing for a fast one or a first
    /// sync (#1281).
    fn slow_refresh_summary(&self, now: Instant) -> Option<String> {
        if !matches!(self.kind, Kind::Refresh) {
            return None;
        }
        self.timing
            .slow_summary(&self.repository, self.pace.elapsed_at(now))
    }

    /// Saves that this sync finished, and says when. The store keeps whole seconds, so the window hears what
    /// a later start reads back. Only a refresh, which read ahead what the store owed, has it forget those
    /// reads. One a Filter switch owed during a first sync waits for the next refresh (#900).
    /// It marks read the trees of the pins it read (#488) first, so a failure to fails the finish, which the
    /// queue tries again.
    fn finish(&self, store: &Store) -> Result<LastSync, Error> {
        self.mark_pin_trees_read(store)?;
        let now = OffsetDateTime::now_utc();
        let finished_at = now.replace_nanosecond(0).unwrap_or(now);
        let state = SyncState {
            started_at: self.started_at,
            finished_at,
            check: self.check.clone(),
            refresh_under_way: false,
        };
        match self.kind {
            Kind::Refresh => store.save_finished_refresh(&self.repository, state)?,
            // No tree gets here: the queue drops one once its steps run out (`step_tree`).
            Kind::First(_) | Kind::Tree => store.save_sync_state(&self.repository, state)?,
        }
        Ok(LastSync {
            repository: self.repository.clone(),
            at: Some(finished_at),
        })
    }
}

impl Leads {
    fn learn_from(&mut self, pull_request: &PullRequestFacts, repository: &RepositoryName) {
        self.named
            .extend(possible_numbers(pull_request, repository));
        self.origins.extend(possible_origin(pull_request));
    }

    /// Leaves only the Origin PRs to ask for. A frozen one stays as it is stored, and the Issues it names
    /// still count, because a Backport can follow it there (ADR 0011).
    fn settle_origins(&mut self, link: &Link<'_>, fetched: &BTreeSet<u32>) -> Result<(), Error> {
        let frozen = link.store.frozen_pull_requests(link.repository)?;
        for origin in frozen.iter().filter(|pr| self.origins.contains(&pr.number)) {
            self.named.extend(possible_numbers(origin, link.repository));
        }
        let held = frozen.iter().map(|pr| pr.number);
        let held: BTreeSet<u32> = held.chain(fetched.iter().copied()).collect();
        self.origins.retain(|number| !held.contains(number));
        Ok(())
    }
}

#[cfg(test)]
mod recovery;
#[cfg(test)]
mod testing;
