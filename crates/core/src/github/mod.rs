//! Tsugiki's GitHub client. It talks through a [`Transport`], so tests replay recorded answers (ADR 0009).

pub mod activity;
pub mod checks;
pub mod clock;
pub(crate) mod close;
pub mod filters;
mod gate;
mod https;
pub mod in_flight;
pub mod issue_content;
pub mod issues;
pub mod item;
pub mod labels;
pub mod live;
pub mod points;
pub mod pull_request_content;
pub mod pull_requests;
pub mod record;
pub mod references;
pub mod refresh;
pub mod replay;
pub mod window;

use std::borrow::Cow;
use std::cell::{Cell, RefCell};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use time::{Date, Duration, OffsetDateTime};

use crate::error::{Error, ErrorKind};
use crate::facts::CommitSha;
use crate::facts::pull_request_content::{NewThreadStart, NewThreadTarget, Side};
use crate::facts::pull_requests::SubmitEvent;
use crate::github::clock::{GitHubClock, skew_warning};
use crate::github::gate::{Gate, Hold};
use crate::github::in_flight::{AnnounceInFlight, Asking};
use crate::github::points::HourPoints;
use crate::github::pull_requests::RateLimit;
use crate::login::Login;
use crate::read_only::WritableRepository;
use crate::repository::{
    FoundRepository, RepositoryCounts, RepositoryName, Visibility, WINDOW_DAYS,
};
use crate::token::{Token, TokenFrom, TokenKind, WriteScope};
use tsugiki_token::{DiffSide, NodeId, ReviewLine, ReviewThreadTarget, SubmitReviewEvent};
pub use tsugiki_token::{IssueCloseReason, RestPath, Selection, Write};

/// A write to an Issue or a PR, short of the item's ID, which [`Write`] names it by. The client takes the ID
/// from the [`WritableRepository`] the write goes to, so no write can name another Repository's item. A
/// review thread's write names the thread by its own node ID instead, which the store's content of the item
/// holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToItem {
    /// A comment on an Issue, or on a PR's Conversation.
    AddComment {
        body: String,
    },
    CloseIssue(IssueCloseReason),
    ClosePullRequest,
    /// Resolves a PR's review thread `thread`.
    ResolveReviewThread {
        thread: NodeId,
    },
    /// Unresolves a PR's review thread `thread`.
    UnresolveReviewThread {
        thread: NodeId,
    },
    /// Marks file `path` of a PR as Viewed.
    MarkFileAsViewed {
        path: String,
    },
    /// Takes the Viewed mark off file `path` of a PR.
    UnmarkFileAsViewed {
        path: String,
    },
    /// Starts an empty Pending review on the PR for `commit_oid`, when it has none (#409).
    StartReview {
        commit_oid: Option<CommitSha>,
    },
    /// Adds a review thread at `target` to the PR's Pending review, or starts one.
    AddReviewThread {
        target: NewThreadTarget,
        body: String,
    },
    /// Adds a line or range thread and submits it as a `COMMENT` Review at once (#419). A line
    /// or range by construction: GitHub's new-review `threads` input has no whole-file subject
    /// type, so the caller refuses a whole-file target before building this.
    CommentNowThread {
        commit_oid: CommitSha,
        path: String,
        side: Side,
        line: u32,
        start: Option<NewThreadStart>,
        body: String,
    },
    /// Adds a reply to review thread `thread` in Pending review `review` (#409), or with no
    /// `review` named, straight out when none is open (#419).
    AddReviewThreadReply {
        review: Option<NodeId>,
        thread: NodeId,
        body: String,
    },
    /// Submits Pending review `review` on the PR as `event`, with an optional summary `body` (#402).
    SubmitReview {
        review: NodeId,
        event: SubmitEvent,
        body: Option<String>,
    },
    /// Adds a Review to the PR and submits it as `event` at once, with an optional summary `body`
    /// (#1308).
    SubmitNewReview {
        event: SubmitEvent,
        body: Option<String>,
    },
    /// Deletes Pending review `review` and its drafts (#416).
    DeleteReview {
        review: NodeId,
    },
    /// Deletes review comment `comment`, such as a draft in the user's Pending review.
    DeleteReviewComment {
        comment: NodeId,
    },
    /// Changes review comment `comment`'s text to `body` (#417).
    UpdateReviewComment {
        comment: NodeId,
        body: String,
    },
    /// Changes Conversation comment `comment`'s text to `body` (#1327).
    UpdateIssueComment {
        comment: NodeId,
        body: String,
    },
    /// Changes the Issue's title to `title` and its body to `body`; a `None` leaves that part (#1328).
    UpdateIssue {
        title: Option<String>,
        body: Option<String>,
    },
    /// Changes the PR's title to `title` and its body to `body`; a `None` leaves that part (#1328).
    UpdatePullRequest {
        title: Option<String>,
        body: Option<String>,
    },
}

