//! Tsugiki keeps what it learns in one SQLite file (ADR 0010). `Store` is the one writer, and `StoreReader`
//! is a read-only connection for screens, so a screen never waits on a sync (ADR 0018). Each connection has
//! a thread that runs its jobs in turn, so a caller waits only for the jobs ahead of its own on that
//! connection.

mod action_history;
mod activity;
mod checks;
mod columns;
mod failed_checks;
mod file;
mod filters;
mod inbox_search;
mod issue_content;
mod issues;
mod migrate;
mod open_items;
mod patch_ids;
mod pr_links;
mod pull_request_content;
mod pull_requests;
mod read_only;
/// Draws the schema in `docs/schema.md` and keeps it current. Only its tests use it.
#[cfg(test)]
mod schema;
mod sync_state;
mod unsent;

pub use activity::{
    Archiving, AuthorMuting, Flagging, HideUndo, Judged, Muting, Opened, PinId, PinTree, Seeing,
    UndoConflict,
};

use pull_requests::FirstSave;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rusqlite::{OpenFlags, OptionalExtension, Transaction, named_params};
use serde::Serialize;
use specta::Type;
use time::OffsetDateTime;

use crate::conventions::Conventions;
use crate::error::{Error, ErrorKind};
use crate::facts::activity::{
    ActionHistory, ActionHistoryPage, ActivityFacts, ItemActivity, ItemKey, ShowMuted,
};
use crate::facts::checks::PrChecks;
use crate::facts::filters::FilterResults;
use crate::facts::inbox_search::InboxSearch;
use crate::facts::issue_content::{IssueComment, IssueContent};
use crate::facts::issues::{IssueFacts, IssuePlace, IssueState};
use crate::facts::patch_ids::{CommitPatches, Findings, LastCheck, ReviewFacts, UncheckedCommit};
use crate::facts::pull_request_content::{
    AcceptedReviewWrite, DraftLineCheck, PullRequestContent, SubmittedReview, ThreadId,
    ThreadState, Viewed, ViewedSnapshot,
};
use crate::facts::pull_requests::{
    MergeObservation, NodeId, PrLinks, PrState, PullRequestFacts, ReviewedCommit,
};
use crate::facts::unsent::{
    CloseAction, DraftId, PendingCommentCheck, PendingCommentClose, PostedId, SaveOutcome,
    SavedCommentClose, SavedDraftUnsent, SavedPostedUnsent, SavedReplyUnsent, SavedThreadUnsent,
    SavedUnsent, UnsentKey, UnsentPlace, UnsentRevision,
};
use crate::facts::{CommitSha, WorkFacts};
use crate::filters::FilterQuery;
use crate::github::refresh::PrProbe;
use crate::login::Login;
use crate::read_only::TokenSeen;
use crate::repository::{OpenItems, RepositoryName, RepositorySync};
use crate::token::TokenKind;
use columns::Items;
pub use columns::Numbers;
pub use filters::NarrowedResults;
pub(crate) use issue_content::AcceptedItemEdit;
#[cfg(test)]
pub(crate) use migrate::with_suffix;
use migrate::{MIGRATIONS, Migration};
pub use pr_links::Updates;
pub use pull_request_content::{ConversationSaved, HeadKept};
pub use sync_state::{ChangeCheck, FirstSyncPlace, OVERLAP, SyncState};

/// The database connection, which only `store` may hold. Code here names it through this alias, so
/// Clippy's ban on `rusqlite::Connection` holds everywhere else, and its other bans hold here too.
#[expect(
    clippy::disallowed_types,
    reason = "store is the one module that holds a database connection, so its tables stay its own"
)]
type Connection = rusqlite::Connection;

const CANT_OPEN: &str = "Tsugiki can't open its database";
const CANT_READ: &str = "Tsugiki can't read its database";
const CANT_WRITE: &str = "Tsugiki can't write to its database";
const CANT_UPDATE: &str = "Tsugiki can't update its database to this version";
const NEWER: &str = "A newer version of Tsugiki wrote this database, so this version won't open it. \
                     Update Tsugiki to read it.";
pub(crate) const IN_USE: &str = "Another Tsugiki has this database open, so this one leaves it alone. \
                                 Use that one, or close it and start Tsugiki again.";
const STOPPED: &str = "Tsugiki's database stopped working. Restart Tsugiki to open it again.";
const NO_CONVERSATION: &str =
    "Tsugiki no longer holds this PR's Conversation. Open the PR again to read it.";

type Job = Box<dyn FnOnce(&mut Connection) + Send>;

/// The facts GitHub returned for a closed or read-back Issue or PR (#395).
pub(crate) enum ClosedItem {
    Issue(IssueFacts, ItemActivity),
    PullRequest(Box<PullRequestFacts>, ItemActivity),
}

/// The update [`Store::save_close_result`] applies to `pending_comment_closes` in the same transaction
/// (#397).
pub(crate) enum CloseRowUpdate {
    Keep,
    Clear,
    Save(PendingCommentClose),
}

fn save_close_result_in(
    connection: &mut Connection,
    repository: &RepositoryName,
    item: &ClosedItem,
    (seen_at, close_row): (Option<OffsetDateTime>, &CloseRowUpdate),
) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    let number = match item {
        ClosedItem::Issue(facts, activity) => {
            let (issues, events) = (std::slice::from_ref(facts), std::slice::from_ref(activity));
            issues::save_in(&transaction, repository, issues, events)?;
            facts.number
        }
        ClosedItem::PullRequest(facts, activity) => {
            let saving = (std::slice::from_ref(facts.as_ref()), FirstSave::Loaded);
            let events = std::slice::from_ref(activity);
            pull_requests::save_in(&transaction, repository, saving, events)?;
            facts.number
        }
    };
    if let Some(at) = seen_at {
        activity::seen_by_write_in(&transaction, repository, number, at)?;
    }
    match close_row {
        CloseRowUpdate::Keep => {}
        CloseRowUpdate::Clear => unsent::clear_comment_close_in(&transaction, repository, number)?,
        CloseRowUpdate::Save(pending) => unsent::save_comment_close_in(&transaction, pending)?,
    }
    transaction.commit()
}

/// The open database.
pub struct Store {
    jobs: Arc<Sender<Job>>,
    thread: JoinHandle<()>,
}

impl Store {
    /// Opens the database at `path`, creating it or moving it to the current schema as needed.
    ///
    /// # Errors
    ///
    /// Returns an error when the database, its directory or its lock can't be opened, another
    /// Tsugiki holds it, the file is damaged or isn't a database or a newer Tsugiki wrote it, or the
    /// migration or checkpoint fails.
    pub fn open(path: &Path) -> Result<Self, Error> {
        open_with(path, MIGRATIONS)
    }

    /// The user signed in when Tsugiki last reached GitHub, if it ever has.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped, or the read fails or stored data is malformed.
    pub fn last_login(&self) -> Result<Option<Login>, Error> {
        let found = self.call(|connection| read_last_login(connection))?;
        found.map_err(saying(CANT_READ))
    }

