//! The one handle the app reads and fetches through, [`Calls`], with a call for each screen and a method for
//! each of the user's actions (ADR 0023). A screen's call reads what the core holds through a view model in
//! `workbench`, whose read sends nothing. A call whose read can find data missing queues through `fetching` a
//! job for what it lacks, and answers. An answer that says its data is on the way holds the job that brings
//! it. The app can name neither `fetching` nor the store's reader, so it runs no query and sends no demand.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use serde::Serialize;
use specta::Type;

use crate::definitions::{
    Answer, Code, Definitions, HitLines, Lookup, OnIndex, OnWaiting, ServerName, ServerRow,
    SymbolOccurrence, Ticket, server_log,
};
use crate::diff::{DiffOf, DiffRow, Diffs, Found, HeadLine, Highlighter};
use crate::disk::FolderSize;
use crate::error::{Error, ErrorKind};
use crate::facts::CommitSha;
use crate::facts::activity::{ActionHistory, ActionHistoryPage, ItemKey, ShowMuted};
use crate::facts::pull_request_content::{
    NewThreadTarget, SendMode, ThreadAction, ThreadId, Viewed, ViewedAction,
};
use crate::facts::pull_requests::{HeadInMirror, NodeId, SubmitEvent, SubmitTarget};
use crate::facts::unsent::{
    COMMENT_BODY_MAX_BYTES, DraftId, PostedId, SaveOutcome, SavedDraftUnsent, SavedPostedUnsent,
    SavedReplyUnsent, SavedThreadUnsent, UnsentKey, UnsentRevision,
};
pub use crate::fetching::{
    CloseAction, ItemFetch, ItemUnfetched, Queued, SubmittedAt, UndoOutcome,
};
use crate::fetching::{DisplayedSurface, Fetched, Fetching, Item, NoHead, ScreenMove};
use crate::filters::{Filter, FilterName, FilterQuery, OnWorkbench};
use crate::folders::Folders;
use crate::highlight::Span;
use crate::latest::LatestReader;
use crate::login::Login;
use crate::mirror::{CloneRefusal, LookupAt};
use crate::mirror_source::MirrorSource;
use crate::read_only::{Connection, RepositoryState};
use crate::repository::{RepositoryName, RepositorySync};
use crate::repository_settings::{MirrorCost, NameCheck, RepositorySettings};
use crate::session::Session;
use crate::session::write::{read_only_reasons, validate_review_target};
use crate::settings::{Home, LoadedSettings, SettingsChanges, SettingsOwner, SettingsView};
use crate::status::{ItemUnread, Shown};
use crate::store::{StoreReader, UnsentWriter};
use crate::work::{Hiding, SeenMark, Unseen};
use crate::workbench::inbox::{Inbox, InboxAsk, InboxPage};
use crate::workbench::issue_view::IssueView;
use crate::workbench::pr_files::{
    DiffSources, DiffThread, FileLine, FilesRead, LineInDiff, OlderDiff, ShownDiff,
};
use crate::workbench::pr_view::PrView;
use crate::workbench::quick_open::{self, QuickOpenFound};
use crate::workbench::{Asked, Workbench, WorkbenchView};

/// The handle the app calls the core through, which it keeps as Tauri's state. Each screen's call answers
/// what the screen shows. An action returns once the core has queued it, but for the checks, which wait for
/// GitHub or git, those that save a settings file first, and Show muted, which waits for the store. A clone
/// is another handle on the same threads.
#[derive(Clone)]
pub struct Calls {
    fetching: Fetching,
    reader: StoreReader,
    unsent_writer: UnsentWriter,
    /// The status board's copy of whether GitHub can be asked now, which each Repository's state reads.
    shown: LatestReader<Shown>,
    settings: SettingsOwner,
    folders: Result<Folders, Error>,
    /// The diff on show, which the Files tab's rows come from.
    diffs: Arc<Diffs>,
    highlighter: Highlighter,
    /// The sequence of the newest diff the window accepted across its Files views (#785).
    accepted: AcceptedDiffs,
    /// The language servers' thread, which the Definition peek asks.
    definitions: Definitions,
}

/// A diff the window accepted on screen (#785): its Repository, the diff's two ends, the paths at the head
/// of the files it changes, and the window-wide sequence that orders it among the accepted diffs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptedDiff {
    pub sequence: u32,
    pub repository: RepositoryName,
    pub base: CommitSha,
    pub head: CommitSha,
    /// The paths at the head of the files the diff changes.
    pub files: Vec<String>,
}

/// The sequence of the newest diff the window accepted, shared across its Files views (#785). The core
/// checks it before it moves the Lookup checkout and tells the language servers of the same diff, so a
/// publication that arrives late can't take either back to an older diff.
#[derive(Clone, Default)]
struct AcceptedDiffs(Arc<Mutex<Option<u32>>>);

impl AcceptedDiffs {
    /// Runs `publish` for `sequence` unless a newer accepted diff came before it. The lock stays held
    /// across `publish` so a newer publication can't overtake this one; `publish` only enqueues the
    /// checkout move and the language servers' message.
    fn publish(&self, sequence: u32, publish: impl FnOnce()) {
        let mut latest = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if latest.is_some_and(|last| sequence <= last) {
            return;
        }
        *latest = Some(sequence);
        publish();
    }

