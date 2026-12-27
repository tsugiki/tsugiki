//! The description and recent comments of one Issue or PR, as GitHub renders them. Only the Issue view and
//! the PR view's Conversation show them, so Tsugiki asks when one opens and while it's on screen. A refresh
//! reads ahead only the Conversations of the PRs in Reach (ADR 0015).

use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer};
use serde_json::json;
use time::OffsetDateTime;

use super::issues::StateReason;
use super::labels::LabelWire;
use super::pull_requests::{Person, RateLimit};
use super::references::NamedRepository;
use super::{GitHub, RATE_LIMIT_FIELDS, Request, Selection};
use crate::error::{Error, ErrorKind};
use crate::facts::issue_content::{
    Comment, CommentId, CommitReference, HiddenReason, IssueComment, IssueContent, IssueEvent,
    IssueEventKind, Reference,
};
use crate::facts::pull_requests::NodeId;
use crate::facts::unsent::PostedId;
use crate::login::Login;
use crate::repository::RepositoryName;

/// Whose conversation a query reads. GitHub gives an Issue and a PR the same description and comments, and
/// a PR its Reviews as well.
#[derive(Debug, Clone, Copy)]
pub(super) enum Thread {
    Issue,
    PullRequest,
    /// A PR's Conversation read ahead without its checks.
    PullRequestConversation,
}

impl Thread {
    const fn operation(self) -> &'static str {
        match self {
            Self::Issue => "FetchIssueContent",
            Self::PullRequest | Self::PullRequestConversation => "FetchPullRequestContent",
        }
    }

    /// The field of `repository` that holds it.
    const fn field(self) -> &'static str {
        match self {
            Self::Issue => "issue",
            Self::PullRequest | Self::PullRequestConversation => "pullRequest",
        }
    }

    const fn noun(self) -> &'static str {
        match self {
            Self::Issue => "Issue",
            Self::PullRequest | Self::PullRequestConversation => "PR",
        }
    }

    pub(super) const fn with_checks(self) -> bool {
        matches!(self, Self::PullRequest)
    }

    fn more_fields(self) -> String {
        match self {
            Self::Issue => EVENTS_FIELDS.to_owned(),
            Self::PullRequest | Self::PullRequestConversation => format!(
                "{} {}",
                super::pull_request_content::REVIEW_FIELDS,
                super::checks::detailed_fields()
            ),
        }
    }

    /// The variables of `query`. Only a PR's query declares `withChecks`, so only it passes the variable.
    fn variables(self, repository: &RepositoryName, number: u32) -> serde_json::Value {
        match self {
            Self::Issue => json!({
                "owner": repository.owner(),
                "name": repository.name(),
                "number": number,
            }),
            Self::PullRequest | Self::PullRequestConversation => json!({
                "owner": repository.owner(),
                "name": repository.name(),
                "number": number,
                "withChecks": self.with_checks(),
            }),
        }
    }

    /// The query for `number`'s Conversation. A PR's query asks for its last commit's checks only when its
    /// `withChecks` variable is true, so a read-ahead that doesn't need them skips them.
    pub(super) fn query(self) -> String {
        match self {
            Self::Issue => format!(
                "query {}($owner: String!, $name: String!, $number: Int!) {{ \
                 repository(owner: $owner, name: $name) {{ {}(number: $number) {{ {CONVERSATION_FIELDS}{} }} }} \
                 {RATE_LIMIT_FIELDS} }} {COMMENT_FRAGMENT}",
                self.operation(),
                self.field(),
                self.more_fields(),
            ),
            Self::PullRequest | Self::PullRequestConversation => format!(
                "query {}($owner: String!, $name: String!, $number: Int!, $withChecks: Boolean!) {{ \
                 repository(owner: $owner, name: $name) {{ {}(number: $number) {{ {CONVERSATION_FIELDS}{} }} }} \
                 {RATE_LIMIT_FIELDS} }} {COMMENT_FRAGMENT} {}",
                self.operation(),
                self.field(),
                self.more_fields(),
                super::pull_request_content::THREAD_STATE_FRAGMENT,
            ),
        }
    }
}

