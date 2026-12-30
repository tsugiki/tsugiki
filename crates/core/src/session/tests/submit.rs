//! Submitting a review (#402, #1308): a Pending review by ID, or a new one at once when none is open.
//! The accepted saves, the queued read, `NOT_FOUND`, and the read-back of a Submit whose outcome is
//! unknown.

use super::comment::start_watched;
use super::review_thread::{
    accepted_review_operations, assert_locked, saved_text, seeded_pr_named, thread_line,
    written_operations,
};
use super::*;
use crate::facts::pull_request_content::{ReviewId, SendMode, Submission};
use crate::facts::pull_requests::{
    LatestReview, NodeId, ReviewDecision, SubmitEvent, SubmitTarget,
};
use crate::facts::unsent::{
    PendingCommentCheck, PendingWriteTarget, UnsentKey, UnsentRevision, UnsentState,
};
use crate::github::testing::{RATE_LIMIT, answer, erring, pr_node, pull_request_answer};
use crate::github::{Reply, Unreachable};
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(5);

const PENDING: &str = "PRR_pending";
const SUMMARY: &str = "Looks good overall.";

pub(super) fn send_submit(
    session: &Session,
    event: SubmitEvent,
    (body, revision): (Option<&str>, Option<i64>),
    sent_at: OffsetDateTime,
) -> Result<(), Error> {
    send_submit_for(session, PENDING, event, (body, revision), sent_at)
}

#[expect(
    clippy::too_many_arguments,
    reason = "a test Submit names its session, review, event, text and time in order"
)]
fn send_submit_for(
    session: &Session,
    review: &str,
    event: SubmitEvent,
    (body, revision): (Option<&str>, Option<i64>),
    sent_at: OffsetDateTime,
) -> Result<(), Error> {
    session.fetching().submit_review(
        (gcmon(), 8),
        (
            SubmitTarget::Pending {
                review: NodeId::new(review.to_owned()),
            },
            event,
            body.map(ToOwned::to_owned),
            revision.map(UnsentRevision::new),
            sent_at,
        ),
        None,
    )
}

pub(super) fn submitted_pr_node(event_state: &str, decision: &str) -> Value {
    let mut node = pr_node(
        8,
        &json!({
            "updatedAt": "2026-11-04T10:00:00Z",
            "headRefOid": RETURNED_HEAD_LIKE,
            "repository": {
                "nameWithOwner": "some-maintainer/gcmon",
                "defaultBranchRef": { "name": "main" },
            },
            "reviewDecision": decision,
            "latestReviews": { "nodes": [
                { "author": { "login": "octocat" }, "state": event_state },
            ] },
        }),
    );
    node["__typename"] = json!("PullRequest");
    node
}

const RETURNED_HEAD_LIKE: &str = "2222222222222222222222222222222222222222";

fn submitted_answer(event_state: &str, decision: &str) -> Result<Reply, Unreachable> {
    submitted_answer_for(PENDING, event_state, decision)
}

fn submitted_answer_for(
    review: &str,
    event_state: &str,
    decision: &str,
) -> Result<Reply, Unreachable> {
    let mut pr = submitted_pr_node(event_state, decision);
    pr["reviewDecision"] = json!(decision);
    answer(
        json!({ "submitPullRequestReview": { "pullRequestReview": {
            "id": review,
            "author": { "login": "octocat" },
            "fullDatabaseId": "77",
            "state": event_state,
            "submittedAt": "2026-11-04T10:00:00Z",
            "pullRequest": pr,
        } } }),
        RATE_LIMIT,
    )
}

fn seeded_submit(name: &str) -> (Folders, TempPath) {
    seeded_pr_named(
        name,
        vec![],
        vec![thread_line("PRRT_draft", Submission::Pending)],
        Some(PENDING),
    )
}

/// The queued read's answer after a Submit: the draft thread now under the submitted Review.
fn submitted_content(state: &str) -> Result<Reply, Unreachable> {
    let thread = crate::github::testing::written_thread(crate::github::testing::WrittenThread {
        id: "PRRT_draft",
        review: PENDING,
        review_state: state,
        head: RETURNED_HEAD_LIKE,
        subject: json!({
            "path": "Lib/ast.py",
            "line": 2,
            "originalLine": 2,
            "diffSide": "RIGHT",
            "subjectType": "LINE",
        }),
    });
    pull_request_answer(
        pr_content(&json!({
            "headRefOid": RETURNED_HEAD_LIKE,
            "reviews": { "totalCount": 1, "nodes": [{
                "id": PENDING,
                "fullDatabaseId": "77",
                "author": { "login": "octocat" },
                "state": state,
                "submittedAt": "2026-11-04T10:00:00Z",
                "bodyHTML": "<p>Looks good overall.</p>",
                "isMinimized": false,
                "minimizedReason": null,
                "commit": { "oid": RETURNED_HEAD_LIKE },
            }] },
            "reviewThreads": { "nodes": [thread] },
        })),
        RATE_LIMIT,
    )
}

pub(super) fn store_facts(session: &Session) -> crate::facts::pull_requests::PullRequestFacts {
    session
        .reader()
        .pull_request(&gcmon(), 8)
        .unwrap()
        .expect("the PR's facts are stored")
        .0
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn accepting_a_submit_saves_the_review_and_its_state_and_queues_one_read() {
    let (folders, _folder) = seeded_submit("submit-approve");
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            submitted_answer("APPROVED", "APPROVED"),
            submitted_content("APPROVED"),
        ],
    );

    send_submit(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap();

    expect_written_change(&changes);
    assert_eq!(changes.recv_timeout(WAIT).unwrap().items, vec![8]);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert!(read.pending.is_empty(), "the pending threads are submitted");
    assert!(read.pending_review_id.is_none());
    assert_eq!(read.reviews.len(), 1);
    assert_eq!(read.reviews[0].state, ReviewState::Approved);
    assert_eq!(
        read.reviews[0].threads[0].comments[0].submission,
        Submission::Submitted
    );
    let facts = store_facts(&session);
    assert_eq!(facts.review_decision, Some(ReviewDecision::Approved));
    assert_eq!(
        facts.latest_reviews,
        vec![LatestReview {
            author: Login::new("octocat"),
            state: ReviewState::Approved,
        }]
    );
    assert_eq!(facts.review_requests.len(), 0);
    let asked = accepted_review_operations(
        &session,
        &summary_place(),
        (earlier, flagged, sent_at),
        &asked,
    );
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        [
            "Viewer",
            "SubmitPullRequestReview",
            "FetchPullRequestContent"
        ],
        "one read of the PR follows the Submit"
    );
    let variables = &asked[1].1;
    assert_eq!(
        *variables,
        json!({ "input": {
            "pullRequestId": "PR_8",
            "pullRequestReviewId": PENDING,
            "event": "APPROVE",
            "body": SUMMARY,
        } })
    );
    session.stop(PLENTY);
}

#[test]
fn each_choice_submits_and_leaves_the_review_requests_and_stale_views() {
    for (name, event, state, decision) in [
        (
            "submit-comment",
            SubmitEvent::Comment,
            "COMMENTED",
            "APPROVED",
        ),
        (
            "submit-request-changes",
            SubmitEvent::RequestChanges,
            "CHANGES_REQUESTED",
            "CHANGES_REQUESTED",
        ),
    ] {
        let (folders, _folder) = seeded_submit(name);
        let (_, _, sent_at) = mark_for_write_tests(&folders);
        draft_summary(&folders, SUMMARY, 1);
        let store = Store::open(&folders.database()).unwrap();
        let mut facts = crate::testing::pr_facts(8);
        facts.author = Some(Login::new("some-author"));
        facts.review_requests = vec![Login::new("octocat")];
        facts.updated_at = crate::testing::moment("2026-11-01T10:00:00Z");
        store.save_pull_requests(&gcmon(), vec![facts]).unwrap();
        store.close();
        let (session, _changes, asked) = write_session(
            folders,
            vec![
                signed_in(),
                submitted_answer(state, decision),
                pull_request_answer(pr_content(&json!({})), RATE_LIMIT),
            ],
        );

        send_submit(&session, event, (Some(SUMMARY), Some(1)), sent_at).unwrap();

        let facts = store_facts(&session);
        assert!(
            !facts.review_requests.contains(&Login::new("octocat")),
            "{name}: the request is over"
        );
        assert_eq!(
            facts
                .latest_reviews
                .iter()
                .find(|latest| latest.author == Login::new("octocat"))
                .map(|latest| latest.state),
            Some(event.state()),
            "{name}"
        );
        assert_eq!(
            asked_operations_through_fetch(&asked),
            [
                "Viewer",
                "SubmitPullRequestReview",
                "FetchPullRequestContent"
            ],
            "{name}"
        );
        session.stop(PLENTY);
    }
}