impl ToItem {
    /// The write that does this to the item GitHub knows as `subject`.
    #[expect(
        clippy::too_many_lines,
        reason = "each write kind maps to its token write here, so a new kind is reviewed in one place"
    )]
    fn on(self, subject: NodeId) -> Write {
        match self {
            Self::AddComment { body } => Write::AddComment { subject, body },
            Self::CloseIssue(reason) => Write::CloseIssue { subject, reason },
            Self::ClosePullRequest => Write::ClosePullRequest { subject },
            Self::ResolveReviewThread { thread } => Write::ResolveReviewThread { thread },
            Self::UnresolveReviewThread { thread } => Write::UnresolveReviewThread { thread },
            Self::MarkFileAsViewed { path } => Write::MarkFileAsViewed {
                pull_request: subject,
                path,
            },
            Self::UnmarkFileAsViewed { path } => Write::UnmarkFileAsViewed {
                pull_request: subject,
                path,
            },
            Self::StartReview { commit_oid } => Write::StartPendingPullRequestReview {
                pull_request: subject,
                commit_oid: commit_oid.map(|sha| sha.as_str().to_owned()),
            },
            Self::AddReviewThread { target, body } => Write::AddPullRequestReviewThread {
                pull_request: subject,
                target: review_target(target),
                body,
            },
            Self::CommentNowThread {
                commit_oid,
                path,
                side,
                line,
                start,
                body,
            } => Write::CommentNowPullRequestReview {
                pull_request: subject,
                commit_oid: commit_oid.as_str().to_owned(),
                path,
                start: start.map(|start| ReviewLine {
                    side: review_side(start.side),
                    line: start.line,
                }),
                end: ReviewLine {
                    side: review_side(side),
                    line,
                },
                body,
            },
            Self::AddReviewThreadReply {
                review,
                thread,
                body,
            } => Write::AddPullRequestReviewThreadReply {
                review,
                thread,
                body,
            },
            Self::SubmitReview {
                review,
                event,
                body,
            } => Write::SubmitPendingPullRequestReview {
                pull_request: subject,
                review,
                event: submit_event(event),
                body,
            },
            Self::SubmitNewReview { event, body } => Write::AddAndSubmitPullRequestReview {
                pull_request: subject,
                event: submit_event(event),
                body,
            },
            Self::DeleteReview { review } => Write::DeletePendingPullRequestReview { review },
            Self::DeleteReviewComment { comment } => {
                Write::DeletePullRequestReviewComment { comment }
            }
            Self::UpdateReviewComment { comment, body } => {
                Write::UpdatePullRequestReviewComment { comment, body }
            }
            Self::UpdateIssueComment { comment, body } => {
                Write::UpdateIssueComment { comment, body }
            }
            Self::UpdateIssue { title, body } => Write::UpdateIssue {
                subject,
                title,
                body,
            },
            Self::UpdatePullRequest { title, body } => Write::UpdatePullRequest {
                pull_request: subject,
                title,
                body,
            },
        }
    }
}

fn submit_event(event: SubmitEvent) -> SubmitReviewEvent {
    match event {
        SubmitEvent::Approve => SubmitReviewEvent::Approve,
        SubmitEvent::RequestChanges => SubmitReviewEvent::RequestChanges,
        SubmitEvent::Comment => SubmitReviewEvent::Comment,
    }
}

fn review_side(side: Side) -> DiffSide {
    match side {
        Side::Left => DiffSide::Left,
        Side::Right => DiffSide::Right,
    }
}

fn review_target(target: NewThreadTarget) -> ReviewThreadTarget {
    match target {
        NewThreadTarget::File { path } => ReviewThreadTarget::File { path },
        NewThreadTarget::Line {
            path,
            side,
            line,
            start,
            ..
        } => ReviewThreadTarget::Line {
            path,
            start: start.map(|start| ReviewLine {
                side: review_side(start.side),
                line: start.line,
            }),
            end: ReviewLine {
                side: review_side(side),
                line,
            },
        },
    }
}

/// One GraphQL request. `operation` names the query, and the replayer finds its recording by that name.
pub struct Request<'a> {
    pub operation: &'a str,
    pub query: Cow<'a, str>,
    /// What the query's `$` names stand for, so what a user typed can't change the query.
    pub variables: Value,
}

/// What GitHub answered.
#[derive(Debug, Clone)]
pub struct Reply {
    pub status: u16,
    /// The `x-ratelimit-reset` header, in seconds since the Unix epoch.
    pub reset: Option<u32>,
    /// The `Date` header: GitHub's time when it answered.
    pub date: Option<OffsetDateTime>,
    pub body: String,
    /// What the answer's headers say of the token that sent the request.
    pub grant: Grant,
}

/// What GitHub's answer says of the token that sent the request: what its scopes let it write, and when it
/// expires.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Grant {
    /// Nothing, for a token GitHub names no scopes of, as a fine-grained one: GitHub doesn't say what one
    /// may write.
    pub scopes: Option<WriteScope>,
    /// Nothing, for a token that doesn't expire.
    pub expires: Option<OffsetDateTime>,
}

/// A REST request that can answer "not modified", which a refresh asks first (ADR 0015).
pub struct ConditionalGet<'a> {
    /// The path on GitHub's API, from its first `/`, with its query.
    pub path: &'a RestPath,
    /// The tag of the last answer, sent as `If-None-Match`.
    pub etag: Option<&'a str>,
}

/// What GitHub answered to a [`ConditionalGet`]. A refresh reads these two and drops the body.
#[derive(Debug, Clone)]
pub struct ConditionalReply {
    pub status: u16,
    /// The `ETag` header.
    pub etag: Option<String>,
    /// The `Date` header: GitHub's time when it answered.
    pub date: Option<OffsetDateTime>,
}