/// The fields an Issue and a PR share: its ID, which a write names it by, the description's raw Markdown
/// and whether the user may edit it, which an edit of its title or body opens and the view gates on
/// (#1328), the rendering, when it was opened, and the last 30 comments.
pub(super) const CONVERSATION_FIELDS: &str = "id body viewerCanUpdate bodyHTML createdAt \
                                              comments(last: 30) { totalCount \
                                              nodes { ...ConversationComment } }";

const COMMENT_FRAGMENT: &str = "fragment ConversationComment on IssueComment { id fullDatabaseId \
    body author { login } createdAt bodyHTML isMinimized minimizedReason }";

pub(crate) const ADDED_COMMENT: Selection<'_> = Selection {
    payload: "{ commentEdge { node { ...ConversationComment } } }",
    fragments: COMMENT_FRAGMENT,
};

/// The payload and fragment of a mutation that edits a posted Conversation comment (#1327).
pub(crate) const UPDATED_ISSUE_COMMENT: Selection<'_> = Selection {
    payload: "{ issueComment { ...ConversationComment } }",
    fragments: COMMENT_FRAGMENT,
};

/// The payload of a mutation that edits an Issue's title or body (#1328).
pub(crate) const UPDATED_ISSUE: Selection<'_> = Selection {
    payload: "{ issue { id title body bodyHTML updatedAt viewerCanUpdate } }",
    fragments: "",
};

/// The payload of a mutation that edits a PR's title or body (#1328).
pub(crate) const UPDATED_PULL_REQUEST: Selection<'_> = Selection {
    payload: "{ pullRequest { id title body bodyHTML updatedAt viewerCanUpdate } }",
    fragments: "",
};

/// GitHub can answer the mutation with a null payload, edge or node.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AddedComment {
    add_comment: Option<CommentPayload>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommentPayload {
    comment_edge: Option<CommentEdge>,
}

#[derive(Deserialize)]
struct CommentEdge {
    node: Option<CommentWire>,
}

impl AddedComment {
    pub(crate) fn comment(self) -> Result<IssueComment, Error> {
        self.add_comment
            .and_then(|payload| payload.comment_edge)
            .and_then(|edge| edge.node)
            .map(IssueComment::from)
            .ok_or_else(|| Error::new(ErrorKind::QueryRefused, "GitHub returned no comment."))
    }
}

/// GitHub's answer to a mutation that edits a posted Conversation comment (#1327).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdatedIssueCommentAnswer {
    update_issue_comment: Option<UpdatedIssueCommentPayload>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdatedIssueCommentPayload {
    issue_comment: Option<CommentWire>,
}

impl UpdatedIssueCommentAnswer {
    /// The accepted edit of `comment` to `body`, or why GitHub's answer confirms nothing.
    pub(crate) fn accepted(
        self,
        (comment, body): (&PostedId, &str),
    ) -> Result<IssueComment, Error> {
        let unconfirmed = || {
            Error::new(
                ErrorKind::WriteOutcomeUnknown,
                "GitHub returned a comment that doesn't confirm the edit.",
            )
        };
        let wire = self
            .update_issue_comment
            .and_then(|payload| payload.issue_comment)
            .ok_or_else(unconfirmed)?;
        if wire.id.as_ref() != Some(comment)
            || super::pull_request_content::normalized_markdown(&wire.body)
                != super::pull_request_content::normalized_markdown(body)
        {
            return Err(unconfirmed());
        }
        Ok(IssueComment::from(wire))
    }
}

/// One item of an accepted title or body edit, or of its read-back (#1328).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItemWire {
    id: NodeId,
    title: String,
    #[serde(default)]
    body: String,
    #[serde(rename = "bodyHTML")]
    body_html: String,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
    #[serde(default)]
    viewer_can_update: bool,
}

/// The accepted edit of an item's title and body, as [`crate::store::AcceptedItemEdit`] keeps it (#1328).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AcceptedItemEdit {
    pub(crate) title: String,
    pub(crate) body: String,
    pub(crate) body_html: String,
    pub(crate) can_edit: bool,
    pub(crate) updated_at: OffsetDateTime,
}