#[test]
fn a_submit_without_a_summary_sends_no_body_and_clears_no_summary() {
    let (folders, _folder) = seeded_submit("submit-approve-bare");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            submitted_answer("APPROVED", "APPROVED"),
            pull_request_answer(pr_content(&json!({})), RATE_LIMIT),
        ],
    );

    send_submit(&session, SubmitEvent::Approve, (None, None), sent_at).unwrap();

    let asked = written_operations(&asked);
    assert_eq!(
        asked[1].1,
        json!({ "input": {
            "pullRequestId": "PR_8",
            "pullRequestReviewId": PENDING,
            "event": "APPROVE",
        } })
    );
    // A bare Submit commits its Sending record under revision 0 before transport, so the accepted
    // clear leaves the summary Empty at revision 1, with no text held.
    let saved = saved_text(&session, &summary_place()).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(1));
    assert_eq!(saved.state, UnsentState::Empty);
    session.stop(PLENTY);
}

#[test]
fn not_found_reads_the_pr_again_reports_it_and_keeps_the_summary() {
    let (folders, _folder) = seeded_submit("submit-not-found");
    let (earlier, flagged, _sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let gone = || {
        erring(
            json!({ "submitPullRequestReview": { "pullRequestReview": Value::Null } }),
            ("NOT_FOUND", "Could not find pullRequestReview"),
            json!(["submitPullRequestReview", "pullRequestReview"]),
        )
    };
    let (session, _changes, asked) = write_session(
        folders.clone(),
        vec![
            signed_in(),
            gone(),
            pull_request_answer(pr_content(&json!({})), RATE_LIMIT),
        ],
    );

    let problem = send_submit(
        &session,
        SubmitEvent::Comment,
        (Some(SUMMARY), Some(1)),
        hours_ago(2),
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NotFound);
    assert_eq!(
        problem.message,
        "Your Pending review was submitted or discarded on GitHub."
    );
    let saved = saved_text(&session, &summary_place()).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(1));
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: SUMMARY.to_owned(),
            not_sent: false,
        }
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "SubmitPullRequestReview",
            "FetchPullRequestContent"
        ],
        "the PR is read again"
    );
    session.stop(PLENTY);
    let store = Store::open(&folders.database()).unwrap();
    assert_eq!(store.pending_comment_checks().unwrap().len(), 0);
    store.close();
}

#[test]
fn a_submit_read_only_is_refused_before_transport_and_keeps_the_summary() {
    let (folders, _folder) = seeded_submit("submit-read-only");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let (session, asked) = chosen_read_only_session(folders.clone());

    let problem = send_submit(
        &session,
        SubmitEvent::Comment,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap_err();

    assert_chosen_read_only_refused(&problem, &asked);
    let saved = saved_text(&session, &summary_place()).unwrap();
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: SUMMARY.to_owned(),
            not_sent: false,
        }
    );
    session.stop(PLENTY);
    let store = Store::open(&folders.database()).unwrap();
    assert_eq!(store.pending_comment_checks().unwrap().len(), 0);
    store.close();
}

#[test]
fn a_not_found_direct_submit_is_a_plain_refusal_with_no_pr_reread() {
    let (folders, _folder) = seeded_direct("direct-not-found", vec![]);
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let gone = erring(
        json!({ "addPullRequestReview": { "pullRequestReview": Value::Null } }),
        ("NOT_FOUND", "Could not find pullRequest"),
        json!(["addPullRequestReview", "pullRequestReview"]),
    );
    let (session, _changes, asked) = write_session(folders, vec![signed_in(), gone]);

    let problem = send_submit_new(
        &session,
        SubmitEvent::Comment,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NotFound);
    assert_eq!(problem.message, "GitHub said: Could not find pullRequest");
    let saved = saved_text(&session, &summary_place()).unwrap();
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: SUMMARY.to_owned(),
            not_sent: false,
        }
    );
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "AddPullRequestReview"],
        "a new review has no Pending review to lose, so the PR is not read again"
    );
    session.stop(PLENTY);
}

#[test]
fn a_refused_submit_keeps_the_summary_and_sends_nothing_more() {
    let (folders, _folder) = seeded_submit("submit-refused");
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let refused = erring(
        json!({ "submitPullRequestReview": { "pullRequestReview": Value::Null } }),
        ("UNPROCESSABLE", "Review can't be submitted."),
        json!(["submitPullRequestReview"]),
    );
    let (session, _changes, asked) = write_session(folders.clone(), vec![signed_in(), refused]);

    let problem = send_submit(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(problem.message, "GitHub said: Review can't be submitted.");
    let saved = saved_text(&session, &summary_place()).unwrap();
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: SUMMARY.to_owned(),
            not_sent: false,
        }
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "SubmitPullRequestReview"],
        "one mutation, no read-back: GitHub refused it outright"
    );
    session.stop(PLENTY);
    let store = Store::open(&folders.database()).unwrap();
    assert_eq!(store.pending_comment_checks().unwrap().len(), 0);
    store.close();
}

fn read_back_review_answer(state: &str) -> Result<Reply, Unreachable> {
    read_back_review_answer_for(PENDING, state)
}

pub(super) fn read_back_review_answer_for(review: &str, state: &str) -> Result<Reply, Unreachable> {
    read_back_review_answer_with(review, state, &[], &[("octocat", "APPROVED")])
}

fn read_back_review_answer_with(
    review: &str,
    state: &str,
    review_requests: &[&str],
    latest_reviews: &[(&str, &str)],
) -> Result<Reply, Unreachable> {
    answer(
        json!({ "node": {
            "__typename": "PullRequestReview",
            "id": review,
            "state": state,
            "pullRequest": included_pull_request_with(latest_reviews, review_requests),
        } }),
        RATE_LIMIT,
    )
}

/// The PR fields the read-back names beside the review (#402): requests standing and latest
/// reviews, as GitHub reports them now.
fn included_pull_request(review_requests: &[&str]) -> Value {
    included_pull_request_with(&[], review_requests)
}

fn included_pull_request_with(latest_reviews: &[(&str, &str)], review_requests: &[&str]) -> Value {
    json!({
        "number": 8,
        "repository": { "nameWithOwner": "some-maintainer/gcmon" },
        "reviewRequests": { "nodes": review_requests.iter().map(|login| json!({
            "requestedReviewer": { "login": login },
        })).collect::<Vec<_>>() },
        "latestReviews": { "nodes": latest_reviews.iter().map(|(login, state)| json!({
            "author": { "login": login },
            "state": state,
        })).collect::<Vec<_>>() },
    })
}

pub(super) fn gone_review_answer() -> Result<Reply, Unreachable> {
    answer(json!({ "node": Value::Null }), RATE_LIMIT)
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn an_unknown_submit_is_read_back_by_the_reviews_state_and_never_sent_twice() {
    // Confirmed: the review reads back in the requested state.
    let (folders, _folder) = seeded_submit("submit-readback-confirmed");
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let store = Store::open(&folders.database()).unwrap();
    let mut facts = crate::testing::pr_facts(8);
    facts.author = Some(Login::new("some-author"));
    facts.review_requests = vec![Login::new("octocat")];
    facts.updated_at = crate::testing::moment("2026-11-01T10:00:00Z");
    store.save_pull_requests(&gcmon(), vec![facts]).unwrap();
    store.close();
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_review_answer("APPROVED"),
            submitted_content("APPROVED"),
        ],
    );

    send_submit(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap();

    expect_written_change(&changes);
    let saved = saved_text(&session, &summary_place()).unwrap();
    assert_eq!(saved.state, UnsentState::Empty);
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(sent_at), false, Some(earlier), Some(flagged))
    );
    let facts = store_facts(&session);
    assert!(!facts.review_requests.contains(&Login::new("octocat")));
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "SubmitPullRequestReview",
            "ReadBackReview",
            "FetchPullRequestContent"
        ],
        "one mutation, then the read-back and its read"
    );
    session.stop(PLENTY);

    // Not confirmed: still Pending, gone, and a different state each keep the summary editable.
    for (name, verdict) in [
        (
            "submit-readback-pending",
            read_back_review_answer("PENDING"),
        ),
        ("submit-readback-gone", gone_review_answer()),
        (
            "submit-readback-other",
            read_back_review_answer("COMMENTED"),
        ),
    ] {
        let (folders, _folder) = seeded_submit(name);
        let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
        draft_summary(&folders, SUMMARY, 1);
        let (session, _changes, asked) = write_session(
            folders,
            vec![signed_in(), Err(Unreachable::WriteOutcomeUnknown), verdict],
        );

        let problem = send_submit(
            &session,
            SubmitEvent::Approve,
            (Some(SUMMARY), Some(1)),
            sent_at,
        )
        .unwrap_err();

        assert_eq!(problem.kind, ErrorKind::WriteRefused, "{name}");
        assert_eq!(problem.message, "Not sent", "{name}");
        let saved = saved_text(&session, &summary_place()).unwrap();
        assert_eq!(
            saved.state,
            UnsentState::Draft {
                body: SUMMARY.to_owned(),
                not_sent: true,
            },
            "{name}"
        );
        assert_eq!(
            gcmon_write_marks(&session),
            (Some(earlier), true, Some(earlier), Some(flagged)),
            "{name}"
        );
        assert_eq!(
            asked_operations(&asked),
            ["Viewer", "SubmitPullRequestReview", "ReadBackReview"],
            "{name}: one mutation"
        );
        session.stop(PLENTY);
    }
}

