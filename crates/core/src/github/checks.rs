//! The checks GitHub reports on a PR: the failed names a preview reads, and the detailed checks of a head
//! for the PR header and the CI hover (#1256, #590).

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::json;
use time::OffsetDateTime;

use super::pull_requests::{Nodes, RateLimit};
use super::refresh::PageInfo;
use super::{GitHub, RATE_LIMIT_FIELDS, Request};
use crate::error::{Error, ErrorKind};
use crate::facts::CommitSha;
use crate::facts::checks::{Check, CheckOutcome, PrChecks};
use crate::facts::pull_requests::CiState;
use crate::repository::RepositoryName;
use crate::web::WebAddress;

const FETCH_FAILED_CHECKS: &str = "FetchFailedChecks";
const FETCH_PULL_REQUEST_CHECKS: &str = "FetchPullRequestChecks";
/// More checks than GitHub answers at a time. A PR with more keeps the names on this page.
const FIELDS: &str = "lastCommit: commits(last: 1) { nodes { commit { statusCheckRollup { \
     contexts(first: 100) { nodes { __typename \
     ... on CheckRun { name conclusion checkSuite { workflowRun { workflow { name } } } } \
     ... on StatusContext { context state } } } } } } }";

/// One check context as the detailed reads ask for it. The failed-names read uses the smaller `FIELDS`
/// instead, so fields it leaves out default to nothing here.
pub(super) const CONTEXT_FIELDS: &str = "__typename \
     ... on CheckRun { name status conclusion detailsUrl startedAt completedAt \
     checkSuite { workflowRun { workflow { name } } } } \
     ... on StatusContext { context state targetUrl createdAt }";

/// The PR Conversation query's last-commit fields, which bring the first page of checks when the query's
/// `withChecks` variable is true.
pub(super) fn detailed_fields() -> String {
    format!(
        "lastCommit: commits(last: 1) @include(if: $withChecks) {{ nodes {{ commit {{ oid messageHeadline \
         parents {{ totalCount }} statusCheckRollup {{ state contexts(first: 100) {{ pageInfo {{ hasNextPage \
         endCursor }} nodes {{ {CONTEXT_FIELDS} }} }} }} }} }} }}"
    )
}

/// A `CheckRun`'s conclusion, as far as a rollup goes.
#[derive(Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum ConclusionWire {
    Failure,
    TimedOut,
    Cancelled,
    StartupFailure,
    ActionRequired,
    Success,
    Skipped,
    Neutral,
    Stale,
    #[serde(other)]
    Unknown,
}

/// A commit status's state, as far as a rollup goes.
#[derive(Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum StatusStateWire {
    Expected,
    Error,
    Failure,
    Pending,
    Success,
    #[serde(other)]
    Unknown,
}

/// A `CheckRun`'s status, as GitHub reports it.
#[derive(Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum CheckStatusWire {
    Queued,
    InProgress,
    Completed,
    Waiting,
    Pending,
    Requested,
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize)]
struct NamedWire {
    name: String,
}