impl From<ItemWire> for AcceptedItemEdit {
    fn from(wire: ItemWire) -> Self {
        Self {
            title: wire.title,
            body: wire.body,
            body_html: wire.body_html,
            can_edit: wire.viewer_can_update,
            updated_at: wire.updated_at,
        }
    }
}

/// The item an accepted edit names, or nothing when GitHub returned a different or no item.
fn confirm_item(
    wire: Option<ItemWire>,
    (subject, title, body): (&NodeId, &str, &str),
) -> Result<AcceptedItemEdit, Error> {
    let unconfirmed = || {
        Error::new(
            ErrorKind::WriteOutcomeUnknown,
            "GitHub returned an item that doesn't confirm the edit.",
        )
    };
    let wire = wire.ok_or_else(unconfirmed)?;
    if wire.id != *subject
        || super::pull_request_content::normalized_markdown(&wire.title)
            != super::pull_request_content::normalized_markdown(title)
        || super::pull_request_content::normalized_markdown(&wire.body)
            != super::pull_request_content::normalized_markdown(body)
    {
        return Err(unconfirmed());
    }
    Ok(AcceptedItemEdit::from(wire))
}

/// GitHub's answer to a mutation that edits an Issue's title or body (#1328).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdatedIssueAnswer {
    update_issue: Option<UpdatedIssuePayload>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdatedIssuePayload {
    issue: Option<ItemWire>,
}

impl UpdatedIssueAnswer {
    /// The accepted edit of `subject` to `title` and `body`, or why GitHub's answer confirms nothing.
    pub(crate) fn accepted(
        self,
        (subject, title, body): (&NodeId, &str, &str),
    ) -> Result<AcceptedItemEdit, Error> {
        confirm_item(
            self.update_issue.and_then(|payload| payload.issue),
            (subject, title, body),
        )
    }
}

/// GitHub's answer to a mutation that edits a PR's title or body (#1328).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdatedPullRequestAnswer {
    update_pull_request: Option<UpdatedPullRequestPayload>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdatedPullRequestPayload {
    pull_request: Option<ItemWire>,
}

impl UpdatedPullRequestAnswer {
    /// The accepted edit of `subject` to `title` and `body`, or why GitHub's answer confirms nothing.
    pub(crate) fn accepted(
        self,
        (subject, title, body): (&NodeId, &str, &str),
    ) -> Result<AcceptedItemEdit, Error> {
        confirm_item(
            self.update_pull_request
                .and_then(|payload| payload.pull_request),
            (subject, title, body),
        )
    }
}

/// The events the Issue view shows, the last 30 of the kinds it draws, in time order (#1067). They come from
/// `timelineItems`, whose own connection keeps the count of the older ones GitHub still holds.
pub(super) const EVENTS_FIELDS: &str = "events: timelineItems(last: 30, itemTypes: [\
     CROSS_REFERENCED_EVENT, REFERENCED_EVENT, CONNECTED_EVENT, DISCONNECTED_EVENT, LABELED_EVENT, \
     UNLABELED_EVENT, ASSIGNED_EVENT, UNASSIGNED_EVENT, CLOSED_EVENT, REOPENED_EVENT, RENAMED_TITLE_EVENT]) \
     { totalCount nodes { __typename \
     ... on CrossReferencedEvent { createdAt actor { login } source { __typename \
       ... on Issue { number title url repository { nameWithOwner } } \
       ... on PullRequest { number title url repository { nameWithOwner } } } } \
     ... on ReferencedEvent { createdAt actor { login } commit { abbreviatedOid messageHeadline url } } \
     ... on ConnectedEvent { createdAt actor { login } source { __typename \
       ... on Issue { number title url repository { nameWithOwner } } \
       ... on PullRequest { number title url repository { nameWithOwner } } } subject { __typename \
       ... on Issue { number title url repository { nameWithOwner } } \
       ... on PullRequest { number title url repository { nameWithOwner } } } } \
     ... on DisconnectedEvent { createdAt actor { login } source { __typename \
       ... on Issue { number title url repository { nameWithOwner } } \
       ... on PullRequest { number title url repository { nameWithOwner } } } subject { __typename \
       ... on Issue { number title url repository { nameWithOwner } } \
       ... on PullRequest { number title url repository { nameWithOwner } } } } \
     ... on LabeledEvent { createdAt actor { login } label { name } } \
     ... on UnlabeledEvent { createdAt actor { login } label { name } } \
     ... on AssignedEvent { createdAt actor { login } assignee { ... on User { login } \
       ... on Bot { login } ... on Organization { login } ... on Mannequin { login } } } \
     ... on UnassignedEvent { createdAt actor { login } assignee { ... on User { login } \
       ... on Bot { login } ... on Organization { login } ... on Mannequin { login } } } \
     ... on ClosedEvent { createdAt actor { login } stateReason } \
     ... on ReopenedEvent { createdAt actor { login } } \
     ... on RenamedTitleEvent { createdAt actor { login } previousTitle } } }";

