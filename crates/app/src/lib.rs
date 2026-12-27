//! The Tauri app around `tsugiki-core`: commands, events, the window and a read-only copy of the core's
//! status for those commands (ADR 0007).

#![forbid(unsafe_code)]

mod first_frame;
mod navigation;
mod slow_commands;
mod startup;
mod wiring;

use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use specta::Type;
pub use startup::run;
use tauri::State;
use tauri_specta::{Builder, Event, collect_commands, collect_events};
use tsugiki_core::build::Build;
use tsugiki_core::calls::{AcceptedDiff, Calls, ItemFetch, PrFiles, UndoOutcome};
use tsugiki_core::definitions::{
    Answer, Code, DiffEnd, HitFile, HitLines, Lookup, OnIndex, OnWaiting, ServerName, ServerRow,
    SymbolOccurrence, Ticket,
};
use tsugiki_core::diff::{DiffOf, DiffRow, Found, HeadLine, PrAt};
use tsugiki_core::error::{Error, ErrorKind};
use tsugiki_core::facts::CommitSha;
use tsugiki_core::facts::activity::{
    ActionHistory, ActionHistoryPage, ItemKey, ShowMuted, UndoAvailable,
};
use tsugiki_core::filters::{FilterQuery, OnWorkbench};
use tsugiki_core::github::in_flight::InFlight;
use tsugiki_core::github::points::HourPoints;
use tsugiki_core::highlight::Span;
use tsugiki_core::latest::{LatestReader, channel};
use tsugiki_core::login::Login;
use tsugiki_core::measurement::Measurement;
use tsugiki_core::mirror::{
    CloneRefusal, Cloning, LookupAt, MirrorProblem, RepositoryMirror, Unfetched,
};
use tsugiki_core::mirror_source::MirrorSource;
use tsugiki_core::misses::{Miss, StartupPhase, StartupTimeline};
use tsugiki_core::read_only::RepositoryState;
use tsugiki_core::releases::NewVersion;
use tsugiki_core::repository::RepositoryName;
use tsugiki_core::repository_settings::{MirrorCost, NameCheck, RepositorySettings};
use tsugiki_core::search::{Query, SearchId, SearchState, TextSearch};
use tsugiki_core::settings::{
    CommandId, Home, LoadedSettings, PaneLayout, SettingsOwner, TokenSource,
};
use tsugiki_core::status::{
    Change, FailedRead, LastSync, PointsBack, RefreshSchedule, RefreshScheduleSnapshot, Status,
    SyncActivity, SyncActivitySnapshot,
};
use tsugiki_core::theme::ThemeKind;
use tsugiki_core::version::Version;
use tsugiki_core::web::{GitHubItem, WebAddress};
use tsugiki_core::work::{Hiding, SeenMark, Unseen};
use tsugiki_core::workbench::inbox::{Inbox, InboxPage};
use tsugiki_core::workbench::issue_view::IssueView;
use tsugiki_core::workbench::pr_files::{FileLine, LineInDiff};
use tsugiki_core::workbench::pr_view::PrView;
use tsugiki_core::workbench::quick_open::QuickOpenFound;
use tsugiki_core::workbench::{Answered, Asked, Workbench, WorkbenchView};

#[tauri::command]
#[specta::specta]
fn about() -> tsugiki_core::About {
    tsugiki_core::about(&version(), Build::CURRENT)
}

/// The typed search clicking the person `login` runs (#472), as the core spells it, for the window to put in
/// the Inbox's search box. This waits on nothing.
#[tauri::command]
#[specta::specta]
fn person_query(login: &str) -> Result<String, Error> {
    let login = Login::parse(login)
        .ok_or_else(|| Error::new(ErrorKind::Internal, "The name doesn't name one person."))?;
    Ok(FilterQuery::person(&login).as_str().to_owned())
}

/// Opens WebView2's DevTools for the window that asks, from the palette (#460). Only a development build
/// has DevTools: a release turns the browser's keys off and refuses here too (ADR 0013).
#[tauri::command]
#[specta::specta]
fn open_devtools<R: tauri::Runtime>(window: tauri::WebviewWindow<R>) -> Result<(), Error> {
    open_devtools_in(Build::CURRENT, &window)
}

fn open_devtools_in<R: tauri::Runtime>(
    build: Build,
    window: &tauri::WebviewWindow<R>,
) -> Result<(), Error> {
    match build {
        Build::Release => Err(Error::new(
            ErrorKind::Internal,
            "A release build of Tsugiki has no DevTools.",
        )),
        Build::Development => {
            show_devtools(window);
            Ok(())
        }
    }
}

/// Tauri has DevTools only in a debug build, and a release never asks for them.
#[cfg(debug_assertions)]
fn show_devtools<R: tauri::Runtime>(window: &tauri::WebviewWindow<R>) {
    window.open_devtools();
}

#[cfg(not(debug_assertions))]
fn show_devtools<R: tauri::Runtime>(_: &tauri::WebviewWindow<R>) {}

/// This build's version, with the commit `build.rs` found, if it found one.
pub(crate) fn version() -> Version {
    Version::new(option_env!("TSUGIKI_COMMIT"))
}

type LatestStatus = LatestReader<Status>;

/// The whole app-wide state, for a window that has just loaded (ADR 0008).
#[tauri::command]
#[specta::specta]
fn status(latest: State<'_, LatestStatus>) -> Status {
    latest.get()
}

type LatestLastSync = LatestReader<Option<LastSync>>;

/// When the open Repository last finished a sync, for a window that has just loaded. A window asking before
/// the core knows gets nothing, and the core's event then tells it.
#[tauri::command]
#[specta::specta]
fn last_sync(latest: State<'_, LatestLastSync>) -> Option<LastSync> {
    latest.get()
}

type LatestSyncActivity = LatestReader<Option<SyncActivity>>;

/// What the queue of syncs is doing, for a window that has just loaded.
#[tauri::command]
#[specta::specta]
fn sync_activity(
    latest: State<'_, LatestSyncActivity>,
    started: State<'_, Started>,
) -> Option<SyncActivitySnapshot> {
    latest
        .get()
        .map(|activity| activity.snapshot(started.instant()))
}

type LatestRefreshSchedule = LatestReader<Option<RefreshSchedule>>;

/// The open Repository's automatic Workbench refresh schedule, for a window that has just loaded (#1214).
#[tauri::command]
#[specta::specta]
fn refresh_schedule(
    latest: State<'_, LatestRefreshSchedule>,
    started: State<'_, Started>,
) -> Option<RefreshScheduleSnapshot> {
    latest
        .get()
        .map(|schedule| schedule.snapshot(started.instant()))
}

type LatestHourPoints = LatestReader<Option<HourPoints>>;