#[derive(Deserialize)]
struct WorkflowRunWire {
    workflow: NamedWire,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CheckSuiteWire {
    workflow_run: Option<WorkflowRunWire>,
}

#[derive(Deserialize)]
#[serde(tag = "__typename", rename_all_fields = "camelCase")]
enum ContextWire {
    CheckRun {
        name: String,
        #[serde(default)]
        status: Option<CheckStatusWire>,
        #[serde(default)]
        conclusion: Option<ConclusionWire>,
        #[serde(default)]
        details_url: Option<String>,
        #[serde(default, with = "time::serde::rfc3339::option")]
        started_at: Option<OffsetDateTime>,
        #[serde(default, with = "time::serde::rfc3339::option")]
        completed_at: Option<OffsetDateTime>,
        #[serde(default)]
        check_suite: Option<CheckSuiteWire>,
    },
    StatusContext {
        context: String,
        state: StatusStateWire,
        #[serde(default)]
        target_url: Option<String>,
        #[serde(default, with = "time::serde::rfc3339::option")]
        created_at: Option<OffsetDateTime>,
    },
}

/// The name people know a `CheckRun` by: "Tests / Ubuntu" for a job of a workflow.
fn check_run_name(name: String, check_suite: Option<CheckSuiteWire>) -> String {
    let run = check_suite.and_then(|suite| suite.workflow_run);
    match run {
        Some(run) => format!("{} / {name}", run.workflow.name),
        None => name,
    }
}

fn conclusion_outcome(conclusion: ConclusionWire) -> CheckOutcome {
    match conclusion {
        ConclusionWire::Failure => CheckOutcome::Failed,
        ConclusionWire::TimedOut => CheckOutcome::TimedOut,
        ConclusionWire::Cancelled => CheckOutcome::Cancelled,
        ConclusionWire::StartupFailure => CheckOutcome::StartupFailure,
        ConclusionWire::ActionRequired => CheckOutcome::ActionRequired,
        ConclusionWire::Success => CheckOutcome::Passed,
        ConclusionWire::Skipped => CheckOutcome::Skipped,
        ConclusionWire::Neutral | ConclusionWire::Unknown => CheckOutcome::Neutral,
        ConclusionWire::Stale => CheckOutcome::Stale,
    }
}

fn status_outcome(
    status: Option<CheckStatusWire>,
    conclusion: Option<ConclusionWire>,
) -> CheckOutcome {
    match status {
        Some(CheckStatusWire::Completed) => conclusion
            .map(conclusion_outcome)
            .unwrap_or(CheckOutcome::Neutral),
        Some(CheckStatusWire::Queued) => CheckOutcome::Queued,
        Some(CheckStatusWire::InProgress) => CheckOutcome::Running,
        Some(CheckStatusWire::Waiting) => CheckOutcome::Waiting,
        Some(CheckStatusWire::Pending) => CheckOutcome::Pending,
        Some(CheckStatusWire::Requested) => CheckOutcome::Requested,
        Some(CheckStatusWire::Unknown) => CheckOutcome::Pending,
        None => conclusion
            .map(conclusion_outcome)
            .unwrap_or(CheckOutcome::Pending),
    }
}

fn details_url(url: Option<String>) -> Option<WebAddress> {
    url.as_deref().and_then(|text| WebAddress::parse(text).ok())
}

impl ContextWire {
    /// The name people know this check by, if it failed: "Tests / Ubuntu" for a job of a workflow.
    fn failed_name(self) -> Option<String> {
        match self {
            Self::CheckRun {
                name,
                conclusion,
                check_suite,
                ..
            } => {
                let failed = matches!(
                    conclusion?,
                    ConclusionWire::Failure
                        | ConclusionWire::TimedOut
                        | ConclusionWire::Cancelled
                        | ConclusionWire::StartupFailure
                        | ConclusionWire::ActionRequired
                        | ConclusionWire::Stale
                );
                failed.then(|| check_run_name(name, check_suite))
            }
            Self::StatusContext { context, state, .. } => {
                matches!(state, StatusStateWire::Failure | StatusStateWire::Error)
                    .then_some(context)
            }
        }
    }

