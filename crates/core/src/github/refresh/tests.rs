use super::*;
use crate::error::ErrorKind;
use crate::facts::pull_requests::{PrState, ReviewState};
use crate::github::Unreachable;
use crate::github::in_flight::Asking;
use crate::github::points::HourPoints;
use crate::github::replay::Replayer;
use crate::github::testing::{
    RATE_LIMIT, Scripted, answer, github, in_flight_heard, page_info, replied, reply_ok,
};
use crate::github::{ConditionalReply, Reply, Transport};
use crate::testing::{cpython, moment, recordings};
use crate::token::Token;
use std::sync::mpsc::{self, Sender};
use tsugiki_test_git::pass_on;

const START: ListPlace = ListPlace::Next(None);
const NEWER: &str = "2026-11-04T10:30:00Z";
const OLDER: &str = "2026-11-04T09:00:00Z";

fn since() -> OffsetDateTime {
    moment("2026-11-04T10:00:00Z")
}

fn filter(text: &str) -> FilterQuery {
    text.to_owned().try_into().unwrap()
}

fn pr(number: u32, updated_at: &str) -> Value {
    json!({ "id": format!("id{number}"), "number": number, "updatedAt": updated_at })
}

fn issue(number: u32) -> Value {
    json!({
        "number": number,
        "title": format!("Issue {number}"),
        "updatedAt": NEWER,
        "state": "OPEN",
        "stateReason": null,
        "assignees": { "nodes": [] },
        "labels": { "nodes": [] },
        "timelineItems": { "nodes": [] },
        "author": { "login": "some-author" },
    })
}

fn list(nodes: &[Value], next: Option<&str>) -> Value {
    json!({ "pageInfo": page_info(next), "nodes": nodes })
}

/// An answer with these lists, and the fields of `searches` next to them.
fn polled(issues: &Value, prs: &Value, searches: Value) -> Result<Reply, Unreachable> {
    let mut data = searches;
    data["repository"] = json!({
        "openIssues": { "totalCount": 7 },
        "openPrs": { "totalCount": 5 },
        "issues": issues,
        "pullRequests": prs,
    });
    answer(data, RATE_LIMIT)
}

fn poll_of<'a>(
    issues: &'a ListPlace,
    prs: &'a ListPlace,
    filters: &'a [FilterQuery],
) -> PollRequest<'a> {
    PollRequest {
        since: since(),
        issues,
        pull_requests: prs,
        filters,
        size: 50,
    }
}

#[test]
fn a_poll_asks_for_each_list_and_narrows_each_filter_to_the_same_time() {
    let filters = [filter("is:open OR label:bug"), filter("author:@me")];
    let empty = json!({ "issueCount": 0, "pageInfo": page_info(None), "nodes": [] });
    let searches = json!({ "f0": empty, "f1": empty });
    let (script, asked) = Scripted::new(vec![polled(&list(&[], None), &list(&[], None), searches)]);

    let answer = github(script)
        .poll_repository(&cpython(), &poll_of(&START, &START, &filters))
        .unwrap();

    let (operation, sent) = asked.recv().unwrap();
    assert_eq!(operation, "RefreshRepository");
    assert_eq!(sent["owner"], "python");
    assert_eq!(sent["name"], "cpython");
    assert_eq!(sent["since"], "2026-11-04T10:00:00Z");
    assert_eq!(sent["issues"], 50);
    assert_eq!(sent["prs"], 50);
    assert_eq!(
        sent["filter0"],
        "repo:python/cpython (is:open OR label:bug) updated:>=2026-11-04T10:00:00Z"
    );
    assert_eq!(
        sent["filter1"],
        "repo:python/cpython (author:@me) updated:>=2026-11-04T10:00:00Z"
    );
    assert_eq!(answer.open, OpenItems { issues: 7, prs: 5 });
    assert_eq!(answer.filters.len(), 2);
    assert_eq!(answer.filters[1].0, filter("author:@me"));
}