/// The request didn't reach GitHub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unreachable {
    /// No network, no answer in time, or a connection that failed some other way, a certificate that failed
    /// for a reason other than its dates among them.
    Offline,
    WriteOutcomeUnknown,
    /// GitHub's certificate isn't valid at this computer's date and time. The clock may be wrong, or the
    /// certificate may have expired, and the check can't tell which.
    CertificateDates,
    /// `tsugiki-token` wouldn't send the request, as a GraphQL body that isn't a read, or a write whose
    /// selection could add to it (ADR 0025). Asking again fails the same way, so it fails as a query GitHub
    /// refused does, and not as an outage.
    Refused,
}

impl From<Unreachable> for Error {
    fn from(unreachable: Unreachable) -> Self {
        match unreachable {
            Unreachable::WriteOutcomeUnknown => Error::write_outcome_unknown(),
            Unreachable::Offline => Error::new(ErrorKind::Offline, "Tsugiki can't reach GitHub."),
            Unreachable::CertificateDates => Error::new(
                ErrorKind::CertificateDates,
                "GitHub's certificate isn't valid by this computer's clock. Check the date and time.",
            ),
            Unreachable::Refused => Error::new(
                ErrorKind::QueryRefused,
                "Tsugiki refused to send a request to GitHub. The log says why.",
            ),
        }
    }
}

/// How a request reaches GitHub: the network in the app, recorded answers in tests.
pub trait Transport: Send {
    /// Sends the GraphQL read `request` with `token`.
    ///
    /// # Errors
    ///
    /// Returns `Unreachable::Offline` when GitHub can't be reached, `Unreachable::CertificateDates` when
    /// its certificate dates don't fit this computer's clock, and `Unreachable::Refused` when
    /// `tsugiki-token` refuses to send the read.
    fn post(&self, token: &Token, request: &Request<'_>) -> Result<Reply, Unreachable>;

    /// Recordings hold GraphQL answers only (ADR 0009). A transport with no REST counts as unreachable here,
    /// and a refresh then asks by GraphQL.
    ///
    /// # Errors
    ///
    /// Returns `Unreachable::Offline` when GitHub can't be reached, and
    /// `Unreachable::CertificateDates` when its certificate dates don't fit this computer's clock. The
    /// default implementation returns `Unreachable::Offline`.
    fn get(
        &self,
        _token: &Token,
        _request: &ConditionalGet<'_>,
    ) -> Result<ConditionalReply, Unreachable> {
        Err(Unreachable::Offline)
    }

    /// Sends `write`, its payload asked for `selection` (ADR 0025), to `writable`, which only a Repository
    /// that isn't Read-only gives (#914). A transport that doesn't write, as the tests' that only read,
    /// counts as unreachable here.
    ///
    /// # Errors
    ///
    /// Returns `Unreachable::Offline` when GitHub can't be reached, `Unreachable::CertificateDates` when
    /// its certificate dates don't fit this computer's clock, `Unreachable::WriteOutcomeUnknown` when the
    /// write may have reached GitHub and its outcome is unknown, and `Unreachable::Refused` when
    /// `tsugiki-token` refuses to send the write or its selection. The default implementation returns
    /// `Unreachable::Offline`.
    fn write(
        &self,
        _token: &Token,
        _writable: &WritableRepository,
        _sent: (&Write, Selection<'_>),
    ) -> Result<Reply, Unreachable> {
        Err(Unreachable::Offline)
    }
}

/// How to reach GitHub: the network, the environment and gh in the app, stand-ins in tests.
pub struct GitHubAccess {
    pub transport: Box<dyn Transport>,
    pub token_from: TokenFrom,
}

/// The signed-in user.
#[derive(Debug, PartialEq, Eq, Deserialize)]
pub struct Viewer {
    pub login: Login,
}

/// The fields of `rateLimit` each query asks for, which `RateLimit` reads. An answer whose points don't parse
/// fails, so a query that missed a field would fail each time.
const RATE_LIMIT_FIELDS: &str = "rateLimit { cost limit used remaining resetAt }";

/// The question of who is signed in. The status refresh asks it once a minute, and each query costs at least
/// a point, so it asks what its points were too.
fn viewer_request() -> Request<'static> {
    Request {
        operation: "Viewer",
        query: format!("query Viewer {{ viewer {{ login }} {RATE_LIMIT_FIELDS} }}").into(),
        variables: Value::Null,
    }
}

fn check_repository_query() -> String {
    format!(
        "query CheckRepository($owner: String!, $name: String!, $updated: String!, \
         $closed: String!) {{ repository(owner: $owner, name: $name) {{ nameWithOwner diskUsage \
         issues(states: OPEN) {{ totalCount }} pullRequests(states: OPEN) {{ totalCount }} }} \
         updated: search(query: $updated, type: ISSUE_ADVANCED, first: 0) {{ issueCount }} \
         closed: search(query: $closed, type: ISSUE_ADVANCED, first: 0) {{ issueCount }} \
         {RATE_LIMIT_FIELDS} }}"
    )
}

/// The question of a Repository's size, which the Mirror worker asks before a clone. It asks what its points
/// were, so they count in the hour's.
fn repository_size_query() -> String {
    format!(
        "query RepositorySize($owner: String!, $name: String!) {{ \
         repository(owner: $owner, name: $name) {{ diskUsage }} {RATE_LIMIT_FIELDS} }}"
    )
}

/// The question of whether a Repository is private, which a token that writes to public repositories alone
/// needs answered (#398).
fn repository_visibility_query() -> String {
    format!(
        "query RepositoryVisibility($owner: String!, $name: String!) {{ \
         repository(owner: $owner, name: $name) {{ isPrivate }} {RATE_LIMIT_FIELDS} }}"
    )
}

/// A failed write to GitHub.
#[derive(Debug)]
pub(crate) enum WriteError {
    /// GitHub answered the mutation with a definite GraphQL permission refusal (`FORBIDDEN` or
    /// `INSUFFICIENT_SCOPES`).
    PermissionRefused(Error),
    Other(Error),
}

/// An error read from a GraphQL reply, keeping permission refusals apart so writes can act on them while
/// reads still treat them as refused queries.
enum ReplyError {
    PermissionRefused(String),
    Other(Error),
}

/// A GraphQL client that holds the token, so no caller has to.
pub struct GitHub {
    transport: Box<dyn Transport>,
    token: Token,
    /// GitHub's time, as its last dated reply told it. It lives in memory only, because a saved time is
    /// already in GitHub's time.
    clock: Cell<GitHubClock>,
    /// The hour's points, summed from every answer that reported them, whichever job asked. Nothing until
    /// the first such answer.
    points: Cell<Option<HourPoints>>,
    /// The rate limit's gate, which each request passes. It holds while `points` are below the floor, and
    /// after GitHub refused a request for its rate limit.
    gate: Cell<Gate>,
    last_write: Cell<Option<std::time::Instant>>,
    /// What the requests sent now ask, which the caller says through [`Self::asking`].
    asking: RefCell<Option<Asking>>,
    /// Hears each request as it goes and once it ends, so the status bar can show one GitHub is slow to
    /// answer while the thread waits for it.
    announce_in_flight: RefCell<AnnounceInFlight>,
    /// What GitHub's last answer said of the token. Nothing, until GitHub first answers.
    grant: Cell<Option<Grant>>,
    /// The number of requests sent to the transport, failed or not, for the refresh timing summary (#1281).
    requests_sent: Cell<u64>,
}

impl GitHub {
    pub fn new(transport: Box<dyn Transport>, token: Token) -> Self {
        Self {
            transport,
            token,
            grant: Cell::new(None),
            clock: Cell::new(GitHubClock::default()),
            points: Cell::new(None),
            gate: Cell::new(Gate::default()),
            last_write: Cell::new(None),
            asking: RefCell::new(None),
            announce_in_flight: RefCell::new(Box::new(|_| {})),
            requests_sent: Cell::new(0),
        }
    }