/// GitHub's `BigInt`, such as a `fullDatabaseId`, which it sends as a string of digits. Its `databaseId` is
/// a 32-bit `Int`, too small for the numbers of comments and Reviews today. Nothing, for null.
pub(super) fn big_int<'de, D: Deserializer<'de>>(answer: D) -> Result<Option<u64>, D::Error> {
    let Some(digits) = Option::<String>::deserialize(answer)? else {
        return Ok(None);
    };
    let number = digits.parse().map_err(|cause| {
        D::Error::custom(format!(
            "GitHub's BigInt {digits:?} isn't a number: {cause}"
        ))
    })?;
    Ok(Some(number))
}

/// GitHub's word on whether a comment, a Review or a thread's first comment is hidden, and the reason.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MinimizedWire {
    is_minimized: bool,
    minimized_reason: Option<String>,
}

impl MinimizedWire {
    /// The reason GitHub gives in `minimizedReason`, which it spells in lower case, as "off-topic". Nothing
    /// for a comment that isn't hidden.
    pub(super) fn reason(&self) -> Option<HiddenReason> {
        if !self.is_minimized {
            return None;
        }
        let reason = self.minimized_reason.as_deref().unwrap_or_default();
        Some(
            match reason.to_ascii_lowercase().replace('_', "-").as_str() {
                "abuse" => HiddenReason::Abuse,
                "off-topic" => HiddenReason::OffTopic,
                "outdated" => HiddenReason::Outdated,
                "resolved" => HiddenReason::Resolved,
                "duplicate" => HiddenReason::Duplicate,
                "spam" => HiddenReason::Spam,
                _ => HiddenReason::Unstated,
            },
        )
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommentWire {
    #[serde(default)]
    id: Option<PostedId>,
    #[serde(default, deserialize_with = "big_int")]
    full_database_id: Option<u64>,
    #[serde(default)]
    body: String,
    author: Option<Person>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(rename = "bodyHTML")]
    body_html: String,
    #[serde(flatten)]
    minimized: MinimizedWire,
}

impl From<CommentWire> for IssueComment {
    fn from(wire: CommentWire) -> Self {
        Self {
            id: wire.full_database_id.map(CommentId::new),
            comment: Comment {
                author: wire.author.map(|person| person.login),
                created_at: wire.created_at,
                body_html: wire.body_html,
                hidden: wire.minimized.reason(),
            },
            body: wire.body,
            node: wire.id,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommentsWire {
    total_count: u32,
    nodes: Vec<Option<CommentWire>>,
}

/// A PR or an Issue that kind of event points at. Both carry the same fields, so the kind only says whether
/// a hand link names a PR.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubjectWire {
    #[serde(rename = "__typename")]
    kind: SubjectKind,
    number: u32,
    title: String,
    url: String,
    repository: NamedRepository,
}

#[derive(Deserialize)]
enum SubjectKind {
    Issue,
    PullRequest,
}

impl SubjectWire {
    fn reference(self) -> Reference {
        Reference {
            repository: self.repository.name_with_owner,
            number: self.number,
            title: self.title,
            url: self.url,
        }
    }

    fn is_pull_request(&self) -> bool {
        matches!(self.kind, SubjectKind::PullRequest)
    }
}

/// The PR of a hand link. GitHub puts the PR on one side of the event, so this names whichever side is one.
fn linked(source: SubjectWire, subject: SubjectWire) -> Reference {
    if source.is_pull_request() {
        source.reference()
    } else {
        subject.reference()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommitReferenceWire {
    abbreviated_oid: String,
    message_headline: String,
    url: String,
}

/// One item of the Issue's `timelineItems`, of the kinds [`EVENTS_FIELDS`] asks for.
#[derive(Deserialize)]
#[expect(
    clippy::enum_variant_names,
    reason = "GitHub's `__typename` names each kind, and each ends with Event"
)]
#[serde(tag = "__typename", rename_all_fields = "camelCase")]
enum EventWire {
    CrossReferencedEvent {
        #[serde(with = "time::serde::rfc3339")]
        created_at: OffsetDateTime,
        actor: Option<Person>,
        source: SubjectWire,
    },
    ReferencedEvent {
        #[serde(with = "time::serde::rfc3339")]
        created_at: OffsetDateTime,
        actor: Option<Person>,
        commit: Option<CommitReferenceWire>,
    },
    ConnectedEvent {
        #[serde(with = "time::serde::rfc3339")]
        created_at: OffsetDateTime,
        actor: Option<Person>,
        source: SubjectWire,
        subject: SubjectWire,
    },
    DisconnectedEvent {
        #[serde(with = "time::serde::rfc3339")]
        created_at: OffsetDateTime,
        actor: Option<Person>,
        source: SubjectWire,
        subject: SubjectWire,
    },
    LabeledEvent {
        #[serde(with = "time::serde::rfc3339")]
        created_at: OffsetDateTime,
        actor: Option<Person>,
        label: LabelWire,
    },
    UnlabeledEvent {
        #[serde(with = "time::serde::rfc3339")]
        created_at: OffsetDateTime,
        actor: Option<Person>,
        label: LabelWire,
    },
    AssignedEvent {
        #[serde(with = "time::serde::rfc3339")]
        created_at: OffsetDateTime,
        actor: Option<Person>,
        assignee: Option<Person>,
    },
    UnassignedEvent {
        #[serde(with = "time::serde::rfc3339")]
        created_at: OffsetDateTime,
        actor: Option<Person>,
        assignee: Option<Person>,
    },
    ClosedEvent {
        #[serde(with = "time::serde::rfc3339")]
        created_at: OffsetDateTime,
        actor: Option<Person>,
        state_reason: Option<StateReason>,
    },
    ReopenedEvent {
        #[serde(with = "time::serde::rfc3339")]
        created_at: OffsetDateTime,
        actor: Option<Person>,
    },
    RenamedTitleEvent {
        #[serde(with = "time::serde::rfc3339")]
        created_at: OffsetDateTime,
        actor: Option<Person>,
        previous_title: String,
    },
}

impl EventWire {
    #[expect(
        clippy::too_many_lines,
        reason = "each wire variant maps to its event kind in one table, so a new variant's mapping is reviewed in one place"
    )]
    fn event(self) -> Option<IssueEvent> {
        let (created_at, actor, kind) = match self {
            Self::CrossReferencedEvent {
                created_at,
                actor,
                source,
            } => (
                created_at,
                actor,
                IssueEventKind::CrossReferenced {
                    reference: source.reference(),
                },
            ),
            Self::ReferencedEvent {
                created_at,
                actor,
                commit,
            } => {
                // The commit a reference named can have gone, and the line has nothing to say without it.
                let commit = commit?;
                (
                    created_at,
                    actor,
                    IssueEventKind::Referenced {
                        commit: CommitReference {
                            sha: commit.abbreviated_oid,
                            message: commit.message_headline,
                            url: commit.url,
                        },
                    },
                )
            }
            Self::ConnectedEvent {
                created_at,
                actor,
                source,
                subject,
            } => (
                created_at,
                actor,
                IssueEventKind::Connected {
                    reference: linked(source, subject),
                },
            ),
            Self::DisconnectedEvent {
                created_at,
                actor,
                source,
                subject,
            } => (
                created_at,
                actor,
                IssueEventKind::Disconnected {
                    reference: linked(source, subject),
                },
            ),
            Self::LabeledEvent {
                created_at,
                actor,
                label,
            } => (
                created_at,
                actor,
                IssueEventKind::Labeled { label: label.name },
            ),
            Self::UnlabeledEvent {
                created_at,
                actor,
                label,
            } => (
                created_at,
                actor,
                IssueEventKind::Unlabeled { label: label.name },
            ),
            Self::AssignedEvent {
                created_at,
                actor,
                assignee,
            } => (
                created_at,
                actor,
                IssueEventKind::Assigned {
                    assignee: assignee.map(|assignee| assignee.login),
                },
            ),
            Self::UnassignedEvent {
                created_at,
                actor,
                assignee,
            } => (
                created_at,
                actor,
                IssueEventKind::Unassigned {
                    assignee: assignee.map(|assignee| assignee.login),
                },
            ),
            Self::ClosedEvent {
                created_at,
                actor,
                state_reason,
            } => (
                created_at,
                actor,
                IssueEventKind::Closed {
                    completed: !matches!(
                        state_reason,
                        Some(StateReason::NotPlanned | StateReason::Duplicate)
                    ),
                },
            ),
            Self::ReopenedEvent { created_at, actor } => {
                (created_at, actor, IssueEventKind::Reopened)
            }
            Self::RenamedTitleEvent {
                created_at,
                actor,
                previous_title,
            } => (
                created_at,
                actor,
                IssueEventKind::Renamed { previous_title },
            ),
        };
        Some(IssueEvent {
            actor: actor.map(|actor| actor.login),
            created_at,
            kind,
        })
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct EventsWire {
    total_count: u32,
    #[serde(default)]
    nodes: Vec<Option<EventWire>>,
}

/// The answer to [`CONVERSATION_FIELDS`].
#[derive(Deserialize)]
pub(super) struct IssueWire {
    id: NodeId,
    /// The description's raw Markdown, which an edit opens (#1328). Absent in answers recorded before
    /// Tsugiki asked for it, until the next read.
    #[serde(default)]
    body: String,
    /// Whether GitHub lets the user edit this item's title and description (#1328).
    #[serde(default)]
    viewer_can_update: bool,
    #[serde(rename = "bodyHTML")]
    body_html: String,
    #[serde(rename = "createdAt", with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    comments: CommentsWire,
    /// A PR's query asks for no events, so its Conversation keeps none until an Issue's ticket adds them.
    #[serde(default)]
    events: EventsWire,
}

impl From<IssueWire> for IssueContent {
    fn from(wire: IssueWire) -> Self {
        let comments: Vec<IssueComment> = wire
            .comments
            .nodes
            .into_iter()
            .flatten()
            .map(IssueComment::from)
            .collect();
        let held = u32::try_from(comments.len()).unwrap_or(u32::MAX);
        // A referenced event whose commit GitHub no longer has is dropped, but it was still one of the
        // events this read brought, so it doesn't count as an older one.
        let fetched_events = wire.events.nodes.iter().flatten().count();
        let events: Vec<IssueEvent> = wire
            .events
            .nodes
            .into_iter()
            .flatten()
            .filter_map(EventWire::event)
            .collect();
        let held_events = u32::try_from(fetched_events).unwrap_or(u32::MAX);
        Self {
            id: Some(wire.id),
            body: wire.body,
            can_edit: wire.viewer_can_update,
            body_html: wire.body_html,
            comments,
            earlier_comments: wire.comments.total_count.saturating_sub(held),
            events,
            earlier_events: wire.events.total_count.saturating_sub(held_events),
            opened_at: Some(wire.created_at),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReadBackComment {
    #[serde(flatten)]
    comment: CommentWire,
    viewer_did_author: bool,
}

/// Criteria used by #396 and #397 read-back to match a Conversation comment on GitHub.
pub(crate) struct CommentMatch<'a> {
    pub(crate) body: &'a str,
    pub(crate) since: OffsetDateTime,
    pub(crate) account: Option<&'a Login>,
}

impl GitHub {
    /// Looks for a comment matching `expected` on `subject` (#396, #397).
    #[expect(
        clippy::too_many_lines,
        reason = "the paging loop reads its own wire types and cursor in one scenario; splitting it would hide the page order"
    )]
    pub(crate) fn find_posted_comment(
        &self,
        subject: &NodeId,
        expected: CommentMatch<'_>,
    ) -> Result<Option<IssueComment>, Error> {
        #[derive(Deserialize)]
        struct Data {
            node: Option<Subject>,
        }
        #[derive(Deserialize)]
        struct Subject {
            comments: Connection,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Connection {
            nodes: Vec<Option<ReadBackComment>>,
            page_info: PageInfo,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct PageInfo {
            has_previous_page: bool,
            start_cursor: Option<String>,
        }

        let comments = "comments(last: 30, before: $before) {
            nodes { ...ConversationComment body viewerDidAuthor }
            pageInfo { hasPreviousPage startCursor }
        }";
        let query = format!(
            "query ReadBackComment($id: ID!, $before: String) {{ node(id: $id) {{
                ... on Issue {{ {comments} }}
                ... on PullRequest {{ {comments} }}
            }} {RATE_LIMIT_FIELDS} }} {COMMENT_FRAGMENT}"
        );
        let mut before = None;
        loop {
            let Data { node } = self.query(&Request {
                operation: "ReadBackComment",
                query: query.as_str().into(),
                variables: json!({ "id": subject, "before": before }),
            })?;
            let Some(Subject { comments }) = node else {
                return Err(Error::new(
                    ErrorKind::NotFound,
                    "GitHub no longer returns the Conversation.",
                ));
            };
            for candidate in comments.nodes.into_iter().rev().flatten() {
                if candidate.comment.created_at < expected.since {
                    return Ok(None);
                }
                let authored = match expected.account {
                    Some(login) => candidate
                        .comment
                        .author
                        .as_ref()
                        .is_some_and(|author| &author.login == login),
                    None => candidate.viewer_did_author,
                };
                if authored && candidate.comment.body == expected.body {
                    return Ok(Some(candidate.comment.into()));
                }
            }
            if !comments.page_info.has_previous_page {
                return Ok(None);
            }
            let cursor = comments.page_info.start_cursor;
            if cursor.is_none() || cursor == before {
                return Err(Error::new(
                    ErrorKind::QueryRefused,
                    "GitHub returned no earlier comment page.",
                ));
            }
            before = cursor;
        }
    }