/// The hour's GitHub points, for a window that has just loaded. Nothing, until GitHub's first answer of the
/// run says, and from the hour's reset until an answer of the next hour says.
#[tauri::command]
#[specta::specta]
fn hour_points(latest: State<'_, LatestHourPoints>) -> Option<HourPoints> {
    latest.get()
}

type LatestPointsBack = LatestReader<Option<PointsBack>>;

/// The time GitHub's points come back, while the rate limit's gate holds every request to GitHub, for a
/// window that has just loaded.
#[tauri::command]
#[specta::specta]
fn points_back(latest: State<'_, LatestPointsBack>) -> Option<PointsBack> {
    latest.get()
}

type LatestInFlight = LatestReader<Option<InFlight>>;

/// The request to GitHub in flight, for a window that has just loaded.
#[tauri::command]
#[specta::specta]
fn in_flight(latest: State<'_, LatestInFlight>) -> Option<InFlight> {
    latest.get()
}

type LatestUndo = LatestReader<Option<UndoAvailable>>;

/// Which Archive or Mute entry Undo currently holds in memory, if any (#1071).
#[tauri::command]
#[specta::specta]
fn undo_available(latest: State<'_, LatestUndo>) -> Option<UndoAvailable> {
    latest.get()
}

type LatestCloning = LatestReader<Option<Cloning>>;

/// The clone of a mirror under way, for a window that has just loaded.
#[tauri::command]
#[specta::specta]
fn cloning(latest: State<'_, LatestCloning>) -> Option<Cloning> {
    latest.get()
}

type LatestMirrorProblem = LatestReader<Option<MirrorProblem>>;

/// The latest reason no mirror can be made, for a window as it loads.
#[tauri::command]
#[specta::specta]
fn mirror_problem(latest: State<'_, LatestMirrorProblem>) -> Option<MirrorProblem> {
    latest.get()
}

type LatestMirrorQuestion = LatestReader<Option<RepositoryName>>;

/// The first Repository whose mirror waits to hear where it gets its objects, for a window as it loads.
#[tauri::command]
#[specta::specta]
fn mirror_question(latest: State<'_, LatestMirrorQuestion>) -> Option<RepositoryName> {
    latest.get()
}

type LatestNewVersion = LatestReader<Option<NewVersion>>;

/// The newest version out that is newer than the running one, for a window as it loads. Nothing, until a
/// check finds one.
#[tauri::command]
#[specta::specta]
fn new_version(latest: State<'_, LatestNewVersion>) -> Option<NewVersion> {
    latest.get()
}

type LatestMirrorStates = LatestReader<Vec<RepositoryMirror>>;

/// The state of each Repository's mirror the worker has heard of, for a window as it loads.
#[tauri::command]
#[specta::specta]
fn mirror_states(latest: State<'_, LatestMirrorStates>) -> Vec<RepositoryMirror> {
    latest.get()
}

/// Whether the mirrors' worker holds back git while GitHub can't be reached. A type of its own, as Tauri
/// tells managed state apart by type, and another `bool` would take its place.
#[derive(Clone, Copy)]
struct MirrorsHeld(bool);

type LatestMirrorsHeld = LatestReader<MirrorsHeld>;

/// Whether the mirrors' worker holds back git while GitHub can't be reached, for a window as it loads.
#[tauri::command]
#[specta::specta]
fn mirrors_held(latest: State<'_, LatestMirrorsHeld>) -> bool {
    latest.get().0
}

/// Says why the clone in `folder` can't lend its objects to `repository`'s mirror, or nothing if it can.
fn check_named_clone(
    repository: &str,
    folder: &Path,
    calls: &Calls,
) -> Result<Option<CloneRefusal>, Error> {
    Ok(calls.check_clone(folder, &RepositoryName::parse(repository)?))
}

/// Starts `repository`'s clone ahead of the others, with its objects from `source`, and saves the answer in
/// `machine.toml`.
fn choose_named_source(repository: &str, source: MirrorSource, calls: &Calls) -> Result<(), Error> {
    calls.choose_mirror_source(RepositoryName::parse(repository)?, source)
}

/// Opens the system's picker for a folder or a program, and gives the one the user picked, if they picked
/// one.
pub(crate) type PickPath = Arc<dyn Fn(Pick) -> Option<PathBuf> + Send + Sync>;

/// What the system's picker picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pick {
    Folder,
    /// A language server's program, for its row in Settings › Advanced.
    Program,
}

/// The system's picker, which the commands share.
pub(crate) struct Picker(PickPath);

/// The log that language server `server` writes for `repository`, which lives beside its Lookup checkout,
/// once the server has written one.
fn server_log_of(repository: &str, server: ServerName, calls: &Calls) -> Result<PathBuf, Error> {
    calls.server_log(&RepositoryName::parse(repository)?, server)
}

/// Looks at git and the disk again, and tries the clones that waited for them, and returns at once.
#[tauri::command]
#[specta::specta]
fn check_mirrors_again(calls: State<'_, Calls>) {
    calls.check_mirrors_again();
}

/// Refreshes the open Repository now, and returns at once.
#[tauri::command]
#[specta::specta]
fn refresh(calls: State<'_, Calls>) {
    calls.refresh();
}

/// Tells the core the user opened an Issue, which reads what it says from GitHub, and returns at once. Its
/// Last seen stays: only Mark Seen moves it.
#[tauri::command]
#[specta::specta]
fn open_issue(repository: &str, number: u32, calls: State<'_, Calls>) -> Result<(), Error> {
    calls.open_issue(RepositoryName::parse(repository)?, number);
    Ok(())
}

/// Tells the core the user opened PR `number`. The Files tab reads the diff once it shows.
fn open_pull_request(repository: &str, number: u32, calls: &Calls) -> Result<(), Error> {
    calls.open_pull_request(&RepositoryName::parse(repository)?, number)
}

/// Mark Seen on what `mark` names, as the window drew it: an item, and for an Issue every PR in its tree.
/// Returns at once, and the `changed` event follows, then `acted` with the list it left (#1052).
#[tauri::command]
#[specta::specta]
fn mark_seen(
    repository: &str,
    mark: SeenMark,
    asked: Asked,
    calls: State<'_, Calls>,
) -> Result<(), Error> {
    calls.mark_seen(RepositoryName::parse(repository)?, mark, asked);
    Ok(())
}

/// Mark Unseen on what `unseen` names, which unarchives the item that holds it when the window draws that
/// Archived (#491). Returns at once, and the `changed` event follows, then `acted` with the list it left
/// (#1052).
#[tauri::command]
#[specta::specta]
fn mark_unseen(
    repository: &str,
    unseen: Unseen,
    asked: Asked,
    calls: State<'_, Calls>,
) -> Result<(), Error> {
    calls.mark_unseen(RepositoryName::parse(repository)?, unseen, asked);
    Ok(())
}