    /// The number of requests this client has sent, failed ones included.
    pub(crate) fn requests_sent(&self) -> u64 {
        self.requests_sent.get()
    }

    /// Tells `announce` of each request from now on as it goes, and nothing once it ends.
    pub fn announce_in_flight(&mut self, announce: AnnounceInFlight) {
        self.announce_in_flight = RefCell::new(announce);
    }

    /// Runs `ask`, whose requests ask what `asked` says, and gives what it gave. A request sent outside any
    /// `asking` goes unannounced.
    pub fn asking<T>(&self, asked: Asking, ask: impl FnOnce() -> T) -> T {
        let before = self.asking.replace(Some(asked));
        let _restore = AskingBefore {
            asking: &self.asking,
            before,
        };
        ask()
    }

    /// Sends a request through `send`, announcing it while it is out, and gives what it gave.
    fn in_flight<T>(&self, send: impl FnOnce() -> T) -> T {
        self.requests_sent
            .set(self.requests_sent.get().saturating_add(1));
        let asked = self.asking.borrow().clone();
        let Some(asked) = asked else {
            return send();
        };
        in_flight::announced(&self.announce_in_flight, asked, send)
    }

    /// GitHub's clock, as its replies so far tell it.
    pub fn clock(&self) -> GitHubClock {
        self.clock.get()
    }

    /// The time by this computer's clock that GitHub's points come back, while the gate holds every
    /// request: below the floor of points, or after GitHub refused a request for its rate limit.
    pub fn points_back(&self) -> Option<OffsetDateTime> {
        self.gate_holds().map(|(back, _)| back)
    }

    /// The time by this computer's clock the gate opens, and why it holds, while it does.
    fn gate_holds(&self) -> Option<(OffsetDateTime, Hold)> {
        let clock = self.clock.get();
        let (until, why) = self
            .gate
            .get()
            .holds_until(self.points.get(), clock.now())?;
        Some((clock.local(until), why))
    }

    /// Lets a request through the gate, or answers at once, with the time the points come back, while the
    /// gate holds. The words say whether the floor holds it or GitHub's refusal.
    fn pass_gate(&self) -> Result<(), Error> {
        match self.gate_holds() {
            Some((back, Hold::Floor)) => Err(rate_limited(Some(back), HELD)),
            Some((back, Hold::Refused)) => Err(rate_limited(Some(back), RATE_LIMITED)),
            None => Ok(()),
        }
    }

