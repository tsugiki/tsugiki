//! What the core's tests share, and share with the tests of the crates that use the core. Those reach it
//! through the `testing` feature, which only their `[dev-dependencies]` turn on, so no release build has
//! it. What needs `tsugiki-test-git`, which only tests may depend on, is for the core's own tests.

#![expect(clippy::unwrap_used, reason = "a failed setup step ends the test")]

use std::path::{Path, PathBuf};

use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

use crate::facts::CommitSha;
#[cfg(test)]
use crate::facts::activity::{ActionHistory, RecordedAction};
use crate::facts::issue_content::IssueContent;
use crate::facts::issues::{IssueFacts, IssueState};
use crate::facts::pull_requests::{PrState, PullRequestFacts};
use crate::folders::Folders;
use crate::latest::{self, LatestReader};
use crate::login::Login;
use crate::repository::RepositoryName;
use crate::repository_settings::RepositorySettings;
use crate::settings::{LoadedSettings, Settings, SettingsView};

#[cfg(test)]
mod fixture;
mod reads;

pub use reads::Reads;
#[cfg(test)]
pub(crate) mod import;

#[cfg(test)]
pub(crate) use fixture::Fixture;
/// A test's folder or file under the repo's ignored `.temp` folder, removed when the test passes.
#[cfg(test)]
pub(crate) use tsugiki_test_git::{TempPath, files_in, temp_path};

/// Adds `text` to the config of the repository whose git folder is `git_folder`, as `git config` writes it,
/// without a git to write it, since starting one is slow on Windows (ADR 0003).
#[cfg(test)]
pub(crate) fn add_config(git_folder: &Path, text: &str) {
    use std::io::Write as _;
    let mut config = std::fs::OpenOptions::new()
        .append(true)
        .open(git_folder.join("config"))
        .unwrap();
    config.write_all(text.as_bytes()).unwrap();
}

/// The Repository a test works in.
///
/// # Panics
///
/// Panics if the fixture name `python/cpython` isn't a Repository name.
pub fn cpython() -> RepositoryName {
    RepositoryName::parse("python/cpython").unwrap()
}

/// A second Repository, for a test that tells two apart.
///
/// # Panics
///
/// Panics if the fixture name `some-maintainer/gcmon` isn't a Repository name.
pub fn gcmon() -> RepositoryName {
    RepositoryName::parse("some-maintainer/gcmon").unwrap()
}

/// [`cpython`]'s settings, as a Repository just added has them.
pub fn cpython_settings() -> RepositorySettings {
    RepositorySettings::new(cpython())
}

/// What the settings owner's view says of settings that list `repositories`, and the defaults for the rest.
pub fn listing(repositories: Vec<RepositorySettings>) -> SettingsView {
    let settings = Settings {
        repositories,
        ..Settings::default()
    };
    SettingsView {
        loaded: LoadedSettings {
            settings,
            ..LoadedSettings::default()
        },
        ..SettingsView::default()
    }
}

/// A reader of the [`listing`] of `repositories`, which nothing writes again, for a thread that reads the
/// settings owner's view.
pub fn listed(repositories: Vec<RepositorySettings>) -> LatestReader<SettingsView> {
    latest::channel(listing(repositories)).1
}

/// The user signed in.
pub fn me() -> Login {
    Login::new("octocat")
}

/// The commit `text` names in 40 hex digits, with any white space around them dropped.
///
/// # Panics
///
/// Panics if `text`, trimmed, isn't 7 to 40 hex digits.
pub fn sha(text: &str) -> CommitSha {
    CommitSha::parse(text.trim()).unwrap()
}

/// The commit whose SHA is 40 of `digit`.
pub fn sha_of(digit: char) -> CommitSha {
    sha(&digit.to_string().repeat(40))
}

/// The moment `text` names in RFC 3339, as GitHub writes one.
///
/// # Panics
///
/// Panics if `text` isn't an RFC 3339 timestamp.
pub fn moment(text: &str) -> OffsetDateTime {
    OffsetDateTime::parse(text, &Rfc3339).unwrap()
}

/// `hours` before now, to the second, as GitHub and the store keep a moment.
///
/// # Panics
///
/// Panics if `hours` is too large to form a duration or to subtract from the current time, or if the
/// result has no whole-second representation.
pub fn hours_ago(hours: i64) -> OffsetDateTime {
    let at = OffsetDateTime::now_utc() - Duration::hours(hours);
    at.replace_nanosecond(0).unwrap()
}

/// An open PR `number` to main, with no author or anything else: a base whose fields a test overrides.
pub fn pr_facts(number: u32) -> PullRequestFacts {
    PullRequestFacts {
        totals: None,
        number,
        title: format!("PR {number}"),
        state: PrState::Open,
        is_draft: false,
        author: None,
        target_branch: "main".to_owned(),
        ci: None,
        updated_at: OffsetDateTime::UNIX_EPOCH,
        review_requests: vec![],
        latest_reviews: vec![],
        assignees: vec![],
        labels: vec![],
        closing_issues: vec![],
        merge_commit: None,
        base: None,
        head: None,
        mergeability: None,
        review_decision: None,
        off_default: None,
    }
}

/// An open Issue `number`, with no author or anything else: a base whose fields a test overrides.
pub fn issue_facts(number: u32) -> IssueFacts {
    IssueFacts {
        number,
        title: format!("Issue {number}"),
        author: None,
        assignees: vec![],
        labels: vec![],
        created_at: None,
        updated_at: OffsetDateTime::UNIX_EPOCH,
        state: Some(IssueState::Open),
    }
}

/// A read of an Issue or a PR with no description and no comments, kept from before Tsugiki asked for its
/// ID and its opening: a base whose fields a test overrides.
pub fn empty_conversation() -> IssueContent {
    IssueContent {
        id: None,
        body: String::new(),
        can_edit: false,
        body_html: String::new(),
        comments: vec![],
        earlier_comments: 0,
        events: vec![],
        earlier_events: 0,
        opened_at: None,
    }
}

/// Folders that are all `folder`: the data, the settings and the logs.
pub fn one_folder(folder: &Path) -> Folders {
    Folders {
        data: folder.to_path_buf(),
        settings: folder.to_path_buf(),
        logs: folder.to_path_buf(),
    }
}

/// Where `npm run record` keeps real GitHub's answers, which the tests replay (ADR 0009).
pub fn recordings() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/github")
}

/// Extracts `(action, undone)` tuples from an Action history page (#1172).
#[cfg(test)]
pub(crate) fn history_actions(history: ActionHistory) -> Vec<(RecordedAction, bool)> {
    history
        .entries
        .into_iter()
        .map(|entry| (entry.action, entry.undone))
        .collect()
}