    /// Forgets the last accepted diff, as a window loaded afresh starts its sequence again (#785).
    fn reset(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// The parts of [`Calls`] that the session doesn't give: where the Mirrors are, the settings, and the
/// language servers.
pub struct CallParts {
    pub folders: Result<Folders, Error>,
    pub settings: SettingsOwner,
    pub definitions: Definitions,
}

impl Calls {
    /// The handle on `session` and `parts`, with a Highlighter of its own, once it has started what the
    /// window opens on. Make one per run: each starts the syncs and the clones again.
    pub fn new(session: &Session, parts: CallParts) -> Self {
        Self::launched(
            session.fetching(),
            (session.reader(), session.unsent_writer()),
            session.shown(),
            parts,
        )
    }

    /// The handle on `fetching`, `store` (`reader` and `unsent_writer`), `shown` and `parts`, once it has
    /// started what the window opens on: the open Repository's sync, and its Mirror's clone ahead of the
    /// others. From here the settings owner hands the session each Repository's settings it saves otherwise,
    /// before the window can ask for a change. The Repositories added before 0.2 have no Mirror yet, and get
    /// theirs after the open one's. One the user hasn't said where its objects come from asks when its turn
    /// comes.
    fn launched(
        fetching: Fetching,
        (reader, unsent_writer): (StoreReader, UnsentWriter),
        shown: LatestReader<Shown>,
        parts: CallParts,
    ) -> Self {
        let CallParts {
            folders,
            settings,
            definitions,
        } = parts;
        let calls = Self {
            fetching,
            reader,
            unsent_writer,
            shown,
            settings,
            folders,
            diffs: Arc::default(),
            highlighter: Highlighter::start(),
            accepted: AcceptedDiffs::default(),
            definitions,
        };
        let view = calls.settings.view();
        calls.start(&view);
        let fetching = calls.fetching.clone();
        calls
            .settings
            .tell_session(Box::new(move |save| fetching.settings_changed(save)));
        for repository in &view.loaded.settings.repositories {
            let source = view.mirror_sources.get(&repository.name).cloned();
            calls.fetching.clone_mirror(repository.name.clone(), source);
        }
        calls
    }

    /// Opens the Repository the window launches on or the user added, with its Mirror's objects from where
    /// the user said, if they have.
    fn start(&self, view: &SettingsView) {
        if let Home::Repository { repository, .. } = &view.home {
            let source = view.mirror_sources.get(&repository.name).cloned();
            self.open(&repository.name, source);
        }
    }

    /// Syncs `repository`, under the name the window knows it by, so the window recognises the changes. It
    /// takes every other sync step and the timed refresh from the one open before (ADR 0015), whose sync, if
    /// unfinished, goes on in its turns. Its Mirror's clone goes ahead of the others waiting, after the one
    /// under way, and doesn't wait on the sync. While neither `source` nor the Mirror worker holds an answer
    /// of where its objects come from, the clone waits for one.
    fn open(&self, repository: &RepositoryName, source: Option<MirrorSource>) {
        self.fetching.sync(repository.clone());
        self.fetching.clone_mirror_next(repository.clone(), source);
    }

    /// The settings of Repository `name`, or the defaults for one the settings don't list.
    fn repository(&self, name: RepositoryName) -> RepositorySettings {
        self.settings.view().repository(name)
    }

    /// The rows of a view of `repository`'s Workbench, with what its Sidebar shows, in the order
    /// `machine.toml` keeps for the list (#592).
    ///
    /// # Errors
    ///
    /// Returns an error when the store can't read `repository`'s work facts.
    pub fn workbench(
        &self,
        repository: RepositoryName,
        view: &WorkbenchView,
    ) -> Result<Workbench, Error> {
        let settings = self.settings.view();
        let repository = settings.repository(repository);
        let workbench = Workbench::read(&self.reader, &repository, view, settings.panes.order)?;
        if *view != WorkbenchView::Counts {
            self.fetching.displayed_pull_requests(
                repository.name,
                DisplayedSurface::Workbench,
                workbench.open_pr_numbers(),
            );
        }
        Ok(workbench)
    }

    /// Page `page` of `repository`'s Inbox, as of now, narrowed by the forms the cache reads in `search`
    /// (#464).
    ///
    /// # Errors
    ///
    /// Returns an error when the store can't read `repository`'s Inbox.
    pub fn inbox(
        &self,
        repository: RepositoryName,
        page: InboxPage,
        search: &str,
    ) -> Result<Inbox, Error> {
        let repository = self.repository(repository);
        let inbox = Inbox::read_now(&self.reader, &repository, InboxAsk { page, search })?;
        self.fetching.displayed_pull_requests(
            repository.name,
            DisplayedSurface::Inbox {
                append: matches!(page, InboxPage::Older { .. }),
            },
            inbox.open_pr_numbers(),
        );
        Ok(inbox)
    }

    /// Page `page` of `repository`'s Action history, newest first (#1172).
    ///
    /// # Errors
    ///
    /// Returns an error when the store can't read `repository`'s action history.
    pub fn action_history(
        &self,
        repository: &RepositoryName,
        page: ActionHistoryPage,
    ) -> Result<ActionHistory, Error> {
        self.reader.action_history(repository, page)
    }

    /// Sends the Inbox's search box text `text` to GitHub, which answers which results it finds and how many,
    /// ahead of the sync's next step (#465). The `changed` event follows the answer, and the Inbox then reads
    /// the rows it listed. Returns why a search failed (#1109). A blank text sends nothing.
    ///
    /// # Errors
    ///
    /// Returns an error when Tsugiki isn't connected or has no token, when GitHub can't answer the
    /// search or refuses it, or when the store can't save the answer.
    pub fn search_inbox(&self, repository: RepositoryName, text: &str) -> Result<(), Error> {
        let text = text.trim();
        if text.is_empty() {
            Ok(())
        } else {
            self.fetching.search(repository, text.to_owned())
        }
    }

    /// Fetches the placeholders `numbers` of the Inbox, which the user scrolled to, in batches of 50, and
    /// keeps them in the cache (#466). The `changed` event follows, and the Inbox then draws their rows in
    /// the placeholders' places. Answers the numbers the core handled, so the window asks again for the rest.
    /// A number the core handled is asked for once, and one it couldn't handle comes back for a later ask.
    /// Placeholders the user never scrolled to cost no request.
    ///
    /// # Errors
    ///
    /// Returns an error when Tsugiki isn't connected (`Offline`).
    pub fn fill_inbox_placeholders(
        &self,
        repository: RepositoryName,
        numbers: Vec<u32>,
    ) -> Result<Vec<u32>, Error> {
        if numbers.is_empty() {
            Ok(Vec::new())
        } else {
            self.fetching.fill_placeholders(repository, numbers)
        }
    }

    /// Saves a Filter named `name` that searches `query` at the end of `repository`'s Filters, off the
    /// Workbench, and starts its first whole search at once, ahead of the sync's next step (#471). A name the
    /// Repository's Filters already use is refused. The dialog opens `query` with Tsugiki's additions spelled
    /// out, and what the user confirms there is what's saved.
    ///
    /// # Errors
    ///
    /// Returns an error when the settings owner has stopped or started without folders, when either
    /// file can't be read or parsed, when `machine.toml`'s `settings_path` starts with `~`, when
    /// `settings.toml` doesn't hold `repository` or names it twice, when two of its Filters search
    /// alike, when `name` or `query` is already used there, or when saving `settings.toml` fails.
    pub fn save_filter(
        &self,
        repository: RepositoryName,
        name: FilterName,
        query: FilterQuery,
    ) -> Result<(), Error> {
        let filter = Filter {
            name,
            query: query.clone(),
            on_workbench: OnWorkbench::Off,
        };
        self.settings
            .append_filter(repository.clone(), filter)
            .map(drop)?;
        // A sync already queued was built before the Filter existed, so the session runs the whole search of
        // this one ahead of the queue, with ADR 0015's `created:` splitting past 1,000.
        self.fetching.search_filter(repository, query);
        Ok(())
    }

    /// The Issue view of Issue `number`, or nothing if Tsugiki doesn't hold it.
    ///
    /// # Errors
    ///
    /// Returns an error when the store can't read the Issue or its tree.
    pub fn issue(
        &self,
        repository: RepositoryName,
        number: u32,
    ) -> Result<Option<IssueView>, Error> {
        let repository = self.repository(repository);
        let view = IssueView::read(&self.reader, &repository, number)?;
        if let Some(issue) = &view {
            self.fetching.displayed_pull_requests(
                repository.name,
                DisplayedSurface::Issue(number),
                issue.open_pr_numbers(),
            );
        }
        Ok(view)
    }

    /// The PR view of PR `number`, or nothing if Tsugiki doesn't hold it.
    ///
    /// # Errors
    ///
    /// Returns an error when the store can't read the PR or its tree.
    pub fn pull_request(
        &self,
        repository: RepositoryName,
        number: u32,
    ) -> Result<Option<PrView>, Error> {
        PrView::read(&self.reader, &self.repository(repository), number)
    }

    /// The state of `repository`, open or not, which each write control reads: why Tsugiki can't write
    /// there, if it can't, and whether GitHub can be reached (#398). It can't when the user chose Read-only
    /// for it in the settings, or the store marks it as one the token can't write to (#914).
    ///
    /// # Errors
    ///
    /// Returns an error when the store can't read whether the token can write to `repository`.
    pub fn repository_state(&self, repository: &RepositoryName) -> Result<RepositoryState, Error> {
        let reasons = read_only_reasons(&self.repository(repository.clone()), &self.reader)?;
        let connection = if self.shown.read(|shown| shown.account.is_offline()) {
            Connection::Offline
        } else {
            Connection::Online
        };
        Ok(RepositoryState::new(reasons, connection))
    }

    /// The last sync of `repository`, open or not, and its open Issues and PRs as GitHub last counted them,
    /// which its page in Settings shows (#534).
    ///
    /// # Errors
    ///
    /// Returns an error when the store can't read `repository`'s last sync.
    pub fn repository_sync(&self, repository: &RepositoryName) -> Result<RepositorySync, Error> {
        self.reader.repository_sync(repository)
    }

    /// The Issues and PRs of `repository` that quick open finds for what the user `typed`.
    ///
    /// # Errors
    ///
    /// Returns an error when the store can't read `repository`'s titled items.
    pub fn quick_open(
        &self,
        repository: &RepositoryName,
        typed: &str,
    ) -> Result<QuickOpenFound, Error> {
        quick_open::find(&self.reader, repository, typed)
    }

    fn sources(&self) -> Result<DiffSources<'_>, Error> {
        let folders = self.folders()?;
        Ok(DiffSources {
            reader: &self.reader,
            folders,
            diffs: &self.diffs,
            highlighter: &self.highlighter,
        })
    }

    fn folders(&self) -> Result<&Folders, Error> {
        self.folders.as_ref().map_err(Clone::clone)
    }

    /// What the calls for a PR's screens read from and ask.
    fn pull_request_work(&self) -> PullRequestWork<'_> {
        PullRequestWork {
            sources: self.sources(),
            settings: self.settings.reader(),
            fetching: &self.fetching,
            definitions: &self.definitions,
            accepted: &self.accepted,
        }
    }

