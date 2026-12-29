//! The facts returned by a close and the read that checks an unconfirmed close.

use serde::Deserialize;
use serde_json::json;

use super::issues::{ISSUE_FIELDS, IssueWire};
use super::pull_requests::{PULL_REQUEST_FIELDS, PullRequestWire};
use super::{GitHub, IssueCloseReason, RATE_LIMIT_FIELDS, Request, Selection, ToItem};
use crate::error::{Error, ErrorKind};
use crate::facts::activity::ItemActivity;
use crate::facts::issues::{IssueFacts, IssueState};
use crate::facts::pull_requests::{NodeId, PrState, PullRequestFacts};
use crate::facts::unsent::ResolvedClose;
use crate::repository::RepositoryName;

#[derive(Clone)]
pub(crate) enum Close {
    Issue(IssueCloseReason),
    PullRequest,
}

impl Close {
    pub(crate) fn from_resolved(target: &ResolvedClose) -> Self {
        match target {
            ResolvedClose::Completed => Self::Issue(IssueCloseReason::Completed),
            ResolvedClose::NotPlanned => Self::Issue(IssueCloseReason::NotPlanned),
            ResolvedClose::Duplicate { canonical } => Self::Issue(IssueCloseReason::Duplicate {
                canonical: canonical.clone(),
            }),
            ResolvedClose::PullRequest => Self::PullRequest,
        }
    }

    pub(crate) fn to_resolved(&self) -> ResolvedClose {
        match self {
            Self::Issue(IssueCloseReason::Completed) => ResolvedClose::Completed,
            Self::Issue(IssueCloseReason::NotPlanned) => ResolvedClose::NotPlanned,
            Self::Issue(IssueCloseReason::Duplicate { canonical }) => ResolvedClose::Duplicate {
                canonical: canonical.clone(),
            },
            Self::PullRequest => ResolvedClose::PullRequest,
        }
    }
    pub(crate) fn write(&self) -> ToItem {
        match self {
            Self::Issue(reason) => ToItem::CloseIssue(reason.clone()),
            Self::PullRequest => ToItem::ClosePullRequest,
        }
    }

    pub(crate) fn fragment(&self) -> String {
        match self {
            Self::Issue(_) => format!(
                "fragment ClosedItem on Issue {{ repository {{ nameWithOwner }} {ISSUE_FIELDS} duplicateOf {{ id }} }}"
            ),
            Self::PullRequest => {
                format!("fragment ClosedItem on PullRequest {{ {PULL_REQUEST_FIELDS} }}")
            }
        }
    }

    pub(crate) fn selection<'a>(&self, fragments: &'a str) -> Selection<'a> {
        let payload = match self {
            Self::Issue(_) => "{ issue { __typename ...ClosedItem } }",
            Self::PullRequest => "{ pullRequest { __typename ...ClosedItem } }",
        };
        Selection { payload, fragments }
    }

    pub(crate) fn matches(&self, item: &CloseFacts) -> bool {
        match (self, item) {
            (
                Self::Issue(reason),
                CloseFacts::Issue {
                    facts, duplicate, ..
                },
            ) => match reason {
                IssueCloseReason::Completed => facts.state == Some(IssueState::Closed),
                IssueCloseReason::NotPlanned => facts.state == Some(IssueState::NotPlanned),
                IssueCloseReason::Duplicate { canonical } => {
                    facts.state == Some(IssueState::Duplicate)
                        && duplicate.as_ref() == Some(canonical)
                }
            },
            (Self::PullRequest, CloseFacts::PullRequest { facts, .. }) => {
                facts.state == PrState::Closed
            }
            _ => false,
        }
    }
}