#[test]
#[expect(
    clippy::cognitive_complexity,
    reason = "a restart test checks the saved record, locked state and resumed recovery in one flow"
)]
#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
fn a_stalled_submit_check_restores_locked_and_resumes_without_sending_again() {
    let (folders, _folder) = seeded_submit("submit-stall");
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let store = Store::open(&folders.database()).unwrap();
    let mut facts = crate::testing::pr_facts(8);
    facts.author = Some(Login::new("some-author"));
    facts.review_requests = vec![Login::new("octocat")];
    facts.latest_reviews = vec![LatestReview {
        author: Login::new("octocat"),
        state: ReviewState::Commented,
    }];
    facts.updated_at = crate::testing::moment("2026-11-01T10:00:00Z");
    store.save_pull_requests(&gcmon(), vec![facts]).unwrap();
    store.close();
    let sent1 = sent_at;
    let stalled = stalled_write(folders.clone(), move |fetching1, checking| {
        fetching1.submit_review(
            (gcmon(), 8),
            (
                SubmitTarget::Pending {
                    review: NodeId::new(PENDING.to_owned()),
                },
                SubmitEvent::Approve,
                Some(SUMMARY.to_owned()),
                Some(UnsentRevision::new(1)),
                sent1,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    let problem = stop_stalled(stalled);
    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);

    let store = Store::open(&folders.database()).unwrap();
    let checks = store.pending_comment_checks().unwrap();
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0].key.place, summary_place());
    assert_eq!(checks[0].revision, UnsentRevision::new(1));
    assert_eq!(checks[0].body, SUMMARY);
    assert_eq!(checks[0].sent_at, sent_at);
    assert!(matches!(
        &checks[0].target,
        PendingWriteTarget::Submit { review, event }
        if review.as_str() == PENDING && *event == SubmitEvent::Approve
    ));
    store.close();

    let (session2, changed2, asked2) = start_watched(
        folders.clone(),
        vec![
            Err(Unreachable::Offline),
            signed_in(),
            read_back_review_answer("APPROVED"),
            submitted_content("APPROVED"),
        ],
    );
    assert_locked(&session2, &summary_place(), SUMMARY, 1);
    assert!(changed2.try_recv().is_err(), "no verdict while offline");
    let duplicate = send_submit(
        &session2,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap_err();
    assert_eq!(duplicate.kind, ErrorKind::WriteOutcomeUnknown);

    session2.fetching().refresh();
    assert_eq!(changed2.recv_timeout(WAIT).unwrap().items, vec![8]);
    let saved = saved_text(&session2, &summary_place()).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(2));
    assert_eq!(saved.state, UnsentState::Empty);
    assert_eq!(
        gcmon_write_marks(&session2),
        (Some(sent_at), false, Some(earlier), Some(flagged))
    );
    assert_eq!(
        asked_operations(&asked2),
        ["Viewer", "ReadBackReview", "FetchPullRequestContent"],
        "recovery sends no mutation"
    );
    session2.stop(PLENTY);
    let store = Store::open(&folders.database()).unwrap();
    assert_eq!(store.pending_comment_checks().unwrap().len(), 0);
    store.close();
}

#[test]
fn a_submit_without_a_read_pending_review_is_refused_before_transport() {
    let (folders, _folder) = seeded_pr_named("submit-no-pending", vec![], vec![], None);
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);

    let problem = send_submit(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    let saved = saved_text(&session, &summary_place()).unwrap();
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: SUMMARY.to_owned(),
            not_sent: false,
        }
    );
    session.stop(PLENTY);
}

#[test]
fn a_submit_for_a_review_other_than_the_one_read_is_refused_before_transport() {
    // A refresh replaced the Pending review the form showed, so the store's kept ID no longer
    // matches the one the Submit names (#402): nothing goes, or the wrong review would publish.
    let (folders, _folder) = seeded_submit("submit-mismatch");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);

    let problem = send_submit_for(
        &session,
        "PRR_other_pending",
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "Your Pending review has changed on GitHub. Reopen the PR, and submit the review it shows \
         now."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    let saved = saved_text(&session, &summary_place()).unwrap();
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: SUMMARY.to_owned(),
            not_sent: false,
        }
    );
    session.stop(PLENTY);
}

#[test]
fn success_preserves_a_newer_summary_edit() {
    let (folders, _folder) = seeded_submit("submit-newer-summary");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, "Edited after", 2);
    let (session, _changes, _asked) = write_session(
        folders,
        vec![
            signed_in(),
            submitted_answer("COMMENTED", "APPROVED"),
            pull_request_answer(pr_content(&json!({})), RATE_LIMIT),
        ],
    );

    send_submit(
        &session,
        SubmitEvent::Comment,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap();

    let saved = saved_text(&session, &summary_place()).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(2));
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: "Edited after".to_owned(),
            not_sent: false,
        }
    );
    session.stop(PLENTY);
}