    /// Keeps `login` as the user signed in when Tsugiki last reached GitHub.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn remember_login(&self, login: &Login) -> Result<(), Error> {
        let login = login.clone();
        let written = self.call(move |connection| write_last_login(connection, &login))?;
        written.map_err(saying(CANT_WRITE))
    }

    /// Stores `pull_requests` of `repository` in one transaction (ADR 0010).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_pull_requests(
        &self,
        repository: &RepositoryName,
        pull_requests: Vec<PullRequestFacts>,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        self.save_fetched_pull_requests(&repository, pull_requests, Vec::new())
    }

    /// Stores `pull_requests` and what GitHub says happened on them in one transaction, so a crash can't
    /// keep a PR's new `updatedAt` and lose the activity that a later sync then has no reason to ask for.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_fetched_pull_requests(
        &self,
        repository: &RepositoryName,
        pull_requests: Vec<PullRequestFacts>,
        events: Vec<ItemActivity>,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let saved = self.call(move |connection| {
            pull_requests::save(connection, &repository, &pull_requests, &events)
        })?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Stores a PR the user fetched by its number, which the store lacked (#981), as
    /// `save_fetched_pull_requests` does. A PR updated since the next refresh's poll starts, a little before
    /// the last sync of `repository` started, is one that refresh would find changed, so it may have opened
    /// since, as the refresh would judge it (#823). An older one, or one in a Repository that has finished
    /// no sync, was loaded from before.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_unstored_pull_request(
        &self,
        repository: &RepositoryName,
        (facts, activity): (PullRequestFacts, ItemActivity),
    ) -> Result<(), Error> {
        let (repository, pr) = (repository.clone(), (facts, activity));
        let saved = self.call(move |connection| save_unstored_in(connection, &repository, pr))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Stores PRs a refresh fetched, as `save_fetched_pull_requests` does, and in the same transaction owes
    /// a read of the Conversation of each of `changed`. A refresh that stops after this has saved them can't
    /// tell they changed, so the next one reads them ahead from here (#205). A PR the store doesn't hold yet
    /// may have opened since the last refresh (#823).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_changed_pull_requests(
        &self,
        repository: &RepositoryName,
        (pull_requests, events): (Vec<PullRequestFacts>, Vec<ItemActivity>),
        changed: Vec<u32>,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let saved = self.call(move |connection| {
            let transaction = connection.transaction()?;
            let saving = (pull_requests.as_slice(), FirstSave::MayHaveOpened);
            pull_requests::save_in(&transaction, &repository, saving, &events)?;
            sync_state::owe_read_ahead(&transaction, &repository, &changed)?;
            transaction.commit()
        })?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Applies probed PR updates and activity in one transaction, owing a Conversation read-ahead only for
    /// PRs whose CI, reviews, or review requests changed, and returns each PR number whose stored facts
    /// changed (#1213).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_probed_pull_requests(
        &self,
        repository: &RepositoryName,
        probes: Vec<PrProbe>,
        events: Vec<ItemActivity>,
    ) -> Result<Vec<u32>, Error> {
        let repository = repository.clone();
        let saved = self.call(move |connection| {
            let transaction = connection.transaction()?;
            let saved = pull_requests::save_probed_in(&transaction, &repository, &probes, &events)?;
            sync_state::owe_read_ahead(&transaction, &repository, &saved.read_ahead)?;
            transaction.commit()?;
            Ok::<_, rusqlite::Error>(saved.touched)
        })?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Owes a read of the Conversation of each of `numbers`, PRs of `repository`, until a read of it saves or
    /// a refresh finishes.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn owe_read_ahead(
        &self,
        repository: &RepositoryName,
        numbers: Vec<u32>,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let saved = self.call(move |connection| {
            sync_state::owe_read_ahead(connection, &repository, &numbers)
        })?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// The PRs of `repository` whose Conversations the store owes a read. Saving a PR's Conversation pays
    /// its debt, and saving a finished refresh pays them all.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped, or the read fails or stored data is malformed.
    pub fn read_ahead_owed(&self, repository: &RepositoryName) -> Result<BTreeSet<u32>, Error> {
        let repository = repository.clone();
        let read =
            self.call(move |connection| sync_state::read_ahead_owed(connection, &repository))?;
        read.map_err(saying(CANT_READ))
    }

    /// The head each of `repository`'s held Conversations was read at, of those read with one.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped, or the read fails or stored data is malformed.
    pub fn conversation_heads(
        &self,
        repository: &RepositoryName,
    ) -> Result<BTreeMap<u32, CommitSha>, Error> {
        let repository = repository.clone();
        let read =
            self.call(move |connection| pull_request_content::read_heads(connection, &repository))?;
        read.map_err(saying(CANT_READ))
    }

    /// Each PR Tsugiki has of `repository`, for a sync to see what it's missing.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped, or the read fails or stored data is malformed.
    pub fn pull_requests(
        &self,
        repository: &RepositoryName,
    ) -> Result<Vec<PullRequestFacts>, Error> {
        let repository = repository.clone();
        let read = self.call(move |connection| pull_requests::read_all(connection, &repository))?;
        read.map_err(saying(CANT_READ))
    }

    /// The Issues of `repository` saved before Tsugiki kept states, which a sync fetches once (#231).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped, or the read fails or stored data is malformed.
    pub fn issues_without_state(&self, repository: &RepositoryName) -> Result<Vec<u32>, Error> {
        let repository = repository.clone();
        let read =
            self.call(move |connection| issues::numbers_without_state(connection, &repository))?;
        read.map_err(saying(CANT_READ))
    }

    /// The merged and closed PRs of `repository`, which only a refresh that sees one move fetches again
    /// (ADR 0011).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped, or the read fails or stored data is malformed.
    pub fn frozen_pull_requests(
        &self,
        repository: &RepositoryName,
    ) -> Result<Vec<PullRequestFacts>, Error> {
        let mut found = self.pull_requests(repository)?;
        found.retain(PullRequestFacts::is_frozen);
        Ok(found)
    }

    /// Each Issue Tsugiki has of `repository`, for a sync to see what it's missing.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped, or the read fails or stored data is malformed.
    pub fn issues(&self, repository: &RepositoryName) -> Result<Vec<IssueFacts>, Error> {
        let repository = repository.clone();
        let read = self.call(move |connection| issues::read_all(connection, &repository))?;
        read.map_err(saying(CANT_READ))
    }

    /// Replaces what the search `query` found in `repository`, in one transaction (ADR 0010).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_filter_results(
        &self,
        repository: &RepositoryName,
        query: &FilterQuery,
        results: FilterResults,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let query = query.clone();
        let saved =
            self.call(move |connection| filters::save(connection, &repository, &query, &results))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Applies a narrowed search to what `query` found in `repository`, in one transaction (ADR 0010).
    /// Answers with the numbers that joined or left the Filter.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn merge_filter_results(
        &self,
        repository: &RepositoryName,
        query: &FilterQuery,
        narrowed: NarrowedResults,
    ) -> Result<BTreeSet<u32>, Error> {
        let repository = repository.clone();
        let query = query.clone();
        let merge = move |connection: &mut Connection| {
            filters::merge(connection, &repository, &query, &narrowed)
        };
        let merged = self.call(merge)?;
        merged.map_err(saying(CANT_WRITE))
    }

    /// Keeps `search` as `repository`'s answer to the Inbox search `query`, dropping the answer to every
    /// other query, in one transaction (#465).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_inbox_search(
        &self,
        repository: &RepositoryName,
        query: &str,
        search: InboxSearch,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let query = query.to_owned();
        let saved = self
            .call(move |connection| inbox_search::save(connection, &repository, &query, &search))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Each search of `repository` that has run, with its results, for a refresh to see how to ask again.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped, or the read fails or stored data is malformed.
    pub fn filter_results(
        &self,
        repository: &RepositoryName,
    ) -> Result<BTreeMap<FilterQuery, FilterResults>, Error> {
        let repository = repository.clone();
        let read = self.call(move |connection| filters::read_all(connection, &repository))?;
        read.map_err(saying(CANT_READ))
    }

    /// The searches of `repository` that are due for one whole search (#1264).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped, or the read fails or stored data is malformed.
    pub fn filter_rebuilds(
        &self,
        repository: &RepositoryName,
    ) -> Result<BTreeSet<FilterQuery>, Error> {
        let repository = repository.clone();
        let read = self.call(move |connection| filters::rebuilds(connection, &repository))?;
        read.map_err(saying(CANT_READ))
    }

    /// The facts behind the Workbench of `repository`, as this writer last saved them.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped, or the read fails or stored data is malformed.
    pub fn work_facts(&self, repository: &RepositoryName) -> Result<WorkFacts, Error> {
        let repository = repository.clone();
        let read = self.call(move |connection| read_work_facts(connection, &repository))?;
        read.map_err(saying(CANT_READ))
    }

    /// The last sync of `repository` that finished, if one has.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped, or the read fails or stored data is malformed.
    pub fn sync_state(&self, repository: &RepositoryName) -> Result<Option<SyncState>, Error> {
        let repository = repository.clone();
        let read = self.call(move |connection| sync_state::read(connection, &repository))?;
        read.map_err(saying(CANT_READ))
    }

    /// Saves where `repository`'s syncs stand: a refresh under way, or a first sync that finished. Neither
    /// has read ahead, so the reads the store owes stay owed for the next refresh (#900).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_sync_state(
        &self,
        repository: &RepositoryName,
        state: SyncState,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let saved = self.call(move |connection| {
            let transaction = connection.transaction()?;
            save_sync_state_in(&transaction, &repository, &state)?;
            transaction.commit()
        })?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Saves that a refresh of `repository` finished, as `save_sync_state` does, and in the same transaction
    /// forgets every read ahead the store owed: the refresh read each PR it owed, or found it out of Reach.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_finished_refresh(
        &self,
        repository: &RepositoryName,
        state: SyncState,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let saved = self.call(move |connection| {
            let transaction = connection.transaction()?;
            save_sync_state_in(&transaction, &repository, &state)?;
            sync_state::forget_read_ahead(&transaction, &repository)?;
            transaction.commit()
        })?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Keeps `open` as what GitHub last counted open in `repository` (#534), and gives whether it differs
    /// from what the store held. A count that matches writes nothing.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_open_items(
        &self,
        repository: &RepositoryName,
        open: OpenItems,
    ) -> Result<bool, Error> {
        let repository = repository.clone();
        let saved = self.call(move |connection| open_items::save(connection, &repository, open))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// The place this Repository's first sync got to, if one stopped partway.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped, or the read fails or stored data is malformed.
    pub fn first_sync_place(
        &self,
        repository: &RepositoryName,
    ) -> Result<Option<FirstSyncPlace>, Error> {
        let repository = repository.clone();
        let read = self.call(move |connection| sync_state::read_place(connection, &repository))?;
        read.map_err(saying(CANT_READ))
    }

    /// Keeps the place `repository`'s first sync got to.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_first_sync_place(
        &self,
        repository: &RepositoryName,
        place: FirstSyncPlace,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let saved =
            self.call(move |connection| sync_state::save_place(connection, &repository, &place))?;
        saved.map_err(saying(CANT_WRITE))
    }

    #[cfg(test)]
    pub(crate) fn forget_sync_state(&self, repository: &RepositoryName) -> Result<(), Error> {
        let repository = repository.clone();
        let forgot = self.call(move |connection| sync_state::forget(connection, &repository))?;
        forgot.map_err(saying(CANT_WRITE))
    }

    /// Says what stopped the search `query`, and leaves what it last found.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_filter_problem(
        &self,
        repository: &RepositoryName,
        query: &FilterQuery,
        problem: &str,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let query = query.clone();
        let problem = problem.to_owned();
        let save = move |connection: &mut Connection| {
            filters::save_problem(connection, &repository, &query, &problem)
        };
        let saved = self.call(save)?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Removes the results of each search of `repository` outside `keep`, which the user has edited away.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn keep_only_filters(
        &self,
        repository: &RepositoryName,
        keep: Vec<FilterQuery>,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let saved =
            self.call(move |connection| filters::keep_only(connection, &repository, &keep))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Stores `issues` of `repository` in one transaction (ADR 0010).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_issues(
        &self,
        repository: &RepositoryName,
        issues: Vec<IssueFacts>,
    ) -> Result<(), Error> {
        self.save_fetched_issues(repository, issues, Vec::new())
    }

    /// Stores `issues` and what GitHub says happened on them in one transaction, as
    /// `save_fetched_pull_requests` does.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_fetched_issues(
        &self,
        repository: &RepositoryName,
        issues: Vec<IssueFacts>,
        events: Vec<ItemActivity>,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let saved =
            self.call(move |connection| issues::save(connection, &repository, &issues, &events))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Stores the Issues and PRs a fill of the Inbox's placeholders fetched, in one transaction, as
    /// `save_fetched_issues` and `save_unstored_pull_request` do each alone (#466). A PR updated since the
    /// next refresh's poll starts may have opened since, as `save_unstored_pull_request` says.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_fetched_items(
        &self,
        repository: &RepositoryName,
        (issues, issue_events): (Vec<IssueFacts>, Vec<ItemActivity>),
        pull_requests: Vec<(PullRequestFacts, ItemActivity)>,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let saved = self.call(move |connection| {
            let transaction = connection.transaction()?;
            issues::save_in(&transaction, &repository, &issues, &issue_events)?;
            let synced = sync_state::read(&transaction, &repository)?;
            for (facts, activity) in pull_requests {
                let first = if synced
                    .as_ref()
                    .is_some_and(|state| facts.updated_at >= state.changes_since())
                {
                    FirstSave::MayHaveOpened
                } else {
                    FirstSave::Loaded
                };
                let saving = (std::slice::from_ref(&facts), first);
                pull_requests::save_in(&transaction, &repository, saving, &[activity])?;
            }
            transaction.commit()
        })?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Which of `numbers` the store doesn't hold as an Issue or a PR of `repository`, so a fill of the
    /// Inbox's placeholders asks GitHub only for those (#466).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped, or the read fails or stored data is malformed.
    pub fn numbers_lacking(
        &self,
        repository: &RepositoryName,
        numbers: &[u32],
    ) -> Result<Vec<u32>, Error> {
        let repository = repository.clone();
        let asked = Numbers::of(numbers.iter().copied());
        let held =
            self.call(move |connection| read_held_numbers(connection, &repository, &asked))?;
        let held = held.map_err(saying(CANT_READ))?;
        Ok((numbers.iter())
            .copied()
            .filter(|number| !held.contains(number))
            .collect())
    }

    /// Stores `issues` of `repository` and what GitHub says happened on them, and keeps each of `issueless`
    /// as a number that will never name an Issue, which `named_issues_lacking` leaves out from then on
    /// (#980). One transaction holds it all.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_issues_and_issueless(
        &self,
        repository: &RepositoryName,
        (issues, events): (Vec<IssueFacts>, Vec<ItemActivity>),
        issueless: Vec<u32>,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let save = move |connection: &mut Connection| {
            issues::save_with_issueless(connection, &repository, (&issues, &events), &issueless)
        };
        let saved = self.call(save)?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// The numbers the PRs of `repository` name as fixed under `conventions`, that Tsugiki holds as neither
    /// an Issue nor a PR, and that can still name an Issue (#980).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped, or the read fails or stored data is malformed.
    pub fn named_issues_lacking(
        &self,
        repository: &RepositoryName,
        conventions: Conventions,
    ) -> Result<BTreeSet<u32>, Error> {
        let repository = repository.clone();
        let read = move |connection: &mut Connection| {
            issues::named_and_lacking(connection, &repository, conventions)
        };
        let read = self.call(read)?;
        read.map_err(saying(CANT_READ))
    }

    /// The numbers of `viewer`'s open PRs whose CI failed after Tsugiki last asked which checks failed.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped, or the read fails or stored data is malformed.
    pub fn pull_requests_with_unread_checks(
        &self,
        repository: &RepositoryName,
        viewer: &Login,
    ) -> Result<Vec<u32>, Error> {
        let repository = repository.clone();
        let viewer = viewer.clone();
        let read =
            self.call(move |connection| failed_checks::unread(connection, &repository, &viewer))?;
        read.map_err(saying(CANT_READ))
    }

    /// Replaces what the store knows about each PR's failed checks.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_failed_checks(
        &self,
        repository: &RepositoryName,
        read: Vec<(u32, Vec<String>)>,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let saved =
            self.call(move |connection| failed_checks::save(connection, &repository, &read))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Replaces the detailed checks kept for PR `number` with `checks` (#1256).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_pull_request_checks(
        &self,
        repository: &RepositoryName,
        number: u32,
        checks: PrChecks,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let saved =
            self.call(move |connection| checks::save(connection, &repository, number, &checks))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Forgets the detailed checks kept for PR `number` when a read couldn't get them (#1256).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn forget_pull_request_checks(
        &self,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let saved = self.call(move |connection| checks::forget(connection, &repository, number))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Keeps a comment GitHub accepted on an Issue or PR, clears the matching Unsent text revision and
    /// Appends a confirmed comment, clears the matching Unsent text revision and Sending record (#394, #397),
    /// records any follow-up close from Comment and close, and advances Last seen to `seen_at` while clearing
    /// Marked unseen (#395) in one transaction.
    pub(crate) fn save_accepted_comment(
        &self,
        (repository, number): (&RepositoryName, u32),
        comment: IssueComment,
        (revision, seen_at, close): (Option<UnsentRevision>, OffsetDateTime, Option<CloseAction>),
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let save = move |connection: &mut Connection| {
            issue_content::save_accepted_comment(
                connection,
                (&repository, number),
                &comment,
                (revision, seen_at, close.as_ref()),
            )
        };
        self.call(save)?.map_err(saying(CANT_WRITE))
    }

    /// Keeps GitHub's accepted edit of a posted Conversation comment, clears the matching Posted edit
    /// Unsent revision and advances Last seen in one transaction (#1327).
    pub(crate) fn save_accepted_posted_edit(
        &self,
        (repository, number): (&RepositoryName, u32),
        comment: IssueComment,
        (place, revision, seen_at): (&UnsentPlace, UnsentRevision, OffsetDateTime),
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let place = place.clone();
        let save = move |connection: &mut Connection| {
            issue_content::save_accepted_posted_edit(
                connection,
                (&repository, number),
                &comment,
                (&place, revision, seen_at),
            )
        };
        let saved = self.call(save)?.map_err(saying(CANT_WRITE))?;
        if saved {
            Ok(())
        } else {
            Err(Error::new(
                ErrorKind::Conflict,
                "Tsugiki no longer holds this comment. Reopen the item to read it again.",
            ))
        }
    }

    /// Keeps GitHub's accepted edit of an item's title and description, clears the submitted title and
    /// body Unsent revisions and advances Last seen in one transaction (#1328). One `Change` then says
    /// the title changed everywhere it reads from.
    #[expect(
        clippy::too_many_arguments,
        reason = "one accepted edit, its two places with their revisions and the seen time: splitting it would scatter one save"
    )]
    pub(crate) fn save_accepted_item_edit(
        &self,
        (repository, number): (&RepositoryName, u32),
        edit: AcceptedItemEdit,
        (title_place, title_revision): (&UnsentPlace, UnsentRevision),
        (body_place, body_revision): (&UnsentPlace, UnsentRevision),
        seen_at: OffsetDateTime,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let title_place = title_place.clone();
        let body_place = body_place.clone();
        let save = move |connection: &mut Connection| {
            issue_content::save_accepted_item_edit(
                connection,
                (&repository, number),
                &edit,
                (
                    (&title_place, title_revision),
                    (&body_place, body_revision),
                    seen_at,
                ),
            )
        };
        let saved = self.call(save)?.map_err(saying(CANT_WRITE))?;
        if saved {
            Ok(())
        } else {
            Err(Error::new(
                ErrorKind::Conflict,
                "Tsugiki no longer holds this item. Reopen it to read it again.",
            ))
        }
    }

    /// Keeps a closed or read-back Issue or PR, updates any persisted Comment and close row as `close_row`
    /// says (#397), and when `seen_at` is given advances Last seen and clears Marked unseen on that item in
    /// one transaction (#395).
    pub(crate) fn save_close_result(
        &self,
        repository: &RepositoryName,
        item: ClosedItem,
        (seen_at, close_row): (Option<OffsetDateTime>, CloseRowUpdate),
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let save = move |connection: &mut Connection| {
            save_close_result_in(connection, &repository, &item, (seen_at, &close_row))
        };
        self.call(save)?.map_err(saying(CANT_WRITE))
    }

    /// Keeps GitHub's accepted review thread write, clears the matching Unsent text revision and advances
    /// Last seen to `seen_at` while clearing Marked unseen, in one transaction (#400). Says what it did to
    /// the head in the PR's facts and to the commit the user's latest Review covered.
    pub(crate) fn save_accepted_review_write(
        &self,
        (repository, number): (&RepositoryName, u32),
        accepted: AcceptedReviewWrite,
        (place, revision, seen_at): (&UnsentPlace, UnsentRevision, OffsetDateTime),
    ) -> Result<ConversationSaved, Error> {
        let repository = repository.clone();
        let place = place.clone();
        let save = move |connection: &mut Connection| {
            pull_request_content::save_accepted_review(
                connection,
                (&repository, number),
                &accepted,
                (&place, revision, seen_at),
            )
        };
        let saved = self.call(save)?;
        match saved.map_err(saying(CANT_WRITE))? {
            pull_request_content::ReviewWriteSaved::Saved(saved) => Ok(saved),
            pull_request_content::ReviewWriteSaved::NoContent => Err(Error::new(
                ErrorKind::Conflict,
                "Tsugiki no longer holds this PR's Conversation. Open the PR again to read it.",
            )),
            pull_request_content::ReviewWriteSaved::NoThread => Err(Error::new(
                ErrorKind::Conflict,
                "Tsugiki no longer holds this review thread. Reopen the PR to read it again.",
            )),
            pull_request_content::ReviewWriteSaved::NoDraft => Err(Error::new(
                ErrorKind::Conflict,
                "Tsugiki no longer holds this draft comment. Reopen the PR to read it again.",
            )),
            pull_request_content::ReviewWriteSaved::StaleFacts => Err(Error::new(
                ErrorKind::Conflict,
                "Tsugiki has a newer read of this PR than its Comment now answer. Open the PR again, \
                 and send once it has settled.",
            )),
        }
    }

    /// Keeps a confirmed Submit of the user's Pending review on PR `number`: its facts as GitHub's
    /// answer gave them, the pending threads now submitted, the cleared Submit summary revision and
    /// Sending record, and Last seen advanced to `seen_at` while clearing Marked unseen, in one
    /// transaction (#402). Says what it did to the head in the PR's facts and to the commit the user's
    /// latest Review covered, as a Conversation save does.
    pub(crate) fn save_submitted_review(
        &self,
        (repository, number): (&RepositoryName, u32),
        submitted: SubmittedReview,
        (place, revision, seen_at): (&UnsentPlace, Option<UnsentRevision>, OffsetDateTime),
    ) -> Result<ConversationSaved, Error> {
        let repository = repository.clone();
        let place = place.clone();
        let save = move |connection: &mut Connection| {
            let item = (&repository, number);
            let saved = (&place, revision, seen_at);
            pull_request_content::save_submitted(connection, item, &submitted, saved)
        };
        let saved = self.call(save)?;
        match saved.map_err(saying(CANT_WRITE))? {
            pull_request_content::SubmittedSaved::Saved(saved) => Ok(saved),
            pull_request_content::SubmittedSaved::NoContent => {
                Err(Error::new(ErrorKind::Conflict, NO_CONVERSATION))
            }
            pull_request_content::SubmittedSaved::StaleFacts => Err(Error::new(
                ErrorKind::Conflict,
                "Tsugiki has a newer read of this PR than its Submit's answer. Open the PR again, \
                 and submit once it has settled.",
            )),
        }
    }

    pub(crate) fn save_deleted_draft(
        &self,
        item: (&RepositoryName, u32),
        (draft, ended_review): (DraftId, Option<NodeId>),
        seen_at: OffsetDateTime,
    ) -> Result<(), Error> {
        let (repository, number) = (item.0.clone(), item.1);
        let save = move |connection: &mut Connection| {
            pull_request_content::save_deleted_draft(
                connection,
                (&repository, number),
                (draft, ended_review.as_ref()),
                seen_at,
            )
        };
        self.call(save)?.map_err(saying(CANT_WRITE))
    }

    /// Keeps a confirmed discard of Pending review `review` on PR `number` (#416): when the cached
    /// Conversation still holds that review, its drafts leave the Store and its kept ID clears, in one
    /// transaction. A replacement Pending review stays open. Advances Last seen to `seen_at` while clearing
    /// Marked unseen.
    pub(crate) fn save_discarded_review(
        &self,
        (repository, number): (&RepositoryName, u32),
        review: &NodeId,
        seen_at: OffsetDateTime,
    ) -> Result<(), Error> {
        let (repository, review) = (repository.clone(), review.clone());
        let save = move |connection: &mut Connection| {
            pull_request_content::save_discarded(
                connection,
                (&repository, number),
                &review,
                seen_at,
            )
        };
        let saved = self.call(save)?;
        if saved.map_err(saying(CANT_WRITE))? {
            Ok(())
        } else {
            Err(Error::new(ErrorKind::Conflict, NO_CONVERSATION))
        }
    }

    /// Keeps GitHub's state of review thread `state.id` of PR `number`, and advances Last seen to `seen_at`
    /// while clearing Marked unseen, in one transaction (#379, #399).
    pub(crate) fn save_thread_resolution(
        &self,
        (repository, number): (&RepositoryName, u32),
        state: &ThreadState,
        seen_at: OffsetDateTime,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let state = state.clone();
        let save = move |connection: &mut Connection| {
            pull_request_content::update_thread(connection, (&repository, number), &state, seen_at)
        };
        let saved = self.call(save)?;
        match saved.map_err(saying(CANT_WRITE)) {
            Ok(true) => Ok(()),
            Ok(false) => Err(Error::new(
                ErrorKind::Conflict,
                "Tsugiki no longer holds this review thread. Reopen the PR to read it again.",
            )),
            Err(problem) => Err(problem),
        }
    }

    /// Keeps `review` as PR `number`'s Pending review ID until its next read replaces it (#409). The answer
    /// a start-review write gave is the only source, so a failure here leaves the review to be found again.
    pub(crate) fn save_pending_review_id(
        &self,
        (repository, number): (&RepositoryName, u32),
        review: &NodeId,
    ) -> Result<(), Error> {
        let (repository, review) = (repository.clone(), review.clone());
        let save = move |connection: &mut Connection| {
            issue_content::save_pending_review_id(connection, &repository, number, Some(&review))
        };
        let saved = self.call(save)?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Forgets PR `number`'s cached Pending review ID when it is still `review`, as a newer read may have
    /// saved another (#409). Gives whether the ID was cleared.
    pub(crate) fn clear_pending_review_id(
        &self,
        (repository, number): (&RepositoryName, u32),
        review: &NodeId,
    ) -> Result<bool, Error> {
        let (repository, review) = (repository.clone(), review.clone());
        let clear = move |connection: &mut Connection| {
            issue_content::clear_pending_review_id(connection, &repository, number, &review)
        };
        let cleared = self.call(clear)?;
        cleared.map_err(saying(CANT_WRITE))
    }

    /// Records that a review start on PR `number` had an unknown outcome (#409).
    pub(crate) fn mark_pending_review_start_unknown(
        &self,
        (repository, number): (&RepositoryName, u32),
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let mark = move |connection: &mut Connection| {
            issue_content::mark_pending_review_start_unknown(connection, &repository, number)
        };
        let marked = self.call(mark)?;
        marked.map_err(saying(CANT_WRITE))
    }

    /// Forgets PR `number`'s unresolved review start once a check found no Pending review or the start was
    /// known not to have happened (#409).
    pub(crate) fn clear_pending_review_start_unknown(
        &self,
        (repository, number): (&RepositoryName, u32),
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let clear = move |connection: &mut Connection| {
            issue_content::clear_pending_review_start_unknown(connection, &repository, number)
        };
        let cleared = self.call(clear)?;
        cleared.map_err(saying(CANT_WRITE))
    }

    /// Keeps GitHub's Viewed mark `state` for file `path` of PR `number` at `head`, without moving Last seen
    /// (#583). Gives a conflict when the store no longer keeps the snapshot of `head`.
    pub(crate) fn save_file_viewed(
        &self,
        (repository, number): (&RepositoryName, u32),
        (head, path, state): (&CommitSha, &str, Viewed),
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let head = head.clone();
        let path = path.to_owned();
        let save = move |connection: &mut Connection| {
            pull_request_content::update_viewed(
                connection,
                (&repository, number),
                (&head, &path, state),
            )
        };
        let saved = self.call(save)?;
        match saved.map_err(saying(CANT_WRITE)) {
            Ok(true) => Ok(()),
            Ok(false) => Err(Error::new(
                ErrorKind::Conflict,
                "Tsugiki no longer holds this file's Viewed state at this head. Open the PR again to read it.",
            )),
            Err(problem) => Err(problem),
        }
    }

    /// Saves or clears a composer's Unsent text at `revision`, only from the `based_on` revision it
    /// last acknowledged (#394, #1400).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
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
        let save = move |connection: &mut Connection| {
            unsent::save(connection, &key, body.as_deref(), revision, based_on)
        };
        let saved = self.call(save)?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Commits a comment Sending or read-back record (#394, #397).
    pub(crate) fn save_pending_comment_check(
        &self,
        check: &PendingCommentCheck,
    ) -> Result<(), Error> {
        let check = check.clone();
        let saved = self.call(move |connection| unsent::save_pending_check(connection, &check))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Clears a Sending record after a known refusal while keeping the Unsent text (#397).
    pub(crate) fn clear_sending_comment(
        &self,
        key: UnsentKey,
        revision: UnsentRevision,
    ) -> Result<(), Error> {
        let cleared =
            self.call(move |connection| unsent::clear_sending(connection, &key, revision))?;
        cleared.map_err(saying(CANT_WRITE))
    }

    /// Persisted Sending and pending comment read-back records, oldest first (#394, #397).
    pub(crate) fn pending_comment_checks(&self) -> Result<Vec<PendingCommentCheck>, Error> {
        let read = self.call(|connection| unsent::pending_checks(connection))?;
        read.map_err(saying(CANT_READ))
    }

    /// Completes a pending item edit check that found no matching title and body on GitHub: deletes the
    /// check and marks both submitted revisions not sent, keeping their text (#1328).
    #[expect(
        clippy::too_many_arguments,
        reason = "both places of one edit with their revisions: splitting it would scatter one settlement"
    )]
    pub(crate) fn finish_unmatched_item_edit(
        &self,
        repository: &RepositoryName,
        title_place: &UnsentPlace,
        title_revision: UnsentRevision,
        body_place: &UnsentPlace,
        body_revision: UnsentRevision,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let title_place = title_place.clone();
        let body_place = body_place.clone();
        let finish = move |connection: &mut Connection| {
            unsent::finish_unmatched_item_edit(
                connection,
                &repository,
                &title_place,
                title_revision,
                &body_place,
                body_revision,
            )
        };
        let saved = self.call(finish)?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Completes a pending comment check that found no matching comment on GitHub (#394).
    pub(crate) fn finish_unmatched_comment_check(
        &self,
        key: UnsentKey,
        revision: UnsentRevision,
    ) -> Result<(), Error> {
        let saved = self
            .call(move |connection| unsent::finish_unmatched_check(connection, &key, revision))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Persists the follow-up close state of Comment and close (#397).
    pub(crate) fn save_pending_comment_close(
        &self,
        close: &PendingCommentClose,
    ) -> Result<(), Error> {
        let close = close.clone();
        let saved = self.call(move |connection| unsent::save_comment_close(connection, &close))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Reads the persisted follow-up close row for `number` in `repository`, if any (#397).
    pub(crate) fn pending_comment_close(
        &self,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<Option<PendingCommentClose>, Error> {
        let repository = repository.clone();
        let read = move |connection: &mut Connection| {
            unsent::pending_comment_close(connection, &repository, number)
        };
        self.call(read)?.map_err(saying(CANT_READ))
    }

    /// Persisted unfinished follow-up closes (`ready` or `checking`), oldest first (#397).
    pub(crate) fn pending_comment_closes(&self) -> Result<Vec<PendingCommentClose>, Error> {
        let read = self.call(|connection| unsent::pending_comment_closes(connection))?;
        read.map_err(saying(CANT_READ))
    }

    /// Replaces what's kept of what Issue `number` says.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_issue_content(
        &self,
        repository: &RepositoryName,
        number: u32,
        content: IssueContent,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let saved = self.call(move |connection| {
            issue_content::save(connection, &repository, number, &content)
        })?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Keeps what PR `number` says, its Reviews included, in place of what was kept before. `read` pairs the
    /// content with GitHub's `updatedAt` for the PR at the read. A refresh no longer owes a read of it. The
    /// PR's facts keep the head the content names when that `updatedAt` is later than at the read whose head
    /// they keep.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_pull_request_content(
        &self,
        repository: &RepositoryName,
        number: u32,
        read: (PullRequestContent, OffsetDateTime),
    ) -> Result<(), Error> {
        let merge = MergeObservation {
            head: read.0.head.clone(),
            ..MergeObservation::default()
        };
        let saved = self.save_pull_request_read(repository, number, (read.0, read.1, merge));
        saved.map(|_kept| ())
    }

    /// Keeps what PR `number` says as `save_pull_request_content` does, and says what that did to the head
    /// in the PR's facts and to the commit the user's latest Review covered.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_read_of_pull_request(
        &self,
        repository: &RepositoryName,
        number: u32,
        (content, updated_at): (PullRequestContent, OffsetDateTime),
    ) -> Result<ConversationSaved, Error> {
        let merge = MergeObservation {
            head: content.head.clone(),
            ..MergeObservation::default()
        };
        self.save_pull_request_read(repository, number, (content, updated_at, merge))
    }

    /// Keeps what PR `number` says together with its `(head, base)` and `mergeable` observation (#1213).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_pull_request_read(
        &self,
        repository: &RepositoryName,
        number: u32,
        (content, updated_at, merge): (PullRequestContent, OffsetDateTime, MergeObservation),
    ) -> Result<ConversationSaved, Error> {
        let repository = repository.clone();
        let saved = self.call(move |connection| {
            pull_request_content::save(
                connection,
                &repository,
                number,
                (&content, updated_at, &merge),
            )
        })?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Replaces PR `number`'s Viewed snapshot with `snapshot` in one transaction (#582).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_pull_request_viewed(
        &self,
        repository: &RepositoryName,
        number: u32,
        snapshot: ViewedSnapshot,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let save = move |connection: &mut Connection| {
            pull_request_content::save_viewed(connection, &repository, number, &snapshot)
        };
        let saved = self.call(save)?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// The commit each of the user's Reviews in `repository` covered, for its mirror to keep. None before
    /// Tsugiki knows who the user is.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped, or the read fails or stored data is malformed.
    pub fn reviewed_commits(
        &self,
        repository: &RepositoryName,
    ) -> Result<Vec<ReviewedCommit>, Error> {
        let repository = repository.clone();
        let reviewed = move |connection: &mut Connection| {
            pull_request_content::reviewed_commits(connection, &repository)
        };
        let read = self.call(reviewed)?;
        read.map_err(saying(CANT_READ))
    }

    /// Keeps the per-file patch-ids of each commit in `patches`, which the Stale review check compares.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_patch_ids(
        &self,
        repository: &RepositoryName,
        patches: Vec<CommitPatches>,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let saved =
            self.call(move |connection| patch_ids::save(connection, &repository, &patches))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Keeps `unchecked` as the commits of `repository` whose patch-ids the Mirror worker can't read now, in
    /// place of those kept before.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_unchecked(
        &self,
        repository: &RepositoryName,
        unchecked: Vec<UncheckedCommit>,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let saved = self.call(move |connection| {
            patch_ids::save_unchecked(connection, &repository, &unchecked)
        })?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Forgets why the Mirror worker couldn't read patch-ids in a run that ended, as a new run starts.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn forget_unchecked(&self) -> Result<(), Error> {
        let forgot = self.call(|connection| patch_ids::forget_unchecked(connection))?;
        forgot.map_err(saying(CANT_WRITE))
    }

    /// The Repositories whose kept links rules other than `LinkRule::SET` worked out, which the session
    /// refills, or nothing while the set worked them out (#950).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped, or the read fails or stored data is malformed.
    pub fn stale_links(&self) -> Result<Option<Vec<RepositoryName>>, Error> {
        let found = self.call(|connection| pr_links::stale(connection))?;
        found.map_err(saying(CANT_READ))
    }

    /// Works out the links of the first `most` PRs of `repository` from number `from` up again, under
    /// `LinkRule::SET`, in place of those kept. Answers with the number the next batch starts from, or
    /// nothing once the Repository has no PR left. A batch that fails keeps the links it would replace.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn refill_links(
        &self,
        repository: &RepositoryName,
        from: u32,
        most: std::num::NonZeroU32,
    ) -> Result<Option<u32>, Error> {
        let repository = repository.clone();
        let refilled =
            self.call(move |connection| pr_links::refill(connection, &repository, from, most))?;
        refilled.map_err(saying(CANT_WRITE))
    }

    /// Saves the names of `LinkRule::SET` as the rules that worked out the kept links, once the session has
    /// refilled those of each Repository `stale_links` named. The links of a Repository whose stored name no
    /// longer parses go with it.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn keep_link_rules(&self) -> Result<(), Error> {
        let kept = self.call(pr_links::refilled)?;
        kept.map_err(saying(CANT_WRITE))
    }

    /// Keeps each of `checks` as its PR's last check, whose verdict stands while a newer check waits.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_last_checks(
        &self,
        repository: &RepositoryName,
        checks: Vec<(u32, LastCheck)>,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let saved = self.call(move |connection| {
            patch_ids::save_last_checks(connection, &repository, &checks)
        })?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Keeps `findings` of when checks first found Reviews stale, each found one dated `now`.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn save_findings(
        &self,
        repository: &RepositoryName,
        findings: Findings,
        now: OffsetDateTime,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let saved = self.call(move |connection| {
            patch_ids::save_findings(connection, &repository, &findings, now)
        })?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Mark Seen on `seeing`'s items: clears their Marked unseen, moves their Last seen on to its `up_to`, if
    /// it's given, and acknowledges its findings, the Stale reviews the window drew on them (#908).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn mark_seen(&self, repository: &RepositoryName, seeing: Seeing) -> Result<(), Error> {
        let repository = repository.clone();
        let now = OffsetDateTime::now_utc();
        let saved = self
            .call(move |connection| activity::mark_seen(connection, &repository, &seeing, now))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Flags `flagging`'s Issue or PR Marked unseen from `at`, and unarchives what it names.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn mark_unseen(
        &self,
        repository: &RepositoryName,
        flagging: Flagging,
        at: OffsetDateTime,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let saved = self
            .call(move |connection| activity::mark_unseen(connection, &repository, flagging, at))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Archive on `archiving`'s item: Mark Seen on its numbers, and the item kept as archived from their
    /// `up_to`, or from `now` without one, as `activity::archive` says.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn archive(
        &self,
        repository: &RepositoryName,
        archiving: Archiving,
        now: OffsetDateTime,
    ) -> Result<(), Error> {
        self.archive_with_undo(repository, archiving, now).map(drop)
    }

    /// Archive on `archiving`'s item, returning the local state captured in the same transaction for Undo
    /// (#1071).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn archive_with_undo(
        &self,
        repository: &RepositoryName,
        archiving: Archiving,
        now: OffsetDateTime,
    ) -> Result<HideUndo, Error> {
        let repository = repository.clone();
        let saved = self
            .call(move |connection| activity::archive(connection, &repository, &archiving, now))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// The Issues and PRs of `repository` a save found closed that the store held open, whose closing the
    /// sync hasn't judged yet (#820), but for a Pinned issue's, which waits for its unpin (#488).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped, or the read fails or stored data is malformed.
    pub fn closings(&self, repository: &RepositoryName) -> Result<BTreeSet<u32>, Error> {
        let repository = repository.clone();
        let read = self.call(move |connection| activity::closings(connection, &repository))?;
        read.map_err(saying(CANT_READ))
    }

    /// Archives the items whose closing `judged` says archives them, put away `now`, and forgets the
    /// closings it judged, as `activity::archive_closed` says.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn archive_closed(
        &self,
        repository: &RepositoryName,
        judged: Judged,
        now: OffsetDateTime,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let archive = move |connection: &mut Connection| {
            activity::archive_closed(connection, &repository, &judged, now)
        };
        let saved = self.call(archive)?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// The PRs of `repository` a save stored for the first time that name an Archived Issue, whose opening
    /// the sync hasn't judged yet (#823).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped, or the read fails or stored data is malformed.
    pub fn openings(&self, repository: &RepositoryName) -> Result<BTreeSet<u32>, Error> {
        let repository = repository.clone();
        let read = self.call(move |connection| activity::openings(connection, &repository))?;
        read.map_err(saying(CANT_READ))
    }

    /// Brings back to the Inbox the Issues a PR opened on, as `opened` judges them, and forgets the openings
    /// it judged, as `activity::bring_back` says.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn bring_back(&self, repository: &RepositoryName, opened: Opened) -> Result<(), Error> {
        let repository = repository.clone();
        let bring = move |connection: &mut Connection| {
            activity::bring_back(connection, &repository, &opened)
        };
        let saved = self.call(bring)?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Unarchives the item `key` names.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn unarchive(&self, repository: &RepositoryName, key: ItemKey) -> Result<(), Error> {
        let repository = repository.clone();
        let now = OffsetDateTime::now_utc();
        let saved =
            self.call(move |connection| activity::unarchive(connection, &repository, key, now))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Mute on `muting`'s item: Mark Seen on its numbers, and the item kept as muted, as `activity::mute`
    /// says.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn mute(
        &self,
        repository: &RepositoryName,
        muting: Muting,
        now: OffsetDateTime,
    ) -> Result<(), Error> {
        self.mute_with_undo(repository, muting, now).map(drop)
    }

    /// Mute on `muting`'s item, returning the local state captured in the same transaction for Undo (#1071).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn mute_with_undo(
        &self,
        repository: &RepositoryName,
        muting: Muting,
        now: OffsetDateTime,
    ) -> Result<HideUndo, Error> {
        let repository = repository.clone();
        let saved =
            self.call(move |connection| activity::mute(connection, &repository, &muting, now))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Verifies and restores a captured Archive or Mute in one transaction (#1071).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails. A conflict with later
    /// changes is the inner `Err`.
    pub fn undo_hide(&self, undo: HideUndo) -> Result<Result<(), UndoConflict>, Error> {
        let now = OffsetDateTime::now_utc();
        let restored = self.call(move |connection| activity::undo_hide(connection, &undo, now))?;
        restored.map_err(saying(CANT_WRITE))
    }

    /// Unmutes the item `key` names.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn unmute(&self, repository: &RepositoryName, key: ItemKey) -> Result<(), Error> {
        let repository = repository.clone();
        let now = OffsetDateTime::now_utc();
        let saved =
            self.call(move |connection| activity::unmute(connection, &repository, key, now))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Mute author on `muting`'s author: Mark Seen on the items it names, and the author kept as muted, as
    /// `activity::mute_author` says.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn mute_author(
        &self,
        repository: &RepositoryName,
        muting: AuthorMuting,
        now: OffsetDateTime,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let saved = self
            .call(move |connection| activity::mute_author(connection, &repository, &muting, now))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Unmutes `author`.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn unmute_author(&self, repository: &RepositoryName, author: &Login) -> Result<(), Error> {
        let (repository, author) = (repository.clone(), author.clone());
        let now = OffsetDateTime::now_utc();
        let job = move |connection: &mut Connection| {
            activity::unmute_author(connection, &repository, &author, now)
        };
        let saved = self.call(job)?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Pins Issue `number` (#488), as `activity::pin` says.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn pin(&self, repository: &RepositoryName, number: u32) -> Result<(), Error> {
        let repository = repository.clone();
        let now = OffsetDateTime::now_utc();
        let saved =
            self.call(move |connection| activity::pin(connection, &repository, number, now))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Unpins Issue `number` (#488), and archives it, put away `now`, where its pin held back its closing,
    /// as `activity::unpin` says.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn unpin(
        &self,
        repository: &RepositoryName,
        number: u32,
        now: OffsetDateTime,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let unpin = move |connection: &mut Connection| {
            activity::unpin(connection, &repository, number, now)
        };
        let saved = self.call(unpin)?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Drops the pins of `numbers`, which a fetch found name no Issue of `repository` (#488).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn drop_pins(&self, repository: &RepositoryName, numbers: Vec<u32>) -> Result<(), Error> {
        let repository = repository.clone();
        let saved =
            self.call(move |connection| activity::drop_pins(connection, &repository, &numbers))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// The Pinned issues of `repository` (#488), each with whether a sync has read its tree since the pin.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped, or the read fails or stored data is malformed.
    pub fn pins(&self, repository: &RepositoryName) -> Result<BTreeMap<u32, PinTree>, Error> {
        let repository = repository.clone();
        let read = self.call(move |connection| activity::pins(connection, &repository))?;
        read.map_err(saying(CANT_READ))
    }

    /// Keeps that a sync read the trees of the Issues `read` pins (#488), as `activity::read_pin_trees`
    /// says.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn read_pin_trees(
        &self,
        repository: &RepositoryName,
        read: BTreeMap<u32, PinId>,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let saved =
            self.call(move |connection| activity::read_pin_trees(connection, &repository, &read))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Forgets the Read-only marks of each token of another kind than `kind`, which Tsugiki knows before
    /// GitHub first answers, and gives the Repositories they were on (#398).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn forget_read_only_of_other_kinds(
        &self,
        kind: TokenKind,
    ) -> Result<Vec<RepositoryName>, Error> {
        let saved = self.call(move |connection| read_only::forget_other_kinds(connection, kind))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Forgets the Read-only marks of each token but `token`, and gives the Repositories they were on
    /// (#398).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn forget_read_only_of_other_tokens(
        &self,
        token: TokenSeen,
    ) -> Result<Vec<RepositoryName>, Error> {
        let saved =
            self.call(move |connection| read_only::forget_other_tokens(connection, token))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Marks `repository` Read-only, as `token` can't write to it, and gives whether it wasn't before
    /// (#398).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn mark_read_only(
        &self,
        token: TokenSeen,
        repository: &RepositoryName,
    ) -> Result<bool, Error> {
        let repository = repository.clone();
        let saved = self.call(move |connection| read_only::mark(connection, token, &repository))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Forgets the Read-only marks of each Repository not in `listed`, and gives the Repositories they
    /// were on (#398).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn forget_read_only_of_unlisted(
        &self,
        listed: Vec<RepositoryName>,
    ) -> Result<Vec<RepositoryName>, Error> {
        let saved = self.call(move |connection| read_only::forget_unlisted(connection, &listed))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Clears `repository`'s Read-only mark, and gives whether it had one (#398).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn clear_read_only(&self, repository: &RepositoryName) -> Result<bool, Error> {
        let repository = repository.clone();
        let saved = self.call(move |connection| read_only::clear(connection, &repository))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Turns `repository`'s "Show muted" to `show` (#825).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn switch_show_muted(
        &self,
        repository: &RepositoryName,
        show: ShowMuted,
    ) -> Result<(), Error> {
        let repository = repository.clone();
        let saved = self
            .call(move |connection| activity::switch_show_muted(connection, &repository, show))?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// The events kept for item `number`, oldest first.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped, or the read fails or stored data is malformed.
    #[cfg(test)]
    pub fn activity(
        &self,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<Vec<crate::facts::activity::Activity>, Error> {
        let repository = repository.clone();
        let read = self.call(move |connection| activity::read(connection, &repository, number))?;
        read.map_err(saying(CANT_READ))
    }

    /// A page of `repository`'s Action history, newest first (#1172).
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped, or the read fails or stored data is malformed.
    #[cfg(test)]
    pub fn action_history(
        &self,
        repository: &RepositoryName,
        page: ActionHistoryPage,
    ) -> Result<ActionHistory, Error> {
        let repository = repository.clone();
        let read =
            self.call(move |connection| action_history::read(connection, &repository, page))?;
        read.map_err(saying(CANT_READ))
    }

    /// Finishes what was asked for and closes the file.
    pub fn close(self) {
        drop(self.jobs);
        #[expect(
            clippy::let_underscore_must_use,
            reason = "a thread that panicked has closed the file too, and `call` has already said so"
        )]
        let _ = self.thread.join();
    }

    /// Runs `work` on the thread that owns the connection, and waits for its answer.
    fn call<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Connection) -> T + Send + 'static,
    ) -> Result<T, Error> {
        ask(&self.jobs, work)
    }

    /// This store, except that call number `lost`, if any, goes missing as if its thread had stopped. The
    /// other calls reach the database in order, so a step can save one thing and fail on the next. The
    /// receiver hears of each call.
    #[cfg(test)]
    pub(crate) fn failing_at_call(
        &self,
        lost: Option<usize>,
    ) -> (Self, std::sync::mpsc::Receiver<usize>) {
        let (jobs, calls) = std::sync::mpsc::channel::<Job>();
        let (seen, heard) = std::sync::mpsc::channel();
        let database = Arc::clone(&self.jobs);
        let thread = std::thread::spawn(move || {
            for (call, job) in calls.iter().enumerate() {
                seen.send(call).expect("the test holds the receiver");
                if lost != Some(call) {
                    #[expect(
                        clippy::let_underscore_must_use,
                        reason = "a store thread that has gone drops the job, and its caller hears it failed"
                    )]
                    let _ = database.send(job);
                }
            }
        });
        (
            Self {
                jobs: Arc::new(jobs),
                thread,
            },
            heard,
        )
    }

    /// A store whose thread has gone, as it would be after a panic there.
    #[cfg(test)]
    pub(crate) fn stopped() -> Self {
        let (jobs, _) = std::sync::mpsc::channel();
        Self {
            jobs: Arc::new(jobs),
            thread: std::thread::spawn(|| {}),
        }
    }
}

/// An Issue or a PR as quick open reads it and lists it. Quick open hands it to the window as it is, so a
/// field added here reaches the window unless it is skipped, as `updated_at` is; a test of quick open pins
/// what the window gets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct TitledItem {
    pub number: u32,
    pub title: String,
    /// What quick open orders by, which the window doesn't show.
    #[serde(skip)]
    #[specta(skip)]
    pub updated_at: OffsetDateTime,
    #[serde(flatten)]
    pub kind: TitledKind,
}

/// Whether a `TitledItem` is an Issue or a PR, with its state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TitledKind {
    Issue {
        /// Nothing for an Issue stored before Tsugiki kept states, until GitHub sends it again.
        state: Option<IssueState>,
    },
    PullRequest {
        state: PrState,
        is_draft: bool,
    },
}

/// Saves PR `facts` the user fetched, as `Store::save_unstored_pull_request` says.
fn save_unstored_in(
    connection: &mut Connection,
    repository: &RepositoryName,
    (facts, activity): (PullRequestFacts, ItemActivity),
) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    let synced = sync_state::read(&transaction, repository)?;
    let first = if synced.is_some_and(|state| facts.updated_at >= state.changes_since()) {
        FirstSave::MayHaveOpened
    } else {
        FirstSave::Loaded
    };
    let saving = (std::slice::from_ref(&facts), first);
    pull_requests::save_in(&transaction, repository, saving, &[activity])?;
    transaction.commit()
}