    /// Reads posted Conversation comment `comment` back by its node ID after an edit whose outcome was
    /// unknown (#1327). Gives nothing when GitHub no longer returns that comment.
    pub(crate) fn read_back_issue_comment(
        &self,
        comment: &PostedId,
    ) -> Result<Option<IssueComment>, Error> {
        #[derive(Deserialize)]
        struct Data {
            node: Option<CommentNode>,
        }
        #[derive(Deserialize)]
        #[serde(tag = "__typename")]
        enum CommentNode {
            IssueComment(Box<CommentWire>),
            #[serde(other)]
            Other,
        }
        let query = format!(
            "query ReadBackIssueComment($id: ID!) {{ node(id: $id) {{ __typename ... on \
             IssueComment {{ ...ConversationComment }} }} {RATE_LIMIT_FIELDS} }} {COMMENT_FRAGMENT}"
        );
        let Data { node } = self.query(&Request {
            operation: "ReadBackIssueComment",
            query: query.as_str().into(),
            variables: json!({ "id": comment.node() }),
        })?;
        match node {
            Some(CommentNode::IssueComment(wire)) => {
                let wire = *wire;
                if wire.id.as_ref() != Some(comment) {
                    return Err(Error::new(
                        ErrorKind::QueryRefused,
                        "GitHub returned another comment.",
                    ));
                }
                Ok(Some(IssueComment::from(wire)))
            }
            _ => Ok(None),
        }
    }