    /// Notes in the gate a refusal for GitHub's rate limit, and gives `problem` the time by this computer's
    /// clock the gate opens. GitHub's reset is a time on its own clock. Any other problem passes as it is.
    fn note_refusal(&self, problem: Error) -> Error {
        let ErrorKind::RateLimited { resets_at } = problem.kind else {
            return problem;
        };
        let reset = resets_at.and_then(|at| OffsetDateTime::from_unix_timestamp(at.into()).ok());
        let gate = Gate::refused_at(reset, self.clock.get().now());
        self.gate.set(gate);
        rate_limited(self.points_back(), &problem.message)
    }

    /// The hour's points as this run's answers count them. Nothing before the first answer that said, and
    /// nothing once the hour has reset by GitHub's clock, until an answer of the next hour says.
    pub fn hour_points(&self) -> Option<HourPoints> {
        self.shown_hour().map(|(points, _)| points)
    }

    /// The time left until the hour's points reset by GitHub's clock, while there are any to show.
    pub fn hour_left(&self) -> Option<std::time::Duration> {
        self.shown_hour()
            .and_then(|(_, left)| std::time::Duration::try_from(left).ok())
    }

    /// The hour's points and the time left until they reset, by one reading of GitHub's clock, so the points
    /// and the time left agree.
    fn shown_hour(&self) -> Option<(HourPoints, Duration)> {
        let points = self.points.get()?;
        let left = points.resets_at - self.clock.get().now();
        left.is_positive().then_some((points, left))
    }

    /// Adds the points of an answer to the hour's.
    fn count(&self, answer: RateLimit) {
        let now = self.clock.get().now();
        if let Some(points) = HourPoints::after(self.points.get(), answer, now) {
            self.points.set(Some(points));
        }
    }

    /// Turns `reply` into its data, and counts the points it cost. A refusal for the rate limit holds the
    /// gate.
    fn answer<D: DeserializeOwned>(&self, reply: &Reply) -> Result<D, Error> {
        read(reply, |answer| self.count(answer)).map_err(|problem| self.read_error(problem))
    }

    /// Reads `reply` as `answer` does, leaving out each field under `repository` that `refusable` names and
    /// GitHub refused, as `read_with_refused` says.
    fn answer_with_refused<D: DeserializeOwned>(
        &self,
        reply: &Reply,
        refusable: impl Fn(&str) -> bool,
    ) -> Result<(D, Vec<Refused>), Error> {
        read_with_refused(reply, |answer| self.count(answer), refusable)
            .map_err(|problem| self.read_error(problem))
    }

    /// Maps a reply error on a read into an [`Error`], keeping `FORBIDDEN` and `INSUFFICIENT_SCOPES` as
    /// refused queries so reads leave Read-only marks alone.
    fn read_error(&self, problem: ReplyError) -> Error {
        match problem {
            ReplyError::PermissionRefused(message) => Error::new(ErrorKind::QueryRefused, &message),
            ReplyError::Other(problem) => self.note_refusal(problem),
        }
    }

    /// Sends `request` if the gate lets it through, and sets GitHub's clock by the reply's `Date`.
    fn post(&self, request: &Request<'_>) -> Result<Reply, Error> {
        #[cfg(any(test, feature = "testing"))]
        https::assert_read(request);
        self.pass_gate()?;
        let reply = self.in_flight(|| self.transport.post(&self.token, request))?;
        if reply.status == 200 {
            self.set_clock(reply.date);
            self.grant.set(Some(reply.grant));
        }
        Ok(reply)
    }

    /// Waits between writes before the caller checks whether its target is still writable.
    pub(crate) fn space_writes(&self) {
        if let Some(previous) = self.last_write.get() {
            let gap = std::time::Duration::from_secs(1);
            std::thread::sleep(gap.saturating_sub(previous.elapsed()));
        }
    }

    /// Refuses a write ahead of committing Sending while GitHub's rate-limit refusal holds (#397).
    pub(crate) fn check_write_gate(&self) -> Result<(), Error> {
        let clock = self.clock.get();
        if let Some(until) = self.gate.get().refused_until(clock.now()) {
            return Err(rate_limited(Some(clock.local(until)), RATE_LIMITED));
        }
        Ok(())
    }

    /// Does `write` to the item `writable` holds, its payload asked for `selection`, and reads its answer
    /// as a read's (ADR 0025). The write uses `writable` up, so the next write works out again whether it
    /// may go. The rate limit's floor, which holds a sync back, doesn't hold back a write the user sends
    /// (#393), but while GitHub refuses requests this asks nothing. The answer says what the token may
    /// write, as a read's does.
    pub(crate) fn write<D: DeserializeOwned>(
        &self,
        writable: WritableRepository,
        write: ToItem,
        selection: Selection<'_>,
    ) -> Result<D, WriteError> {
        let write = write.on(writable.subject().clone());
        #[cfg(any(test, feature = "testing"))]
        https::assert_write(&write, selection);
        self.check_write_gate().map_err(WriteError::Other)?;
        let sent = (&write, selection);
        let reply = self.in_flight(|| {
            self.last_write.set(Some(std::time::Instant::now()));
            self.transport.write(&self.token, &writable, sent)
        });
        let reply = reply.map_err(|cause| WriteError::Other(cause.into()))?;
        if reply.status == 200 {
            self.set_clock(reply.date);
            self.grant.set(Some(reply.grant));
        }
        read(&reply, |answer| self.count(answer))
            .map_err(|problem| self.write_reply_error(reply.status, problem))
    }