    /// The user opened PR `number`: the session reads its Conversation from GitHub, each time, and again each
    /// minute while the user can see it, and the Mirror worker fetches its head first if it lacks it. It
    /// waits for one git, which says whether the mirror holds the head. The Conversation is read even when
    /// the mirrors' folder can't be found. Its Last seen stays.
    ///
    /// # Errors
    ///
    /// Returns an error when Tsugiki's folders can't be found or when the store can't read the PR.
    pub fn open_pull_request(&self, repository: &RepositoryName, number: u32) -> Result<(), Error> {
        self.pull_request_work()
            .open_pull_request(repository, number)
    }

    /// What PR `number`'s Files tab shows, or nothing if Tsugiki doesn't hold it, once the job that brings
    /// what the read found missing is queued. A diff that isn't on show waits on git, and never on GitHub.
    ///
    /// # Errors
    ///
    /// Returns an error when Tsugiki's folders can't be found, when the store can't read the PR, its
    /// Viewed state, its Unsent text or its Pending review, when the Repository isn't listed in the
    /// settings or the mirror lacks the PR's target branch (`NotFound`), when GitHub named no head
    /// (`NotFound`), or when the diff can't be read from the mirror.
    pub fn pr_files(
        &self,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<Option<PrFiles>, Error> {
        self.pull_request_work().pr_files(repository, number)
    }

    /// The window accepted the diff `accepted` on screen (#785): the Repository's Lookup checkout moves to
    /// its ends, where text search looks for them, and the language servers open its changed files. A
    /// publication older than one already accepted is discarded.
    pub fn accept_diff(&self, accepted: AcceptedDiff) {
        self.pull_request_work().accept_diff(accepted);
    }

    /// Rows `rows` of the diff `of` names.
    ///
    /// # Errors
    ///
    /// Returns an error when Tsugiki's folders can't be found, when the store can't read the PR,
    /// when Tsugiki doesn't hold the PR (`NotFound`), or when the diff can't be read from the mirror.
    pub fn pr_rows(&self, of: &DiffOf, rows: Range<u32>) -> Result<Vec<DiffRow>, Error> {
        self.sources()?.rows(of, rows)
    }

    /// The spans of rows `rows` of the diff `of` names, but those of the files `collapsed` names.
    ///
    /// # Errors
    ///
    /// Returns an error when Tsugiki's folders can't be found, when the store can't read the PR,
    /// when Tsugiki doesn't hold the PR (`NotFound`), or when the diff can't be read from the mirror.
    pub fn pr_spans(
        &self,
        of: &DiffOf,
        rows: Range<u32>,
        collapsed: &[u32],
    ) -> Result<Vec<Vec<Span>>, Error> {
        self.sources()?.spans(of, rows, collapsed)
    }

    /// Where the code of the diff `of` names holds `query`.
    ///
    /// # Errors
    ///
    /// Returns an error when Tsugiki's folders can't be found, when the store can't read the PR,
    /// when Tsugiki doesn't hold the PR (`NotFound`), or when the diff can't be read from the mirror.
    pub fn pr_find(&self, of: &DiffOf, query: &str) -> Result<Found, Error> {
        self.sources()?.find(of, query)
    }

    /// Lines `lines` of file `file` of the diff `of` names, at its head.
    ///
    /// # Errors
    ///
    /// Returns an error when Tsugiki's folders can't be found, when the store can't read the PR,
    /// when Tsugiki doesn't hold the PR (`NotFound`), or when the diff can't be read from the mirror.
    pub fn pr_lines(
        &self,
        of: &DiffOf,
        file: u32,
        lines: Range<u32>,
    ) -> Result<Vec<HeadLine>, Error> {
        self.sources()?.lines(of, file, lines)
    }

    /// The row of the diff `of` names that shows `line`, or else the line at the head.
    ///
    /// # Errors
    ///
    /// Returns an error when Tsugiki's folders can't be found, when the store can't read the PR,
    /// when Tsugiki doesn't hold the PR (`NotFound`), or when the diff can't be read from the mirror.
    pub fn pr_row(&self, of: &DiffOf, line: &FileLine) -> Result<Option<LineInDiff>, Error> {
        self.sources()?.row(of, line)
    }

    /// Where `lookup`'s word is defined. `hearing` holds the listeners to what the lookup waits for, and to
    /// how the index of a server that answers while it builds it goes.
    ///
    /// # Errors
    ///
    /// Returns an error when the language servers' thread has stopped, when the Lookup checkout isn't at
    /// the lookup's commits or can't be turned into a URI, or when the server can't start or exits without
    /// a recorded problem. A server that is stopped or has another problem answers [`Answer::Problem`]
    /// instead.
    pub fn look_up(
        &self,
        lookup: Lookup,
        ticket: Ticket,
        hearing: (OnWaiting, OnIndex),
    ) -> Result<Answer, Error> {
        self.definitions.look_up(lookup, ticket, hearing)
    }

    /// Cancels the lookup with `ticket`.
    pub fn cancel_definitions(&self, ticket: Ticket) {
        self.definitions.cancel(ticket);
    }

    /// Other occurrences of `lookup`'s symbol in the same file, from a running language server (#839).
    pub fn document_highlights(&self, lookup: Lookup, ticket: Ticket) -> Vec<SymbolOccurrence> {
        self.definitions.highlights(lookup, ticket)
    }

    /// Cancels the highlight request with `ticket`.
    pub fn cancel_highlights(&self, ticket: Ticket) {
        self.definitions.cancel_highlights(ticket);
    }

    /// The lines `wanted` names of a hit's file, from `repository`'s Mirror.
    ///
    /// # Errors
    ///
    /// Returns an error when Tsugiki's folders can't be found, when `wanted` names an outside file no
    /// server named, or when the file can't be read from the Mirror at the hit's commit or from disk.
    pub fn definition_code(
        &self,
        repository: &RepositoryName,
        wanted: &HitLines,
    ) -> Result<Code, Error> {
        self.definitions.code(&self.mirror(repository)?, wanted)
    }

    /// The spans of the lines [`Calls::definition_code`] reads.
    ///
    /// # Errors
    ///
    /// Returns an error when Tsugiki's folders can't be found, when `wanted` names an outside file no
    /// server named, or when the file can't be read from the Mirror at the hit's commit or from
    /// disk, as [`Calls::definition_code`] does.
    pub fn definition_spans(
        &self,
        repository: &RepositoryName,
        wanted: &HitLines,
    ) -> Result<Vec<Vec<Span>>, Error> {
        let mirror = self.mirror(repository)?;
        (self.definitions).spans(&self.highlighter, &mirror, wanted)
    }

    fn mirror(&self, repository: &RepositoryName) -> Result<PathBuf, Error> {
        Ok(self.folders()?.mirror(repository))
    }

    /// Each language server's row in Settings › Advanced, as the servers' thread last wrote them.
    pub fn language_servers(&self) -> Vec<ServerRow> {
        self.definitions.rows()
    }

    /// The log that language server `server` writes for `repository`, which lives beside its Lookup
    /// checkout, once the server has written one.
    ///
    /// # Errors
    ///
    /// Returns an error when Tsugiki's folders can't be found, or when `server` has written no log for
    /// `repository` yet (`NotFound`).
    pub fn server_log(
        &self,
        repository: &RepositoryName,
        server: ServerName,
    ) -> Result<PathBuf, Error> {
        let log = server_log(&self.folders()?.lookup(repository), server);
        if !log.is_file() {
            let message = format!(
                "{} has written no log for {repository} yet.",
                server.as_str()
            );
            return Err(Error::new(ErrorKind::NotFound, &message));
        }
        Ok(log)
    }

    /// Reads both settings files again, and answers with the settings in force.
    ///
    /// # Errors
    ///
    /// Returns an error when the settings owner has stopped or started without folders.
    pub fn reread_settings(&self) -> Result<LoadedSettings, Error> {
        self.in_force(self.settings.reread())
    }

    /// Saves what Settings' Apply changed, and answers with the settings in force after.
    ///
    /// # Errors
    ///
    /// Returns an error when the settings owner has stopped or started without folders, when a
    /// change needs a file that can't be read or parsed, when a Theme pick names `system`, `light`
    /// or `dark`, when saving `settings.toml` finds `settings_path` starting with `~`, when a save
    /// that merges general settings finds an `[appearance]` or `[diff]` value Tsugiki can't read,
    /// when a Repository edit names one not held or conflicts with the file, or when saving a file
    /// fails.
    pub fn apply_settings(&self, changes: SettingsChanges) -> Result<LoadedSettings, Error> {
        self.in_force(self.settings.apply(changes))
    }

    /// The settings in force once `settings` was read or applied. The language servers' thread hears they
    /// may have changed either way, as a failed read leaves the last settings in force.
    fn in_force(&self, settings: Result<SettingsView, Error>) -> Result<LoadedSettings, Error> {
        self.definitions.reconfigured();
        settings.map(|view| view.loaded)
    }

    /// Saves or clears a composer's Unsent text straight on the Store thread, bypassing the session thread
    /// (#394). The save applies only from the `based_on` revision the composer last acknowledged; a save
    /// from before the Store moved underneath it comes back `Kept` with the state that stands (#1400).
    ///
    /// # Errors
    ///
    /// Returns an error when `revision` isn't positive, or `based_on` is negative or not below
    /// `revision` (`QueryRefused`), or when the store has stopped or can't save the text.
    #[expect(
        clippy::too_many_arguments,
        reason = "key, body, revision and its base are the save itself; no fifth argument is coming"
    )]
    pub fn save_unsent_text(
        &self,
        key: UnsentKey,
        body: Option<String>,
        revision: UnsentRevision,
        based_on: UnsentRevision,
    ) -> Result<SaveOutcome, Error> {
        if revision.get() <= 0 {
            return Err(Error::new(
                ErrorKind::QueryRefused,
                "Unsent text revision must be positive.",
            ));
        }
        if based_on.get() < 0 || based_on.get() >= revision.get() {
            return Err(Error::new(
                ErrorKind::QueryRefused,
                "Unsent text save must be based on an earlier revision.",
            ));
        }
        self.unsent_writer
            .save_unsent_text(key, body, revision, based_on)
    }

    /// Moves a stranded new review thread's Unsent text from `source` to `destination` (#420), returning
    /// the destination revision once the Store confirms the move in one transaction.
    ///
    /// # Errors
    ///
    /// Returns an error when `revision` isn't positive (`QueryRefused`), when either place isn't a new
    /// review thread on one PR (`QueryRefused`), when `destination` can't anchor a thread
    /// (`QueryRefused`), when the source is stale or no longer stranded, or the destination is occupied
    /// (`Conflict`), or when the store has stopped or can't save the text.
    pub fn move_unsent_text(
        &self,
        source: UnsentKey,
        destination: UnsentKey,
        revision: UnsentRevision,
    ) -> Result<UnsentRevision, Error> {
        validate_revision(revision)?;
        let target = match (&source.place, &destination.place) {
            (
                crate::facts::unsent::UnsentPlace::NewThread { number: from, .. },
                crate::facts::unsent::UnsentPlace::NewThread {
                    number: to,
                    target:
                        target @ crate::facts::pull_request_content::NewThreadTarget::Line { .. },
                },
            ) if from == to && source.repository == destination.repository => target,
            _ => {
                return Err(Error::new(
                    ErrorKind::QueryRefused,
                    "Only a new review thread's Unsent text can be re-placed.",
                ));
            }
        };
        validate_review_target(target)?;
        self.unsent_writer
            .move_unsent_text(source, destination, revision)?
    }

    /// Posts a Conversation comment (with optional follow-up close for Comment and close) and waits until
    /// the Store has kept GitHub's answer.
    ///
    /// # Errors
    ///
    /// Returns an error when the body is empty or over GitHub's 262,144-byte limit, when `revision`
    /// isn't positive (`QueryRefused`), when a follow-up close is refused (`Conflict`,
    /// `QueryRefused`), when Tsugiki isn't connected or has no token, when the Repository is
    /// Read-only or the item hasn't been read, when GitHub refuses the write or its outcome is
    /// unknown, or when the store can't save the comment or its check.
    pub fn post_comment(
        &self,
        item: (RepositoryName, u32),
        (body, revision, submitted_at, close): (
            String,
            UnsentRevision,
            SubmittedAt,
            Option<CloseAction>,
        ),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        validate_comment_body(&body)?;
        validate_revision(revision)?;
        self.fetching
            .send_comment(item, (body, revision, submitted_at.at(), close), checking)
    }

    /// Sends a new review thread at `target` and waits until the Store has kept GitHub's answer (#400).
    /// `mode` drafts it into the Pending review, or submits it at once as its own Review (#419); a
    /// whole-file target can't submit at once, and the core refuses that before transport.
    ///
    /// # Errors
    ///
    /// Returns an error when the body is empty or over GitHub's 262,144-byte limit, when `revision`
    /// isn't positive (`QueryRefused`), when `target` can't anchor a thread (`QueryRefused`), when
    /// its line moved or can't be checked (`Conflict`), when `mode` submits at once but the stored
    /// read shows a Pending review (`Conflict`), when Tsugiki isn't connected or has no token, when
    /// the Repository is Read-only or the PR hasn't been read, when GitHub refuses the write or its
    /// outcome is unknown, or when the store can't save it.
    pub fn post_review_thread(
        &self,
        item: (RepositoryName, u32),
        (target, body, revision, mode, submitted_at): (
            NewThreadTarget,
            String,
            UnsentRevision,
            SendMode,
            SubmittedAt,
        ),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        validate_comment_body(&body)?;
        validate_revision(revision)?;
        validate_review_target(&target)?;
        self.fetching.send_review_thread(
            item,
            (target, body, revision, mode, submitted_at.at()),
            checking,
        )
    }

    /// Replies in review thread `thread` and waits until the Store has kept GitHub's answer (#400).
    /// `mode` drafts the reply into the Pending review, or sends it straight out with no review
    /// named (#419); a reply that GitHub puts into a Pending review opened meanwhile is saved there
    /// and said so.
    ///
    /// # Errors
    ///
    /// Returns an error when the body is empty or over GitHub's 262,144-byte limit, when `revision`
    /// isn't positive (`QueryRefused`), when the store doesn't hold `thread` (`Conflict`), when a
    /// Pending review can't be found, started or confirmed, when Tsugiki isn't connected or has no
    /// token, when the Repository is Read-only or the PR hasn't been read, when GitHub refuses the
    /// write or its outcome is unknown, or when the store can't read or save it.
    pub fn reply_to_review_thread(
        &self,
        item: (RepositoryName, u32),
        (thread, body, revision, mode, submitted_at): (
            ThreadId,
            String,
            UnsentRevision,
            SendMode,
            SubmittedAt,
        ),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        validate_comment_body(&body)?;
        validate_revision(revision)?;
        self.fetching.send_review_reply(
            item,
            (thread, body, revision, mode, submitted_at.at()),
            checking,
        )
    }

    /// Submits on PR `item` as `event` with an optional summary `body`, and waits until the Store has
    /// kept GitHub's answer: the Pending review `target` names (#402), or a new Review when GitHub
    /// reports none open (#1308). `revision` is the summary's Unsent revision, or nothing when no
    /// summary was sent.
    ///
    /// # Errors
    ///
    /// Returns an error when a summary is over GitHub's 262,144-byte limit, when `target` is new
    /// and an event other than Approve has no summary or a blank one, when `revision` isn't positive
    /// (`QueryRefused`), when the store's Pending review differs from `target` or a new Review can't
    /// be based on the stored read (`Conflict`), when Tsugiki isn't connected or has no token, when
    /// the Repository is Read-only or the PR hasn't been read, when GitHub refuses the write, when
    /// its outcome is unknown or it no longer holds the review (`NotFound`), or when the store
    /// can't read or save it.
    pub fn submit_review(
        &self,
        item: (RepositoryName, u32),
        (target, event, body, revision, submitted_at): (
            SubmitTarget,
            SubmitEvent,
            Option<String>,
            Option<UnsentRevision>,
            SubmittedAt,
        ),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        if let Some(body) = &body {
            validate_summary_body(body)?;
        }
        if matches!(target, SubmitTarget::New)
            && event != SubmitEvent::Approve
            && body.as_deref().is_none_or(|body| body.trim().is_empty())
        {
            return Err(Error::new(
                ErrorKind::QueryRefused,
                if event == SubmitEvent::RequestChanges {
                    "Request changes needs a summary."
                } else {
                    "A Comment needs a summary."
                },
            ));
        }
        if let Some(revision) = revision {
            validate_revision(revision)?;
        }
        self.fetching.submit_review(
            item,
            (target, event, body, revision, submitted_at.at()),
            checking,
        )
    }

    /// Discards the Pending review `review` the user saw on PR `item`, and waits until the Store has kept
    /// GitHub's answer (#416).
    ///
    /// # Errors
    ///
    /// Returns an error when Tsugiki isn't connected or has no token, when the Repository is
    /// Read-only or the PR hasn't been read, when the store's Pending review differs from `review`
    /// (`Conflict`), when GitHub refuses the delete or its outcome is unknown, or when the store
    /// can't read or save it.
    pub fn discard_review(
        &self,
        item: (RepositoryName, u32),
        (review, submitted_at): (NodeId, SubmittedAt),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        self.fetching
            .discard_review(item, (review, submitted_at.at()), checking)
    }

    /// Keeps the deleted draft's body before Undo checks its placement or sends the replacement.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or can't write the text, or when the original
    /// place already holds Unsent text or an uncertain check (`Conflict`).
    pub fn restore_draft_text(
        &self,
        key: UnsentKey,
        body: String,
    ) -> Result<UnsentRevision, Error> {
        self.unsent_writer.restore_text(key, body)
    }

    /// Deletes the displayed draft and returns once its absence is confirmed and saved.
    ///
    /// # Errors
    ///
    /// Returns an error when Tsugiki isn't connected or has no token, when the Repository is
    /// Read-only or the PR hasn't been read, when the store doesn't hold the draft or its body
    /// changed (`Conflict`), when GitHub refuses the read or delete or its outcome is unknown, or
    /// when the store can't read or save it.
    pub fn delete_review_comment(
        &self,
        item: (RepositoryName, u32),
        (draft, original_body): (DraftId, String),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        self.fetching.delete_draft(
            item,
            (draft, original_body, SubmittedAt::now().at()),
            checking,
        )
    }

    /// Edits draft comment `draft` from `original_body` to `body`, and waits until the Store has kept
    /// GitHub's answer (#417).
    ///
    /// # Errors
    ///
    /// Returns an error when the body is empty or over GitHub's 262,144-byte limit, when `revision`
    /// isn't positive (`QueryRefused`), when the store doesn't hold the pending draft or it changed
    /// (`Conflict`), when GitHub no longer holds it (`NotFound`), when Tsugiki isn't connected or
    /// has no token, when the Repository is Read-only or the PR hasn't been read, when GitHub
    /// refuses the write or its outcome is unknown, or when the store can't read or save it.
    pub fn update_review_comment(
        &self,
        item: (RepositoryName, u32),
        (draft, original_body, body, revision, submitted_at): (
            DraftId,
            String,
            String,
            UnsentRevision,
            SubmittedAt,
        ),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        validate_comment_body(&body)?;
        validate_revision(revision)?;
        self.fetching.edit_review_comment(
            item,
            (draft, original_body, body, revision, submitted_at.at()),
            checking,
        )
    }

    /// Edits posted Conversation comment `comment` from `original_body` to `body`, and waits until the
    /// Store has kept GitHub's answer (#1327).
    ///
    /// # Errors
    ///
    /// Returns an error when the body is empty or over GitHub's 262,144-byte limit, when `revision`
    /// isn't positive (`QueryRefused`), when the store doesn't hold the posted comment or it changed
    /// (`Conflict`), when Tsugiki isn't connected or has no token, when the Repository is Read-only or
    /// the item hasn't been read, when GitHub refuses the write or its outcome is unknown, or when the
    /// store can't read or save it.
    pub fn update_posted_comment(
        &self,
        item: (RepositoryName, u32),
        (comment, original_body, body, revision, submitted_at): (
            PostedId,
            String,
            String,
            UnsentRevision,
            SubmittedAt,
        ),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        validate_comment_body(&body)?;
        validate_revision(revision)?;
        self.fetching.edit_posted_comment(
            item,
            (comment, original_body, body, revision, submitted_at.at()),
            checking,
        )
    }

    /// Edits submitted review comment `comment` from `original_body` to `body`, and waits until the Store
    /// has kept GitHub's answer (#1327).
    ///
    /// # Errors
    ///
    /// Returns an error when the body is empty or over GitHub's 262,144-byte limit, when `revision`
    /// isn't positive (`QueryRefused`), when the store doesn't hold the submitted comment or it changed
    /// (`Conflict`), when Tsugiki isn't connected or has no token, when the Repository is Read-only or
    /// the PR hasn't been read, when GitHub refuses the write or its outcome is unknown, or when the
    /// store can't read or save it.
    pub fn update_submitted_comment(
        &self,
        item: (RepositoryName, u32),
        (comment, original_body, body, revision, submitted_at): (
            PostedId,
            String,
            String,
            UnsentRevision,
            SubmittedAt,
        ),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        validate_comment_body(&body)?;
        validate_revision(revision)?;
        self.fetching.edit_submitted_comment(
            item,
            (comment, original_body, body, revision, submitted_at.at()),
            checking,
        )
    }

    /// Edits item `(repository, number)`'s title and body at once, and waits until the Store has kept
    /// GitHub's answer (#1328). An empty description is allowed; an empty title is not.
    ///
    /// # Errors
    ///
    /// Returns an error when the title is empty, the body is over GitHub's 262,144-byte limit, or
    /// either revision isn't positive (`QueryRefused`), when the store doesn't hold the item or it
    /// changed (`Conflict`), when Tsugiki isn't connected or has no token, when the Repository is
    /// Read-only or the item hasn't been read, when GitHub refuses the write or its outcome is
    /// unknown, or when the store can't read or save it.
    pub fn update_item_title_body(
        &self,
        item: (RepositoryName, u32),
        (original_title, original_body, title, body, title_revision, body_revision, submitted_at): (
            String,
            String,
            String,
            String,
            UnsentRevision,
            UnsentRevision,
            SubmittedAt,
        ),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        if title.trim().is_empty() {
            return Err(Error::new(
                ErrorKind::QueryRefused,
                "Write a title before saving.",
            ));
        }
        if body.len() > COMMENT_BODY_MAX_BYTES {
            return Err(Error::new(
                ErrorKind::QueryRefused,
                &format!(
                    "Description is {} bytes, over GitHub's 262,144-byte limit.",
                    body.len()
                ),
            ));
        }
        validate_revision(title_revision)?;
        validate_revision(body_revision)?;
        self.fetching.edit_item(
            item,
            (
                original_title,
                original_body,
                title,
                body,
                title_revision,
                body_revision,
                submitted_at.at(),
            ),
            checking,
        )
    }

    /// Closes an Issue or PR and waits until the Store has kept GitHub's answer.
    ///
    /// # Errors
    ///
    /// Returns an error when Tsugiki isn't connected or has no token, when the Repository is
    /// Read-only or the item hasn't been read, when the item is already closed or its duplicate
    /// target is invalid (`Conflict`, `QueryRefused`), when GitHub refuses the close or its
    /// outcome is unknown, or when the store can't read or save it.
    pub fn close_on_github(
        &self,
        item: (RepositoryName, u32),
        (close, submitted_at): (CloseAction, SubmittedAt),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        self.fetching.write_item(
            item,
            (
                crate::fetching::WriteAction::Close(close),
                submitted_at.at(),
            ),
            checking,
        )
    }

    /// Resolves or unresolves review thread `thread` of PR `number`, and waits until the Store has kept
    /// GitHub's answer (#399).
    ///
    /// # Errors
    ///
    /// Returns an error when Tsugiki isn't connected or has no token, when the Repository is
    /// Read-only or the PR hasn't been read, when the store doesn't hold the thread (`Conflict`),
    /// when GitHub refuses the change or its outcome is unknown, or when the store can't read or
    /// save it.
    pub fn set_thread_resolution(
        &self,
        item: (RepositoryName, u32),
        (thread, action, submitted_at): (ThreadId, ThreadAction, SubmittedAt),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        self.fetching
            .change_thread(item, (thread, action, submitted_at.at()), checking)
    }

    /// Marks file `path` of PR `number` Viewed, or takes the mark off, and waits until the Store has kept
    /// GitHub's answer (#583).
    ///
    /// # Errors
    ///
    /// Returns an error when Tsugiki isn't connected or has no token, when the Repository is
    /// Read-only or the PR hasn't been read, when the store holds no Viewed snapshot for the file
    /// or head, or no longer keeps it (`Conflict`), when GitHub refuses the change or its outcome
    /// is unknown, or when the store can't read or save it.
    pub fn set_file_viewed(
        &self,
        item: (RepositoryName, u32),
        (path, action, submitted_at): (String, ViewedAction, SubmittedAt),
        checking: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<(), Error> {
        self.fetching
            .change_viewed(item, (path, action, submitted_at.at()), checking)
    }

    /// Refreshes the open Repository now.
    pub fn refresh(&self) {
        self.fetching.refresh();
    }

    /// The user opened Issue `number`: the session reads what it says from GitHub now, and again each minute
    /// while the user can see it. Its Last seen stays: only Mark Seen moves it.
    pub fn open_issue(&self, repository: RepositoryName, number: u32) {
        let item = Item { repository, number };
        self.fetching.fetch_issue(item.repository.clone(), number);
        (self.fetching).screen_moved(ScreenMove::Opened(Fetched::Issue(item)));
    }

    /// The user asked for Issue or PR `number`, which the database lacks (#981): the session fetches it
    /// ahead of the sync's queued work and saves it, and this waits for the answer, which says whether it
    /// was an Issue or a PR, or why nothing came. The window then opens it as it opens any other item.
    pub fn fetch_item(&self, repository: RepositoryName, number: u32) -> ItemFetch {
        self.fetching.fetch_unstored(repository, number)
    }

    /// Another view hides the Issue or PR `number` the user opened, as a PR from an Issue's tree hides the
    /// Issue's: the session stops reading it each minute until it shows.
    pub fn hide_item(&self, repository: RepositoryName, number: u32) {
        let item = Item { repository, number };
        self.fetching.screen_moved(ScreenMove::Hid(item));
    }

    /// The Issue or PR `number` shows again: the session reads it at once if its minute came round while it
    /// was hidden.
    pub fn show_item(&self, repository: RepositoryName, number: u32) {
        let item = Item { repository, number };
        self.fetching.screen_moved(ScreenMove::Showed(item));
    }

    /// The user left the Issue or PR `number`, whose view is gone: the session reads it each minute no more.
    pub fn close_item(&self, repository: RepositoryName, number: u32) {
        let item = Item { repository, number };
        self.fetching.screen_moved(ScreenMove::Closed(item));
    }

    /// The window hid, as when the user minimised it: the session reads no item on screen until it shows.
    pub fn window_hidden(&self) {
        self.fetching.screen_moved(ScreenMove::WindowHid);
    }

    /// The window shows again: each item on screen whose minute came round meanwhile reads at once.
    pub fn window_shown(&self) {
        self.fetching.screen_moved(ScreenMove::WindowShowed);
    }

    /// The window loaded afresh, and shows: the session reads none of the items the page before had open,
    /// and the page starts its accepted diffs at the first again (#785).
    pub fn window_loaded(&self) {
        self.accepted.reset();
        self.fetching.screen_moved(ScreenMove::WindowLoaded);
    }

    /// Mark Seen on what `mark` names.
    pub fn mark_seen(&self, repository: RepositoryName, mark: SeenMark, asked: Asked) {
        self.fetching.mark_seen(repository, mark, Some(asked));
    }

    /// Mark Unseen on what `unseen` names, which unarchives the item that holds it.
    pub fn mark_unseen(&self, repository: RepositoryName, unseen: Unseen, asked: Asked) {
        self.fetching.mark_unseen(repository, unseen, Some(asked));
    }

    /// Archive on the item `hiding` names, with Mark Seen as the window drew it.
    pub fn archive(&self, repository: RepositoryName, hiding: Hiding, asked: Asked) {
        self.fetching.archive(repository, hiding, Some(asked));
    }

    /// Mark Seen on the item `hiding` names, which stays Archived.
    pub fn keep_archived(&self, repository: RepositoryName, hiding: Hiding, asked: Asked) {
        self.fetching.keep_archived(repository, hiding, Some(asked));
    }

    /// Unarchives the item `item` names.
    pub fn unarchive(&self, repository: RepositoryName, item: ItemKey, asked: Asked) {
        self.fetching.unarchive(repository, item, Some(asked));
    }

    /// Mute on the item `hiding` names, with Mark Seen as the window drew it.
    pub fn mute(&self, repository: RepositoryName, hiding: Hiding, asked: Asked) {
        self.fetching.mute(repository, hiding, Some(asked));
    }

    /// Unmutes the item `item` names.
    pub fn unmute(&self, repository: RepositoryName, item: ItemKey) {
        self.fetching.unmute(repository, item);
    }

    /// Mute author on `author` in `repository`.
    pub fn mute_author(&self, repository: RepositoryName, author: Login, asked: Asked) {
        self.fetching.mute_author(repository, author, Some(asked));
    }

    /// Unmutes `author` in `repository`.
    pub fn unmute_author(&self, repository: RepositoryName, author: Login) {
        self.fetching.unmute_author(repository, author);
    }

    /// Pins Issue `number` of `repository` (#488).
    pub fn pin(&self, repository: RepositoryName, number: u32, asked: Asked) {
        self.fetching.pin(repository, number, Some(asked));
    }

    /// Unpins Issue `number` of `repository` (#488).
    pub fn unpin(&self, repository: RepositoryName, number: u32, asked: Asked) {
        self.fetching.unpin(repository, number, Some(asked));
    }

    /// Turns "Show muted" on the Inbox of `repository` to `show` (#825), once the store has kept it.
    ///
    /// # Errors
    ///
    /// Returns an error when Tsugiki isn't connected (`Offline`), or when the store has stopped or
    /// can't save the choice.
    pub fn switch_show_muted(
        &self,
        repository: RepositoryName,
        show: ShowMuted,
    ) -> Result<(), Error> {
        self.fetching.switch_show_muted(repository, show)
    }

    /// Undoes the last successful Archive or Mute in `repository`, if one is held (#1071).
    ///
    /// # Errors
    ///
    /// Returns an error when Tsugiki isn't connected (`Offline`), or when the store has stopped or
    /// can't undo the held entry.
    pub fn undo(
        &self,
        repository: RepositoryName,
        expected_id: Option<u32>,
    ) -> Result<UndoOutcome, Error> {
        self.fetching.undo(repository, expected_id)
    }

    /// Says the Repository the user typed is one Tsugiki has, or else asks GitHub what adding it would load,
    /// and waits for its answer.
    ///
    /// # Errors
    ///
    /// Returns an error when the session isn't connected or has no token, or when GitHub's check of
    /// `typed` fails (`NotFound` when GitHub has no such Repository or the token can't see it).
    pub fn check_repository(&self, typed: RepositoryName) -> Result<NameCheck, Error> {
        (self.settings).check_name(typed, &mut |name| self.fetching.check(name))
    }

    /// Asks GitHub what the Mirror of `repository` takes, with the check Add repository makes, and waits for
    /// its answer.
    ///
    /// # Errors
    ///
    /// Returns an error when the session isn't connected or has no token, or when GitHub's check of
    /// `repository` fails (`NotFound` when GitHub has no such Repository or the token can't see it).
    pub fn mirror_cost(&self, repository: RepositoryName) -> Result<MirrorCost, Error> {
        Ok(self.fetching.check(repository)?.mirror)
    }

    /// Adds `repository` with its settings, its choice of Read-only among them (#915), starts its first sync
    /// (ADR 0015) and its Mirror's clone with its objects from `source`, and says what the window opens on
    /// now.
    ///
    /// # Errors
    ///
    /// Returns an error when the settings owner has stopped or started without folders, when either
    /// file can't be read or parsed, when `machine.toml`'s `settings_path` starts with `~`, or when
    /// saving either file fails.
    pub fn add_repository(
        &self,
        repository: RepositorySettings,
        source: MirrorSource,
    ) -> Result<Home, Error> {
        let view = self.settings.add_repository(repository, source)?;
        self.fetching.clear_undo();
        self.start(&view);
        Ok(view.home)
    }

    /// Makes `repository` the open one, and hands it to the session and the Mirror worker. It hands the
    /// worker no answer of where its objects come from: it has each one saved at launch, and each the user
    /// gave since, which `machine.toml` may have failed to keep.
    ///
    /// # Errors
    ///
    /// Returns an error when the settings owner has stopped or started without folders, when the
    /// settings don't hold `repository`, when `machine.toml` can't be read or parsed, or when saving
    /// it fails.
    pub fn open_repository(&self, repository: RepositoryName) -> Result<Home, Error> {
        let view = self.settings.open_repository(repository)?;
        self.fetching.clear_undo();
        if let Home::Repository { repository, .. } = &view.home {
            self.open(&repository.name, None);
        }
        Ok(view.home)
    }

    /// Says why the clone in `folder` can't lend its objects to `repository`'s Mirror, or nothing if it can.
    /// It waits for git commands that only read the clone.
    pub fn check_clone(&self, folder: &Path, repository: &RepositoryName) -> Option<CloneRefusal> {
        self.fetching.check_clone(folder, repository).err()
    }

    /// Starts `repository`'s clone ahead of the others, with its objects from `source`, and saves the answer
    /// in `machine.toml`. The clone goes ahead even if `machine.toml` can't keep it: the next launch asks
    /// again.
    ///
    /// # Errors
    ///
    /// Returns an error when the settings owner has stopped or started without folders, when
    /// `machine.toml` can't be read or parsed, or when saving it fails.
    pub fn choose_mirror_source(
        &self,
        repository: RepositoryName,
        source: MirrorSource,
    ) -> Result<(), Error> {
        self.fetching
            .clone_mirror_next(repository.clone(), Some(source.clone()));
        drop(self.settings.save_mirror_source(repository, source)?);
        Ok(())
    }

    /// The Mirror worker looks at git and the disk again, and tries the clones that waited for them.
    pub fn check_mirrors_again(&self) {
        self.fetching.check_mirrors_again();
    }

    /// What each Repository the settings list has on this machine, in their order, for Settings ›
    /// Repositories (#533). It measures each Mirror on the disk, so the window asks off its own thread.
    ///
    /// # Errors
    ///
    /// Returns an error when Tsugiki can't find its folders.
    pub fn on_this_machine(&self) -> Result<Vec<OnThisMachine>, Error> {
        Ok(on_this_machine(&self.settings.view(), self.folders()?))
    }
}