#[test]
fn a_re_request_after_a_submit_is_a_review_request_again() {
    use crate::repository_settings::RepositorySettings;
    use crate::work::Causes;

    let (folders, _folder) = seeded_submit("submit-re-request");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let store = Store::open(&folders.database()).unwrap();
    let mut facts = crate::testing::pr_facts(8);
    facts.author = Some(Login::new("some-author"));
    facts.review_requests = vec![Login::new("octocat")];
    facts.updated_at = crate::testing::moment("2026-11-01T10:00:00Z");
    store.save_pull_requests(&gcmon(), vec![facts]).unwrap();
    store.close();
    let (session, _changes, _asked) = write_session(
        folders.clone(),
        vec![
            signed_in(),
            submitted_answer("APPROVED", "APPROVED"),
            pull_request_answer(pr_content(&json!({})), RATE_LIMIT),
        ],
    );
    send_submit(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap();

    let settings = RepositorySettings::new(gcmon());
    let facts = session.reader().work_facts(&gcmon()).unwrap();
    let causes = Causes::of(&facts, &settings);
    assert!(
        !causes.review_requests.contains(&8),
        "the Submit ends the Review request the Workbench derives"
    );
    session.stop(PLENTY);

    // GitHub asks again: the next read's facts carry a new request, and the view holds the PR again.
    let store = Store::open(&folders.database()).unwrap();
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(&folders.database()).unwrap();
    let mut facts = reader
        .pull_request(&gcmon(), 8)
        .unwrap()
        .expect("the PR's facts are stored")
        .0;
    facts.review_requests = vec![Login::new("octocat")];
    facts
        .latest_reviews
        .retain(|latest| latest.author != Login::new("octocat"));
    facts.updated_at = OffsetDateTime::now_utc();
    store.save_pull_requests(&gcmon(), vec![facts]).unwrap();
    let facts = store.work_facts(&gcmon()).unwrap();
    let causes = Causes::of(&facts, &settings);
    assert!(
        causes.review_requests.contains(&8),
        "a re-request after the Submit is a Review request again"
    );
    open.close();
    store.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn replays_the_submit_recordings_and_the_not_found_fixture() {
    for (scenario, event, state) in [
        (
            "submit-approve",
            SubmitEvent::Approve,
            ReviewState::Approved,
        ),
        (
            "submit-comment",
            SubmitEvent::Comment,
            ReviewState::Commented,
        ),
        (
            "submit-request-changes",
            SubmitEvent::RequestChanges,
            ReviewState::ChangesRequested,
        ),
    ] {
        let (folders, _folder) = seeded_submit(&format!("replay-{scenario}"));
        let (_, _, sent_at) = mark_for_write_tests(&folders);
        draft_summary(&folders, SUMMARY, 1);
        let dir = recordings().join("pr-1173").join(scenario);
        // The recording's Pending review ID is the one Submit names, as the fixture PR's was named
        // when it was recorded.
        let recording: Value = serde_json::from_str(
            &std::fs::read_to_string(dir.join("SubmitPullRequestReview.json")).unwrap(),
        )
        .unwrap();
        let fixture_review =
            recording["body"]["data"]["submitPullRequestReview"]["pullRequestReview"]["id"]
                .as_str()
                .unwrap()
                .to_owned();
        let store = Store::open(&folders.database()).unwrap();
        let (to_open, reader) = crate::store::reader();
        let open = to_open.open(&folders.database()).unwrap();
        let mut content = reader
            .pull_request_content(&gcmon(), 8)
            .unwrap()
            .expect("the seeded content");
        open.close();
        content.pending_review_id = Some(NodeId::new(fixture_review.clone()));
        store
            .save_pull_request_content(&gcmon(), 8, (content, hours_ago(1)))
            .unwrap();
        store.close();
        let (board, changes) = changes_board();
        let session = Session::start(
            board,
            Ok(folders),
            reaching(access(ReplayedWrites(Replayer::new(dir)))),
            HOURLY,
        );

        send_submit_for(
            &session,
            &fixture_review,
            event,
            (Some(SUMMARY), Some(1)),
            sent_at,
        )
        .unwrap();

        expect_written_change(&changes);
        let read = session
            .reader()
            .pull_request_content(&gcmon(), 8)
            .unwrap()
            .unwrap();
        assert!(read.pending.is_empty(), "{scenario}");
        assert_eq!(read.reviews.len(), 1, "{scenario}");
        assert_eq!(read.reviews[0].state, state, "{scenario}");
        assert_eq!(
            saved_text(&session, &summary_place()).unwrap().state,
            UnsentState::Empty,
            "{scenario}"
        );
        session.stop(PLENTY);
    }

    let (folders, _folder) = seeded_submit("replay-submit-not-found");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let dir = recordings().join("pr-1173").join("submit-not-found");
    let (board, changes) = changes_board();
    let session = Session::start(
        board,
        Ok(folders),
        reaching(access(ReplayedWrites(Replayer::new(dir)))),
        HOURLY,
    );

    let problem = send_submit(
        &session,
        SubmitEvent::Comment,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NotFound);
    assert_eq!(
        problem.message,
        "Your Pending review was submitted or discarded on GitHub."
    );
    assert_eq!(
        saved_text(&session, &summary_place()).unwrap().state,
        UnsentState::Draft {
            body: SUMMARY.to_owned(),
            not_sent: false,
        }
    );
    assert!(changes.try_recv().is_err());
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn an_answer_that_does_not_confirm_the_submit_reads_the_review_back() {
    // A review in a different state than the one asked for confirms nothing. GitHub may still have
    // published a review, so the exact review is read back instead of the summary unlocking (#402).
    let (folders, _folder) = seeded_submit("submit-wrong-state");
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let store = Store::open(&folders.database()).unwrap();
    let mut facts = crate::testing::pr_facts(8);
    facts.author = Some(Login::new("some-author"));
    facts.review_requests = vec![Login::new("octocat")];
    facts.updated_at = crate::testing::moment("2026-11-01T10:00:00Z");
    store.save_pull_requests(&gcmon(), vec![facts]).unwrap();
    store.close();
    let (session, _changes, asked) = write_session(
        folders.clone(),
        vec![
            signed_in(),
            submitted_answer("COMMENTED", "APPROVED"),
            read_back_review_answer("APPROVED"),
            submitted_content("APPROVED"),
        ],
    );

    send_submit(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap();

    assert_eq!(
        saved_text(&session, &summary_place()).unwrap().state,
        UnsentState::Empty
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(sent_at), false, Some(earlier), Some(flagged))
    );
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "SubmitPullRequestReview",
            "ReadBackReview",
            "FetchPullRequestContent"
        ],
        "one mutation, then the read-back and its read"
    );
    session.stop(PLENTY);

    // No PR in the answer confirms nothing either, and still reads back.
    let (folders, _folder) = seeded_submit("submit-no-pr");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let store = Store::open(&folders.database()).unwrap();
    let mut facts = crate::testing::pr_facts(8);
    facts.author = Some(Login::new("some-author"));
    facts.review_requests = vec![Login::new("octocat")];
    facts.updated_at = crate::testing::moment("2026-11-01T10:00:00Z");
    store.save_pull_requests(&gcmon(), vec![facts]).unwrap();
    store.close();
    let no_pr = answer(
        json!({ "submitPullRequestReview": { "pullRequestReview": {
            "id": PENDING,
            "fullDatabaseId": "77",
            "state": "APPROVED",
            "submittedAt": "2026-11-04T10:00:00Z",
            "pullRequest": Value::Null,
        } } }),
        RATE_LIMIT,
    );
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            no_pr,
            read_back_review_answer("APPROVED"),
            submitted_content("APPROVED"),
        ],
    );

    send_submit(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap();

    assert_eq!(
        saved_text(&session, &summary_place()).unwrap().state,
        UnsentState::Empty
    );
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "SubmitPullRequestReview",
            "ReadBackReview",
            "FetchPullRequestContent"
        ],
        "one mutation, then the read-back and its read"
    );
    session.stop(PLENTY);

    // A PR other than the one submitted confirms nothing either, and still reads back.
    let (folders, _folder) = seeded_submit("submit-wrong-pr");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let store = Store::open(&folders.database()).unwrap();
    let mut facts = crate::testing::pr_facts(8);
    facts.author = Some(Login::new("some-author"));
    facts.review_requests = vec![Login::new("octocat")];
    facts.updated_at = crate::testing::moment("2026-11-01T10:00:00Z");
    store.save_pull_requests(&gcmon(), vec![facts]).unwrap();
    store.close();
    let mut wrong_pr = submitted_pr_node("APPROVED", "APPROVED");
    wrong_pr["number"] = json!(9);
    let wrong = answer(
        json!({ "submitPullRequestReview": { "pullRequestReview": {
            "id": PENDING,
            "fullDatabaseId": "77",
            "state": "APPROVED",
            "submittedAt": "2026-11-04T10:00:00Z",
            "pullRequest": wrong_pr,
        } } }),
        RATE_LIMIT,
    );
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            wrong,
            read_back_review_answer("APPROVED"),
            submitted_content("APPROVED"),
        ],
    );

    send_submit(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap();

    assert_eq!(
        saved_text(&session, &summary_place()).unwrap().state,
        UnsentState::Empty
    );
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "SubmitPullRequestReview",
            "ReadBackReview",
            "FetchPullRequestContent"
        ],
        "one mutation, then the read-back and its read"
    );
    session.stop(PLENTY);
}

#[test]
fn a_submit_the_store_cannot_save_reports_unknown_and_keeps_its_summary() {
    let (folders, _folder) = seeded_submit("submit-save-failed");
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let store = Store::open(&folders.database()).unwrap();
    crate::store::testing::refuse_review_writes(&store);
    store.close();
    let (session, _changes, asked) = write_session(
        folders,
        vec![signed_in(), submitted_answer("APPROVED", "APPROVED")],
    );

    let problem = send_submit(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
    assert!(
        problem
            .message
            .starts_with("GitHub accepted the Submit, but Tsugiki couldn't save it.")
    );
    assert_eq!(
        saved_text(&session, &summary_place()).unwrap().state,
        UnsentState::Checking {
            body: SUMMARY.to_owned(),
        },
        "the failed save keeps the summary locked in Checking"
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    // The failed save keeps the Sending record, so a restart can confirm it again; the queued read
    // of the PR still runs, as after an accepted Submit.
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "SubmitPullRequestReview",
            "FetchPullRequestContent"
        ]
    );
    session.stop(PLENTY);
}

#[test]
fn a_submit_without_a_token_reports_why_nothing_was_sent() {
    let (folders, _folder) = seeded_submit("submit-no-token");
    let (session, _changes, asked) = no_token_session(folders);

    let problem = send_submit(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        hours_ago(1),
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NoToken);
    assert_eq!(
        problem.message,
        "Tsugiki needs a GitHub token to submit a review."
    );
    assert!(asked.try_recv().is_err());
    session.stop(PLENTY);
}