#[test]
fn a_poll_with_no_filters_asks_for_no_searches() {
    assert!(!poll_query(0).contains("search("));
    assert!(!poll_query(0).contains("$first"));
    assert!(poll_query(2).contains("$first: Int!"));
    assert!(poll_query(2).contains("f1: search(query: $filter1"));
}

#[test]
fn a_poll_reads_what_changed() {
    let filters = [filter("a")];
    let hit = json!({
        "__typename": "Issue",
        "number": 3,
        "updatedAt": NEWER,
        "repository": { "nameWithOwner": "python/cpython" },
    });
    let searches = json!({ "f0": {
        "issueCount": 1,
        "pageInfo": page_info(Some("more")),
        "nodes": [hit],
    } });
    let (script, _asked) = Scripted::new(vec![polled(
        &list(&[issue(1), Value::Null], None),
        &list(&[pr(2, NEWER), Value::Null], None),
        searches,
    )]);

    let answer = github(script)
        .poll_repository(&cpython(), &poll_of(&START, &START, &filters))
        .unwrap();

    assert_eq!(answer.issues[0].number, 1);
    assert_eq!(answer.issues[0].title, "Issue 1");
    assert_eq!(answer.pull_requests[0].number, 2);
    assert_eq!(answer.next_issues, ListPlace::Finished);
    assert_eq!(answer.next_pull_requests, ListPlace::Finished);
    let (_, page) = &answer.filters[0];
    assert_eq!(page.hits[0].number, 3);
    assert_eq!(page.next.as_deref(), Some("more"));
}

#[test]
fn a_list_with_more_pages_says_where_to_carry_on() {
    let (script, _asked) = Scripted::new(vec![polled(
        &list(&[issue(1)], Some("issues")),
        &list(&[pr(2, NEWER)], Some("prs")),
        json!({}),
    )]);

    let answer = github(script)
        .poll_repository(&cpython(), &poll_of(&START, &START, &[]))
        .unwrap();

    assert_eq!(
        answer.next_issues,
        ListPlace::Next(Some("issues".to_owned()))
    );
    assert_eq!(
        answer.next_pull_requests,
        ListPlace::Next(Some("prs".to_owned()))
    );
}

#[test]
fn the_first_pr_older_than_the_poll_ends_the_list() {
    let (script, _asked) = Scripted::new(vec![polled(
        &list(&[], None),
        &list(&[pr(2, NEWER), pr(3, OLDER)], Some("more")),
        json!({}),
    )]);

    let answer = github(script)
        .poll_repository(&cpython(), &poll_of(&START, &START, &[]))
        .unwrap();

    let numbers: Vec<u32> = answer.pull_requests.iter().map(|pr| pr.number).collect();
    assert_eq!(numbers, [2]);
    assert_eq!(answer.next_pull_requests, ListPlace::Finished);
}

#[test]
fn a_list_already_read_asks_for_nothing_and_stays_finished() {
    let next = ListPlace::Next(Some("cursor".to_owned()));
    let (script, asked) = Scripted::new(vec![polled(
        &list(&[], Some("ignored")),
        &list(&[], None),
        json!({}),
    )]);

    let answer = github(script)
        .poll_repository(&cpython(), &poll_of(&ListPlace::Finished, &next, &[]))
        .unwrap();

    let (_, sent) = asked.recv().unwrap();
    assert_eq!(sent["issues"], 0);
    assert_eq!(sent["issuesAfter"], Value::Null);
    assert_eq!(sent["prs"], 50);
    assert_eq!(sent["prsAfter"], "cursor");
    assert_eq!(answer.next_issues, ListPlace::Finished);
    assert!(answer.next_issues.is_finished());
}

#[test]
fn a_poll_github_refuses_says_so() {
    let refused = reply_ok(r#"{"data":null,"errors":[{"message":"Bad query"}]}"#);
    let (script, _asked) = Scripted::new(vec![refused]);

    let problem = github(script)
        .poll_repository(&cpython(), &poll_of(&START, &START, &[]))
        .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::QueryRefused);
}