    /// Reads item `subject` back by its node ID after a title or body edit whose outcome was unknown
    /// (#1328). Gives nothing when GitHub no longer returns that item, and refuses an answer that names
    /// another item.
    pub(crate) fn read_back_item(
        &self,
        subject: &NodeId,
    ) -> Result<Option<AcceptedItemEdit>, Error> {
        #[derive(Deserialize)]
        struct Data {
            node: Option<ItemNode>,
        }
        #[derive(Deserialize)]
        #[serde(tag = "__typename")]
        enum ItemNode {
            Issue(Box<ItemWire>),
            PullRequest(Box<ItemWire>),
            #[serde(other)]
            Other,
        }
        let fields = "id title body bodyHTML updatedAt viewerCanUpdate";
        let query = format!(
            "query ReadBackItem($id: ID!) {{ node(id: $id) {{ __typename ... on Issue {{ {fields} }} \
             ... on PullRequest {{ {fields} }} }} {RATE_LIMIT_FIELDS} }}"
        );
        let Data { node } = self.query(&Request {
            operation: "ReadBackItem",
            query: query.as_str().into(),
            variables: json!({ "id": subject }),
        })?;
        match node {
            Some(ItemNode::Issue(wire) | ItemNode::PullRequest(wire)) => {
                let wire = *wire;
                if wire.id != *subject {
                    return Err(Error::new(
                        ErrorKind::QueryRefused,
                        "GitHub returned another item.",
                    ));
                }
                Ok(Some(AcceptedItemEdit::from(wire)))
            }
            _ => Ok(None),
        }
    }