fn read_last_login(connection: &Connection) -> rusqlite::Result<Option<Login>> {
    connection
        .query_row("SELECT login FROM viewer WHERE id = 1", [], |row| {
            row.get("login")
        })
        .optional()
}

fn write_last_login(connection: &Connection, login: &Login) -> rusqlite::Result<()> {
    connection
        .execute(
            "INSERT INTO viewer (id, login) VALUES (1, :login)
             ON CONFLICT (id) DO UPDATE SET login = excluded.login
             WHERE login <> excluded.login",
            named_params! { ":login": login },
        )
        .map(drop)
}

/// Which of `numbers` `repository` holds as an Issue or a PR, for `Store::numbers_lacking` (#466).
fn read_held_numbers(
    connection: &mut Connection,
    repository: &RepositoryName,
    numbers: &Numbers,
) -> rusqlite::Result<BTreeSet<u32>> {
    let sql = "SELECT number FROM issues
               WHERE repository = :repository
                 AND number IN (SELECT value FROM json_each(:numbers))
               UNION
               SELECT number FROM pull_requests
               WHERE repository = :repository
                 AND number IN (SELECT value FROM json_each(:numbers))";
    let mut statement = connection.prepare(sql)?;
    let asked = named_params! { ":repository": repository, ":numbers": numbers };
    statement
        .query_map(asked, |row| row.get("number"))?
        .collect::<rusqlite::Result<_>>()
}