/// Archive on the item `hiding` names, with the Mark Seen the window drew for it (#490). Returns at once,
/// and the `changed` event follows, then `acted` with the list it left (#1052).
#[tauri::command]
#[specta::specta]
fn archive(
    repository: &str,
    hiding: Hiding,
    asked: Asked,
    calls: State<'_, Calls>,
) -> Result<(), Error> {
    calls.archive(RepositoryName::parse(repository)?, hiding, asked);
    Ok(())
}

/// Mark Seen with the mark `hiding` carries on the item it names, which the window draws Archived: it stays
/// Archived, in its place in the Archived view (#491). Returns at once, and the `changed` event follows, then
/// `acted` with the list it left (#1052).
#[tauri::command]
#[specta::specta]
fn keep_archived(
    repository: &str,
    hiding: Hiding,
    asked: Asked,
    calls: State<'_, Calls>,
) -> Result<(), Error> {
    calls.keep_archived(RepositoryName::parse(repository)?, hiding, asked);
    Ok(())
}

/// Unarchives the item `item` names, and returns at once. The `changed` event follows, then `acted` with the
/// list it left (#1052).
#[tauri::command]
#[specta::specta]
fn unarchive(
    repository: &str,
    item: ItemKey,
    asked: Asked,
    calls: State<'_, Calls>,
) -> Result<(), Error> {
    calls.unarchive(RepositoryName::parse(repository)?, item, asked);
    Ok(())
}

/// Mute on the item `hiding` names, with the Mark Seen the window drew for it (#492). Returns at once, and
/// the `changed` event follows, then `acted` with the list it left (#1052).
#[tauri::command]
#[specta::specta]
fn mute(
    repository: &str,
    hiding: Hiding,
    asked: Asked,
    calls: State<'_, Calls>,
) -> Result<(), Error> {
    calls.mute(RepositoryName::parse(repository)?, hiding, asked);
    Ok(())
}

/// Unmutes the item `item` names, and returns at once.
#[tauri::command]
#[specta::specta]
fn unmute(repository: &str, item: ItemKey, calls: State<'_, Calls>) -> Result<(), Error> {
    calls.unmute(RepositoryName::parse(repository)?, item);
    Ok(())
}

/// Mute author on `author` in `repository` (#494). Returns at once: the core marks their open items seen in
/// the background, and the `changed` event follows, then `acted` with the list it left (#1052).
#[tauri::command]
#[specta::specta]
fn mute_author(
    repository: &str,
    author: Login,
    asked: Asked,
    calls: State<'_, Calls>,
) -> Result<(), Error> {
    calls.mute_author(RepositoryName::parse(repository)?, author, asked);
    Ok(())
}

/// Unmutes `author` in `repository`, and returns at once.
#[tauri::command]
#[specta::specta]
fn unmute_author(repository: &str, author: Login, calls: State<'_, Calls>) -> Result<(), Error> {
    calls.unmute_author(RepositoryName::parse(repository)?, author);
    Ok(())
}

/// Pins Issue `number` of `repository` (#488), and returns at once. The `changed` event follows, then
/// `acted` with the list it left (#1052).
#[tauri::command]
#[specta::specta]
fn pin(repository: &str, number: u32, asked: Asked, calls: State<'_, Calls>) -> Result<(), Error> {
    calls.pin(RepositoryName::parse(repository)?, number, asked);
    Ok(())
}

/// Unpins Issue `number` of `repository` (#488), and returns at once. The `changed` event follows, then
/// `acted` with the list it left (#1052).
#[tauri::command]
#[specta::specta]
fn unpin(
    repository: &str,
    number: u32,
    asked: Asked,
    calls: State<'_, Calls>,
) -> Result<(), Error> {
    calls.unpin(RepositoryName::parse(repository)?, number, asked);
    Ok(())
}

/// Turns "Show muted" on the Inbox of `repository` to `show` (#825), once the store has kept it.
fn switch_show_muted_of(repository: &str, show: ShowMuted, calls: &Calls) -> Result<(), Error> {
    calls.switch_show_muted(RepositoryName::parse(repository)?, show)
}

/// Undoes the last successful Archive or Mute in `repository`, if one is held (#1071).
fn undo_of(
    repository: &str,
    expected_id: Option<u32>,
    calls: &Calls,
) -> Result<UndoOutcome, Error> {
    calls.undo(RepositoryName::parse(repository)?, expected_id)
}

/// Tells the core another view hides the Issue or PR the user opened, and returns at once.
#[tauri::command]
#[specta::specta]
fn hide_item(repository: &str, number: u32, calls: State<'_, Calls>) -> Result<(), Error> {
    calls.hide_item(RepositoryName::parse(repository)?, number);
    Ok(())
}

/// Tells the core the Issue or PR the user opened shows again, and returns at once.
#[tauri::command]
#[specta::specta]
fn show_item(repository: &str, number: u32, calls: State<'_, Calls>) -> Result<(), Error> {
    calls.show_item(RepositoryName::parse(repository)?, number);
    Ok(())
}

/// Tells the core the user left the Issue or PR they opened, and returns at once.
#[tauri::command]
#[specta::specta]
fn close_item(repository: &str, number: u32, calls: State<'_, Calls>) -> Result<(), Error> {
    calls.close_item(RepositoryName::parse(repository)?, number);
    Ok(())
}

/// Tells the core the window hid, and returns at once.
#[tauri::command]
#[specta::specta]
fn window_hidden(calls: State<'_, Calls>) {
    calls.window_hidden();
}

/// Tells the core the window shows again, and returns at once.
#[tauri::command]
#[specta::specta]
fn window_shown(calls: State<'_, Calls>) {
    calls.window_shown();
}

/// Tells the core the window loaded afresh, with no item open, and returns at once.
#[tauri::command]
#[specta::specta]
fn window_loaded(calls: State<'_, Calls>) {
    calls.window_loaded();
}

/// The settings Tsugiki last read, and what was wrong with their files (ADR 0014).
#[tauri::command]
#[specta::specta]
fn settings(owner: State<'_, SettingsOwner>) -> LoadedSettings {
    owner.view().loaded
}

/// Turns the window that asks to `side`, its title bar and native controls with it, or back to following
/// the system with none (#755). The page asks for the side of the theme it is about to show, once it has the
/// `themes` answer, and sends the next ask only after this one answers. Back to the system, it says the side
/// the window is on, or none if the window can't say.
///
/// It doesn't wait, so Tauri runs it on the main thread, where the window's theme is read at once.
#[tauri::command]
#[specta::specta]
fn turn_window<R: tauri::Runtime>(
    side: Option<ThemeKind>,
    window: tauri::WebviewWindow<R>,
) -> Option<ThemeKind> {
    let themed = first_frame::ThemedWindow {
        set_theme: &|theme| window.set_theme(theme),
        theme: &|| window.theme(),
    };
    first_frame::turn_window(side, &themed)
}