    fn write_reply_error(&self, status: u16, problem: ReplyError) -> WriteError {
        match problem {
            ReplyError::PermissionRefused(message) => {
                WriteError::PermissionRefused(Error::new(ErrorKind::WriteRefused, &message))
            }
            ReplyError::Other(problem) => {
                let problem = self.note_refusal(problem);
                WriteError::Other(match problem.kind {
                    ErrorKind::RateLimited { .. } => {
                        let clock = self.clock.get();
                        let until = self
                            .gate
                            .get()
                            .refused_until(clock.now())
                            .map(|until| clock.local(until));
                        rate_limited(until, &problem.message)
                    }
                    ErrorKind::Internal if (400..500).contains(&status) => {
                        Error::new(ErrorKind::WriteRefused, &problem.message)
                    }
                    ErrorKind::Internal => Error::write_outcome_unknown(),
                    ErrorKind::Offline
                    | ErrorKind::CertificateDates
                    | ErrorKind::NoToken
                    | ErrorKind::Unauthorized
                    | ErrorKind::WriteRefused
                    | ErrorKind::WriteOutcomeUnknown
                    | ErrorKind::NotFound
                    | ErrorKind::Conflict
                    | ErrorKind::QueryRefused => problem,
                })
            }
        }
    }

    /// What GitHub's last answer said of the token: each answer, a read too, says what its scopes let it
    /// write. Nothing, until GitHub first answers.
    pub fn grant(&self) -> Option<Grant> {
        self.grant.get()
    }

    /// The kind of the token the client sends.
    pub fn token_kind(&self) -> TokenKind {
        self.token.kind()
    }

    /// Whether `repository` is public or private. GitHub says a private one a token can't see doesn't
    /// exist, as it says of one that doesn't.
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
    pub fn repository_visibility(&self, repository: &RepositoryName) -> Result<Visibility, Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Holder {
            is_private: bool,
        }
        #[derive(Deserialize)]
        struct Data {
            repository: Holder,
        }
        let data: Data = self.query(&Request {
            operation: "RepositoryVisibility",
            query: Cow::Owned(repository_visibility_query()),
            variables: json!({ "owner": repository.owner(), "name": repository.name() }),
        })?;
        Ok(if data.repository.is_private {
            Visibility::Private
        } else {
            Visibility::Public
        })
    }

    /// Sets GitHub's clock by `date`, from a reply GitHub sent. Another status can come from a proxy, whose
    /// clock is its own. No `date` leaves the clock as it was.
    fn set_clock(&self, date: Option<OffsetDateTime>) {
        let Some(date) = date else {
            return;
        };
        let (clock, skew) = self.clock.get().after(date, OffsetDateTime::now_utc());
        self.clock.set(clock);
        if let Some(skew) = skew {
            log::warn!("{}", skew_warning(skew));
        }
    }