/// Answers each list check the same way, and says what it was asked.
struct Lists {
    answer: Result<ConditionalReply, Unreachable>,
    asked: Sender<(String, Option<String>)>,
}

impl Transport for Lists {
    fn post(&self, _: &Token, _: &Request<'_>) -> Result<Reply, Unreachable> {
        Err(Unreachable::Offline)
    }

    fn get(
        &self,
        _: &Token,
        request: &ConditionalGet<'_>,
    ) -> Result<ConditionalReply, Unreachable> {
        let seen = (request.path.to_string(), request.etag.map(str::to_owned));
        pass_on(&self.asked, seen);
        self.answer.clone()
    }
}

fn listing(answer: Result<ConditionalReply, Unreachable>, tag: Option<&Etag>) -> ListCheck {
    let lists = Lists {
        answer,
        asked: mpsc::channel().0,
    };
    github(lists).check_list(&cpython(), tag).unwrap()
}

fn checked(status: u16, etag: Option<&str>) -> Result<ConditionalReply, Unreachable> {
    Ok(ConditionalReply {
        date: None,
        status,
        etag: etag.map(str::to_owned),
    })
}

#[test]
fn a_list_check_sends_the_tag_it_was_given() {
    let (sent, asked) = mpsc::channel();
    let lists = Lists {
        answer: checked(304, None),
        asked: sent,
    };
    let tag = Etag::new("W/\"abc\"");

    let check = github(lists).check_list(&cpython(), Some(&tag));

    assert_eq!(check, Ok(ListCheck::Same));
    assert_eq!(
        asked.recv().unwrap(),
        (
            "/repos/python/cpython/issues?state=all&sort=updated&per_page=1".to_owned(),
            Some("W/\"abc\"".to_owned())
        )
    );
}

#[test]
fn a_list_check_is_in_flight_until_github_answers() {
    let lists = Lists {
        answer: checked(304, None),
        asked: mpsc::channel().0,
    };
    let mut github = github(lists);
    let (announce, heard) = in_flight_heard();
    github.announce_in_flight(announce);
    let refresh = Asking::Refresh {
        repository: cpython(),
    };

    let check = github.asking(refresh.clone(), || github.check_list(&cpython(), None));

    assert_eq!(check, Ok(ListCheck::Same));
    assert_eq!(heard.try_iter().collect::<Vec<_>>(), [Some(refresh), None]);
}

#[test]
fn a_list_check_says_nothing_about_graphql() {
    let lists = Lists {
        answer: checked(304, None),
        asked: mpsc::channel().0,
    };
    let github = github(lists);

    assert_eq!(github.check_list(&cpython(), None), Ok(ListCheck::Same));
    assert_eq!(github.viewer().unwrap_err().kind, ErrorKind::Offline);
}

#[test]
fn a_list_that_moved_gives_its_new_tag() {
    let check = listing(checked(200, Some("\"new\"")), None);
    assert_eq!(check, ListCheck::Moved(Some(Etag::new("\"new\""))));
}

#[test]
fn a_list_check_that_fails_counts_as_moved() {
    assert_eq!(listing(checked(200, None), None), ListCheck::Moved(None));
    assert_eq!(listing(checked(500, None), None), ListCheck::Moved(None));
    assert_eq!(
        listing(Err(Unreachable::Offline), None),
        ListCheck::Moved(None)
    );
}

#[test]
fn a_transport_with_no_rest_counts_as_unreachable() {
    let (script, _asked) = Scripted::new(Vec::new());
    assert_eq!(
        github(script).check_list(&cpython(), None),
        Ok(ListCheck::Moved(None))
    );
}

#[test]
fn a_list_check_while_the_rate_limit_holds_asks_nothing_and_fails() {
    let (sent, asked) = mpsc::channel();
    let lists = Lists {
        answer: checked(304, None),
        asked: sent,
    };
    let github = github(lists);
    github.points.set(Some(HourPoints {
        limit: 5000,
        used: 4990,
        remaining: 10,
        resets_at: OffsetDateTime::now_utc() + time::Duration::minutes(20),
        spent: 0,
        since: None,
    }));

    let check = github.check_list(&cpython(), Some(&Etag::new("W/\"abc\"")));

    assert!(
        matches!(check, Err(ref e) if matches!(e.kind, ErrorKind::RateLimited { .. })),
        "{check:?}"
    );
    assert!(asked.try_recv().is_err(), "the check asked GitHub");
}