    /// The description and recent comments of Issue `number`.
    ///
    /// # Errors
    ///
    /// Returns `ErrorKind::Offline` when GitHub can't be reached, `ErrorKind::CertificateDates` when its
    /// certificate dates don't fit this computer's clock, `ErrorKind::Unauthorized` when it refuses the
    /// token, `ErrorKind::RateLimited` when the rate limit holds or refuses the request,
    /// `ErrorKind::QueryRefused` when GitHub refuses the query, and `ErrorKind::Internal` when GitHub
    /// sends an answer Tsugiki can't read or parse.
    ///
    /// Returns `ErrorKind::NotFound` when `repository` doesn't exist or the token can't see it, or when
    /// `repository` has no Issue `#number` that the token can see.
    pub fn issue_content(
        &self,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<IssueContent, Error> {
        let (wire, _points): (IssueWire, RateLimit) =
            self.conversation(Thread::Issue, repository, number)?;
        Ok(wire.into())
    }

    /// The content of `thread` `number`, as `W` reads it, and the points GitHub has left.
    pub(super) fn conversation<W: DeserializeOwned>(
        &self,
        thread: Thread,
        repository: &RepositoryName,
        number: u32,
    ) -> Result<(W, RateLimit), Error> {
        #[derive(Deserialize)]
        #[serde(bound = "W: DeserializeOwned", rename_all = "camelCase")]
        struct Data<W> {
            repository: RepositoryWire<W>,
            rate_limit: RateLimit,
        }
        #[derive(Deserialize)]
        #[serde(bound = "W: DeserializeOwned")]
        struct RepositoryWire<W> {
            #[serde(alias = "pullRequest")]
            issue: Option<W>,
        }
        let variables = thread.variables(repository, number);
        let data: Data<W> = self.query(&Request {
            operation: thread.operation(),
            query: thread.query().into(),
            variables,
        })?;
        let read = data.repository.issue.ok_or_else(|| {
            Error::new(
                ErrorKind::NotFound,
                &format!("GitHub has no {} #{number} in {repository}.", thread.noun()),
            )
        })?;
        Ok((read, data.rate_limit))
    }
}

#[cfg(test)]
mod tests;