/// What the window opens on.
#[tauri::command]
#[specta::specta]
fn home(owner: State<'_, SettingsOwner>) -> Home {
    owner.view().home
}

/// Where the token comes from, for the Settings dialog's Account page (#429).
#[tauri::command]
#[specta::specta]
fn token_source() -> TokenSource {
    TokenSource::IN_USE
}

/// How the user laid out the panes on this machine: the Sidebar's and the Workbench list's widths (#187), and
/// whether the Sidebar (#234) and the list (#242) show.
#[tauri::command]
#[specta::specta]
fn pane_layout(owner: State<'_, SettingsOwner>) -> PaneLayout {
    owner.view().panes
}

/// The command palette's commands the user ran on this machine, most recently run first, which the palette
/// lists first (#556).
#[tauri::command]
#[specta::specta]
fn recent_commands(owner: State<'_, SettingsOwner>) -> Vec<CommandId> {
    owner.recent_commands()
}

/// The native side's recorded moments of this launch's start-up, in milliseconds from Tsugiki's code
/// starting to run.
#[derive(Debug, Clone, Copy, Default)]
#[expect(
    clippy::struct_field_names,
    reason = "the `_ms` suffix says each moment is a millisecond count, as the recorder's clock gives"
)]
struct NativeStartup {
    window_shown_ms: Option<f64>,
    core_started_ms: Option<f64>,
    core_ready_ms: Option<f64>,
    database_ready_ms: Option<f64>,
}

/// A start-up moment the window records on the native timeline.
#[derive(Debug, Clone, Copy)]
enum StartupMark {
    WindowShown,
    CoreStarted,
    CoreReady,
    DatabaseReady,
}

/// A moment the recorder thread writes into its copy of the start-up, and the caller waiting for it to.
struct Marked {
    mark: StartupMark,
    at_ms: f64,
    done: mpsc::Sender<()>,
}

impl NativeStartup {
    fn note(&mut self, mark: StartupMark, at_ms: f64) {
        let slot = match mark {
            StartupMark::WindowShown => &mut self.window_shown_ms,
            StartupMark::CoreStarted => &mut self.core_started_ms,
            StartupMark::CoreReady => &mut self.core_ready_ms,
            StartupMark::DatabaseReady => &mut self.database_ready_ms,
        };
        *slot = slot.or(Some(at_ms));
    }
}

/// The moment Tsugiki's code started running, for the performance HUD's start-up time (ADR 0017). The
/// process itself started a moment earlier, but Rust has no portable way to ask the OS when.
#[derive(Clone)]
pub(crate) struct Started {
    origin: Instant,
    startup: LatestReader<NativeStartup>,
    marks: mpsc::Sender<Marked>,
}

impl Started {
    pub(crate) fn now() -> Self {
        let origin = Instant::now();
        let (mut latest, startup) = channel(NativeStartup::default());
        let (marks, recorded) = mpsc::channel::<Marked>();
        drop(std::thread::spawn(move || {
            let mut native = NativeStartup::default();
            while let Ok(mark) = recorded.recv() {
                native.note(mark.mark, mark.at_ms);
                latest.set(&native);
                #[expect(
                    clippy::let_underscore_must_use,
                    reason = "the caller may have gone, and the moment is still recorded"
                )]
                let _ = mark.done.send(());
            }
        }));
        Self {
            origin,
            startup,
            marks,
        }
    }

    pub(crate) fn instant(&self) -> Instant {
        self.origin
    }

    /// The milliseconds since Tsugiki started running.
    fn millis(&self) -> f64 {
        self.origin.elapsed().as_secs_f64() * 1000.0
    }

    /// Notes `mark` at this moment for the recorder thread, and waits until it is published.
    fn note(&self, mark: StartupMark) {
        let at_ms = self.millis();
        let (done, published) = mpsc::channel();
        if self.marks.send(Marked { mark, at_ms, done }).is_ok() {
            #[expect(
                clippy::let_underscore_must_use,
                reason = "the recorder thread lives as long as this value, so it answers"
            )]
            let _ = published.recv();
        }
    }

    /// Notes the moment the call that shows the window returned.
    pub(crate) fn window_shown(&self) {
        self.note(StartupMark::WindowShown);
    }

    /// Notes the moment the core started connecting.
    pub(crate) fn core_started(&self) {
        self.note(StartupMark::CoreStarted);
    }

    /// Notes the moment the core had started its threads and its commands.
    pub(crate) fn core_ready(&self) {
        self.note(StartupMark::CoreReady);
    }

    /// Notes the moment the database was open, after any migration.
    pub(crate) fn database_ready(&self) {
        self.note(StartupMark::DatabaseReady);
    }

    /// The native phases, once the window has shown and the core and database are both ready.
    pub(crate) fn startup_timeline(&self) -> Option<StartupTimeline> {
        // Read the phases before the clock, so the phases it reports are no later than `running_ms`.
        let startup = self.startup.get();
        let running_ms = self.millis();
        let start = startup.core_started_ms?;
        let ready = startup.core_ready_ms?.max(startup.database_ready_ms?);
        Some(StartupTimeline {
            running_ms,
            window: StartupPhase {
                start_ms: 0.0,
                duration_ms: startup.window_shown_ms?,
            },
            core_database: StartupPhase {
                start_ms: start,
                duration_ms: ready - start,
            },
        })
    }
}

/// The milliseconds since Tsugiki started running.
#[tauri::command]
#[specta::specta]
fn time_running(started: State<'_, Started>) -> f64 {
    started.millis()
}

/// The native side's part of this launch's start-up timeline, for the window's start-up breakdown.
#[tauri::command]
#[specta::specta]
fn startup_timeline(started: State<'_, Started>) -> Option<StartupTimeline> {
    started.startup_timeline()
}

/// Writes what the performance HUD measured to `tsugiki.log`, and says the summary line it wrote.
#[tauri::command]
#[specta::specta]
fn record_measurement(measurement: Measurement) -> String {
    let summary = measurement.summary(&version());
    log::info!("{summary}");
    for line in measurement.long_frame_lines() {
        log::info!("{line}");
    }
    summary
}

/// Writes a budget the window missed to `tsugiki.log`, and says the line it wrote.
#[tauri::command]
#[specta::specta]
fn record_miss(miss: Miss) -> String {
    let line = miss.line();
    log::info!("{line}");
    line
}

/// Says the Repository the user typed is one Tsugiki has, or else asks GitHub what adding it would load.
fn check_typed_repository(input: &str, calls: &Calls) -> Result<NameCheck, Error> {
    calls.check_repository(RepositoryName::parse(input)?)
}

/// Asks GitHub what the mirror of `repository` takes, with the check Add repository makes. The Files tab asks
/// for a Repository Tsugiki has.
fn check_mirror_cost(repository: &str, calls: &Calls) -> Result<MirrorCost, Error> {
    calls.mirror_cost(RepositoryName::parse(repository)?)
}