fn probe_answer(fields: &Value) -> Result<Reply, Unreachable> {
    answer(json!({ "repository": fields }), RATE_LIMIT)
}

fn probed(number: u32) -> Value {
    json!({
        "number": number,
        "reviewRequests": { "nodes": [{ "requestedReviewer": { "login": "some-reviewer" } }] },
        "timelineItems": { "nodes": [] },
        "latestReviews": { "nodes": [{ "author": { "login": "some-author" }, "state": "APPROVED" }] },
        "lastCommit": { "nodes": [{ "commit": { "statusCheckRollup": { "state": "SUCCESS" } } }] },
    })
}

#[test]
fn a_probe_reads_ci_and_reviews_and_skips_a_pr_that_has_gone() {
    let fields = json!({ "p1": probed(1), "p2": null });
    let (script, asked) = Scripted::new(vec![probe_answer(&fields)]);

    let batch = github(script)
        .probe_pull_requests(&cpython(), &[1, 2, 3], 2)
        .unwrap();

    assert_eq!(asked.recv().unwrap().0, "ProbePullRequests");
    assert_eq!(batch.asked_for, 2);
    assert_eq!(
        batch.probes,
        [PrProbe {
            number: 1,
            ci: Some(CiState::Success),
            review_requests: vec![Login::new("some-reviewer")],
            latest_reviews: vec![LatestReview {
                author: Login::new("some-author"),
                state: ReviewState::Approved,
            }],
            updated_at: None,
            merge: MergeObservation::default(),
        }]
    );
}

#[test]
fn a_probe_asks_for_half_after_a_bad_gateway() {
    let bad_gateway = replied(502, "");
    let (script, _asked) =
        Scripted::new(vec![bad_gateway, probe_answer(&json!({ "p1": probed(1) }))]);

    let batch = github(script)
        .probe_pull_requests(&cpython(), &[1, 2], 2)
        .unwrap();

    assert_eq!(batch.asked_for, 1);
}

#[test]
fn a_probe_of_each_number_asks_for_it_by_name() {
    let query = probe_query(&[5, 6]);
    assert!(query.contains("p5: pullRequest(number: 5)"));
    assert!(query.contains("p6: pullRequest(number: 6)"));
}

#[test]
fn a_probe_changes_only_what_it_read() {
    let stored = PullRequestFacts {
        number: 1,
        title: "A title".to_owned(),
        state: PrState::Open,
        is_draft: true,
        author: None,
        target_branch: "main".to_owned(),
        ci: Some(CiState::Pending),
        updated_at: since(),
        review_requests: Vec::new(),
        latest_reviews: Vec::new(),
        assignees: vec![Login::new("some-assignee")],
        labels: vec![],
        closing_issues: vec![9],
        merge_commit: None,
        base: None,
        head: None,
        mergeability: None,
        off_default: None,
    };
    let probe = PrProbe {
        number: 1,
        ci: Some(CiState::Failure),
        review_requests: vec![Login::new("some-reviewer")],
        latest_reviews: Vec::new(),
        updated_at: None,
        merge: MergeObservation::default(),
    };

    let after = probe.applied_to(&stored);

    assert_eq!(
        after,
        PullRequestFacts {
            ci: Some(CiState::Failure),
            review_requests: vec![Login::new("some-reviewer")],
            ..stored
        }
    );
}

/// The text of the recorded query in `<operation>.json`, which says what a test has to ask to replay it.
fn recorded_query(operation: &str) -> String {
    let text = std::fs::read_to_string(recordings().join(format!("{operation}.json"))).unwrap();
    let recording: Value = serde_json::from_str(&text).unwrap();
    recording["query"].as_str().unwrap().to_owned()
}