// Add each read a screen waits on to `view_statements` in the tests, which check its plans (ADR 0017).
fn read_work_facts(
    connection: &mut Connection,
    repository: &RepositoryName,
) -> rusqlite::Result<WorkFacts> {
    work_facts_in(&connection.transaction()?, repository)
}

fn work_facts_in(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
) -> rusqlite::Result<WorkFacts> {
    let viewer = read_last_login(transaction)?;
    let pull_requests = pull_requests::read_all(transaction, repository)?;
    Ok(WorkFacts {
        activity: activity::read_facts(transaction, repository, viewer.as_ref())?,
        reviews: patch_ids::read_facts(transaction, repository, &pull_requests)?,
        viewer,
        pull_requests,
        issues: issues::read_all(transaction, repository)?,
        filters: filters::read_all(transaction, repository)?,
    })
}

/// The Issues and the PRs that quick open searches, from one transaction (ADR 0018).
fn read_titled(
    connection: &mut Connection,
    repository: &RepositoryName,
) -> rusqlite::Result<Vec<TitledItem>> {
    let transaction = connection.transaction()?;
    let mut titled = issues::read_titled(&transaction, repository)?;
    titled.extend(pull_requests::read_titled(&transaction, repository)?);
    Ok(titled)
}

/// When the Repository's last sync finished and its open items, from one transaction.
fn read_repository_sync(
    connection: &mut Connection,
    repository: &RepositoryName,
) -> rusqlite::Result<RepositorySync> {
    let transaction = connection.transaction()?;
    let synced = sync_state::read(&transaction, repository)?;
    let open = open_items::read(&transaction, repository)?;
    Ok(RepositorySync {
        last_sync: synced.map(|state| state.finished_at),
        open,
    })
}