#[test]
fn a_thread_write_is_refused_while_a_submit_reads_back() {
    let (folders, _folder) = seeded_submit("submit-thread-conflict");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let target = crate::facts::pull_request_content::NewThreadTarget::Line {
        path: "Lib/ast.py".to_owned(),
        side: crate::facts::pull_request_content::Side::Right,
        line: 12,
        start: None,
        head: CommitSha::parse("1111111111111111111111111111111111111111").unwrap(),
    };
    let RefusedReadBackWrite {
        session,
        asked,
        waiting,
        changes: _changes,
        send,
    } = refused_read_back_write(folders, move |fetching, checking| {
        fetching.submit_review(
            (gcmon(), 8),
            (
                SubmitTarget::Pending {
                    review: NodeId::new(PENDING.to_owned()),
                },
                SubmitEvent::Approve,
                Some(SUMMARY.to_owned()),
                Some(UnsentRevision::new(1)),
                sent_at,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    waiting.recv_timeout(WAIT).unwrap();

    let problem = session
        .fetching()
        .send_review_thread(
            (gcmon(), 8),
            (
                target,
                "Looks good".to_owned(),
                UnsentRevision::new(1),
                SendMode::PendingReview,
                sent_at,
            ),
            None,
        )
        .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "SubmitPullRequestReview", "ReadBackReview"],
        "the thread is not sent while the Submit reads back"
    );
    session.stop(PLENTY);
    let _sent = send.join().unwrap();
}

#[test]
fn a_confirmed_read_back_without_the_prs_facts_settles_unlocked_and_sends_nothing() {
    let (folders, _folder) = seeded_submit("submit-readback-no-facts");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let sent1 = sent_at;
    let stalled = stalled_write(folders.clone(), move |fetching1, checking| {
        fetching1.submit_review(
            (gcmon(), 8),
            (
                SubmitTarget::Pending {
                    review: NodeId::new(PENDING.to_owned()),
                },
                SubmitEvent::Approve,
                Some(SUMMARY.to_owned()),
                Some(UnsentRevision::new(1)),
                sent1,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    let _problem = stop_stalled(stalled);

    let (session2, changed2, asked2) = start_watched(
        folders.clone(),
        vec![
            signed_in(),
            read_back_review_answer("APPROVED"),
            submitted_content("APPROVED"),
        ],
    );
    assert_locked(&session2, &summary_place(), SUMMARY, 1);
    session2.fetching().refresh();
    // The settled check unlocks the summary as editable again: the confirmed review can't be saved
    // through facts the store lacks, and retrying that won't change. It reports the conflict rather
    // than pretending the Submit never sent.
    let _change = changed2.recv_timeout(WAIT).unwrap();
    let saved = saved_text(&session2, &summary_place()).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(1));
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: SUMMARY.to_owned(),
            not_sent: true,
        },
        "the settled check leaves the summary editable"
    );
    let operations = asked_operations(&asked2);
    assert!(
        !operations
            .iter()
            .any(|operation| operation == "SubmitPullRequestReview"),
        "recovery sends no mutation: {operations:?}"
    );
    assert_eq!(
        operations,
        ["ReadBackReview", "FetchPullRequestContent"],
        "one check and its read, with no retry: {operations:?}"
    );
    session2.stop(PLENTY);

    // The Sending record is gone, so a restart doesn't resume a check that will never settle.
    let store = Store::open(&folders.database()).unwrap();
    assert_eq!(store.pending_comment_checks().unwrap().len(), 0);
    store.close();
}

#[test]
fn a_confirmed_read_back_the_read_does_not_show_still_saves_the_submitted_state() {
    let (folders, _folder) = seeded_submit("submit-readback-unshown");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let store = Store::open(&folders.database()).unwrap();
    let mut facts = crate::testing::pr_facts(8);
    facts.author = Some(Login::new("some-author"));
    facts.review_requests = vec![Login::new("octocat")];
    facts.updated_at = crate::testing::moment("2026-11-01T10:00:00Z");
    store.save_pull_requests(&gcmon(), vec![facts]).unwrap();
    store.close();
    let (session, _changes, _asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_review_answer("APPROVED"),
            pull_request_answer(pr_content(&json!({})), RATE_LIMIT),
        ],
    );

    send_submit(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap();

    let facts = store_facts(&session);
    assert_eq!(
        facts.latest_reviews,
        vec![LatestReview {
            author: Login::new("octocat"),
            state: ReviewState::Approved,
        }],
        "the submitted state stands even when the read shows no such Review"
    );
    assert_eq!(facts.review_requests.len(), 0);
    session.stop(PLENTY);
}

#[test]
fn a_confirmed_read_back_keeps_a_review_request_made_since_the_send() {
    // The response was lost, and someone requested the submitter's review again before recovery
    // finished. The saved facts are GitHub's as the read-back named them, so that newer request
    // survives instead of being cleared off the cached facts (#402).
    let (folders, _folder) = seeded_submit("submit-readback-re-requested");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let store = Store::open(&folders.database()).unwrap();
    let mut facts = crate::testing::pr_facts(8);
    facts.author = Some(Login::new("some-author"));
    facts.review_requests = vec![Login::new("octocat")];
    facts.updated_at = crate::testing::moment("2026-11-01T10:00:00Z");
    store.save_pull_requests(&gcmon(), vec![facts]).unwrap();
    store.close();
    let re_requested = answer(
        json!({ "node": {
            "__typename": "PullRequestReview",
            "id": PENDING,
            "state": "APPROVED",
            "pullRequest": included_pull_request(&["octocat"]),
        } }),
        RATE_LIMIT,
    );
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            re_requested,
            submitted_content("APPROVED"),
        ],
    );

    send_submit(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap();

    let facts = store_facts(&session);
    assert_eq!(
        facts.review_requests,
        vec![Login::new("octocat")],
        "a request made since the lost response survives the recovery"
    );
    assert_eq!(
        facts.latest_reviews,
        vec![LatestReview {
            author: Login::new("octocat"),
            state: ReviewState::Approved,
        }],
        "the review the read-back confirmed stands as the latest"
    );
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "SubmitPullRequestReview",
            "ReadBackReview",
            "FetchPullRequestContent"
        ],
        "one mutation, the read-back, and the read that confirms it"
    );
    session.stop(PLENTY);
}