#[test]
fn the_recorded_poll_reads_as_a_poll() {
    let filters = [filter("a"), filter("b")];
    let github = github(Replayer::new(recordings()));

    let answer = github
        .poll_repository(&cpython(), &poll_of(&START, &START, &filters))
        .unwrap();

    assert!(answer.open.total() > 0);
    assert_eq!(answer.filters.len(), 2);
    assert!(answer.issues.iter().any(|issue| !issue.labels.is_empty()));
}

#[test]
fn the_recorded_probe_reads_as_a_probe() {
    let query = recorded_query("ProbePullRequests");
    let numbers: Vec<u32> = query
        .split(" p")
        .skip(1)
        .filter_map(|field| field.split_once(':')?.0.parse().ok())
        .collect();
    let github = github(Replayer::new(recordings()));

    let batch = github
        .probe_pull_requests(&cpython(), &numbers, numbers.len())
        .unwrap();

    assert!(!batch.probes.is_empty());
}

#[test]
fn a_list_checks_date_sets_githubs_clock_and_a_proxys_doesnt() {
    let ahead = OffsetDateTime::now_utc() + time::Duration::minutes(5);
    let clock_after = |status: u16| {
        let answer = Ok(ConditionalReply {
            status,
            etag: None,
            date: Some(ahead),
        });
        let lists = Lists {
            answer,
            asked: mpsc::channel().0,
        };
        let github = github(lists);
        drop(github.check_list(&cpython(), None));
        github.clock().now()
    };

    assert!(clock_after(304) >= ahead);
    assert!(clock_after(407) < ahead - time::Duration::minutes(4));
}

#[test]
fn a_probe_reads_updated_at_commits_and_mergeable() {
    let query = probe_query(&[5]);
    assert!(query.contains("updatedAt baseRefOid headRefOid mergeable"));

    let base = "1111111111111111111111111111111111111111";
    let head = "2222222222222222222222222222222222222222";
    let prev = "3333333333333333333333333333333333333333";
    let mut with_merge = probed(5);
    with_merge["updatedAt"] = json!(NEWER);
    with_merge["baseRefOid"] = json!(base);
    with_merge["headRefOid"] = json!(head);
    with_merge["mergeable"] = json!("CONFLICTING");
    with_merge["headForcePush"] = json!({
        "nodes": [{
            "createdAt": NEWER,
            "beforeCommit": { "oid": prev },
            "afterCommit": { "oid": head },
        }]
    });
    with_merge["baseForcePush"] = json!({
        "nodes": [{
            "createdAt": NEWER,
            "beforeCommit": { "oid": prev },
            "afterCommit": { "oid": base },
        }]
    });
    let (script, _asked) = Scripted::new(vec![probe_answer(&json!({
        "p5": with_merge,
        "p6": probed(6),
    }))]);

    let batch = github(script)
        .probe_pull_requests(&cpython(), &[5, 6], 2)
        .unwrap();

    assert_eq!(batch.probes.len(), 2);
    let fifth = batch.probes.iter().find(|p| p.number == 5).unwrap();
    let sixth = batch.probes.iter().find(|p| p.number == 6).unwrap();
    assert_eq!(fifth.updated_at, Some(moment(NEWER)));
    assert_eq!(
        fifth.merge,
        MergeObservation {
            head: CommitSha::parse(head),
            base: CommitSha::parse(base),
            mergeable: Some(MergeableState::Conflicting),
            resets: crate::facts::pull_requests::RefResets {
                head: Some(crate::facts::pull_requests::RefReset {
                    before: CommitSha::parse(prev).unwrap(),
                    after: CommitSha::parse(head).unwrap(),
                    at: moment(NEWER),
                }),
                base: Some(crate::facts::pull_requests::RefReset {
                    before: CommitSha::parse(prev).unwrap(),
                    after: CommitSha::parse(base).unwrap(),
                    at: moment(NEWER),
                }),
            },
        }
    );
    assert_eq!(sixth.updated_at, None);
    assert_eq!(sixth.merge, MergeObservation::default());
}