    /// The size of `repository` on GitHub in bytes, about what a clone of it takes. GitHub gives kilobytes,
    /// or nothing for a repository with no commits.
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
    pub fn repository_size(&self, repository: &RepositoryName) -> Result<u64, Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Holder {
            disk_usage: Option<u64>,
        }
        #[derive(Deserialize)]
        struct Data {
            repository: Holder,
        }
        let data: Data = self.query(&Request {
            operation: "RepositorySize",
            query: Cow::Owned(repository_size_query()),
            variables: json!({ "owner": repository.owner(), "name": repository.name() }),
        })?;
        Ok(data.repository.disk_usage.unwrap_or(0).saturating_mul(1024))
    }

    /// Asks GitHub who the token belongs to.
    ///
    /// # Errors
    ///
    /// Returns `ErrorKind::Offline` when GitHub can't be reached, `ErrorKind::CertificateDates` when its
    /// certificate dates don't fit this computer's clock, `ErrorKind::Unauthorized` when it refuses the
    /// token, `ErrorKind::RateLimited` when the rate limit holds or refuses the request,
    /// `ErrorKind::QueryRefused` when GitHub refuses the query, and `ErrorKind::Internal` when GitHub
    /// sends an answer Tsugiki can't read or parse.
    pub fn viewer(&self) -> Result<Viewer, Error> {
        #[derive(Deserialize)]
        struct Data {
            viewer: Viewer,
        }
        let data: Data = self.query(&viewer_request())?;
        Ok(data.viewer)
    }

    /// Asks GitHub, in one query, whether `name` exists, what it holds and what the user may do in it (ADR
    /// 0015). The answer carries the name as GitHub spells it, which follows a rename and fixes the case.
    ///
    /// A search doesn't follow a rename, and counts nothing under the old name, so that case takes a second
    /// query with the new one.
    ///
    /// # Errors
    ///
    /// Returns `ErrorKind::Offline` when GitHub can't be reached, `ErrorKind::CertificateDates` when its
    /// certificate dates don't fit this computer's clock, `ErrorKind::Unauthorized` when it refuses the
    /// token, `ErrorKind::RateLimited` when the rate limit holds or refuses the request,
    /// `ErrorKind::QueryRefused` when GitHub refuses the query, and `ErrorKind::Internal` when GitHub
    /// sends an answer Tsugiki can't read or parse.
    ///
    /// Returns `ErrorKind::NotFound` when GitHub has no Repository named `name`, or the token can't see
    /// it. A renamed Repository's second query can fail the same ways.
    pub fn check_repository(
        &self,
        name: &RepositoryName,
        today: Date,
    ) -> Result<FoundRepository, Error> {
        let found = self.count_repository(name, today)?;
        if found.name.is_same(name) {
            Ok(found)
        } else {
            self.count_repository(&found.name, today)
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "the count read and its not-found rewording belong together, and its wire types are local to this query"
    )]
    fn count_repository(
        &self,
        name: &RepositoryName,
        today: Date,
    ) -> Result<FoundRepository, Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Repository {
            name_with_owner: RepositoryName,
            /// In kilobytes, or nothing for a Repository with no commits.
            disk_usage: Option<u64>,
            issues: Total,
            pull_requests: Total,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Total {
            total_count: u32,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Found {
            issue_count: u32,
        }
        #[derive(Deserialize)]
        struct Data {
            repository: Repository,
            updated: Found,
            closed: Found,
        }

        let since = today.saturating_sub(Duration::days(i64::from(WINDOW_DAYS)));
        let request = Request {
            operation: "CheckRepository",
            query: check_repository_query().into(),
            variables: json!({
                "owner": name.owner(),
                "name": name.name(),
                "updated": format!("repo:{name} updated:>={since}"),
                "closed": format!("repo:{name} is:closed closed:>={since}"),
            }),
        };
        let data: Data = self.query(&request).map_err(|problem| match problem.kind {
            ErrorKind::NotFound => Error::new(
                ErrorKind::NotFound,
                &format!("GitHub has no Repository named {name}, or your token can't see it."),
            ),
            ErrorKind::Offline
            | ErrorKind::CertificateDates
            | ErrorKind::NoToken
            | ErrorKind::Unauthorized
            | ErrorKind::WriteRefused
            | ErrorKind::WriteOutcomeUnknown
            | ErrorKind::RateLimited { .. }
            | ErrorKind::Conflict
            | ErrorKind::QueryRefused
            | ErrorKind::Internal => problem,
        })?;
        Ok(FoundRepository {
            name: data.repository.name_with_owner,
            counts: RepositoryCounts {
                open_issues: data.repository.issues.total_count,
                open_prs: data.repository.pull_requests.total_count,
                updated_in_window: data.updated.issue_count,
                closed_in_window: data.closed.issue_count,
                disk_kb: data.repository.disk_usage.unwrap_or(0),
            },
        })
    }

    fn query<D: DeserializeOwned>(&self, request: &Request<'_>) -> Result<D, Error> {
        let reply = self.post(request)?;
        self.answer(&reply)
    }
}

/// Gives `asking` back what it held before, as an `asking` ends, a panic included.
struct AskingBefore<'a> {
    asking: &'a RefCell<Option<Asking>>,
    before: Option<Asking>,
}

impl Drop for AskingBefore<'_> {
    fn drop(&mut self) {
        *self.asking.borrow_mut() = self.before.take();
    }
}

/// The status GitHub answers with when a query ran out of its 10 seconds (ADR 0015).
const BAD_GATEWAY: u16 = 502;

const RATE_LIMITED: &str =
    "GitHub's rate limit has been reached. Tsugiki can read again after it resets.";

const HELD: &str = "GitHub's rate limit is low, so Tsugiki leaves the hour's last points to your other \
                    tools until it resets.";

/// The error for a request GitHub's rate limit holds back, which can go at `back`, if known.
fn rate_limited(back: Option<OffsetDateTime>, message: &str) -> Error {
    let resets_at = back.and_then(|at| u32::try_from(at.unix_timestamp()).ok());
    Error::new(ErrorKind::RateLimited { resets_at }, message)
}

/// Turns an answer into its data, or into the error the UI can act on (ADR 0008). An answer whose data
/// reports its points hands them to `count` first, even when the query failed, since GitHub charged for it.
fn read<D: DeserializeOwned>(
    reply: &Reply,
    count: impl FnOnce(RateLimit),
) -> Result<D, ReplyError> {
    let (data, _refused) = read_with_refused(reply, count, |_| false)?;
    Ok(data)
}

/// A field under `repository` that GitHub refused while it answered the others, with what it said.
struct Refused {
    field: String,
    message: String,
}

