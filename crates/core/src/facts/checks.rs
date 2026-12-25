//! The checks GitHub reports on a PR's head: its overall CI state, each check's outcome and details link,
//! and the head commit's timing and merge facts, kept per head for the PR header and the CI hover (#590).

use serde::{Deserialize, Serialize};
use specta::Type;
use time::OffsetDateTime;

use crate::facts::CommitSha;
use crate::facts::pull_requests::CiState;
use crate::web::WebAddress;

/// One check's outcome as GitHub reported it: where it stands and, once finished, how it ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum CheckOutcome {
    /// A `CheckRun` waiting for a runner.
    Queued,
    /// A `CheckRun` that is running.
    Running,
    /// A `CheckRun` waiting on a deployment or another check.
    Waiting,
    /// A check that GitHub reports as pending, such as a `StatusContext` still being updated.
    Pending,
    /// A `CheckRun` requested from GitHub but not yet queued.
    Requested,
    /// A `StatusContext` GitHub expects but hasn't reported yet.
    Expected,
    Passed,
    Skipped,
    Neutral,
    Failed,
    TimedOut,
    Cancelled,
    ActionRequired,
    StartupFailure,
    /// A `CheckRun` GitHub marked stale.
    Stale,
    /// A `StatusContext` GitHub reports as an error.
    Error,
}

/// One check GitHub reported on a PR's head.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Check {
    /// The name people know it by: "Tests / Ubuntu" for a job of a workflow, or a status context's name.
    pub name: String,
    pub outcome: CheckOutcome,
    /// The page on GitHub that shows the check's log, when it has one.
    pub details_url: Option<WebAddress>,
    /// The time a `CheckRun` started, or a `StatusContext` was created.
    #[serde(with = "time::serde::rfc3339::option")]
    #[specta(type = Option<String>)]
    pub started_at: Option<OffsetDateTime>,
    /// The time a `CheckRun` completed, if it has.
    #[serde(with = "time::serde::rfc3339::option")]
    #[specta(type = Option<String>)]
    pub completed_at: Option<OffsetDateTime>,
}

/// The CI facts of a PR's head commit, as GitHub reported them for one read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct PrChecks {
    /// The commit these facts belong to.
    #[specta(type = String)]
    pub head: CommitSha,
    /// The head commit's first line.
    pub headline: String,
    /// The head's parent count; more than one means a merge commit.
    pub parents: u32,
    /// GitHub's overall CI state for the head, as its rollup reports it.
    pub state: Option<CiState>,
    /// The checks GitHub reported, in name order.
    pub checks: Vec<Check>,
}