/// One Repository's facts as one read transaction sees them, for a view that works out what to read next
/// from what it has read, as the Inbox does (ADR 0018). Each read takes only the rows it names, so its cost
/// follows what it asks for and not what the store holds. `StoreReader::read_snapshot` hands one out.
pub struct Snapshot<'a> {
    transaction: Transaction<'a>,
    repository: RepositoryName,
}

impl Snapshot<'_> {
    /// The user signed in when Tsugiki last reached GitHub, if it ever has.
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn viewer(&self) -> Result<Option<Login>, Error> {
        read_last_login(&self.transaction).map_err(saying(CANT_READ))
    }

    /// Every Issue and PR of the Repository, as a search of the Inbox reads the whole cache (#464).
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn work_facts(&self) -> Result<WorkFacts, Error> {
        work_facts_in(&self.transaction, &self.repository).map_err(saying(CANT_READ))
    }

    /// The Issues a PR that opened on them brought back to the Inbox (#823), closed or not.
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn brought_back(&self) -> Result<BTreeSet<u32>, Error> {
        activity::brought_back(&self.transaction, &self.repository).map_err(saying(CANT_READ))
    }

    /// The Repository's answer to the Inbox search `query`, if GitHub has answered it (#465).
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn inbox_search(&self, query: &str) -> Result<Option<InboxSearch>, Error> {
        inbox_search::read(&self.transaction, &self.repository, query).map_err(saying(CANT_READ))
    }

    /// The Repository's "Show muted" (#825).
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn show_muted(&self) -> Result<ShowMuted, Error> {
        activity::show_muted(&self.transaction, &self.repository).map_err(saying(CANT_READ))
    }

    /// The links of each PR with these numbers that the store holds, under `conventions`, in number order.
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn pr_links(
        &self,
        numbers: &BTreeSet<u32>,
        conventions: Conventions,
    ) -> Result<Vec<PrLinks>, Error> {
        let numbers = Numbers::of(numbers.iter().copied());
        let (transaction, repository) = (&self.transaction, &self.repository);
        pr_links::read(transaction, repository, conventions, &numbers).map_err(saying(CANT_READ))
    }

    /// The PRs that fix one of `issues` under `conventions`.
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn prs_fixing(
        &self,
        issues: &BTreeSet<u32>,
        conventions: Conventions,
    ) -> Result<BTreeSet<u32>, Error> {
        let issues = Numbers::of(issues.iter().copied());
        let (transaction, repository) = (&self.transaction, &self.repository);
        pr_links::fixing(transaction, repository, conventions, &issues).map_err(saying(CANT_READ))
    }

    /// The PRs that name one of `origins` as their Origin PR under `conventions`, and some that name it
    /// below another their links put first.
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn prs_naming_origins(
        &self,
        origins: &BTreeSet<u32>,
        conventions: Conventions,
    ) -> Result<BTreeSet<u32>, Error> {
        let origins = Numbers::of(origins.iter().copied());
        let (transaction, repository) = (&self.transaction, &self.repository);
        let named = pr_links::naming_origins(transaction, repository, conventions, &origins);
        named.map_err(saying(CANT_READ))
    }

    /// Each PR whose last update `updates` takes, whatever its state, with that update, the latest first.
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn pull_requests_updated(
        &self,
        updates: Updates,
    ) -> Result<Vec<(u32, OffsetDateTime)>, Error> {
        pr_links::updated(&self.transaction, &self.repository, updates).map_err(saying(CANT_READ))
    }

    /// The PRs with these numbers that the store holds, the latest update first.
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn pull_requests_numbered(
        &self,
        numbers: &BTreeSet<u32>,
    ) -> Result<Vec<PullRequestFacts>, Error> {
        let numbers = Numbers::of(numbers.iter().copied());
        pull_requests::read(
            &self.transaction,
            &self.repository,
            Items::Numbered(&numbers),
        )
        .map_err(saying(CANT_READ))
    }

    /// The Issues with these numbers that the store holds, whatever their state, in number order.
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn issues_numbered(&self, numbers: &BTreeSet<u32>) -> Result<Vec<IssueFacts>, Error> {
        let numbers = Numbers::of(numbers.iter().copied());
        issues::read(
            &self.transaction,
            &self.repository,
            Items::Numbered(&numbers),
        )
        .map_err(saying(CANT_READ))
    }

    /// Where each Issue with these numbers that the store holds stands, whatever its state, in number order.
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn issue_places_numbered(&self, numbers: &BTreeSet<u32>) -> Result<Vec<IssuePlace>, Error> {
        let numbers = Numbers::of(numbers.iter().copied());
        self.issue_places(issues::PlaceScope::Numbered(&numbers))
    }

    /// Where each open Issue whose last update `updates` takes stands, the latest update first and then the
    /// highest number first.
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn open_issue_places(&self, updates: Updates) -> Result<Vec<IssuePlace>, Error> {
        self.issue_places(issues::PlaceScope::Open(updates))
    }

    fn issue_places(&self, scope: issues::PlaceScope<'_>) -> Result<Vec<IssuePlace>, Error> {
        issues::read_places(&self.transaction, &self.repository, scope).map_err(saying(CANT_READ))
    }

    /// The activity of the Issues and PRs `numbers`, as `viewer` reads it.
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn activity_of(
        &self,
        viewer: Option<&Login>,
        numbers: &BTreeSet<u32>,
    ) -> Result<ActivityFacts, Error> {
        let numbers = Numbers::of(numbers.iter().copied());
        let items = Items::Numbered(&numbers);
        activity::read_facts_of(&self.transaction, &self.repository, viewer, items)
            .map_err(saying(CANT_READ))
    }

    /// What the Stale review check of `pull_requests` reads.
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn reviews_of(&self, pull_requests: &[PullRequestFacts]) -> Result<ReviewFacts, Error> {
        patch_ids::read_facts(&self.transaction, &self.repository, pull_requests)
            .map_err(saying(CANT_READ))
    }

    /// Each search of the Repository, with its last results.
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn filter_results(&self) -> Result<BTreeMap<FilterQuery, FilterResults>, Error> {
        filters::read_all(&self.transaction, &self.repository).map_err(saying(CANT_READ))
    }

    /// What Issue `number` says, once Tsugiki has read it.
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn issue_content(&self, number: u32) -> Result<Option<IssueContent>, Error> {
        issue_content::read(&self.transaction, &self.repository, number).map_err(saying(CANT_READ))
    }

    /// PR `number`'s Conversation, once Tsugiki has read it.
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn pull_request_content(&self, number: u32) -> Result<Option<PullRequestContent>, Error> {
        let (transaction, repository) = (&self.transaction, &self.repository);
        pull_request_content::read(transaction, repository, number).map_err(saying(CANT_READ))
    }

    /// PR `number`'s detailed checks, once Tsugiki has read them for its current head.
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn pull_request_checks(&self, number: u32) -> Result<Option<PrChecks>, Error> {
        let (transaction, repository) = (&self.transaction, &self.repository);
        checks::read(transaction, repository, number).map_err(saying(CANT_READ))
    }

    /// Saved Unsent text or active uncertain check for `place` in this Repository (#394).
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn unsent_text(&self, place: &UnsentPlace) -> Result<Option<SavedUnsent>, Error> {
        unsent::read(&self.transaction, &self.repository, place).map_err(saying(CANT_READ))
    }

    /// Persisted follow-up close state from Comment and close for `number` in this Repository (#397).
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn pending_comment_close(&self, number: u32) -> Result<Option<SavedCommentClose>, Error> {
        unsent::read_comment_close(&self.transaction, &self.repository, number)
            .map_err(saying(CANT_READ))
    }

    /// Saved Unsent text or active uncertain check for each new review thread target of PR `number` (#404).
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn new_thread_unsent(&self, number: u32) -> Result<Vec<SavedThreadUnsent>, Error> {
        unsent::read_new_threads(&self.transaction, &self.repository, number)
            .map_err(saying(CANT_READ))
    }

    /// Saved Unsent text or active uncertain check for each reply composer of PR `number` (#409).
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn reply_unsent(&self, number: u32) -> Result<Vec<SavedReplyUnsent>, Error> {
        unsent::read_replies(&self.transaction, &self.repository, number).map_err(saying(CANT_READ))
    }

    /// Saved Unsent text or active uncertain check for each draft edit of PR `number` (#417).
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn draft_edit_unsent(&self, number: u32) -> Result<Vec<SavedDraftUnsent>, Error> {
        unsent::read_edits(&self.transaction, &self.repository, number).map_err(saying(CANT_READ))
    }

    /// Saved Unsent text or active uncertain check for each posted comment edit of item `number` (#1327).
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn posted_edit_unsent(&self, number: u32) -> Result<Vec<SavedPostedUnsent>, Error> {
        unsent::read_posted_edits(&self.transaction, &self.repository, number)
            .map_err(saying(CANT_READ))
    }

    /// Saved Unsent text or active uncertain check for each submitted review comment edit of PR
    /// `number` (#1327).
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn submitted_edit_unsent(&self, number: u32) -> Result<Vec<SavedPostedUnsent>, Error> {
        unsent::read_submitted_edits(&self.transaction, &self.repository, number)
            .map_err(saying(CANT_READ))
    }

    /// Saved Unsent text or active uncertain check for each way of editing item `number`: its title and
    /// its description (#1328).
    ///
    /// # Errors
    ///
    /// Returns an error when the read fails or stored data is malformed.
    pub fn item_edit_unsent(&self, number: u32) -> Result<Vec<(UnsentPlace, SavedUnsent)>, Error> {
        unsent::read_item_edits(&self.transaction, &self.repository, number)
            .map_err(saying(CANT_READ))
    }
}