/// What a Repository has on this machine, which `machine.toml` and the disk hold.
#[derive(Debug, PartialEq, Eq, Serialize, Type)]
pub struct OnThisMachine {
    pub repository: RepositoryName,
    /// Where its Mirror gets its objects, or nothing if the user hasn't said.
    pub source: Option<MirrorSource>,
    pub mirror: FolderSize,
}

/// What each Repository `view` lists has on this machine, with its Mirror where `folders` keeps it.
fn on_this_machine(view: &SettingsView, folders: &Folders) -> Vec<OnThisMachine> {
    (view.loaded.settings.repositories.iter())
        .map(|repository| OnThisMachine {
            repository: repository.name.clone(),
            source: view.mirror_sources.get(&repository.name).cloned(),
            mirror: FolderSize::of(&folders.mirror(&repository.name)),
        })
        .collect()
}

/// What the Files tab shows.
#[expect(
    clippy::large_enum_variant,
    reason = "Ready carries the diff, threads and unsent text; the other states are small placeholders"
)]
#[derive(Debug, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PrFiles {
    /// The Repository's mirror is still being cloned, and the clone says how far it is.
    Cloning {
        #[serde(skip)]
        #[specta(skip)]
        clone: Queued,
    },
    /// The Repository's mirror isn't cloned yet, and its clone waits for the user to say where it gets its
    /// objects.
    Asking,
    /// The mirror lacks the PR's commits, and is fetching them.
    Fetching {
        #[serde(skip)]
        #[specta(skip)]
        fetch: Queued,
    },
    /// Tsugiki doesn't know the PR's head, and is reading the Conversation that names it.
    FindingHead {
        #[serde(skip)]
        #[specta(skip)]
        fetch: Queued,
    },
    /// Tsugiki doesn't know the PR's head, and the read of the Conversation that names it failed for `why`.
    Unread { why: ItemUnread },
    /// The diff, whose rows the window asks for by number, with the threads it shows and each file's Viewed
    /// mark when the stored snapshot matches its head.
    Ready {
        #[serde(flatten)]
        diff: ShownDiff,
        threads: DiffThreads,
        viewed: Option<Vec<Viewed>>,
        /// Saved Unsent text or active uncertain check for each new review thread target (#404).
        unsent: Vec<SavedThreadUnsent>,
        /// Saved Unsent text or active uncertain check for each review thread reply (#409).
        unsent_replies: Vec<SavedReplyUnsent>,
        /// Saved Unsent text or active uncertain check for each draft edit (#417).
        unsent_edits: Vec<SavedDraftUnsent>,
        /// Saved Unsent text or active uncertain check for each submitted review comment edit (#1327).
        unsent_submitted_edits: Vec<SavedPostedUnsent>,
        /// Whether the user's Pending review has a draft comment on the PR or is open with none (#404,
        /// #409).
        pending_review: bool,
    },
}