#[derive(Deserialize)]
struct Identity {
    id: NodeId,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Name {
    name_with_owner: RepositoryName,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IssueAfterClose {
    #[serde(flatten)]
    facts: IssueWire,
    duplicate_of: Option<Identity>,
    repository: Name,
}

#[derive(Deserialize)]
#[serde(tag = "__typename")]
enum CloseItem {
    Issue(Box<IssueAfterClose>),
    PullRequest(Box<PullRequestWire>),
}

pub(crate) enum CloseFacts {
    Issue {
        facts: IssueFacts,
        activity: ItemActivity,
        duplicate: Option<NodeId>,
        repository: RepositoryName,
    },
    PullRequest {
        facts: Box<PullRequestFacts>,
        activity: ItemActivity,
        repository: RepositoryName,
    },
}

impl CloseFacts {
    pub(crate) fn is(&self, repository: &RepositoryName, number: u32) -> bool {
        let (actual_repository, actual_number) = match self {
            Self::Issue {
                repository, facts, ..
            } => (repository, facts.number),
            Self::PullRequest {
                repository, facts, ..
            } => (repository, facts.number),
        };
        actual_number == number && actual_repository.is_same(repository)
    }

    pub(crate) fn is_open(&self) -> bool {
        match self {
            Self::Issue { facts, .. } => facts.state == Some(IssueState::Open),
            Self::PullRequest { facts, .. } => facts.state == PrState::Open,
        }
    }
}

impl CloseItem {
    fn facts(self) -> CloseFacts {
        match self {
            Self::Issue(issue) => {
                let (facts, activity) = issue.facts.into();
                CloseFacts::Issue {
                    facts,
                    activity,
                    duplicate: issue.duplicate_of.map(|item| item.id),
                    repository: issue.repository.name_with_owner,
                }
            }
            Self::PullRequest(pr) => {
                let repository = pr.repository().clone();
                let (facts, activity) = (*pr).into();
                CloseFacts::PullRequest {
                    facts: Box::new(facts),
                    activity,
                    repository,
                }
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CloseAnswer {
    close_issue: Option<IssuePayload>,
    close_pull_request: Option<PullRequestPayload>,
}

#[derive(Deserialize)]
struct IssuePayload {
    issue: Option<CloseItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PullRequestPayload {
    pull_request: Option<CloseItem>,
}

impl CloseAnswer {
    pub(crate) fn facts(self) -> Option<CloseFacts> {
        self.close_issue
            .and_then(|payload| payload.issue)
            .or_else(|| {
                self.close_pull_request
                    .and_then(|payload| payload.pull_request)
            })
            .map(CloseItem::facts)
    }
}

impl GitHub {
    /// Resolves an Issue at the exact Repository and number shown in the confirmation.
    pub(crate) fn canonical_issue(
        &self,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<NodeId, Error> {
        #[derive(Deserialize)]
        struct Data {
            repository: Option<Holder>,
        }
        #[derive(Deserialize)]
        struct Holder {
            issue: Option<Issue>,
        }
        #[derive(Deserialize)]
        struct Issue {
            id: NodeId,
            number: u32,
            repository: Name,
        }

        let query = format!(
            "query CanonicalIssue($owner: String!, $name: String!, $number: Int!) {{
                repository(owner: $owner, name: $name) {{
                    issue(number: $number) {{ id number repository {{ nameWithOwner }} }}
                }}
                {RATE_LIMIT_FIELDS}
            }}"
        );
        let data: Data = self.query(&Request {
            operation: "CanonicalIssue",
            query: query.into(),
            variables: json!({ "owner": repository.owner(), "name": repository.name(), "number": number }),
        })?;
        data.repository
            .and_then(|holder| holder.issue)
            .filter(|issue| {
                issue.number == number && issue.repository.name_with_owner.is_same(repository)
            })
            .map(|issue| issue.id)
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::NotFound,
                    "GitHub couldn't resolve the canonical Issue.",
                )
            })
    }

    pub(crate) fn read_back_close(
        &self,
        subject: &NodeId,
        close: &Close,
    ) -> Result<CloseFacts, Error> {
        #[derive(Deserialize)]
        struct Data {
            node: Option<CloseItem>,
        }
        let query = format!(
            "query ReadBackClose($id: ID!) {{
                node(id: $id) {{ __typename ...ClosedItem }}
                {RATE_LIMIT_FIELDS}
            }} {}",
            close.fragment()
        );
        let data: Data = self.query(&Request {
            operation: "ReadBackClose",
            query: query.into(),
            variables: json!({ "id": subject }),
        })?;
        match (close, data.node) {
            (Close::Issue(_), Some(item @ CloseItem::Issue(_)))
            | (Close::PullRequest, Some(item @ CloseItem::PullRequest(_))) => Ok(item.facts()),
            _ => Err(Error::new(
                ErrorKind::NotFound,
                "GitHub no longer returns the requested item.",
            )),
        }
    }
}

#[cfg(test)]
mod tests;