/// Asks the read-only connection, from any thread. A question asked before the database opens waits for it.
#[derive(Clone, Debug)]
pub(crate) struct StoreReader {
    jobs: Weak<Sender<Job>>,
}

/// The head of a PR and the branch its diff starts from, as the Store keeps them for a new review thread
/// (#401).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredHead {
    pub(crate) head: Option<CommitSha>,
    pub(crate) target_branch: Option<String>,
}

impl StoreReader {
    /// The latest head of PR `number` in `repository` and its Target branch, from its facts or else its
    /// Conversation's head. Nothing when the store holds neither.
    pub(crate) fn pull_request_head(
        &self,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<Option<StoredHead>, Error> {
        self.read_snapshot(repository, move |snapshot| {
            let facts = snapshot
                .pull_requests_numbered(&BTreeSet::from([number]))?
                .into_iter()
                .next();
            let content = snapshot.pull_request_content(number)?;
            let Some(facts) = facts else {
                return Ok(content.map(|content| StoredHead {
                    head: content.head,
                    target_branch: None,
                }));
            };
            let head = facts
                .head
                .clone()
                .or_else(|| content.and_then(|content| content.head));
            Ok(Some(StoredHead {
                head,
                target_branch: Some(facts.target_branch),
            }))
        })
    }

    /// The facts behind the Workbench of `repository`.
    pub fn work_facts(&self, repository: &RepositoryName) -> Result<WorkFacts, Error> {
        let repository = repository.clone();
        let read = self.call(move |connection| read_work_facts(connection, &repository))?;
        read.map_err(saying(CANT_READ))
    }

    /// PR `number`'s facts, and its Conversation once Tsugiki has read it, or nothing if the store lacks the
    /// PR.
    pub fn pull_request(
        &self,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<Option<(PullRequestFacts, Option<PullRequestContent>)>, Error> {
        self.read_snapshot(repository, move |snapshot| {
            let held = snapshot.pull_requests_numbered(&BTreeSet::from([number]))?;
            let Some(pr) = held.into_iter().next() else {
                return Ok(None);
            };
            Ok(Some((pr, snapshot.pull_request_content(number)?)))
        })
    }

    /// Saved Unsent text or active uncertain check for each new review thread target of PR `number` (#404).
    pub fn new_thread_unsent(
        &self,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<Vec<SavedThreadUnsent>, Error> {
        let repository = repository.clone();
        let read = move |connection: &mut Connection| {
            unsent::read_new_threads(connection, &repository, number)
        };
        let read = self.call(read)?;
        read.map_err(saying(CANT_READ))
    }

    /// Saved Unsent text or active uncertain check for each review thread reply composer of PR `number`
    /// (#409).
    pub fn reply_unsent(
        &self,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<Vec<SavedReplyUnsent>, Error> {
        let repository = repository.clone();
        let read = move |connection: &mut Connection| {
            unsent::read_replies(connection, &repository, number)
        };
        let read = self.call(read)?;
        read.map_err(saying(CANT_READ))
    }

    /// Saved Unsent text or active uncertain check for each draft edit of PR `number` (#417).
    pub fn draft_edit_unsent(
        &self,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<Vec<SavedDraftUnsent>, Error> {
        let repository = repository.clone();
        let read =
            move |connection: &mut Connection| unsent::read_edits(connection, &repository, number);
        let read = self.call(read)?;
        read.map_err(saying(CANT_READ))
    }

    /// Saved Unsent text or active uncertain check for each submitted review comment edit of PR
    /// `number` (#1327).
    pub fn submitted_edit_unsent(
        &self,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<Vec<SavedPostedUnsent>, Error> {
        let repository = repository.clone();
        let read = move |connection: &mut Connection| {
            unsent::read_submitted_edits(connection, &repository, number)
        };
        let read = self.call(read)?;
        read.map_err(saying(CANT_READ))
    }

    /// GitHub's ID of the user's Pending review on PR `number`, from its last read, which Submit names
    /// (#402). Nothing, before Tsugiki has read it, or for a read kept from before Tsugiki asked for it.
    pub(crate) fn pending_review_id(
        &self,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<Option<NodeId>, Error> {
        let repository = repository.clone();
        let read = move |connection: &mut Connection| {
            issue_content::pending_review_id(connection, &repository, number)
        };
        let read = self.call(read)?;
        read.map_err(saying(CANT_READ))
    }

    /// Whether PR `number` has a review start whose outcome is unknown (#409).
    pub(crate) fn pending_review_start_unknown(
        &self,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<bool, Error> {
        let repository = repository.clone();
        let read = move |connection: &mut Connection| {
            issue_content::pending_review_start_unknown(connection, &repository, number)
        };
        let read = self.call(read)?;
        read.map_err(saying(CANT_READ))
    }

    /// Whether PR `number` has a draft comment in the user's Pending review (#404).
    pub fn pending_review(&self, repository: &RepositoryName, number: u32) -> Result<bool, Error> {
        let repository = repository.clone();
        let read = move |connection: &mut Connection| {
            pull_request_content::pending_review(connection, &repository, number)
        };
        let read = self.call(read)?;
        read.map_err(saying(CANT_READ))
    }

    /// PR `number`'s Viewed snapshot, once Tsugiki has fetched every page of it (#582).
    pub fn pull_request_viewed(
        &self,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<Option<ViewedSnapshot>, Error> {
        let repository = repository.clone();
        let read = move |connection: &mut Connection| {
            pull_request_content::read_viewed(connection, &repository, number)
        };
        let read = self.call(read)?;
        read.map_err(saying(CANT_READ))
    }

    /// PR `number`'s detailed checks, once Tsugiki has read them for its current head (#1256).
    #[cfg(test)]
    pub fn pull_request_checks(
        &self,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<Option<PrChecks>, Error> {
        let repository = repository.clone();
        let read = self.call(move |connection| checks::read(connection, &repository, number))?;
        read.map_err(saying(CANT_READ))
    }

    /// Whether the store marks `repository` as one the token can't write to (#398).
    pub fn token_cant_write(&self, repository: &RepositoryName) -> Result<bool, Error> {
        let repository = repository.clone();
        let read = self.call(move |connection| read_only::marked(connection, &repository))?;
        read.map_err(saying(CANT_READ))
    }

    /// The moment the last sync of `repository` finished, and its open Issues and PRs as GitHub last counted
    /// them (#534).
    pub fn repository_sync(&self, repository: &RepositoryName) -> Result<RepositorySync, Error> {
        let repository = repository.clone();
        let read = self.call(move |connection| read_repository_sync(connection, &repository))?;
        read.map_err(saying(CANT_READ))
    }

    /// GitHub's ID of Issue or PR `number` of `repository`, which a write names it by, from its last read.
    /// Nothing, before Tsugiki has read it (#914).
    pub fn node_id(
        &self,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<Option<NodeId>, Error> {
        let repository = repository.clone();
        let read =
            self.call(move |connection| issue_content::node_id(connection, &repository, number))?;
        read.map_err(saying(CANT_READ))
    }

    /// Review thread `thread`'s resolution and permissions of PR `number`, as the store last confirmed them.
    /// Nothing, if the store doesn't hold the thread.
    pub(crate) fn thread_state(
        &self,
        repository: &RepositoryName,
        number: u32,
        thread: &ThreadId,
    ) -> Result<Option<ThreadState>, Error> {
        let repository = repository.clone();
        let thread = thread.clone();
        let read = move |connection: &mut Connection| {
            pull_request_content::thread_state(connection, &repository, number, &thread)
        };
        let state = self.call(read)?;
        state.map_err(saying(CANT_READ))
    }

    /// The number, title, state and last update of each Issue and PR of `repository`, in no order.
    pub fn titled_items(&self, repository: &RepositoryName) -> Result<Vec<TitledItem>, Error> {
        let repository = repository.clone();
        let read = self.call(move |connection| read_titled(connection, &repository))?;
        read.map_err(saying(CANT_READ))
    }

    /// A page of `repository`'s Action history, newest first (#1172).
    pub fn action_history(
        &self,
        repository: &RepositoryName,
        page: ActionHistoryPage,
    ) -> Result<ActionHistory, Error> {
        let repository = repository.clone();
        let read =
            self.call(move |connection| action_history::read(connection, &repository, page))?;
        read.map_err(saying(CANT_READ))
    }

    /// What `read` answers from a snapshot of `repository`, which it reads in one transaction.
    pub fn read_snapshot<T: Send + 'static>(
        &self,
        repository: &RepositoryName,
        read: impl FnOnce(&Snapshot<'_>) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let repository = repository.clone();
        let job = move |connection: &mut Connection| {
            let transaction = connection.transaction().map_err(saying(CANT_READ))?;
            read(&Snapshot {
                transaction,
                repository,
            })
        };
        self.call(job)?
    }

    fn call<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Connection) -> T + Send + 'static,
    ) -> Result<T, Error> {
        let stopped = || Error::new(ErrorKind::Internal, STOPPED);
        ask(&*self.jobs.upgrade().ok_or_else(stopped)?, work)
    }
}

impl Store {
    /// A weak handle to the Store thread, for a background check that saves its result once it ends (#401).
    pub(crate) fn handle(&self) -> StoreHandle {
        StoreHandle {
            jobs: Arc::downgrade(&self.jobs),
        }
    }

    /// The number of the Issue or PR of `repository` whose GitHub node ID is `node`, from its last read
    /// (#417).
    pub(crate) fn number_for_node(
        &self,
        repository: &RepositoryName,
        node: &NodeId,
    ) -> Result<Option<u32>, Error> {
        let (repository, node) = (repository.clone(), node.clone());
        let read = move |connection: &mut Connection| {
            issue_content::number_for_node(connection, &repository, &node)
        };
        let read = self.call(read)?;
        read.map_err(saying(CANT_READ))
    }

    /// The item number in `repository` whose kept Conversation comment has node ID `comment` (#1327).
    /// Nothing when no kept comment names it.
    pub(crate) fn number_for_posted(
        &self,
        repository: &RepositoryName,
        comment: PostedId,
    ) -> Result<Option<u32>, Error> {
        let repository = repository.clone();
        let read = move |connection: &mut Connection| {
            issue_content::number_for_posted(connection, &repository, &comment)
        };
        let read = self.call(read)?;
        read.map_err(saying(CANT_READ))
    }

    /// The item number in `repository` whose kept submitted review comment has node ID `comment`
    /// (#1327). Nothing when no kept comment names it.
    pub(crate) fn number_for_submitted(
        &self,
        repository: &RepositoryName,
        comment: PostedId,
    ) -> Result<Option<u32>, Error> {
        let repository = repository.clone();
        let read = move |connection: &mut Connection| {
            pull_request_content::number_for_submitted(connection, &repository, &comment)
        };
        let read = self.call(read)?;
        read.map_err(saying(CANT_READ))
    }
}

/// A weak handle to the Store thread, for a thread of its own to save what it found (#401).
#[derive(Clone, Debug)]
pub(crate) struct StoreHandle {
    jobs: Weak<Sender<Job>>,
}

impl StoreHandle {
    /// Replaces thread `thread`'s pending line check of PR `number` with `check`, and says whether the
    /// thread still had a pending check.
    pub(crate) fn set_review_line_check(
        &self,
        (repository, number): (&RepositoryName, u32),
        thread: &ThreadId,
        check: Option<DraftLineCheck>,
    ) -> Result<bool, Error> {
        let (repository, thread) = (repository.clone(), thread.clone());
        let changed = self.call(move |connection| {
            pull_request_content::update_line_check(
                connection,
                (&repository, number),
                &thread,
                check,
            )
        })?;
        changed.map_err(saying(CANT_WRITE))
    }

    fn call<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Connection) -> T + Send + 'static,
    ) -> Result<T, Error> {
        let (reply, answer) = mpsc::channel();
        let job = Box::new(move |connection: &mut Connection| {
            #[expect(
                clippy::let_underscore_must_use,
                reason = "this fails only if the caller has gone, and it waits for this answer"
            )]
            let _ = reply.send(work(connection));
        });
        let sent = self.jobs.upgrade().and_then(|jobs| jobs.send(job).ok());
        sent.and_then(|()| answer.recv().ok())
            .ok_or_else(|| Error::new(ErrorKind::Internal, STOPPED))
    }
}

/// Why Undo's restore wrote nothing at the original place.
enum RestoreRefusal {
    /// The place already holds Unsent text or an uncertain send.
    Occupied,
    /// The place was free, but its saved revision left no newer revision for the restored text (#1421).
    SaveRefused,
}

/// Sends Unsent text saves straight to the Store thread without routing through the session thread (#394).
/// Holds only a weak handle so `Store::close` can end the thread without waiting on callers.
#[derive(Clone, Debug)]
pub(crate) struct UnsentWriter {
    jobs: Weak<Sender<Job>>,
}

impl UnsentWriter {
    /// Reserves an empty composer for Undo. A newer edit or an uncertain send keeps its text.
    pub fn restore_text(&self, key: UnsentKey, body: String) -> Result<UnsentRevision, Error> {
        let restore = move |connection: &mut Connection| -> rusqlite::Result<_> {
            // Occupancy reads the saved row directly: an absent row or an Empty tombstone is free,
            // whatever an uncertain send reports as Checking. A standing pending check refuses
            // explicitly, since no save may land over the text it is checking (#1400).
            let held = unsent::saved_row(connection, &key.repository, &key.place)?;
            if held.as_ref().is_some_and(|(body, _)| body.is_some()) {
                return Ok(Err(RestoreRefusal::Occupied));
            }
            if unsent::has_pending_check(connection, &key.repository, &key.place)? {
                return Ok(Err(RestoreRefusal::Occupied));
            }
            let based_on = held.map_or(UnsentRevision::new(0), |(_, revision)| revision);
            let revision = UnsentRevision::new(based_on.get().saturating_add(1));
            match unsent::save(connection, &key, Some(&body), revision, based_on)? {
                SaveOutcome::Saved => Ok(Ok(revision)),
                SaveOutcome::Kept(_) => Ok(Err(RestoreRefusal::SaveRefused)),
            }
        };
        let saved = self.call(restore)?.map_err(saying(CANT_WRITE))?;
        match saved {
            Ok(revision) => Ok(revision),
            Err(RestoreRefusal::Occupied) => Err(Error::new(
                ErrorKind::Conflict,
                "The original place already has Unsent text. Your deleted draft is available to copy.",
            )),
            Err(RestoreRefusal::SaveRefused) => Err(Error::new(
                ErrorKind::Conflict,
                "The original place has reached its edit limit. Your deleted draft is available to copy.",
            )),
        }
    }

    /// Marks a new review thread's Unsent text at `revision` as waiting for placement (#420).
    pub fn mark_needs_placement(
        &self,
        key: UnsentKey,
        revision: UnsentRevision,
    ) -> Result<(), Error> {
        let marked =
            self.call(move |connection| unsent::mark_needs_placement(connection, &key, revision))?;
        marked.map_err(saying(CANT_WRITE))
    }

    /// Saves or clears a composer's Unsent text at `revision` straight on the Store thread, only from
    /// the `based_on` revision it last acknowledged (#1400).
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
        let save = move |connection: &mut Connection| {
            unsent::save(connection, &key, body.as_deref(), revision, based_on)
        };
        let saved = self.call(save)?;
        saved.map_err(saying(CANT_WRITE))
    }

    /// Moves a stranded new review thread's Unsent text to `destination` (#420). Returns the destination
    /// revision the text landed at, or why it kept its place.
    ///
    /// # Errors
    ///
    /// Returns an error when the store has stopped or the write fails.
    pub fn move_unsent_text(
        &self,
        source: UnsentKey,
        destination: UnsentKey,
        revision: UnsentRevision,
    ) -> Result<Result<UnsentRevision, Error>, Error> {
        debug_assert_eq!(source.repository, destination.repository);
        let key = unsent::MoveKey {
            repository: source.repository.clone(),
            source,
            destination,
            revision,
        };
        let moved = self.call(move |connection| unsent::move_new_thread(connection, &key))?;
        match moved.map_err(saying(CANT_WRITE))? {
            Ok(landed) => Ok(Ok(landed)),
            Err(unsent::MoveRefusal::Stale) => Ok(Err(Error::new(
                ErrorKind::Conflict,
                "This comment was already placed or edited. Pick a line again.",
            ))),
            Err(unsent::MoveRefusal::NotStranded) => Ok(Err(Error::new(
                ErrorKind::Conflict,
                "This comment is no longer waiting to be placed.",
            ))),
            Err(unsent::MoveRefusal::Occupied) => Ok(Err(Error::new(
                ErrorKind::Conflict,
                "That line already holds Unsent text or a comment being checked. Pick a different line.",
            ))),
        }
    }

    fn call<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Connection) -> T + Send + 'static,
    ) -> Result<T, Error> {
        let (reply, answer) = mpsc::channel();
        let job = Box::new(move |connection: &mut Connection| {
            #[expect(
                clippy::let_underscore_must_use,
                reason = "this fails only if the caller has gone, and it waits for this answer"
            )]
            let _ = reply.send(work(connection));
        });
        // Drop the upgraded Arc before waiting on the reply so `Store::close` doesn't block on this caller.
        let sent = self.jobs.upgrade().and_then(|jobs| jobs.send(job).ok());
        sent.and_then(|()| answer.recv().ok())
            .ok_or_else(|| Error::new(ErrorKind::Internal, STOPPED))
    }
}