#[test]
fn a_confirmed_read_back_keeps_a_newer_latest_review_of_the_senders() {
    // The lost Submit was an approval; since then the same reviewer requested changes. GitHub's
    // latest review is the newer one, and the fallback that stands the confirmed state must not
    // overwrite it (#402).
    let (folders, _folder) = seeded_submit("submit-readback-newer-state");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let store = Store::open(&folders.database()).unwrap();
    let mut facts = crate::testing::pr_facts(8);
    facts.author = Some(Login::new("some-author"));
    facts.review_requests = vec![Login::new("octocat")];
    facts.updated_at = crate::testing::moment("2026-11-01T10:00:00Z");
    store.save_pull_requests(&gcmon(), vec![facts]).unwrap();
    store.close();
    let newer = read_back_review_answer_with(
        PENDING,
        "APPROVED",
        &[],
        &[("octocat", "CHANGES_REQUESTED")],
    );
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            newer,
            submitted_content("APPROVED"),
        ],
    );

    send_submit(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap();

    let facts = store_facts(&session);
    assert_eq!(
        facts.latest_reviews,
        vec![LatestReview {
            author: Login::new("octocat"),
            state: ReviewState::ChangesRequested,
        }],
        "the newer review GitHub named stands over the confirmed Submit's state"
    );
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "SubmitPullRequestReview",
            "ReadBackReview",
            "FetchPullRequestContent"
        ],
        "one mutation, the read-back, and the read that confirms it"
    );
    session.stop(PLENTY);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_confirmed_read_back_credits_the_sending_account_not_another_lagging_review() {
    // A lagging read may not show the just-submitted review yet, and holds another author's earlier
    // review in the same state. The confirmed save must credit the sending account, never that
    // review: crediting it would clear the other author's request and leave the user's standing.
    let (folders, _folder) = seeded_submit("submit-readback-account");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let store = Store::open(&folders.database()).unwrap();
    let mut facts = crate::testing::pr_facts(8);
    facts.author = Some(Login::new("some-author"));
    facts.review_requests = vec![Login::new("octocat"), Login::new("some-reviewer")];
    facts.updated_at = crate::testing::moment("2026-11-01T10:00:00Z");
    store.save_pull_requests(&gcmon(), vec![facts]).unwrap();
    store.close();
    // The read shows only some-reviewer's earlier APPROVED review (id 88, before the send).
    let lagging = pull_request_answer(
        pr_content(&json!({
            "headRefOid": RETURNED_HEAD_LIKE,
            "reviews": { "totalCount": 1, "nodes": [{
                "id": "PRR_other",
                "fullDatabaseId": "88",
                "author": { "login": "some-reviewer" },
                "state": "APPROVED",
                "submittedAt": "2026-11-02T10:00:00Z",
                "bodyHTML": "<p>Earlier approval.</p>",
                "isMinimized": false,
                "minimizedReason": null,
                "commit": { "oid": RETURNED_HEAD_LIKE },
            }] },
        })),
        RATE_LIMIT,
    );
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            // The read-back names only some-reviewer's earlier approval, with both requests
            // already gone as GitHub takes them off at Submit: the recovery credits the sending
            // account for the confirmed review, and never the other author's.
            read_back_review_answer_with(
                PENDING,
                "APPROVED",
                &[],
                &[("some-reviewer", "APPROVED")],
            ),
            lagging,
        ],
    );

    send_submit(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap();

    let facts = store_facts(&session);
    assert!(
        facts
            .latest_reviews
            .iter()
            .any(|latest| latest.author == Login::new("octocat")
                && latest.state == ReviewState::Approved),
        "the sending account's submitted state stands"
    );
    assert_eq!(
        facts.latest_reviews,
        vec![
            LatestReview {
                author: Login::new("octocat"),
                state: ReviewState::Approved,
            },
            LatestReview {
                author: Login::new("some-reviewer"),
                state: ReviewState::Approved,
            },
        ],
        "the sending account's submitted state stands beside the read-back's own latest reviews"
    );
    assert!(
        facts.review_requests.is_empty(),
        "both requests are gone, as the read-back named them"
    );
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "SubmitPullRequestReview",
            "ReadBackReview",
            "FetchPullRequestContent"
        ],
        "one mutation, the read-back, and the read that confirms it"
    );
    session.stop(PLENTY);

    // A read-back naming no PR confirms nothing, so the check stays queued and locked (#402).
    let no_pr_read_back = answer(
        json!({ "node": {
            "__typename": "PullRequestReview",
            "id": PENDING,
            "state": "APPROVED",
            "pullRequest": Value::Null,
        } }),
        RATE_LIMIT,
    );
    let (folders, _folder) = seeded_submit("submit-readback-no-pr");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let store = Store::open(&folders.database()).unwrap();
    let mut facts = crate::testing::pr_facts(8);
    facts.author = Some(Login::new("some-author"));
    facts.review_requests = vec![Login::new("octocat")];
    facts.updated_at = crate::testing::moment("2026-11-01T10:00:00Z");
    store.save_pull_requests(&gcmon(), vec![facts]).unwrap();
    store.close();
    let (session, _changes, asked) = write_session(
        folders.clone(),
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            no_pr_read_back,
        ],
    );
    let fetching = session.fetching();
    let (checking, waiting) = mpsc::channel();
    let sent_at2 = sent_at;
    let send = std::thread::spawn(move || {
        fetching.submit_review(
            (gcmon(), 8),
            (
                SubmitTarget::Pending {
                    review: NodeId::new(PENDING.to_owned()),
                },
                SubmitEvent::Approve,
                Some(SUMMARY.to_owned()),
                Some(UnsentRevision::new(1)),
                sent_at2,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    waiting.recv_timeout(WAIT).unwrap();

    let saved = saved_text(&session, &summary_place()).unwrap();
    assert_eq!(
        saved.state,
        UnsentState::Checking {
            body: SUMMARY.to_owned(),
        },
        "the check that can't confirm stays locked"
    );
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "SubmitPullRequestReview", "ReadBackReview"],
        "one mutation and its check, with no retry: the answer names no PR"
    );
    session.stop(PLENTY);
    let problem = send.join().unwrap().unwrap_err();
    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
    let store = Store::open(&folders.database()).unwrap();
    assert_eq!(
        store.pending_comment_checks().unwrap().len(),
        1,
        "the Sending record stays for the next try"
    );
    store.close();
}

#[test]
fn a_restored_check_with_no_sending_account_credits_the_reads_own_latest_review() {
    // A Sending record saved before the sending account was kept (or with none known) reads back
    // with no account (#402): the confirmed save then stands the read's own latest review in the
    // submitted state, as the only author the check can name.
    let (folders, _folder) = seeded_submit("submit-readback-no-account");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let store = Store::open(&folders.database()).unwrap();
    let mut facts = crate::testing::pr_facts(8);
    facts.author = Some(Login::new("some-author"));
    facts.review_requests = vec![Login::new("octocat")];
    facts.updated_at = crate::testing::moment("2026-11-01T10:00:00Z");
    store.save_pull_requests(&gcmon(), vec![facts]).unwrap();
    let check = PendingCommentCheck {
        key: UnsentKey {
            repository: gcmon(),
            place: summary_place(),
        },
        revision: UnsentRevision::new(1),
        subject: NodeId::new("PR_8".to_owned()),
        account: None,
        since: sent_at,
        sent_at,
        body: SUMMARY.to_owned(),
        close: None,
        target: PendingWriteTarget::Submit {
            review: NodeId::new(PENDING.to_owned()),
            event: SubmitEvent::Approve,
        },
    };
    store.save_pending_comment_check(&check).unwrap();
    store.close();

    let (session, changed, asked) = start_watched(
        folders.clone(),
        vec![
            signed_in(),
            read_back_review_answer("APPROVED"),
            submitted_content("APPROVED"),
        ],
    );
    assert_locked(&session, &summary_place(), SUMMARY, 1);
    session.fetching().refresh();
    let _change = changed.recv_timeout(WAIT).unwrap();

    let saved = saved_text(&session, &summary_place()).unwrap();
    assert_eq!(saved.state, UnsentState::Empty);
    let facts = store_facts(&session);
    assert_eq!(
        facts.latest_reviews,
        vec![LatestReview {
            author: Login::new("octocat"),
            state: ReviewState::Approved,
        }],
        "with no account known, the read's own latest review in that state stands"
    );
    assert_eq!(facts.review_requests.len(), 0);
    assert_eq!(
        asked_operations(&asked),
        ["ReadBackReview", "FetchPullRequestContent"],
        "recovery sends no mutation"
    );
    session.stop(PLENTY);
    let store = Store::open(&folders.database()).unwrap();
    assert_eq!(store.pending_comment_checks().unwrap().len(), 0);
    store.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_confirmed_read_back_the_store_cannot_read_stays_locked_for_the_next_try() {
    // The review reads back submitted, but the store can't read the PR's facts to save through:
    // a transient failure, so the check stays queued and the summary locked, with the Sending
    // record kept for the next try. No second mutation goes out (#402).
    let (folders, _folder) = seeded_submit("submit-readback-store-fails");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let store = Store::open(&folders.database()).unwrap();
    let mut facts = crate::testing::pr_facts(8);
    facts.author = Some(Login::new("some-author"));
    facts.review_requests = vec![Login::new("octocat")];
    facts.updated_at = crate::testing::moment("2026-11-01T10:00:00Z");
    store.save_pull_requests(&gcmon(), vec![facts]).unwrap();
    crate::store::testing::refuse_pull_request_reads(&store);
    store.close();

    let (session, _changes, asked) = write_session(
        folders.clone(),
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_review_answer("APPROVED"),
            submitted_content("APPROVED"),
        ],
    );
    let fetching = session.fetching();
    let (checking, waiting) = mpsc::channel();
    let sent_at2 = sent_at;
    let send = std::thread::spawn(move || {
        fetching.submit_review(
            (gcmon(), 8),
            (
                SubmitTarget::Pending {
                    review: NodeId::new(PENDING.to_owned()),
                },
                SubmitEvent::Approve,
                Some(SUMMARY.to_owned()),
                Some(UnsentRevision::new(1)),
                sent_at2,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    waiting.recv_timeout(WAIT).unwrap();

    let saved = saved_text(&session, &summary_place()).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(1));
    assert_eq!(
        saved.state,
        UnsentState::Checking {
            body: SUMMARY.to_owned(),
        },
        "the unsettled check keeps the summary locked"
    );
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "SubmitPullRequestReview",
            "ReadBackReview",
            "FetchPullRequestContent"
        ],
        "one mutation, the read-back and its read"
    );
    session.stop(PLENTY);
    let problem = send.join().unwrap().unwrap_err();
    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);

    let store = Store::open(&folders.database()).unwrap();
    assert_eq!(
        store.pending_comment_checks().unwrap().len(),
        1,
        "the Sending record stays for the next try"
    );
    store.close();
}

const DIRECT: &str = "PRR_direct";

fn send_submit_new(
    session: &Session,
    event: SubmitEvent,
    (body, revision): (Option<&str>, Option<i64>),
    sent_at: OffsetDateTime,
) -> Result<(), Error> {
    session.fetching().submit_review(
        (gcmon(), 8),
        (
            SubmitTarget::New,
            event,
            body.map(ToOwned::to_owned),
            revision.map(UnsentRevision::new),
            sent_at,
        ),
        None,
    )
}

fn direct_answer_for(
    review: &str,
    event_state: &str,
    decision: &str,
) -> Result<Reply, Unreachable> {
    let mut pr = submitted_pr_node(event_state, decision);
    pr["reviewDecision"] = json!(decision);
    answer(
        json!({ "addPullRequestReview": { "pullRequestReview": {
            "id": review,
            "author": { "login": "octocat" },
            "fullDatabaseId": "78",
            "state": event_state,
            "submittedAt": "2026-11-04T10:00:00Z",
            "pullRequest": pr,
        } } }),
        RATE_LIMIT,
    )
}

/// The queued read's answer after a direct Submit: the submitted Review in the Conversation.
fn direct_content(state: &str) -> Result<Reply, Unreachable> {
    pull_request_answer(
        pr_content(&json!({
            "headRefOid": RETURNED_HEAD_LIKE,
            "reviews": { "totalCount": 1, "nodes": [{
                "id": DIRECT,
                "fullDatabaseId": "78",
                "author": { "login": "octocat" },
                "state": state,
                "submittedAt": "2026-11-04T10:00:00Z",
                "bodyHTML": "<p>Looks good overall.</p>",
                "isMinimized": false,
                "minimizedReason": null,
                "commit": { "oid": RETURNED_HEAD_LIKE },
            }] },
        })),
        RATE_LIMIT,
    )
}

fn seeded_direct(
    name: &str,
    prior: Vec<crate::facts::pull_request_content::Review>,
) -> (Folders, TempPath) {
    seeded_pr_named(name, prior, vec![], None)
}

/// The viewer's earlier submitted Review, which a direct send's baseline names.
fn prior_direct_review() -> crate::facts::pull_request_content::Review {
    crate::facts::pull_request_content::Review {
        id: Some(ReviewId::new(77)),
        author: Some(Login::new("octocat")),
        state: ReviewState::Approved,
        commit: None,
        submitted_at: hours_ago(2),
        body_html: "<p>Looks good overall.</p>".to_owned(),
        hidden: None,
        threads: vec![],
    }
}

fn read_back_new_answer(
    reviews: &[(&str, u64, &str, &str, &str)],
    review_requests: &[&str],
    latest_reviews: &[(&str, &str)],
) -> Result<Reply, Unreachable> {
    answer(
        json!({ "repository": { "pullRequest": {
            "id": "PR_8",
            "reviews": { "totalCount": reviews.len(), "nodes": reviews.iter().map(|(id, database_id, author, state, body)| json!({
                "id": id,
                "fullDatabaseId": database_id.to_string(),
                "author": { "login": author },
                "state": state,
                "body": body,
            })).collect::<Vec<_>>() },
            "reviewRequests": { "nodes": review_requests.iter().map(|login| json!({
                "requestedReviewer": { "login": login },
            })).collect::<Vec<_>>() },
            "latestReviews": { "nodes": latest_reviews.iter().map(|(login, state)| json!({
                "author": { "login": login },
                "state": state,
            })).collect::<Vec<_>>() },
        } } }),
        RATE_LIMIT,
    )
}

pub(super) fn request_octocat_facts(folders: &Folders) {
    let store = Store::open(&folders.database()).unwrap();
    let mut facts = crate::testing::pr_facts(8);
    facts.author = Some(Login::new("some-author"));
    facts.review_requests = vec![Login::new("octocat")];
    facts.updated_at = crate::testing::moment("2026-11-01T10:00:00Z");
    store.save_pull_requests(&gcmon(), vec![facts]).unwrap();
    store.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn accepting_a_direct_submit_saves_the_review_and_its_state_and_queues_one_read() {
    let (folders, _folder) = seeded_direct("direct-approve", vec![]);
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            direct_answer_for(DIRECT, "APPROVED", "APPROVED"),
            direct_content("APPROVED"),
        ],
    );

    send_submit_new(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap();

    expect_written_change(&changes);
    assert_eq!(changes.recv_timeout(WAIT).unwrap().items, vec![8]);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert!(read.pending.is_empty(), "no Pending review stands");
    assert!(read.pending_review_id.is_none());
    assert_eq!(read.reviews.len(), 1);
    assert_eq!(read.reviews[0].state, ReviewState::Approved);
    let facts = store_facts(&session);
    assert_eq!(facts.review_decision, Some(ReviewDecision::Approved));
    assert_eq!(
        facts.latest_reviews,
        vec![LatestReview {
            author: Login::new("octocat"),
            state: ReviewState::Approved,
        }]
    );
    assert_eq!(facts.review_requests.len(), 0);
    let asked = accepted_review_operations(
        &session,
        &summary_place(),
        (earlier, flagged, sent_at),
        &asked,
    );
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        ["Viewer", "AddPullRequestReview", "FetchPullRequestContent"],
        "one write, then one read of the PR"
    );
    assert_eq!(
        asked[1].1,
        json!({ "input": {
            "pullRequestId": "PR_8",
            "event": "APPROVE",
            "body": SUMMARY,
        } })
    );
    session.stop(PLENTY);
}