/// Reads an answer as `read` does, but an error of any type whose path is `repository` and one field that
/// `refusable` names leaves only that field out: GitHub answers it with null and the rest stays good.
#[expect(
    clippy::too_many_lines,
    reason = "the status, rate-limit and GraphQL error classifications read in one pass, so a new error kind is judged against the others"
)]
fn read_with_refused<D: DeserializeOwned>(
    reply: &Reply,
    count: impl FnOnce(RateLimit),
    refusable: impl Fn(&str) -> bool,
) -> Result<(D, Vec<Refused>), ReplyError> {
    #[derive(Deserialize)]
    struct Envelope {
        data: Option<Value>,
        #[serde(default)]
        errors: Vec<GraphqlError>,
    }
    #[derive(Deserialize)]
    struct GraphqlError {
        #[serde(rename = "type")]
        kind: Option<GraphqlErrorKind>,
        message: String,
        #[serde(default)]
        path: Vec<Value>,
    }
    #[derive(Deserialize)]
    enum GraphqlErrorKind {
        #[serde(rename = "RATE_LIMITED")]
        RateLimited,
        #[serde(rename = "NOT_FOUND")]
        NotFound,
        #[serde(rename = "FORBIDDEN")]
        Forbidden,
        #[serde(rename = "INSUFFICIENT_SCOPES")]
        InsufficientScopes,
        #[serde(other)]
        Other,
    }

    // GitHub returns null at these exact paths when it no longer knows the requested ID or number.
    fn gone_node(error: &GraphqlError) -> bool {
        if !matches!(error.kind, Some(GraphqlErrorKind::NotFound)) {
            return false;
        }
        match error.path.as_slice() {
            [Value::String(field), index] if field == "nodes" => index.is_u64(),
            [Value::String(field), _] => field == "repository",
            _ => false,
        }
    }

    let internal = |message: &str| ReplyError::Other(Error::new(ErrorKind::Internal, message));
    // The reset is GitHub's here, which the client turns into this computer's as it holds its gate.
    // `x-ratelimit-reset` is the hour's reset, which a secondary limit doesn't wait for: GitHub asks for
    // about a minute then, which the gate holds when the refusal names no reset.
    let refused = || {
        let secondary = reply.body.contains("secondary rate limit");
        let resets_at = reply.reset.filter(|_| !secondary);
        ReplyError::Other(Error::new(
            ErrorKind::RateLimited { resets_at },
            RATE_LIMITED,
        ))
    };
    if reply.status != 200 {
        log::warn!(
            "GitHub answered with status {}: {}",
            reply.status,
            reply.body
        );
    }
    match reply.status {
        200 => {}
        401 => {
            return Err(ReplyError::Other(Error::new(
                ErrorKind::Unauthorized,
                "GitHub refused the token. Run `gh auth login`, and restart Tsugiki.",
            )));
        }
        429 => return Err(refused()),
        403 if reply.body.contains("rate limit") => return Err(refused()),
        status => return Err(internal(&format!("GitHub answered with status {status}."))),
    }

    // The parser's words mean nothing to a user, so they only go to the log.
    let unreadable = |cause: serde_json::Error| {
        log::error!("GitHub's answer didn't parse: {cause}");
        internal("GitHub sent an answer Tsugiki can't read.")
    };
    // The data is read after the errors: a field that failed comes back null, which `D` may not allow.
    let envelope: Envelope = serde_json::from_str(&reply.body).map_err(unreadable)?;
    let points = envelope
        .data
        .as_ref()
        .and_then(|data| data.get("rateLimit"))
        .filter(|points| !points.is_null())
        .map(RateLimit::deserialize)
        .transpose();
    if let Ok(Some(points)) = points {
        count(points);
    }
    // A cross-reference can come from something this token can't see, such as a repository behind SAML. Its
    // event comes back null, and a PR Tsugiki can't read can't join a tree. Failing would hold back a whole
    // page of Issues on every retry.
    let hidden_source = |error: &&GraphqlError| {
        matches!(
            error.kind,
            Some(GraphqlErrorKind::NotFound | GraphqlErrorKind::Forbidden)
        ) && error.path.last().and_then(Value::as_str) == Some("source")
    };
    let refused_field = |error: &GraphqlError| match error.path.as_slice() {
        [Value::String(place), Value::String(field)]
            if place == "repository" && refusable(field) =>
        {
            Some(field.clone())
        }
        _ => None,
    };
    let failed = |error: &&GraphqlError| {
        !gone_node(error) && !hidden_source(error) && refused_field(error).is_none()
    };
    if let Some(error) = envelope.errors.iter().find(failed) {
        return Err(match error.kind {
            Some(GraphqlErrorKind::RateLimited) => refused(),
            Some(GraphqlErrorKind::NotFound) => ReplyError::Other(Error::new(
                ErrorKind::NotFound,
                &format!("GitHub said: {}", error.message),
            )),
            Some(GraphqlErrorKind::Forbidden | GraphqlErrorKind::InsufficientScopes) => {
                ReplyError::PermissionRefused(format!("GitHub said: {}", error.message))
            }
            Some(GraphqlErrorKind::Other) | None => ReplyError::Other(Error::new(
                ErrorKind::QueryRefused,
                &format!("GitHub said: {}", error.message),
            )),
        });
    }
    if let Err(cause) = points {
        return Err(unreadable(cause));
    }
    let refused = (envelope.errors.iter())
        .filter(|error| !gone_node(error))
        .filter_map(|error| {
            let field = refused_field(error)?;
            let message = error.message.clone();
            Some(Refused { field, message })
        })
        .collect();
    let data = envelope
        .data
        .ok_or_else(|| internal("GitHub sent an answer with no data."))?;
    Ok((serde_json::from_value(data).map_err(unreadable)?, refused))
}

/// The fake GitHub the core's tests share, and share with other crates' tests.
#[cfg(any(test, feature = "testing"))]
pub mod testing;

#[cfg(test)]
mod tests;