/// The writing connection's queue before `Store` opens. Dropping this answers anything waiting.
#[must_use = "dropping this tells every writer that the database stopped"]
pub(crate) struct WriterToOpen {
    jobs: Arc<Sender<Job>>,
    queue: Receiver<Job>,
}

/// A way to send Unsent text saves straight to the Store thread once the database opens (#394).
pub(crate) fn writer() -> (WriterToOpen, UnsentWriter) {
    let (jobs, queue) = mpsc::channel::<Job>();
    let jobs = Arc::new(jobs);
    let writer = UnsentWriter {
        jobs: Arc::downgrade(&jobs),
    };
    (WriterToOpen { jobs, queue }, writer)
}

impl WriterToOpen {
    /// Opens the database at `path` and serves this queue on its Store thread.
    pub fn open(self, path: &Path) -> Result<Store, Error> {
        open_with_queue(path, MIGRATIONS, self.jobs, self.queue)
    }
}

/// The read-only connection before the database is ready for it. Dropping this answers what's waiting.
#[must_use = "dropping this tells every reader that the database stopped"]
pub(crate) struct ReaderToOpen {
    jobs: Arc<Sender<Job>>,
    queue: Receiver<Job>,
}

/// The read-only connection, on its thread. Only this keeps the thread going, so the app's readers can't keep
/// the file open once the session ends.
#[must_use = "dropping this leaves the connection open until the process ends"]
pub(crate) struct OpenReader {
    jobs: Arc<Sender<Job>>,
    thread: JoinHandle<()>,
}