#[test]
fn a_direct_approve_without_a_summary_sends_no_body() {
    let (folders, _folder) = seeded_direct("direct-approve-bare", vec![]);
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            direct_answer_for(DIRECT, "APPROVED", "APPROVED"),
            pull_request_answer(pr_content(&json!({})), RATE_LIMIT),
        ],
    );

    send_submit_new(&session, SubmitEvent::Approve, (None, None), sent_at).unwrap();

    let asked = written_operations(&asked);
    assert_eq!(
        asked[1].1,
        json!({ "input": {
            "pullRequestId": "PR_8",
            "event": "APPROVE",
        } })
    );
    let saved = saved_text(&session, &summary_place()).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(1));
    assert_eq!(saved.state, UnsentState::Empty);
    session.stop(PLENTY);
}

#[test]
fn a_direct_submit_is_refused_when_a_refresh_revealed_a_pending_review() {
    let (folders, _folder) = seeded_submit("direct-revealed-pending");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);

    let problem = send_submit_new(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "You now have a Pending review on GitHub. Reopen the PR, and submit the review it shows \
         now."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    let saved = saved_text(&session, &summary_place()).unwrap();
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: SUMMARY.to_owned(),
            not_sent: false,
        }
    );
    session.stop(PLENTY);
}

#[test]
fn a_direct_submit_is_refused_when_a_kept_pending_draft_has_no_review_id() {
    let (folders, _folder) = seeded_pr_named(
        "direct-kept-draft",
        vec![],
        vec![thread_line("PRRT_draft", Submission::Pending)],
        None,
    );
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);

    let problem = send_submit_new(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "Tsugiki hasn't read this PR's Pending review from GitHub yet. Open the PR again, and \
         submit once it has."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    let saved = saved_text(&session, &summary_place()).unwrap();
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: SUMMARY.to_owned(),
            not_sent: false,
        }
    );
    session.stop(PLENTY);
}

#[test]
fn a_refused_direct_submit_keeps_the_summary_and_sends_nothing_more() {
    let (folders, _folder) = seeded_direct("direct-refused", vec![]);
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let refused = erring(
        json!({ "addPullRequestReview": { "pullRequestReview": Value::Null } }),
        ("UNPROCESSABLE", "Review can't be submitted."),
        json!(["addPullRequestReview"]),
    );
    let (session, _changes, asked) = write_session(folders.clone(), vec![signed_in(), refused]);

    let problem = send_submit_new(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(problem.message, "GitHub said: Review can't be submitted.");
    let saved = saved_text(&session, &summary_place()).unwrap();
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: SUMMARY.to_owned(),
            not_sent: false,
        }
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "AddPullRequestReview"],
        "one mutation, no read-back: GitHub refused it outright"
    );
    session.stop(PLENTY);
    let store = Store::open(&folders.database()).unwrap();
    assert_eq!(store.pending_comment_checks().unwrap().len(), 0);
    store.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn an_unknown_direct_submit_is_read_back_after_its_baseline_and_never_sent_twice() {
    // Confirmed: a new matching Review after the baseline confirms the write.
    let (folders, _folder) =
        seeded_direct("direct-readback-confirmed", vec![prior_direct_review()]);
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    request_octocat_facts(&folders);
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_new_answer(
                &[
                    (PENDING, 77, "octocat", "APPROVED", SUMMARY),
                    (DIRECT, 78, "octocat", "APPROVED", SUMMARY),
                ],
                &[],
                &[("octocat", "APPROVED")],
            ),
            direct_content("APPROVED"),
        ],
    );

    send_submit_new(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap();

    let saved = saved_text(&session, &summary_place()).unwrap();
    assert_eq!(saved.state, UnsentState::Empty);
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(sent_at), false, Some(earlier), Some(flagged))
    );
    let facts = store_facts(&session);
    assert_eq!(facts.review_requests.len(), 0);
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "AddPullRequestReview",
            "ReadBackNewReview",
            "FetchPullRequestContent"
        ],
        "one mutation, then the read-back and its read"
    );
    session.stop(PLENTY);

    // Not confirmed: only the older matching Review stands, so nothing confirms the send.
    let (folders, _folder) = seeded_direct("direct-readback-older", vec![prior_direct_review()]);
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_new_answer(
                &[(PENDING, 77, "octocat", "APPROVED", SUMMARY)],
                &["octocat"],
                &[("octocat", "APPROVED")],
            ),
        ],
    );

    let problem = send_submit_new(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(problem.message, "Not sent");
    let saved = saved_text(&session, &summary_place()).unwrap();
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: SUMMARY.to_owned(),
            not_sent: true,
        }
    );
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "AddPullRequestReview", "ReadBackNewReview"],
        "one mutation, and the older match confirms nothing"
    );
    session.stop(PLENTY);
}

#[test]
fn a_confirmed_direct_read_back_whose_pr_read_names_no_head_keeps_the_stored_head() {
    let (folders, _folder) = seeded_direct("direct-readback-no-head", vec![]);
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    request_octocat_facts(&folders);
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_new_answer(
                &[(DIRECT, 78, "octocat", "COMMENTED", SUMMARY)],
                &[],
                &[("octocat", "COMMENTED")],
            ),
            pull_request_answer(
                pr_content(&json!({
                    "headRefOid": "not-a-sha",
                    "reviews": { "totalCount": 1, "nodes": [{
                        "id": DIRECT,
                        "fullDatabaseId": "78",
                        "author": { "login": "octocat" },
                        "state": "COMMENTED",
                        "submittedAt": "2026-11-04T10:00:00Z",
                        "bodyHTML": "<p>Looks good overall.</p>",
                        "isMinimized": false,
                        "commit": { "oid": RETURNED_HEAD_LIKE },
                    }] },
                })),
                RATE_LIMIT,
            ),
        ],
    );

    send_submit_new(
        &session,
        SubmitEvent::Comment,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap();

    assert_eq!(
        saved_text(&session, &summary_place()).unwrap().state,
        UnsentState::Empty,
        "the confirmed Submit clears the summary"
    );
    let facts = store_facts(&session);
    assert_eq!(
        facts.head.as_ref().map(crate::facts::CommitSha::as_str),
        Some("1111111111111111111111111111111111111111"),
        "a read naming no head leaves the stored head standing"
    );
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "AddPullRequestReview",
            "ReadBackNewReview",
            "FetchPullRequestContent"
        ]
    );
    session.stop(PLENTY);
}