    /// This check as the PR header lists it.
    fn into_check(self) -> Option<Check> {
        match self {
            Self::CheckRun {
                name,
                status,
                conclusion,
                details_url: url,
                started_at,
                completed_at,
                check_suite,
            } => Some(Check {
                name: check_run_name(name, check_suite),
                outcome: status_outcome(status, conclusion),
                details_url: details_url(url),
                started_at,
                completed_at,
            }),
            Self::StatusContext {
                context,
                state,
                target_url,
                created_at,
            } => {
                let outcome = match state {
                    StatusStateWire::Expected => CheckOutcome::Expected,
                    StatusStateWire::Error => CheckOutcome::Error,
                    StatusStateWire::Failure => CheckOutcome::Failed,
                    StatusStateWire::Pending => CheckOutcome::Pending,
                    StatusStateWire::Success => CheckOutcome::Passed,
                    StatusStateWire::Unknown => CheckOutcome::Pending,
                };
                Some(Check {
                    name: context,
                    outcome,
                    details_url: details_url(target_url),
                    started_at: created_at,
                    completed_at: None,
                })
            }
        }
    }
}

#[derive(Deserialize)]
struct RollupWire {
    contexts: Nodes<ContextWire>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommitWire {
    status_check_rollup: Option<RollupWire>,
}

#[derive(Deserialize)]
struct LastCommitWire {
    commit: CommitWire,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PullRequestWire {
    last_commit: Nodes<LastCommitWire>,
}

impl PullRequestWire {
    /// The failed checks of its last commit by name, each once.
    fn failed_names(self) -> Vec<String> {
        let commits = self.last_commit.nodes.into_iter().flatten();
        let rollups = commits.filter_map(|last| last.commit.status_check_rollup);
        let contexts = rollups.flat_map(|rollup| rollup.contexts.nodes.into_iter().flatten());
        let mut names: Vec<String> = contexts.filter_map(ContextWire::failed_name).collect();
        names.sort();
        names.dedup();
        names
    }
}

/// The checks GitHub reported in a page of contexts, in name order.
fn checks_of(nodes: Vec<Option<ContextWire>>) -> Vec<Check> {
    let mut checks: Vec<Check> = nodes
        .into_iter()
        .flatten()
        .filter_map(ContextWire::into_check)
        .collect();
    sort_checks(&mut checks);
    checks
}

/// Puts checks in name order, ignoring case, and then by their exact name.
pub(super) fn sort_checks(checks: &mut [Check]) {
    checks.sort_by(|one, other| {
        one.name
            .to_ascii_lowercase()
            .cmp(&other.name.to_ascii_lowercase())
            .then_with(|| one.name.cmp(&other.name))
    });
}

/// One answer to `failed_checks`.
#[derive(Debug, PartialEq, Eq)]
pub struct FailedChecks {
    /// Each PR it asked about, with the names of the checks that failed. A PR GitHub no longer has names
    /// none, so nobody asks about it again.
    pub found: Vec<(u32, Vec<String>)>,
    pub rate_limit: RateLimit,
}

fn failed_checks_query(numbers: &[u32]) -> String {
    let fields: Vec<String> = numbers
        .iter()
        .map(|number| format!("p{number}: pullRequest(number: {number}) {{ {FIELDS} }}"))
        .collect();
    format!(
        "query {FETCH_FAILED_CHECKS}($owner: String!, $name: String!) {{ \
         repository(owner: $owner, name: $name) {{ {} }} {RATE_LIMIT_FIELDS} }}",
        fields.join(" ")
    )
}

/// A page of detailed checks for one PR's head, after the first page a Conversation read brings.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct ChecksPage {
    pub(super) head: Option<CommitSha>,
    pub(super) state: Option<CiState>,
    pub(super) checks: Vec<Check>,
    pub(super) next: Option<String>,
    pub(super) rate_limit: RateLimit,
}

/// The commit facts and checks a detailed read brought, with the cursor of the next page if there is one.
pub(super) struct FirstPage {
    pub(super) checks: PrChecks,
    pub(super) next: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DetailedCommitWire {
    #[serde(default)]
    oid: Option<String>,
    #[serde(default)]
    message_headline: Option<String>,
    #[serde(default)]
    parents: Option<ParentsWire>,
    #[serde(default)]
    status_check_rollup: Option<DetailedRollupWire>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ParentsWire {
    total_count: u32,
}

#[derive(Deserialize)]
struct DetailedRollupWire {
    #[serde(default)]
    state: Option<CiState>,
    #[serde(default)]
    contexts: ContextsWire,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ContextsWire {
    #[serde(default)]
    page_info: Option<PageInfo>,
    #[serde(default)]
    nodes: Vec<Option<ContextWire>>,
}

#[derive(Deserialize)]
pub(super) struct DetailedLastCommitWire {
    pub(super) commit: DetailedCommitWire,
}

/// The first page of a PR's checks, as its Conversation read brings them.
pub(super) fn first_page(
    head_fallback: &str,
    last_commit: Nodes<DetailedLastCommitWire>,
) -> Option<FirstPage> {
    let commit = last_commit.nodes.into_iter().flatten().next()?.commit;
    let head = CommitSha::parse(commit.oid.as_deref().unwrap_or(head_fallback))?;
    let (state, contexts) = match commit.status_check_rollup {
        Some(rollup) => (rollup.state, rollup.contexts),
        None => (None, ContextsWire::default()),
    };
    let next = contexts.page_info.and_then(PageInfo::next);
    let checks = PrChecks {
        head,
        headline: commit.message_headline.unwrap_or_default(),
        parents: commit.parents.map_or(0, |parents| parents.total_count),
        state,
        checks: checks_of(contexts.nodes),
    };
    Some(FirstPage { checks, next })
}

fn checks_page_query() -> String {
    format!(
        "query {FETCH_PULL_REQUEST_CHECKS}($owner: String!, $name: String!, $number: Int!, $after: String) {{ \
         repository(owner: $owner, name: $name) {{ \
         pullRequest(number: $number) {{ \
         lastCommit: commits(last: 1) {{ nodes {{ commit {{ oid statusCheckRollup {{ state \
         contexts(first: 100, after: $after) {{ pageInfo {{ hasNextPage endCursor }} \
         nodes {{ {CONTEXT_FIELDS} }} }} }} }} }} }} }} }} {RATE_LIMIT_FIELDS} }}"
    )
}

impl GitHub {
    /// The failed checks of the first `size` of `numbers`, or half that after a 502 or no answer. `numbers`
    /// holds at least one.
    ///
    /// # Errors
    ///
    /// Returns `ErrorKind::Offline` when GitHub can't be reached, `ErrorKind::CertificateDates` when its
    /// certificate dates don't fit this computer's clock, `ErrorKind::Unauthorized` when it refuses the
    /// token, `ErrorKind::RateLimited` when the rate limit holds or refuses the request,
    /// `ErrorKind::QueryRefused` when GitHub refuses the query, and `ErrorKind::Internal` when GitHub
    /// sends an answer Tsugiki can't read or parse.
    ///
    /// Returns `ErrorKind::NotFound` when `repository` doesn't exist or the token can't see it.
    pub fn failed_checks(
        &self,
        repository: &RepositoryName,
        numbers: &[u32],
        size: usize,
    ) -> Result<FailedChecks, Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Data {
            repository: BTreeMap<String, Option<PullRequestWire>>,
            rate_limit: RateLimit,
        }
        let request = |size: usize| {
            let asked: Vec<u32> = numbers.iter().take(size).copied().collect();
            Request {
                operation: FETCH_FAILED_CHECKS,
                query: failed_checks_query(&asked).into(),
                variables: json!({ "owner": repository.owner(), "name": repository.name() }),
            }
        };
        let (mut data, asked_for): (Data, usize) =
            self.query_at_size(size.min(numbers.len()), request)?;
        let asked = numbers.iter().take(asked_for);
        let found = asked.map(|number| {
            let answer = data.repository.remove(&format!("p{number}")).flatten();
            let names = answer.map_or_else(Vec::new, PullRequestWire::failed_names);
            (*number, names)
        });
        Ok(FailedChecks {
            found: found.collect(),
            rate_limit: data.rate_limit,
        })
    }

    /// The next page of PR `number`'s checks after `after`.
    pub(super) fn pull_request_checks_page(
        &self,
        repository: &RepositoryName,
        number: u32,
        after: &str,
    ) -> Result<ChecksPage, Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Holder {
            pull_request: Option<PullRequestPage>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct PullRequestPage {
            #[serde(default)]
            last_commit: Option<Nodes<DetailedLastCommitWire>>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Data {
            repository: Holder,
            rate_limit: RateLimit,
        }
        let data: Data = self.query(&Request {
            operation: FETCH_PULL_REQUEST_CHECKS,
            query: checks_page_query().into(),
            variables: json!({
                "owner": repository.owner(),
                "name": repository.name(),
                "number": number,
                "after": after,
            }),
        })?;
        let Some(pull_request) = data.repository.pull_request else {
            return Err(Error::new(
                ErrorKind::NotFound,
                &format!("GitHub has no PR #{number} in {repository}."),
            ));
        };
        let commit = pull_request
            .last_commit
            .and_then(|commits| commits.nodes.into_iter().flatten().next())
            .map(|last| last.commit);
        let head = commit
            .as_ref()
            .and_then(|commit| commit.oid.as_deref())
            .and_then(CommitSha::parse);
        let rollup = commit.and_then(|commit| commit.status_check_rollup);
        let (state, checks, next) = match rollup {
            Some(rollup) => {
                let next = rollup.contexts.page_info.and_then(PageInfo::next);
                (rollup.state, checks_of(rollup.contexts.nodes), next)
            }
            None => (None, Vec::new(), None),
        };
        Ok(ChecksPage {
            head,
            state,
            checks,
            next,
            rate_limit: data.rate_limit,
        })
    }
}

#[cfg(test)]
mod tests;