/// The review threads the Files tab shows with a diff.
#[derive(Debug, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DiffThreads {
    /// The threads, in the order the tab shows them, from the PR's Conversation as Tsugiki last read it.
    Shown { threads: Vec<DiffThread> },
    /// The PR has moved on to `newer`, which the mirror is fetching, and the diff is the one before. The
    /// threads' lines count in `newer`, so the tab holds back all `count` of them until its diff comes.
    HeldBack {
        #[specta(type = String)]
        newer: CommitSha,
        count: u32,
        #[serde(skip)]
        #[specta(skip)]
        fetch: Queued,
    },
}

/// What the calls of a PR's screens read from and ask: where the Files tab reads, or why it can't, the
/// settings, which list the Repositories Tsugiki keeps a mirror of, the queues behind `fetching`, and the
/// language servers, which open the files of the diff on show.
struct PullRequestWork<'a> {
    sources: Result<DiffSources<'a>, Error>,
    settings: LatestReader<SettingsView>,
    fetching: &'a Fetching,
    definitions: &'a Definitions,
    accepted: &'a AcceptedDiffs,
}

impl PullRequestWork<'_> {
    /// The user opened PR `number`: the session reads its Conversation from GitHub, each time, and again each
    /// minute while the user can see it, and the Mirror worker fetches its head first if it lacks it. It
    /// waits for one git, which says whether the mirror holds the head. The Conversation is read even when
    /// the mirrors' folder can't be found. Its Last seen stays.
    fn open_pull_request(&self, repository: &RepositoryName, number: u32) -> Result<(), Error> {
        self.fetching.fetch_pull_request(repository.clone(), number);
        let item = Item {
            repository: repository.clone(),
            number,
        };
        (self.fetching).screen_moved(ScreenMove::Opened(Fetched::PullRequest(item)));
        if let Some(head) = self.sources()?.head_in_mirror(repository, number)? {
            self.fetching
                .pull_request_opened(repository.clone(), number, head);
        }
        Ok(())
    }

    /// What PR `number`'s Files tab shows, or nothing if Tsugiki doesn't hold it, once the job that brings
    /// what the read found missing is queued. A diff that isn't on show waits on git, and never on GitHub.
    fn pr_files(&self, repository: &RepositoryName, number: u32) -> Result<Option<PrFiles>, Error> {
        let asks = || self.fetching.mirror_asks(repository);
        let read = self.sources()?.read(repository, number, &asks)?;
        read.map(|read| self.answer(repository, number, read))
            .transpose()
    }

    fn sources(&self) -> Result<&DiffSources<'_>, Error> {
        self.sources.as_ref().map_err(Clone::clone)
    }

    /// What the Files tab of PR `number` shows of `read`. Each answer that waits for data queues the job
    /// that brings it. A Repository the settings don't list has no mirror to wait for.
    #[expect(
        clippy::too_many_lines,
        reason = "each FilesRead state's answer sits in one match, so the queueing and the ready shape stay together"
    )]
    fn answer(
        &self,
        repository: &RepositoryName,
        number: u32,
        read: FilesRead,
    ) -> Result<PrFiles, Error> {
        let fetching = self.fetching;
        Ok(match read {
            FilesRead::Asking => PrFiles::Asking,
            FilesRead::NoMirror => {
                let settings = self.settings.get().loaded.settings;
                let listed =
                    (settings.repositories.iter()).any(|listed| listed.name.is_same(repository));
                if !listed {
                    return Err(Error::new(
                        ErrorKind::NotFound,
                        &format!(
                            "Tsugiki keeps no mirror of {repository}, which the settings don't list."
                        ),
                    ));
                }
                PrFiles::Cloning {
                    clone: fetching.clone_shown(repository.clone()),
                }
            }
            FilesRead::NoHead => match fetching.why_no_head(repository, number) {
                // A read GitHub answered named no head, so another would bring the same.
                Some(NoHead::Unnamed) => {
                    return Err(Error::new(
                        ErrorKind::NotFound,
                        &format!(
                            "GitHub named no head commit of PR #{number} when Tsugiki read its \
                             Conversation, so it has no diff to show."
                        ),
                    ));
                }
                // The session reads the PR on screen again each minute, as for the Conversation tab.
                Some(NoHead::Unread(why)) => PrFiles::Unread { why },
                None => PrFiles::FindingHead {
                    fetch: fetching.find_head(repository.clone(), number),
                },
            },
            FilesRead::Missing { head, older: None } => PrFiles::Fetching {
                fetch: fetching.fetch_head(repository.clone(), head),
            },
            FilesRead::Missing {
                head,
                older: Some(OlderDiff { diff, threads }),
            } => {
                let newer = head.commit.clone();
                let fetch = fetching.fetch_head(repository.clone(), head);
                let threads = DiffThreads::HeldBack {
                    newer,
                    count: threads,
                    fetch,
                };
                PrFiles::Ready {
                    diff,
                    threads,
                    viewed: None,
                    unsent: self
                        .sources()?
                        .reader
                        .new_thread_unsent(repository, number)?,
                    unsent_replies: self.sources()?.reader.reply_unsent(repository, number)?,
                    unsent_edits: self
                        .sources()?
                        .reader
                        .draft_edit_unsent(repository, number)?,
                    unsent_submitted_edits: self
                        .sources()?
                        .reader
                        .submitted_edit_unsent(repository, number)?,
                    pending_review: self.sources()?.reader.pending_review(repository, number)?,
                }
            }
            FilesRead::Held {
                diff,
                threads,
                viewed,
            } => {
                fetching.pull_request_opened(repository.clone(), number, HeadInMirror::Held);
                PrFiles::Ready {
                    diff,
                    threads: DiffThreads::Shown { threads },
                    viewed,
                    unsent: self
                        .sources()?
                        .reader
                        .new_thread_unsent(repository, number)?,
                    unsent_replies: self.sources()?.reader.reply_unsent(repository, number)?,
                    unsent_edits: self
                        .sources()?
                        .reader
                        .draft_edit_unsent(repository, number)?,
                    unsent_submitted_edits: self
                        .sources()?
                        .reader
                        .submitted_edit_unsent(repository, number)?,
                    pending_review: self.sources()?.reader.pending_review(repository, number)?,
                }
            }
        })
    }

    /// Moves the Lookup checkout and opens the language servers' files for the diff the window accepted
    /// (#785). Both use the same diff, and a publication older than one already accepted is discarded.
    fn accept_diff(&self, accepted: AcceptedDiff) {
        let AcceptedDiff {
            sequence,
            repository,
            base,
            head,
            files,
        } = accepted;
        let at = LookupAt { base, head };
        self.accepted.publish(sequence, || {
            self.fetching.look_up(repository.clone(), at.clone());
            self.definitions.opened(repository, at, &files);
        });
    }
}

fn validate_comment_body(body: &str) -> Result<(), Error> {
    if body.trim().is_empty() {
        return Err(Error::new(
            ErrorKind::QueryRefused,
            "Write a comment before sending.",
        ));
    }
    if body.len() > COMMENT_BODY_MAX_BYTES {
        return Err(Error::new(
            ErrorKind::QueryRefused,
            &format!(
                "Comment is {} bytes, over GitHub's 262,144-byte limit.",
                body.len()
            ),
        ));
    }
    Ok(())
}

/// The summary body GitHub takes with a Submit: it may be empty (an Approve needs nothing), and GitHub
/// still holds it to the comment byte limit (#402).
fn validate_summary_body(body: &str) -> Result<(), Error> {
    if body.len() > COMMENT_BODY_MAX_BYTES {
        return Err(Error::new(
            ErrorKind::QueryRefused,
            &format!(
                "Summary is {} bytes, over GitHub's 262,144-byte limit.",
                body.len()
            ),
        ));
    }
    Ok(())
}

fn validate_revision(revision: UnsentRevision) -> Result<(), Error> {
    if revision.get() <= 0 {
        return Err(Error::new(
            ErrorKind::QueryRefused,
            "Unsent text revision must be positive.",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