/// The user's choice in Add repository: the Repository, by the name GitHub gave it, where its mirror gets
/// its objects, and whether the user chose **Read-only** for it (#915). The name stays text until the core
/// parses it, so a name that isn't one gets the same refusal as everywhere else.
#[derive(Debug, Clone, Deserialize, Type)]
pub(crate) struct NewRepository {
    name: String,
    source: MirrorSource,
    read_only: bool,
}

/// Adds the Repository, and starts its first sync (ADR 0015) and its mirror's clone.
fn add_named_repository(repository: NewRepository, calls: &Calls) -> Result<Home, Error> {
    let NewRepository {
        name,
        source,
        read_only,
    } = repository;
    let settings = RepositorySettings {
        read_only,
        ..RepositorySettings::new(RepositoryName::parse(&name)?)
    };
    calls.add_repository(settings, source)
}

/// The switch in a Filter's view: the Repository, the Filter's search, and whether its items go on the
/// Workbench (#819). The name stays text until the core parses it, as in `NewRepository`.
#[derive(Debug, Clone, Deserialize, Type)]
pub(crate) struct FilterSwitch {
    repository: String,
    query: FilterQuery,
    on: OnWorkbench,
}

/// Puts the Filter that `switch` names on the Workbench, or takes it off. The owner hands the session the
/// settings saved, which work out Reach with them at once. The open Repository stays as it is.
fn switch_filter(switch: FilterSwitch, owner: &SettingsOwner) -> Result<(), Error> {
    let FilterSwitch {
        repository,
        query,
        on,
    } = switch;
    let name = RepositoryName::parse(&repository)?;
    owner.put_on_workbench(name, query, on).map(drop)
}

/// Makes the Repository the user picked the open one, and hands it to the session and the mirrors.
fn open_named_repository(name: &str, calls: &Calls) -> Result<Home, Error> {
    calls.open_repository(RepositoryName::parse(name)?)
}

fn read_workbench(
    repository: &str,
    view: &WorkbenchView,
    calls: &Calls,
) -> Result<Workbench, Error> {
    calls.workbench(RepositoryName::parse(repository)?, view)
}

fn read_inbox(
    repository: &str,
    page: InboxPage,
    search: &str,
    calls: &Calls,
) -> Result<Inbox, Error> {
    calls.inbox(RepositoryName::parse(repository)?, page, search)
}

/// Page `page` of a Repository's Action history, newest first (#1172).
fn read_action_history(
    repository: &str,
    page: ActionHistoryPage,
    calls: &Calls,
) -> Result<ActionHistory, Error> {
    calls.action_history(&RepositoryName::parse(repository)?, page)
}

fn read_issue(repository: &str, number: u32, calls: &Calls) -> Result<Option<IssueView>, Error> {
    calls.issue(RepositoryName::parse(repository)?, number)
}

fn read_repository_state(repository: &str, calls: &Calls) -> Result<RepositoryState, Error> {
    calls.repository_state(&RepositoryName::parse(repository)?)
}

fn read_pull_request(
    repository: &str,
    number: u32,
    calls: &Calls,
) -> Result<Option<PrView>, Error> {
    calls.pull_request(RepositoryName::parse(repository)?, number)
}

fn find_items(repository: &str, typed: &str, calls: &Calls) -> Result<QuickOpenFound, Error> {
    calls.quick_open(&RepositoryName::parse(repository)?, typed)
}

/// Fetches Issue or PR `number`, which the database lacks, and says which it was or why nothing came.
fn fetch_unstored(repository: &str, number: u32, calls: &Calls) -> Result<ItemFetch, Error> {
    Ok(calls.fetch_item(RepositoryName::parse(repository)?, number))
}

/// Rows of a PR's diff, as the window asks for them.
#[derive(Debug, Clone, Deserialize, Type)]
pub(crate) struct DiffChunk {
    repository: String,
    number: u32,
    /// The commit the diff ends at, as the Files tab was told.
    head: String,
    /// The merge base the diff starts from, as the Files tab was told.
    base: String,
    start: u32,
    end: u32,
}

impl DiffChunk {
    /// The diff between the commits the chunk names, and its rows.
    fn parse(self) -> Result<(DiffOf, std::ops::Range<u32>), Error> {
        let of = diff_of(&self.repository, self.number, &self.head, &self.base)?;
        Ok((of, self.start..self.end))
    }
}

/// A search in a PR's diff, as the window asks for it when the user types in the Files tab's search (#186).
#[derive(Debug, Clone, Deserialize, Type)]
pub(crate) struct DiffSearch {
    repository: String,
    number: u32,
    /// The commit the diff ends at, as the Files tab was told.
    head: String,
    /// The merge base the diff starts from, as the Files tab was told.
    base: String,
    query: String,
}

impl DiffSearch {
    /// The diff between the commits it names, and the text to find.
    fn parse(self) -> Result<(DiffOf, String), Error> {
        let of = diff_of(&self.repository, self.number, &self.head, &self.base)?;
        Ok((of, self.query))
    }
}

/// Lines of a file at a PR's head that a gap of its diff leaves out, as the window asks for them when the
/// user expands the gap (#182).
#[derive(Debug, Clone, Deserialize, Type)]
pub(crate) struct GapLines {
    repository: String,
    number: u32,
    /// The commit the diff ends at, as the Files tab was told.
    head: String,
    /// The merge base the diff starts from, as the Files tab was told.
    base: String,
    /// The file's place among the diff's files.
    file: u32,
    /// The first line, counted from 1.
    start: u32,
    /// The line after the last.
    end: u32,
}

impl GapLines {
    /// The diff between the commits it names, the file, and its lines. Lines that start at 0 or end before
    /// they start name no lines of a file.
    fn parse(self) -> Result<(DiffOf, u32, std::ops::Range<u32>), Error> {
        if self.start == 0 || self.start > self.end {
            let message = format!(
                "Lines {} to {} aren't lines of a file.",
                self.start, self.end
            );
            return Err(Error::new(ErrorKind::Internal, &message));
        }
        let of = diff_of(&self.repository, self.number, &self.head, &self.base)?;
        Ok((of, self.file, self.start..self.end))
    }
}

/// A line of a file of a PR's diff, as the window asks where it shows when Go to definition lands on it
/// (#444).
#[derive(Debug, Clone, Deserialize, Type)]
pub(crate) struct DiffLine {
    repository: String,
    number: u32,
    /// The commit the diff ends at, as the Files tab was told.
    head: String,
    /// The merge base the diff starts from, as the Files tab was told.
    base: String,
    /// The file's path at `side`: a renamed file's old path at the base.
    path: String,
    side: DiffEnd,
    /// The line's number at `side`, from 1.
    line: u32,
}