#[test]
fn a_submit_whose_read_back_review_query_fails_keeps_the_check_for_the_next_try() {
    let (folders, _folder) = seeded_submit("submit-readback-fails");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let kept = folders.clone();
    let RefusedReadBackWrite {
        session,
        asked,
        waiting,
        changes: _changes,
        send,
    } = refused_read_back_write(folders, move |fetching, checking| {
        fetching.submit_review(
            (gcmon(), 8),
            (
                SubmitTarget::Pending {
                    review: NodeId::new(PENDING.to_owned()),
                },
                SubmitEvent::Approve,
                Some(SUMMARY.to_owned()),
                Some(UnsentRevision::new(1)),
                sent_at,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    waiting.recv_timeout(WAIT).unwrap();

    assert_eq!(
        saved_text(&session, &summary_place()).unwrap().state,
        UnsentState::Checking {
            body: SUMMARY.to_owned(),
        },
        "the failed read leaves the summary locked in Checking"
    );
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "SubmitPullRequestReview", "ReadBackReview"]
    );
    session.stop(PLENTY);
    let problem = send.join().unwrap().unwrap_err();
    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);

    // The Sending record still stands, so a restart resumes the check.
    assert_sending_record_kept(&kept);
}

#[test]
fn a_submit_whose_confirmed_pr_read_fails_keeps_the_check_for_the_next_try() {
    let (folders, _folder) = seeded_submit("submit-pr-read-fails");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let kept = folders.clone();
    // The review reads back confirmed, then the PR read behind it fails
    // transiently: `save_submitted`'s `?` ends the check with that failure,
    // and the queue keeps the Sending record locked for the next try.
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_review_answer("APPROVED"),
            replied(503, "Unavailable"),
        ],
    );
    let fetching = session.fetching();
    let (checking, waiting) = mpsc::channel();
    let send = std::thread::spawn(move || {
        fetching.submit_review(
            (gcmon(), 8),
            (
                SubmitTarget::Pending {
                    review: NodeId::new(PENDING.to_owned()),
                },
                SubmitEvent::Approve,
                Some(SUMMARY.to_owned()),
                Some(UnsentRevision::new(1)),
                sent_at,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    waiting.recv_timeout(WAIT).unwrap();

    assert_eq!(
        saved_text(&session, &summary_place()).unwrap().state,
        UnsentState::Checking {
            body: SUMMARY.to_owned(),
        },
        "the failed PR read leaves the summary locked in Checking"
    );
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "SubmitPullRequestReview",
            "ReadBackReview",
            "FetchPullRequestContent"
        ]
    );
    session.stop(PLENTY);
    assert_eq!(
        send.join().unwrap().unwrap_err().kind,
        ErrorKind::WriteOutcomeUnknown
    );

    // The Sending record still stands, so a restart resumes the check.
    assert_sending_record_kept(&kept);
}

#[test]
fn accepting_a_direct_comment_submits_one_review_and_leaves_no_pending() {
    let (folders, _folder) = seeded_direct("direct-comment", vec![]);
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            direct_answer_for(DIRECT, "COMMENTED", "APPROVED"),
            direct_content("COMMENTED"),
        ],
    );

    send_submit_new(
        &session,
        SubmitEvent::Comment,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap();

    expect_written_change(&changes);
    assert_eq!(changes.recv_timeout(WAIT).unwrap().items, vec![8]);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert!(read.pending.is_empty(), "the Pending threads are submitted");
    assert!(read.pending_review_id.is_none());
    assert_eq!(read.reviews.len(), 1);
    assert_eq!(read.reviews[0].state, ReviewState::Commented);
    assert_eq!(
        saved_text(&session, &summary_place()).unwrap().state,
        UnsentState::Empty
    );
    let asked = written_operations(&asked);
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        ["Viewer", "AddPullRequestReview", "FetchPullRequestContent"],
        "one write, then one read of the PR"
    );
    assert_eq!(
        asked[1].1,
        json!({ "input": {
            "pullRequestId": "PR_8",
            "event": "COMMENT",
            "body": SUMMARY,
        } })
    );
    session.stop(PLENTY);
}

#[test]
fn a_direct_submit_without_a_read_conversation_is_refused_before_transport() {
    let (folders, _folder) = temp_folders("direct-never-read");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);

    let problem = send_submit_new(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "Tsugiki hasn't read this PR's Pending review from GitHub yet. Open the PR again, and \
         submit once it has."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    let saved = saved_text(&session, &summary_place()).unwrap();
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: SUMMARY.to_owned(),
            not_sent: false,
        }
    );
    session.stop(PLENTY);
}

#[test]
fn a_direct_submit_whose_baseline_review_has_no_id_is_refused_before_transport() {
    let mut prior = prior_direct_review();
    prior.id = None;
    let (folders, _folder) = seeded_direct("direct-baseline-unknown", vec![prior]);
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);

    let problem = send_submit_new(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    let saved = saved_text(&session, &summary_place()).unwrap();
    assert_eq!(
        saved.state,
        UnsentState::Draft {
            body: SUMMARY.to_owned(),
            not_sent: false,
        }
    );
    session.stop(PLENTY);
}

#[test]
fn replays_the_direct_submit_recording() {
    let (folders, _folder) = seeded_direct("replay-direct-submit-approve", vec![]);
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    let dir = recordings().join("pr-1173").join("direct-submit-approve");
    let (board, changes) = changes_board();
    let session = Session::start(
        board,
        Ok(folders),
        reaching(access(ReplayedWrites(Replayer::new(dir)))),
        HOURLY,
    );

    send_submit_new(
        &session,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap();

    expect_written_change(&changes);
    let read = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(read.pending.len(), 0);
    assert!(read.pending_review_id.is_none());
    assert_eq!(read.reviews.len(), 1);
    assert_eq!(read.reviews[0].state, ReviewState::Approved);
    assert_eq!(
        saved_text(&session, &summary_place()).unwrap().state,
        UnsentState::Empty
    );
    session.stop(PLENTY);
}

#[test]
#[expect(
    clippy::cognitive_complexity,
    reason = "a restart test checks the saved record, locked state and resumed recovery in one flow"
)]
#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
fn a_stalled_direct_check_restores_locked_and_resumes_without_sending_again() {
    let (folders, _folder) = seeded_direct("direct-stall", vec![prior_direct_review()]);
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    draft_summary(&folders, SUMMARY, 1);
    request_octocat_facts(&folders);
    let sent1 = sent_at;
    let stalled = stalled_write(folders.clone(), move |fetching1, checking| {
        fetching1.submit_review(
            (gcmon(), 8),
            (
                SubmitTarget::New,
                SubmitEvent::Approve,
                Some(SUMMARY.to_owned()),
                Some(UnsentRevision::new(1)),
                sent1,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });
    let problem = stop_stalled(stalled);
    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);

    let store = Store::open(&folders.database()).unwrap();
    let checks = store.pending_comment_checks().unwrap();
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0].key.place, summary_place());
    assert_eq!(checks[0].revision, UnsentRevision::new(1));
    assert_eq!(checks[0].body, SUMMARY);
    assert_eq!(checks[0].sent_at, sent_at);
    assert!(matches!(
        &checks[0].target,
        PendingWriteTarget::SubmitNew { baseline, event }
        if *baseline == Some(ReviewId::new(77)) && *event == SubmitEvent::Approve
    ));
    store.close();

    let (session2, changed2, asked2) = start_watched(
        folders.clone(),
        vec![
            Err(Unreachable::Offline),
            signed_in(),
            read_back_new_answer(
                &[
                    (PENDING, 77, "octocat", "APPROVED", SUMMARY),
                    (DIRECT, 78, "octocat", "APPROVED", SUMMARY),
                ],
                &[],
                &[("octocat", "APPROVED")],
            ),
            direct_content("APPROVED"),
        ],
    );
    assert_locked(&session2, &summary_place(), SUMMARY, 1);
    assert!(changed2.try_recv().is_err(), "no verdict while offline");
    let duplicate = send_submit_new(
        &session2,
        SubmitEvent::Approve,
        (Some(SUMMARY), Some(1)),
        sent_at,
    )
    .unwrap_err();
    assert_eq!(duplicate.kind, ErrorKind::WriteOutcomeUnknown);

    session2.fetching().refresh();
    assert_eq!(changed2.recv_timeout(WAIT).unwrap().items, vec![8]);
    let saved = saved_text(&session2, &summary_place()).unwrap();
    assert_eq!(saved.revision, UnsentRevision::new(2));
    assert_eq!(saved.state, UnsentState::Empty);
    assert_eq!(
        gcmon_write_marks(&session2),
        (Some(sent_at), false, Some(earlier), Some(flagged))
    );
    assert_eq!(
        asked_operations(&asked2),
        ["Viewer", "ReadBackNewReview", "FetchPullRequestContent"],
        "recovery sends no mutation"
    );
    session2.stop(PLENTY);
    let store = Store::open(&folders.database()).unwrap();
    assert_eq!(store.pending_comment_checks().unwrap().len(), 0);
    store.close();
}