/// A way to ask the read-only connection, and what opens it when `Store::open` has made the file current.
pub(crate) fn reader() -> (ReaderToOpen, StoreReader) {
    let (jobs, queue) = mpsc::channel::<Job>();
    let jobs = Arc::new(jobs);
    let reader = StoreReader {
        jobs: Arc::downgrade(&jobs),
    };
    (ReaderToOpen { jobs, queue }, reader)
}

impl ReaderToOpen {
    /// Opens `path` read-only, on a thread of its own.
    #[cfg(any(test, feature = "testing"))]
    pub fn open(self, path: &Path) -> Result<OpenReader, Error> {
        self.open_then(path, || {})
    }

    /// Opens `path` read-only, calls `opened`, and then serves jobs on a thread of its own, so a job waiting
    /// for the connection can't run before `opened` has.
    pub fn open_then(self, path: &Path, opened: impl FnOnce()) -> Result<OpenReader, Error> {
        let mut connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(saying(CANT_OPEN))?;
        opened();
        let queue = self.queue;
        let thread = thread::spawn(move || {
            for job in queue {
                job(&mut connection);
            }
        });
        Ok(OpenReader {
            jobs: self.jobs,
            thread,
        })
    }
}

impl OpenReader {
    /// Finishes the jobs it has and closes the connection. Close this before `Store`: the last connection
    /// to close removes the `-wal` and `-shm` files.
    pub fn close(self) {
        drop(self.jobs);
        #[expect(
            clippy::let_underscore_must_use,
            reason = "a thread that panicked has closed the file too, and `call` has already said so"
        )]
        let _ = self.thread.join();
    }
}

/// Runs `work` on the thread that owns a connection, and waits for its answer.
fn ask<T: Send + 'static>(
    jobs: &Sender<Job>,
    work: impl FnOnce(&mut Connection) -> T + Send + 'static,
) -> Result<T, Error> {
    let (reply, answer) = mpsc::channel();
    let job = Box::new(move |connection: &mut Connection| {
        #[expect(
            clippy::let_underscore_must_use,
            reason = "this fails only if the caller has gone, and it waits for this answer"
        )]
        let _ = reply.send(work(connection));
    });
    jobs.send(job)
        .ok()
        .and_then(|()| answer.recv().ok())
        .ok_or_else(|| Error::new(ErrorKind::Internal, STOPPED))
}

fn open_with(path: &Path, migrations: &[Migration]) -> Result<Store, Error> {
    let (jobs, queue) = mpsc::channel::<Job>();
    open_with_queue(path, migrations, Arc::new(jobs), queue)
}

fn open_with_queue(
    path: &Path,
    migrations: &[Migration],
    jobs: Arc<Sender<Job>>,
    queue: Receiver<Job>,
) -> Result<Store, Error> {
    fs::create_dir_all(path.with_file_name("")).map_err(saying(CANT_OPEN))?;
    let lock = lock(path)?;
    file::check(path, migrate::latest(migrations))?;

    let mut connection = Connection::open(path).map_err(saying(CANT_OPEN))?;
    connection
        .pragma_update(None, "journal_mode", "WAL")
        .map_err(saying(CANT_OPEN))?;
    // The bundled SQLite enforces foreign keys from the start, but another build might not.
    connection
        .pragma_update(None, "foreign_keys", true)
        .map_err(saying(CANT_OPEN))?;
    migrate::run(&mut connection, path, migrations)?;
    // Only a file at the newest schema has the tables this version's code reads. Stale links stay as they
    // are: the session refills them, and a refill that fails leaves the store open (#950). Links a newer
    // Tsugiki worked out stay as they are too, and the store with them (#971).
    if migrate::latest(migrations) == migrate::latest(MIGRATIONS) {
        if pr_links::written_by_newer(&connection).map_err(saying(CANT_OPEN))? {
            return Err(Error::new(ErrorKind::Internal, NEWER));
        }
        pr_links::keep_set_if_empty(&mut connection).map_err(saying(CANT_UPDATE))?;
    }
    // A crash, a force-kill or a quit during a slow request skips closing the store, which would leave a new
    // version in the `-wal` file, where `file::check` can't see it. If another connection blocks this, SQLite
    // says so in the row and not as an error: `migrate` still catches the version, and the next start tries
    // again.
    connection
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .map_err(saying(CANT_UPDATE))?;

    let thread = thread::spawn(move || {
        for job in queue {
            job(&mut connection);
        }
        drop(connection);
        drop(lock);
    });
    Ok(Store { jobs, thread })
}

/// How long a start waits for the lock before it says another Tsugiki has it. Another Tsugiki holds it for as
/// long as it runs. A program that another thread is starting holds a copy of the lock file for a moment,
/// until the system closes the files the program doesn't inherit. On macOS and Linux the lock belongs to the
/// open file and lasts while any copy is open, so a Store that has just closed can still look locked then
/// (#198). Windows starts a program with only the files it inherits.
const LOCK_PATIENCE: Duration = Duration::from_secs(1);

/// How long a start sleeps between two tries at the lock.
const LOCK_RETRY: Duration = Duration::from_millis(20);

/// Takes the lock beside the database at `path`, which one Tsugiki at a time holds while it writes (ADR
/// 0018). It belongs to the folder, so an installed Tsugiki, a development build and a portable copy each
/// hold their own. The system lets go of it when the file closes or the process ends, so a crash can't leave
/// the next start locked out. The empty file stays. A database in memory belongs to its one connection, so it
/// needs none.
fn lock(path: &Path) -> Result<Option<File>, Error> {
    if path == Path::new(":memory:") {
        return Ok(None);
    }
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(migrate::with_suffix(path, ".lock"))
        .map_err(saying(CANT_OPEN))?;
    let deadline = Instant::now() + LOCK_PATIENCE;
    loop {
        match file.try_lock() {
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => thread::sleep(LOCK_RETRY),
            Err(TryLockError::WouldBlock) => return Err(Error::new(ErrorKind::Internal, IN_USE)),
            locked => return locked.map(|()| Some(file)).map_err(saying(CANT_OPEN)),
        }
    }
}

/// Saves `state` as `repository`'s sync state, which leaves its first sync no place to come back to.
fn save_sync_state_in(
    transaction: &Transaction<'_>,
    repository: &RepositoryName,
    state: &SyncState,
) -> rusqlite::Result<()> {
    sync_state::save(transaction, repository, state)?;
    sync_state::forget_place(transaction, repository)?;
    activity::remember_first_sync(transaction, repository, state.started_at)
}

/// Turns a failure into words a user can read (`Error`). SQLite's or the OS's reason goes to the log.
fn saying<E: Display>(message: &'static str) -> impl FnOnce(E) -> Error {
    move |cause| {
        log::error!("{message}: {cause}");
        Error::new(ErrorKind::Internal, message)
    }
}

#[cfg(test)]
pub(crate) mod testing;

#[cfg(test)]
mod tests;