impl DiffLine {
    /// The diff between the commits it names, and the line.
    fn parse(self) -> Result<(DiffOf, FileLine), Error> {
        let of = diff_of(&self.repository, self.number, &self.head, &self.base)?;
        let line = FileLine {
            path: self.path,
            side: self.side,
            line: self.line,
        };
        Ok((of, line))
    }
}

/// The diff of PR `number` from `base` to `head`, as the window names it.
fn diff_of(repository: &str, number: u32, head: &str, base: &str) -> Result<DiffOf, Error> {
    let pr = PrAt {
        repository: RepositoryName::parse(repository)?,
        number,
        head: commit(head)?,
    };
    Ok(DiffOf {
        pr,
        base: commit(base)?,
    })
}

/// The commit `sha` names, as the window sent it.
fn commit(sha: &str) -> Result<CommitSha, Error> {
    CommitSha::parse(sha).ok_or_else(|| {
        let message = format!("{sha:?} isn't a commit.");
        Error::new(ErrorKind::NotFound, &message)
    })
}

/// A diff the Files tab accepted on screen, as the window sends it (#785).
#[derive(Debug, Clone, Deserialize, Type)]
pub(crate) struct AcceptedDiffInput {
    repository: String,
    /// The window-wide sequence that orders this diff among all the Files views accepted.
    sequence: u32,
    /// The commit the diff ends at, as the Files tab was told.
    head: String,
    /// The merge base the diff starts from, as the Files tab was told.
    base: String,
    /// The paths at the head of the files the diff changes.
    files: Vec<String>,
}

impl AcceptedDiffInput {
    /// The accepted diff, with its Repository and commits parsed as the core holds them.
    fn parse(self) -> Result<AcceptedDiff, Error> {
        Ok(AcceptedDiff {
            sequence: self.sequence,
            repository: RepositoryName::parse(&self.repository)?,
            base: commit(&self.base)?,
            head: commit(&self.head)?,
            files: self
                .files
                .into_iter()
                .map(checkout_path)
                .collect::<Result<_, _>>()?,
        })
    }
}

/// A changed file path the window sent, kept inside the Lookup checkout: relative, with no parent, root or
/// current-folder part.
fn checkout_path(path: String) -> Result<String, Error> {
    let inside = !path.is_empty()
        && (Path::new(&path).components()).all(|part| matches!(part, Component::Normal(_)));
    if inside {
        Ok(path)
    } else {
        Err(Error::new(
            ErrorKind::Internal,
            "A changed file path leaves the Lookup checkout.",
        ))
    }
}

/// Tells the core the window accepted diff `diff` on screen: the Lookup checkout moves to its ends and
/// the language servers open its changed files. A publication older than one already accepted is ignored
/// (#785).
#[tauri::command]
#[specta::specta]
fn accept_diff(diff: AcceptedDiffInput, calls: State<'_, Calls>) -> Result<(), Error> {
    calls.accept_diff(diff.parse()?);
    Ok(())
}

fn read_pull_request_files(
    repository: &str,
    number: u32,
    calls: &Calls,
) -> Result<Option<PrFiles>, Error> {
    calls.pr_files(&RepositoryName::parse(repository)?, number)
}

fn read_pull_request_row(line: DiffLine, calls: &Calls) -> Result<Option<LineInDiff>, Error> {
    let (of, line) = line.parse()?;
    calls.pr_row(&of, &line)
}

fn read_pull_request_rows(chunk: DiffChunk, calls: &Calls) -> Result<Vec<DiffRow>, Error> {
    let (of, rows) = chunk.parse()?;
    calls.pr_rows(&of, rows)
}

fn find_in_pull_request(search: DiffSearch, calls: &Calls) -> Result<Found, Error> {
    let (of, query) = search.parse()?;
    calls.pr_find(&of, &query)
}

fn read_pull_request_spans(
    chunk: DiffChunk,
    collapsed: &[u32],
    calls: &Calls,
) -> Result<Vec<Vec<Span>>, Error> {
    let (of, rows) = chunk.parse()?;
    calls.pr_spans(&of, rows, collapsed)
}

fn read_pull_request_lines(lines: GapLines, calls: &Calls) -> Result<Vec<HeadLine>, Error> {
    let (of, file, lines) = lines.parse()?;
    calls.pr_lines(&of, file, lines)
}

/// A lookup of where the picked word is defined, as the window asks for it when the user opens the
/// Definition peek (#438): the word at `column` of line `line` of `path`, with the PR's files at `side`.
#[derive(Debug, Clone, Deserialize, Type)]
pub(crate) struct DefinitionLookup {
    repository: String,
    /// The merge base the diff on show starts from.
    base: String,
    /// The commit the diff on show ends at.
    head: String,
    /// The file's path at `side`: a renamed file's old path at the base.
    path: String,
    side: DiffEnd,
    /// The line's number at `side`, from 1.
    line: u32,
    /// Where the word starts in the line, in UTF-16 code units.
    column: u32,
    /// The window's number for the lookup, which its cancel names.
    ticket: Ticket,
}

/// Each language server's row in Settings › Advanced, as the servers' thread last wrote them. The
/// `language-servers-changed` event brings each change after. This never waits.
#[tauri::command]
#[specta::specta]
fn language_servers(calls: State<'_, Calls>) -> Vec<ServerRow> {
    calls.language_servers()
}

/// Cancels the lookup with `ticket`, as when the user closes the Definition peek while it waits (#440). The
/// lookup then answers that it was cancelled, even if the core takes the cancel before the lookup.
#[tauri::command]
#[specta::specta]
fn cancel_definitions(ticket: Ticket, calls: State<'_, Calls>) {
    calls.cancel_definitions(ticket);
}

/// Cancels the highlight request with `ticket`, as when the user picks another word or clears the pick
/// (#839).
#[tauri::command]
#[specta::specta]
fn cancel_highlights(ticket: Ticket, calls: State<'_, Calls>) {
    calls.cancel_highlights(ticket);
}

/// What became of a query the window asked the text search for (#686).
#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SearchAsked {
    /// It runs, and the state answers it with `id`.
    Running { id: SearchId },
    /// It can't run, in the regex crate's words, and the query running goes on.
    BadQuery { message: String },
}

/// A query over the code of a PR on screen, as the rail's Search asks it (#686).
#[derive(Debug, Clone, Deserialize, Type)]
pub(crate) struct CodeSearch {
    repository: String,
    /// The merge base the diff the Files tab shows starts from.
    base: String,
    /// The commit that diff ends at.
    head: String,
    query: Query,
}

/// Searches the code of the PR on screen for `asked`'s query, in place of the query running (#686), in the
/// Lookup checkout once it holds the diff the query names. This never waits: the `text-search-changed`
/// event says when to ask `text_search_state` what it found.
#[tauri::command]
#[specta::specta]
fn text_search(asked: CodeSearch, search: State<'_, TextSearch>) -> Result<SearchAsked, Error> {
    let repository = RepositoryName::parse(&asked.repository)?;
    let at = LookupAt {
        base: commit(&asked.base)?,
        head: commit(&asked.head)?,
    };
    Ok(match search.search(repository, at, &asked.query) {
        Ok(id) => SearchAsked::Running { id },
        Err(bad) => SearchAsked::BadQuery {
            message: bad.message,
        },
    })
}

/// What the latest query found, or why it found nothing, as the text search's thread last wrote it. This
/// never waits.
#[tauri::command]
#[specta::specta]
fn text_search_state(search: State<'_, TextSearch>) -> SearchState {
    search.state()
}

/// Cancels query `id` while it runs, as the window wants nothing it finds any more: the box was emptied,
/// the diff it searched went, or the PR closed. The state then goes back to idle.
#[tauri::command]
#[specta::specta]
fn text_search_cancel(id: SearchId, search: State<'_, TextSearch>) {
    search.cancel(id);
}

impl DefinitionLookup {
    fn parse(self) -> Result<(Lookup, Ticket), Error> {
        let at = LookupAt {
            base: commit(&self.base)?,
            head: commit(&self.head)?,
        };
        let lookup = Lookup {
            repository: RepositoryName::parse(&self.repository)?,
            at,
            path: self.path,
            side: self.side,
            line: self.line,
            column: self.column,
        };
        Ok((lookup, self.ticket))
    }
}

/// Where `lookup`'s word is defined. `hearing` holds the listeners to what the lookup waits for, as the
/// peek says (#440), and to how the index of a server that answers while it builds it goes (#680).
fn look_up_definition(
    lookup: DefinitionLookup,
    calls: &Calls,
    hearing: (OnWaiting, OnIndex),
) -> Result<Answer, Error> {
    let (lookup, ticket) = lookup.parse()?;
    calls.look_up(lookup, ticket, hearing)
}

/// Other occurrences of `lookup`'s symbol in the same file, from a running language server (#839).
fn look_up_highlights(
    lookup: DefinitionLookup,
    calls: &Calls,
) -> Result<Vec<SymbolOccurrence>, Error> {
    let (lookup, ticket) = lookup.parse()?;
    Ok(calls.document_highlights(lookup, ticket))
}

/// The file a hit is in, as the window names it to read its code (#439).
#[derive(Debug, Clone, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum CodeFile {
    /// A file of the Repository at a commit.
    Repository { path: String, commit: String },
    /// A file outside the Repository, by the path on disk a hit named.
    Outside { path: String },
}

/// Some lines of a hit's file, which the Definition peek shows (#439): lines `start` to `end` of `file`,
/// counted from 1, without `end`.
#[derive(Debug, Clone, Deserialize, Type)]
pub(crate) struct DefinitionCode {
    repository: String,
    file: CodeFile,
    start: u32,
    end: u32,
}

impl DefinitionCode {
    /// Its Repository, and its file's lines.
    fn parse(self) -> Result<(RepositoryName, HitLines), Error> {
        let name = RepositoryName::parse(&self.repository)?;
        let file = match self.file {
            CodeFile::Repository { path, commit: sha } => HitFile::Repository {
                path,
                commit: commit(&sha)?,
            },
            CodeFile::Outside { path } => HitFile::Outside {
                path: PathBuf::from(path),
            },
        };
        let lines = self.start..self.end;
        Ok((name, HitLines { file, lines }))
    }
}

fn read_definition_code(code: DefinitionCode, calls: &Calls) -> Result<Code, Error> {
    let (repository, wanted) = code.parse()?;
    calls.definition_code(&repository, &wanted)
}

/// The spans of the lines `code` names, as the diff's rows have theirs (#455).
fn read_definition_spans(code: DefinitionCode, calls: &Calls) -> Result<Vec<Vec<Span>>, Error> {
    let (repository, wanted) = code.parse()?;
    calls.definition_spans(&repository, &wanted)
}

/// Opens the page of `item` on GitHub with `show`. It leaves Last seen alone: only Mark Seen moves it.
fn open_github_page(
    repository: &str,
    item: GitHubItem,
    show: impl FnOnce(&WebAddress) -> Result<(), Error>,
) -> Result<(), Error> {
    let name = RepositoryName::parse(repository)?;
    show(&WebAddress::of_item(&name, item))
}

/// Sent whenever the app-wide state changes (ADR 0008).
#[derive(Clone, Serialize, Type, Event)]
struct StatusChanged(Status);

/// Sent when a Repository's stored facts change, so each screen showing them asks again (ADR 0008).
#[derive(Clone, Serialize, Type, Event)]
struct Changed(Change);

/// Sent when the core kept a user's action, with the list it showed as it now stands, so the cursor and the
/// Detail pane move by that answer alone (#1052).
#[derive(Clone, Serialize, Type, Event)]
struct Acted(Answered);

/// Sent when a read of an Issue or a PR on screen fails, so a view still waiting for what it says can say
/// why (#189).
#[derive(Clone, Serialize, Type, Event)]
struct ReadFailed(FailedRead);

/// Sent when the open Repository's last sync changes, so the status bar can say.
#[derive(Clone, Serialize, Type, Event)]
struct LastSyncChanged(LastSync);

/// Sent when a Repository's last sync or its count of open items changes, whether it's open or not, so its
/// page in Settings can say (#534).
#[derive(Clone, Serialize, Type, Event)]
struct RepositorySyncChanged {
    repository: RepositoryName,
}

/// Sent when what the queue of syncs is doing changes, so the status bar can say.
#[derive(Clone, Serialize, Type, Event)]
struct SyncActivityChanged(Option<SyncActivitySnapshot>);

/// Sent when the open Repository's automatic Workbench refresh schedule changes, so the status bar can draw
/// its countdown ring or status (#1214).
#[derive(Clone, Serialize, Type, Event)]
struct RefreshScheduleChanged(Option<RefreshScheduleSnapshot>);

/// Sent when an answer from GitHub changes the hour's points, and with nothing when the hour resets, so the
/// status bar can say.
#[derive(Clone, Serialize, Type, Event)]
struct HourPointsChanged(Option<HourPoints>);

/// Sent when the rate limit's gate starts holding every request to GitHub, with the time the points come
/// back, and with nothing when it opens, so quick open offers the browser in place of a fetch.
#[derive(Clone, Serialize, Type, Event)]
struct PointsBackChanged(Option<PointsBack>);

/// Sent when a request to GitHub goes, with what it asks, and with nothing when it ends, so the status bar
/// can show one GitHub is slow to answer.
#[derive(Clone, Serialize, Type, Event)]
struct InFlightChanged(Option<InFlight>);

/// Sent when the in-memory Undo entry changes after a store commit, Undo, Repository switch or reload
/// (#1071).
#[derive(Clone, Serialize, Type, Event)]
struct UndoChanged(Option<UndoAvailable>);

/// Sent when a mirror's clone moves on, and when it ends, so the status bar can say.
#[derive(Clone, Serialize, Type, Event)]
struct CloningChanged(Option<Cloning>);

/// Sent when the worker finds no mirror can be made, and when one can again, so the status bar can say.
#[derive(Clone, Serialize, Type, Event)]
struct MirrorProblemChanged(Option<MirrorProblem>);

/// Sent when the first Repository whose mirror waits to hear where it gets its objects changes, so the
/// status bar can ask.
#[derive(Clone, Serialize, Type, Event)]
struct MirrorQuestionChanged(Option<RepositoryName>);

/// Sent when the state of a Repository's mirror changes, so the Repository picker can say (#320).
#[derive(Clone, Serialize, Type, Event)]
struct MirrorStatesChanged(Vec<RepositoryMirror>);

/// Sent when the mirrors' worker starts or stops holding back git while GitHub can't be reached, so a Files
/// tab waiting for the PR's commits can say they wait for the network (#390).
#[derive(Clone, Serialize, Type, Event)]
struct MirrorsHeldChanged(bool);

/// Sent when a check finds a newer version out than it last found, so the status bar can say.
#[derive(Clone, Serialize, Type, Event)]
struct NewVersionFound(NewVersion);

/// Sent when PR heads arrive in a Repository's mirror, so a Files tab waiting for one asks again.
#[derive(Clone, Serialize, Type, Event)]
struct HeadsFetched(Change);

/// Sent when a language server's row in Settings › Advanced changes: a check of a new path ends, a server
/// starts or stops, or one has a problem.
#[derive(Clone, Serialize, Type, Event)]
struct LanguageServersChanged(Vec<ServerRow>);

/// Sent when what the latest text search found may have changed: it waits, runs, found more or ended
/// (#686). The window then asks `text_search_state`.
#[derive(Clone, Serialize, Type, Event)]
struct TextSearchChanged;

/// The PR heads that aren't in a Repository's mirror once the worker stopped fetching them, and why.
#[derive(Clone, Serialize, Type)]
struct FailedHeads {
    #[serde(flatten)]
    heads: Change,
    why: Unfetched,
}

/// Sent when the mirror's worker stopped fetching PR heads it didn't bring, so a Files tab waiting for one
/// says why and offers to try again (#233, #213).
#[derive(Clone, Serialize, Type, Event)]
struct HeadsFetchFailed(FailedHeads);

/// Every command and event the webview can use. The TypeScript bindings are generated from it (ADR 0008).
#[expect(
    clippy::too_many_lines,
    reason = "one list of every command and event, so a reader checks the webview's surface against its neighbours"
)]
pub fn specta_builder<R: tauri::Runtime>() -> Builder<R> {
    Builder::<R>::new()
        .commands(collect_commands![
            about,
            person_query,
            // Specta reads the types through `Wry`, and Tauri's handler takes the builder's runtime.
            open_devtools::<tauri::Wry>,
            status,
            last_sync,
            sync_activity,
            refresh_schedule,
            hour_points,
            points_back,
            in_flight,
            cloning,
            mirror_problem,
            check_mirrors_again,
            mirror_question,
            mirror_states,
            mirrors_held,
            new_version,
            slow_commands::check_clone,
            slow_commands::choose_mirror_source,
            slow_commands::pick_folder,
            slow_commands::pick_program,
            refresh,
            open_issue,
            slow_commands::open_pull_request,
            hide_item,
            show_item,
            close_item,
            window_hidden,
            window_shown,
            window_loaded,
            mark_seen,
            mark_unseen,
            archive,
            keep_archived,
            unarchive,
            mute,
            unmute,
            mute_author,
            unmute_author,
            pin,
            unpin,
            undo_available,
            slow_commands::undo,
            slow_commands::switch_show_muted,
            slow_commands::save_filter,
            settings,
            slow_commands::themes,
            slow_commands::preview_themes,
            turn_window::<tauri::Wry>,
            home,
            token_source,
            pane_layout,
            recent_commands,
            time_running,
            startup_timeline,
            record_measurement,
            record_miss,
            slow_commands::check_repository,
            slow_commands::mirror_cost,
            slow_commands::add_repository,
            slow_commands::put_filter_on_workbench,
            slow_commands::open_repository,
            slow_commands::save_pane_layout,
            slow_commands::remember_command,
            slow_commands::save_theme,
            slow_commands::reread_settings,
            slow_commands::apply_settings,
            slow_commands::on_this_machine,
            slow_commands::workbench,
            slow_commands::inbox,
            slow_commands::action_history,
            slow_commands::search_inbox,
            slow_commands::fill_inbox_placeholders,
            slow_commands::issue,
            slow_commands::repository_state,
            slow_commands::repository_sync,
            slow_commands::pull_request,
            slow_commands::pull_request_files,
            accept_diff,
            slow_commands::pull_request_rows,
            slow_commands::pull_request_spans,
            slow_commands::pull_request_lines,
            slow_commands::pull_request_find,
            slow_commands::pull_request_row,
            slow_commands::quick_open,
            slow_commands::fetch_item,
            slow_commands::save_unsent_text,
            slow_commands::move_unsent_text,
            slow_commands::post_comment,
            slow_commands::post_review_thread,
            slow_commands::reply_to_review_thread,
            slow_commands::submit_review,
            slow_commands::discard_review,
            slow_commands::update_review_comment,
            slow_commands::update_posted_comment,
            slow_commands::update_submitted_comment,
            slow_commands::update_item,
            slow_commands::delete_review_comment,
            slow_commands::restore_draft_text,
            slow_commands::close_on_github,
            slow_commands::set_thread_resolution,
            slow_commands::set_file_viewed,
            slow_commands::definitions,
            cancel_definitions,
            slow_commands::document_highlights,
            cancel_highlights,
            language_servers,
            slow_commands::open_server_log,
            slow_commands::definition_code,
            slow_commands::definition_spans,
            text_search,
            text_search_state,
            text_search_cancel,
            slow_commands::open_on_github,
            slow_commands::open_link
        ])
        .events(collect_events![
            StatusChanged,
            Changed,
            Acted,
            ReadFailed,
            LastSyncChanged,
            RepositorySyncChanged,
            SyncActivityChanged,
            RefreshScheduleChanged,
            HourPointsChanged,
            PointsBackChanged,
            InFlightChanged,
            CloningChanged,
            MirrorProblemChanged,
            MirrorQuestionChanged,
            MirrorStatesChanged,
            MirrorsHeldChanged,
            NewVersionFound,
            HeadsFetched,
            HeadsFetchFailed,
            LanguageServersChanged,
            TextSearchChanged,
            UndoChanged
        ])
}

#[cfg(test)]
mod tests;
