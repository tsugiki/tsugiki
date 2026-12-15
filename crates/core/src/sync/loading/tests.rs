use serde_json::{Value, json};
use time::{Duration, OffsetDateTime};

use crate::github::testing::{dated, pull_request_answer, signed_in_as};
use crate::github::{Reply, Unreachable};
use crate::login::Login;
use crate::repository::{FoundRepository, OpenItems, RepositoryCounts};
use crate::repository_settings::{RepositoryCheck, RepositorySettings};
use crate::status::SyncPart;
use crate::store::FirstSyncPlace;
use crate::sync::recovery::{Scenario, recovers_from_each_failure, resumes_after_each_step};
use crate::sync::testing::{
    FEW, Harness, LARGE, RATE_LIMIT, comment_by, counted, counted_as, cpython, cross_references,
    empty_window_page, fetched_nodes, hours_ago_text, issue_references, issue_references_with_more,
    issues, plain, pr_node, run_to_the_end, searches_finding, up_to_the_first_issue, window_issue,
    window_issue_referencing, window_page, window_pr,
};
use crate::sync::{Progress, Step, Syncs, UserWorkSync};

/// The replies up to the queue, for a user with no work.
fn up_to_the_queue() -> Vec<Result<Reply, Unreachable>> {
    searches_finding(&[])
}

/// PR `number`, merged, naming no Issue.
fn merged(number: u32) -> Value {
    pr_node(
        number,
        &json!({
            "title": format!("Fix it {number}"),
            "state": "MERGED",
            "mergeCommit": { "oid": format!("{number:040x}") },
        }),
    )
}

fn syncing() -> Syncs {
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    syncs
}

fn run_steps(syncs: &mut Syncs, harness: &Harness, steps: usize) {
    for _ in 0..steps {
        drop(syncs.step(&harness.github, &harness.db.store).unwrap());
    }
}

/// Runs until the sync has asked GitHub for `operation`.
fn run_until_asked(syncs: &mut Syncs, harness: &Harness, operation: &str) -> Vec<(String, Value)> {
    let mut asked = Vec::new();
    while !asked
        .iter()
        .any(|(name, _): &(String, Value)| name == operation)
    {
        drop(syncs.step(&harness.github, &harness.db.store).unwrap());
        asked.extend(harness.asked.try_iter());
    }
    asked
}

/// The PRs that each fetch asked for, in order.
fn fetched_ids(asked: &[(String, Value)]) -> Vec<Value> {
    asked
        .iter()
        .filter(|(name, _)| name == "FetchTreePullRequests")
        .map(|(_, sent)| sent["ids"].clone())
        .collect()
}

fn queue_operations(harness: &Harness) -> Vec<String> {
    let operations = harness.operations();
    let first = operations
        .iter()
        .position(|name| !name.starts_with("Search"))
        .unwrap_or(operations.len());
    operations.into_iter().skip(first).collect()
}

#[test]
fn the_users_own_trees_load_before_the_window() {
    let mut replies = up_to_the_first_issue();
    replies.push(issue_references(&[(1, &[5])], RATE_LIMIT));
    replies.push(fetched_nodes(&[merged(5)], RATE_LIMIT));
    replies.push(empty_window_page());
    replies.push(empty_window_page());
    let harness = Harness::with_window("queue-own-first", replies);
    let mut syncs = syncing();

    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(
        queue_operations(&harness),
        [
            "FetchPullRequests",
            "FetchIssues",
            "FetchIssueReferences",
            "FetchTreePullRequests",
            "WindowIssues",
            "WindowPullRequests",
        ]
    );
    assert_eq!(harness.numbers(), [1, 5]);
    harness.finish();
}

#[test]
fn a_page_and_a_batch_take_turns() {
    let at = hours_ago_text(1);
    let mut replies = up_to_the_queue();
    replies.push(window_page(
        &[window_issue_referencing(10, &at, &[20])],
        Some("more"),
        RATE_LIMIT,
    ));
    replies.push(fetched_nodes(&[merged(20)], RATE_LIMIT));
    replies.push(window_page(
        &[window_issue_referencing(11, &at, &[21])],
        None,
        RATE_LIMIT,
    ));
    replies.push(fetched_nodes(&[merged(21)], RATE_LIMIT));
    replies.push(empty_window_page());
    let harness = Harness::with_window("queue-turns", replies);
    let mut syncs = syncing();

    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(
        queue_operations(&harness),
        [
            "WindowIssues",
            "FetchTreePullRequests",
            "WindowIssues",
            "FetchTreePullRequests",
            "WindowPullRequests",
        ]
    );
    harness.finish();
}

#[test]
fn a_pr_many_lists_bring_is_fetched_once() {
    let at = hours_ago_text(1);
    let mut replies = up_to_the_first_issue();
    replies.push(issue_references(&[(1, &[5])], RATE_LIMIT));
    replies.push(fetched_nodes(&[merged(5)], RATE_LIMIT));
    replies.push(window_page(
        &[
            window_issue_referencing(10, &at, &[5, 20]),
            window_issue_referencing(11, &at, &[20]),
        ],
        None,
        RATE_LIMIT,
    ));
    replies.push(fetched_nodes(&[merged(20)], RATE_LIMIT));
    replies.push(window_page(
        &[window_pr(1, &at), window_pr(5, &at), window_pr(20, &at)],
        None,
        RATE_LIMIT,
    ));
    let harness = Harness::with_window("queue-once", replies);
    let mut syncs = syncing();

    drop(run_to_the_end(&mut syncs, &harness));

    let asked: Vec<(String, Value)> = harness.asked.try_iter().collect();
    assert_eq!(fetched_ids(&asked), [json!(["id5"]), json!(["id20"])]);
    harness.finish();
}

#[test]
fn the_list_of_prs_brings_what_no_issue_reached() {
    let at = hours_ago_text(1);
    let mut replies = up_to_the_queue();
    replies.push(empty_window_page());
    replies.push(window_page(&[window_pr(30, &at)], None, RATE_LIMIT));
    replies.push(fetched_nodes(
        &[pr_node(30, &json!({ "title": "A change with no Issue" }))],
        RATE_LIMIT,
    ));
    let harness = Harness::with_window("queue-standalone", replies);
    let mut syncs = syncing();

    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(harness.numbers(), [30]);
    harness.finish();
}

/// Issue 10 as a page lists it: PR 20 inside the window, PR 21 older than it, and older references besides.
fn issue_with_a_pr_older_than_the_window() -> Value {
    let mut issue = window_issue_with_more(10, "older");
    issue["references"]["nodes"] = json!([older_reference(21), reference(20)]);
    issue
}

fn reference(number: u32) -> Value {
    window_issue_referencing(0, &hours_ago_text(1), &[number])["references"]["nodes"][0].clone()
}

fn older_reference(number: u32) -> Value {
    let mut older = reference(number);
    older["source"]["updatedAt"] = json!("2000-01-01T00:00:00Z");
    older
}

#[test]
fn a_page_queues_only_the_prs_inside_the_window() {
    let mut replies = up_to_the_queue();
    replies.push(window_page(
        &[issue_with_a_pr_older_than_the_window()],
        None,
        RATE_LIMIT,
    ));
    replies.push(fetched_nodes(&[merged(20)], RATE_LIMIT));
    replies.push(empty_window_page());
    let harness = Harness::with_window("queue-older-waits", replies);
    let mut syncs = syncing();

    drop(run_to_the_end(&mut syncs, &harness));

    let asked: Vec<(String, Value)> = harness.asked.try_iter().collect();
    assert_eq!(fetched_ids(&asked), [json!(["id20"])]);
    assert_eq!(long_reads(&asked), Vec::<(Value, Value)>::new());
    harness.finish();
}

#[test]
fn opening_an_issue_brings_its_older_prs_and_older_references() {
    let mut replies = up_to_the_queue();
    replies.push(window_page(
        &[issue_with_a_pr_older_than_the_window()],
        None,
        RATE_LIMIT,
    ));
    replies.push(issue_references_with_more(
        10,
        &[20, 21],
        "older",
        RATE_LIMIT,
    ));
    replies.push(cross_references(&[22], Some("oldest"), RATE_LIMIT));
    replies.push(cross_references(&[], None, RATE_LIMIT));
    replies.push(fetched_nodes(
        &[merged(20), merged(21), merged(22)],
        RATE_LIMIT,
    ));
    replies.push(empty_window_page());
    let harness = Harness::with_window("queue-older-opened", replies);
    let mut syncs = syncing();
    drop(run_until_asked(&mut syncs, &harness, "WindowIssues"));

    syncs.open_issue(&cpython(), 10);
    drop(run_to_the_end(&mut syncs, &harness));

    let asked: Vec<(String, Value)> = harness.asked.try_iter().collect();
    assert_eq!(fetched_ids(&asked), [json!(["id21", "id20", "id22"])]);
    assert_eq!(
        long_reads(&asked),
        [(json!(10), json!("older")), (json!(10), json!("oldest"))]
    );
    harness.finish();
}

#[test]
fn opening_the_users_own_issue_doesnt_read_its_tree_again() {
    let mut replies = up_to_the_first_issue();
    replies.push(issue_references(&[(1, &[])], RATE_LIMIT));
    replies.push(empty_window_page());
    replies.push(empty_window_page());
    let harness = Harness::with_window("queue-open-own", replies);
    let mut syncs = syncing();
    drop(run_until_asked(
        &mut syncs,
        &harness,
        "FetchIssueReferences",
    ));

    syncs.open_issue(&cpython(), 1);
    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(harness.operations(), ["WindowIssues", "WindowPullRequests"]);
    harness.finish();
}

#[test]
fn opening_an_issue_puts_its_prs_next_and_takes_them_from_the_queue() {
    let at = hours_ago_text(1);
    let mut replies = up_to_the_queue();
    // Twenty-six PRs: more than a batch holds, so 45 waits for the second one unless it's opened.
    let waiting: Vec<u32> = (20..45).collect();
    let mut page = vec![window_issue_referencing(10, &at, &waiting)];
    page.push(window_issue_referencing(11, &at, &[45]));
    replies.push(window_page(&page, None, RATE_LIMIT));
    replies.push(issue_references(&[(11, &[45])], RATE_LIMIT));
    replies.push(fetched_nodes(&[merged(45), merged(44)], RATE_LIMIT));
    replies.push(empty_window_page());
    replies.push(fetched_nodes(&[merged(20)], RATE_LIMIT));
    let harness = Harness::with_window("queue-open", replies);
    let mut syncs = syncing();
    let before_it_opened = run_until_asked(&mut syncs, &harness, "WindowIssues");
    assert_eq!(fetched_ids(&before_it_opened), Vec::<Value>::new());

    syncs.open_issue(&cpython(), 11);
    drop(run_to_the_end(&mut syncs, &harness));

    let asked: Vec<(String, Value)> = harness.asked.try_iter().collect();
    let ids = fetched_ids(&asked);
    let first = ids[0].as_array().unwrap();
    assert_eq!(first[0], json!("id45"));
    assert_eq!(asked[0].0, "FetchIssueReferences");
    let all: Vec<&Value> = ids
        .iter()
        .flat_map(|batch| batch.as_array().unwrap())
        .collect();
    assert_eq!(all.iter().filter(|id| ***id == json!("id45")).count(), 1);
    assert_eq!(all.len(), 26);
    harness.finish();
}

/// Issue `number` on a page of the window, with references older than the page holds.
fn window_issue_with_more(number: u32, older: &str) -> Value {
    let mut issue = window_issue_referencing(number, &hours_ago_text(1), &[]);
    issue["references"]["pageInfo"] = json!({ "hasPreviousPage": true, "startCursor": older });
    issue
}

/// The Issue and cursor of each read of older references.
fn long_reads(asked: &[(String, Value)]) -> Vec<(Value, Value)> {
    asked
        .iter()
        .filter(|(name, _)| name == "FetchCrossReferences")
        .map(|(_, sent)| (sent["number"].clone(), sent["before"].clone()))
        .collect()
}

#[test]
fn a_view_that_asks_again_doesnt_read_its_issue_again() {
    let mut replies = up_to_the_queue();
    replies.push(window_page(
        &[window_issue(11, &hours_ago_text(1))],
        None,
        RATE_LIMIT,
    ));
    replies.push(issue_references(&[(11, &[])], RATE_LIMIT));
    replies.push(empty_window_page());
    let harness = Harness::with_window("queue-open-twice", replies);
    let mut syncs = syncing();
    drop(run_until_asked(&mut syncs, &harness, "WindowIssues"));

    syncs.open_issue(&cpython(), 11);
    syncs.open_issue(&cpython(), 11);
    drop(run_until_asked(
        &mut syncs,
        &harness,
        "FetchIssueReferences",
    ));
    // A view on screen asks about once a minute, and by now the tree has been read.
    syncs.open_issue(&cpython(), 11);
    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(
        harness.operations().last().map(String::as_str),
        Some("WindowPullRequests")
    );
    harness.finish();
}

#[test]
fn an_opened_issues_older_references_go_before_the_queue() {
    let at = hours_ago_text(1);
    let mut replies = up_to_the_queue();
    replies.push(window_page(
        &[window_issue_referencing(10, &at, &[20])],
        None,
        RATE_LIMIT,
    ));
    replies.push(issue_references_with_more(11, &[], "older-11", RATE_LIMIT));
    replies.push(cross_references(&[], None, RATE_LIMIT));
    replies.push(fetched_nodes(&[merged(20)], RATE_LIMIT));
    replies.push(empty_window_page());
    let harness = Harness::with_window("queue-long-urgent", replies);
    let mut syncs = syncing();
    drop(run_until_asked(&mut syncs, &harness, "WindowIssues"));

    syncs.open_issue(&cpython(), 11);
    drop(run_until_asked(
        &mut syncs,
        &harness,
        "FetchIssueReferences",
    ));
    let activity = syncs.activity().unwrap().open.unwrap();
    assert_eq!(activity.part, SyncPart::Trees);
    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(
        harness.operations(),
        [
            "FetchCrossReferences",
            "FetchTreePullRequests",
            "WindowPullRequests"
        ]
    );
    harness.finish();
}

#[test]
fn a_page_doesnt_read_the_older_references_of_the_users_own_issue_again() {
    let mut replies = up_to_the_first_issue();
    replies.push(issue_references_with_more(1, &[], "older", RATE_LIMIT));
    replies.push(cross_references(&[], None, RATE_LIMIT));
    replies.push(window_page(
        &[window_issue_with_more(1, "older")],
        None,
        RATE_LIMIT,
    ));
    replies.push(empty_window_page());
    let harness = Harness::with_window("queue-long-own", replies);
    let mut syncs = syncing();

    drop(run_to_the_end(&mut syncs, &harness));

    let asked: Vec<(String, Value)> = harness.asked.try_iter().collect();
    assert_eq!(long_reads(&asked), [(json!(1), json!("older"))]);
    harness.finish();
}

#[test]
fn an_opened_issues_batch_fills_up_from_the_queue() {
    let at = hours_ago_text(1);
    let mut replies = up_to_the_queue();
    replies.push(window_page(
        &[window_issue_referencing(10, &at, &[8, 20])],
        None,
        RATE_LIMIT,
    ));
    replies.push(issue_references(&[(11, &[45])], RATE_LIMIT));
    replies.push(fetched_nodes(
        &[backport(45, 8), merged(8), merged(20)],
        RATE_LIMIT,
    ));
    replies.push(empty_window_page());
    let harness = Harness::with_window("queue-open-origin", replies);
    let mut syncs = syncing();
    drop(run_until_asked(&mut syncs, &harness, "WindowIssues"));

    syncs.open_issue(&cpython(), 11);
    drop(run_to_the_end(&mut syncs, &harness));

    let asked: Vec<(String, Value)> = harness.asked.try_iter().collect();
    assert_eq!(fetched_ids(&asked), [json!(["id45", "id20", "id8"])]);
    assert!(
        !asked
            .iter()
            .any(|(name, _)| name == "FetchOriginPullRequest")
    );
    harness.finish();
}

#[test]
fn an_urgent_origin_waiting_in_the_queue_leaves_it() {
    let at = hours_ago_text(1);
    let waiting: Vec<u32> = (20..45).collect();
    let mut replies = up_to_the_queue();
    replies.push(window_page(
        &[window_issue_referencing(10, &at, &waiting)],
        Some("more"),
        RATE_LIMIT,
    ));
    replies.push(issue_references(&[(11, &[45])], RATE_LIMIT));
    replies.push(fetched_nodes(&[backport(45, 20)], RATE_LIMIT));
    replies.push(pull_request_answer(merged(20), RATE_LIMIT));
    let harness = Harness::with_window("queue-origin-waiting", replies);
    let mut syncs = syncing();
    drop(run_until_asked(&mut syncs, &harness, "WindowIssues"));
    syncs.open_issue(&cpython(), 11);

    drop(run_until_asked(
        &mut syncs,
        &harness,
        "FetchOriginPullRequest",
    ));

    let load = syncs.activity().unwrap().open.unwrap().load.unwrap();
    // The batch took 45 and the 24 newest of the queue, and the Origin PR no longer waits behind them.
    assert_eq!((load.prs_fetched, load.prs_known), (26, 26));
    harness.finish();
}

#[test]
fn an_origin_that_names_no_pr_is_asked_for_once() {
    let at = hours_ago_text(1);
    let mut replies = up_to_the_queue();
    replies.push(empty_window_page());
    replies.push(window_page(&[window_pr(9, &at)], None, RATE_LIMIT));
    replies.push(fetched_nodes(&[backport(9, 7)], RATE_LIMIT));
    replies.push(pull_request_answer(Value::Null, RATE_LIMIT));
    let harness = Harness::with_window("queue-no-origin", replies);
    let mut syncs = syncing();

    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(harness.numbers(), [9]);
    harness.finish();
}

#[test]
fn a_frozen_origin_still_brings_the_issue_it_names() {
    let at = hours_ago_text(1);
    let on_old_issue = pr_node(
        8,
        &json!({
            "title": "gh-900: Fix it",
            "state": "MERGED",
            "mergeCommit": { "oid": "a".repeat(40) },
        }),
    );
    let mut replies = up_to_the_queue();
    replies.push(empty_window_page());
    replies.push(window_page(&[window_pr(8, &at)], None, RATE_LIMIT));
    replies.push(fetched_nodes(&[on_old_issue], RATE_LIMIT));
    replies.push(issues(&[900], RATE_LIMIT));
    replies.extend(searches_finding(&[]));
    replies.push(empty_window_page());
    replies.push(window_page(&[window_pr(9, &at)], None, RATE_LIMIT));
    replies.push(fetched_nodes(&[backport(9, 8)], RATE_LIMIT));
    replies.push(issues(&[900], RATE_LIMIT));
    let harness = Harness::with_window("queue-frozen-origin", replies);
    let mut syncs = syncing();
    drop(run_to_the_end(&mut syncs, &harness));
    drop(harness.operations());

    harness.forget_the_last_sync();
    syncs.add_listed(plain(cpython()));
    drop(run_to_the_end(&mut syncs, &harness));

    let operations = harness.operations();
    assert_eq!(operations.last().unwrap(), "FetchIssues");
    assert!(
        !operations
            .iter()
            .any(|name| name == "FetchOriginPullRequest")
    );
    harness.finish();
}

#[test]
fn opening_an_issue_of_another_repository_changes_nothing() {
    let harness = Harness::with_window("queue-open-other", up_to_the_queue());
    let mut syncs = syncing();

    syncs.open_issue(
        &crate::repository::RepositoryName::parse("python/peps").unwrap(),
        11,
    );
    syncs.open_issue(&cpython(), 11);

    assert_eq!(harness.operations(), Vec::<String>::new());
    harness.finish();
}

#[test]
fn a_pr_on_an_issue_outside_the_window_brings_that_issue() {
    let at = hours_ago_text(1);
    let fresh_on_old = pr_node(30, &json!({ "title": "gh-900: Fix it", "updatedAt": at }));
    let mut replies = up_to_the_queue();
    replies.push(empty_window_page());
    replies.push(window_page(&[window_pr(30, &at)], None, RATE_LIMIT));
    replies.push(fetched_nodes(&[fresh_on_old], RATE_LIMIT));
    replies.push(issues(&[900], RATE_LIMIT));
    let harness = Harness::with_window("queue-old-issue", replies);
    let mut syncs = syncing();

    drop(run_to_the_end(&mut syncs, &harness));

    let held: Vec<u32> = harness
        .db
        .store
        .issues(&cpython())
        .unwrap()
        .iter()
        .map(|issue| issue.number)
        .collect();
    assert_eq!(held, [900]);
    harness.finish();
}

#[test]
fn an_issue_a_later_page_brings_isnt_asked_for_again() {
    let at = hours_ago_text(1);
    let names_later = pr_node(20, &json!({ "title": "gh-11: Fix it" }));
    let mut replies = up_to_the_queue();
    replies.push(window_page(
        &[window_issue_referencing(10, &at, &[20])],
        Some("more"),
        RATE_LIMIT,
    ));
    replies.push(fetched_nodes(&[names_later], RATE_LIMIT));
    replies.push(window_page(&[window_issue(11, &at)], None, RATE_LIMIT));
    replies.push(empty_window_page());
    let harness = Harness::with_window("queue-later-issue", replies);
    let mut syncs = syncing();

    drop(run_to_the_end(&mut syncs, &harness));

    assert!(
        !harness
            .operations()
            .iter()
            .any(|name| name == "FetchIssues")
    );
    harness.finish();
}

fn backport(number: u32, origin: u32) -> Value {
    pr_node(
        number,
        &json!({
            "title": format!("[3.13] Fix it (GH-{origin})"),
            "baseRefName": "3.13",
            "author": { "login": "miss-islington" },
        }),
    )
}

#[test]
fn an_urgent_backport_gets_its_origin_before_the_window() {
    let mut replies = up_to_the_first_issue();
    replies.push(issue_references(&[(1, &[5])], RATE_LIMIT));
    replies.push(fetched_nodes(&[backport(5, 8)], RATE_LIMIT));
    replies.push(pull_request_answer(merged(8), RATE_LIMIT));
    replies.push(empty_window_page());
    replies.push(empty_window_page());
    let harness = Harness::with_window("queue-urgent-origin", replies);
    let mut syncs = syncing();

    drop(run_to_the_end(&mut syncs, &harness));

    let operations = queue_operations(&harness);
    assert_eq!(operations[4], "FetchOriginPullRequest");
    assert_eq!(operations[5], "WindowIssues");
    harness.finish();
}

#[test]
fn another_backports_origin_waits_for_the_lists_and_often_needs_no_query() {
    let at = hours_ago_text(1);
    let mut replies = up_to_the_queue();
    replies.push(window_page(
        &[window_issue_referencing(10, &at, &[5])],
        None,
        RATE_LIMIT,
    ));
    replies.push(fetched_nodes(&[backport(5, 8)], RATE_LIMIT));
    replies.push(window_page(
        &[window_pr(8, &at), window_pr(9, &at)],
        None,
        RATE_LIMIT,
    ));
    replies.push(fetched_nodes(&[merged(8), backport(9, 7)], RATE_LIMIT));
    replies.push(pull_request_answer(merged(7), RATE_LIMIT));
    let harness = Harness::with_window("queue-late-origin", replies);
    let mut syncs = syncing();

    drop(run_to_the_end(&mut syncs, &harness));

    let asked: Vec<(String, Value)> = harness.asked.try_iter().collect();
    let origins: Vec<&Value> = asked
        .iter()
        .filter(|(name, _)| name == "FetchOriginPullRequest")
        .map(|(_, sent)| &sent["number"])
        .collect();
    assert_eq!(origins, [&json!(7)]);
    assert_eq!(asked.last().unwrap().0, "FetchOriginPullRequest");
    harness.finish();
}

/// A first sync that leaves merged PR #5 frozen, then a second that lists it updated at `listed_at`.
fn a_frozen_pr_listed_at(
    name: &str,
    listed_at: &str,
    then: Vec<Result<Reply, Unreachable>>,
) -> Vec<(String, Value)> {
    let at = "2026-11-04T10:00:00Z";
    let mut replies = up_to_the_first_issue();
    replies.push(issue_references(&[(1, &[5])], RATE_LIMIT));
    replies.push(fetched_nodes(
        &[pr_node(
            5,
            &json!({
                "title": "Fix it",
                "state": "MERGED",
                "updatedAt": at,
                "mergeCommit": { "oid": "a".repeat(40) },
            }),
        )],
        RATE_LIMIT,
    ));
    replies.push(empty_window_page());
    replies.push(empty_window_page());
    replies.extend(searches_finding(&[]));
    replies.push(window_page(
        &[window_issue_referencing(10, &hours_ago_text(1), &[5])],
        None,
        RATE_LIMIT,
    ));
    replies.push(window_page(&[window_pr(5, listed_at)], None, RATE_LIMIT));
    replies.extend(then);
    let harness = Harness::with_window(name, replies);
    let mut syncs = syncing();
    drop(run_to_the_end(&mut syncs, &harness));
    harness.forget_the_last_sync();
    let mut again = syncing();
    drop(run_to_the_end(&mut again, &harness));
    let asked = harness.asked.try_iter().collect();
    harness.finish();
    asked
}

#[test]
fn a_frozen_pr_that_hasnt_moved_isnt_fetched_again() {
    let asked = a_frozen_pr_listed_at("queue-frozen", &hours_ago_text(9000), Vec::new());
    assert_eq!(fetched_ids(&asked), [json!(["id5"])]);
}

#[test]
fn a_frozen_pr_that_moved_is_fetched_again() {
    let moved = hours_ago_text(1);
    let then = vec![fetched_nodes(&[merged(5)], RATE_LIMIT)];
    let asked = a_frozen_pr_listed_at("queue-frozen-moved", &moved, then);
    assert_eq!(fetched_ids(&asked), [json!(["id5"]), json!(["id5"])]);
}

#[test]
fn the_status_bar_hears_how_far_the_queue_has_got() {
    let at = hours_ago_text(1);
    let mut page = window_page(
        &[window_issue_referencing(10, &at, &[20, 21])],
        Some("more"),
        RATE_LIMIT,
    );
    if let Ok(reply) = &mut page {
        reply.body = reply
            .body
            .replace(r#""totalCount":1"#, r#""totalCount":40"#);
    }
    let mut replies = up_to_the_queue();
    replies.push(page);
    let harness = Harness::with_window("queue-progress", replies);
    let mut syncs = syncing();
    assert_eq!(syncs.activity().unwrap().open.unwrap().load, None);

    drop(run_until_asked(&mut syncs, &harness, "WindowIssues"));

    let load = syncs.activity().unwrap().open.unwrap().load.unwrap();
    assert_eq!(load.issues_read, 1);
    assert_eq!(load.issues_total, Some(40));
    assert_eq!((load.prs_fetched, load.prs_known), (0, 2));
    harness.finish();
}

#[test]
fn the_status_bar_says_trees_while_the_users_own_come_first() {
    let mut replies = up_to_the_first_issue();
    replies.push(issue_references(&[(1, &[5])], RATE_LIMIT));
    let harness = Harness::with_window("queue-part", replies);
    let mut syncs = syncing();

    drop(run_until_asked(
        &mut syncs,
        &harness,
        "FetchIssueReferences",
    ));

    assert_eq!(
        syncs.activity().unwrap().open.unwrap().part,
        crate::status::SyncPart::Trees
    );
    harness.finish();
}

#[test]
fn quitting_resumes_the_queue_without_fetching_a_pr_twice() {
    let at = hours_ago_text(1);
    let mut replies = up_to_the_queue();
    replies.push(window_page(
        &[window_issue_referencing(10, &at, &[20])],
        Some("more"),
        RATE_LIMIT,
    ));
    replies.push(fetched_nodes(&[merged(20)], RATE_LIMIT));
    replies.push(window_page(
        &[window_issue_referencing(11, &at, &[20, 21])],
        None,
        RATE_LIMIT,
    ));
    replies.push(fetched_nodes(&[merged(21)], RATE_LIMIT));
    replies.push(empty_window_page());
    let harness = Harness::with_window("queue-quit", replies);
    let mut quitting = syncing();
    drop(run_until_asked(
        &mut quitting,
        &harness,
        "FetchTreePullRequests",
    ));
    drop(quitting);

    let mut back = syncing();
    drop(run_to_the_end(&mut back, &harness));

    let asked: Vec<(String, Value)> = harness.asked.try_iter().collect();
    assert_eq!(asked[0].1["after"], json!("more"));
    assert_eq!(fetched_ids(&asked), [json!(["id21"])]);
    harness.finish();
}

#[test]
fn the_window_asks_for_the_last_thirty_days_of_issues() {
    let mut replies = up_to_the_queue();
    replies.push(empty_window_page());
    replies.push(empty_window_page());
    let harness = Harness::with_window("queue-since", replies);
    let mut syncs = syncing();

    drop(run_to_the_end(&mut syncs, &harness));

    let asked: Vec<(String, Value)> = harness
        .asked
        .try_iter()
        .filter(|(operation, _)| operation == "WindowIssues")
        .collect();
    let since = asked[0].1["since"].as_str().unwrap();
    let since =
        OffsetDateTime::parse(since, &time::format_description::well_known::Rfc3339).unwrap();
    let age = OffsetDateTime::now_utc() - since;
    assert!(age >= Duration::days(30) && age < Duration::days(30) + Duration::minutes(1));
    harness.finish();
}

#[test]
fn a_pr_older_than_the_window_ends_its_list_and_stays_out() {
    let mut replies = up_to_the_queue();
    replies.push(empty_window_page());
    replies.push(window_page(
        &[
            window_pr(21, &hours_ago_text(2)),
            window_pr(22, "2020-01-01T10:00:00Z"),
        ],
        Some("older"),
        RATE_LIMIT,
    ));
    replies.push(fetched_nodes(&[merged(21)], RATE_LIMIT));
    let harness = Harness::with_window("queue-older", replies);
    let mut syncs = syncing();

    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(harness.numbers(), [21]);
    harness.finish();
}

/// Quits after the first page, lets `change` happen, and answers with what the next run asks.
fn asked_after_coming_back(name: &str, change: impl Fn(&Harness)) -> Vec<String> {
    let harness = Harness::with_window(name, searches_finding(&[]));
    let mut quitting = syncing();
    drop(quitting.step(&harness.github, &harness.db.store).unwrap());
    change(&harness);

    let mut back = syncing();
    drop(back.step(&harness.github, &harness.db.store).unwrap());

    let operations = harness.operations();
    harness.finish();
    operations
}

const STARTED_OVER: [&str; 2] = ["SearchReviewRequests", "SearchReviewRequests"];

#[test]
fn a_place_goes_on_when_nothing_has_changed() {
    let asked = asked_after_coming_back("window-same", |_| {});
    assert_eq!(asked, ["SearchReviewRequests", "SearchReviewedPrs"]);
}

#[test]
fn signing_in_as_someone_else_starts_the_sync_over() {
    let asked = asked_after_coming_back("window-account", |harness| {
        let other = Login::new("another-account");
        harness.db.store.remember_login(&other).unwrap();
    });
    assert_eq!(asked, STARTED_OVER);
}

#[test]
fn a_place_from_another_version_starts_the_sync_over() {
    let asked = asked_after_coming_back("window-version", |harness| {
        let place = harness
            .db
            .store
            .first_sync_place(&cpython())
            .unwrap()
            .unwrap();
        let version = env!("CARGO_PKG_VERSION");
        let older = place.as_str().replace(version, "0.0.0-older");
        assert_ne!(older, place.as_str());
        harness
            .db
            .store
            .save_first_sync_place(&cpython(), FirstSyncPlace::new(older))
            .unwrap();
    });
    assert_eq!(asked, STARTED_OVER);
}

#[test]
fn editing_the_filters_starts_the_sync_over() {
    let harness = Harness::with_window("window-filters", searches_finding(&[]));
    let mut quitting = syncing();
    drop(quitting.step(&harness.github, &harness.db.store).unwrap());

    let mut back = Syncs::default();
    back.add_listed(RepositorySettings::new(cpython()));
    drop(back.step(&harness.github, &harness.db.store).unwrap());

    assert_eq!(harness.operations(), STARTED_OVER);
    harness.finish();
}

#[test]
fn the_window_tells_a_screen_of_each_page_that_saved_something() {
    let at = hours_ago_text(1);
    let mut replies = up_to_the_queue();
    replies.push(window_page(
        &[window_issue(1, &at)],
        Some("more"),
        RATE_LIMIT,
    ));
    replies.push(window_page(&[window_issue(3, &at)], None, RATE_LIMIT));
    replies.push(window_page(&[window_pr(2, &at)], None, RATE_LIMIT));
    replies.push(fetched_nodes(&[merged(2)], RATE_LIMIT));
    let harness = Harness::with_window("window-news", replies);
    let mut syncs = syncing();

    let mut told = Vec::new();
    while syncs.ready_at().is_some() {
        if let Some(Progress::Changed(change)) =
            syncs.step(&harness.github, &harness.db.store).unwrap()
        {
            told.push(change.items);
        }
    }

    assert_eq!(told, [[1], [3], [2]]);
    harness.finish();
}

#[test]
fn a_window_page_below_the_floor_holds_the_next_step_back() {
    let mut replies = up_to_the_queue();
    replies.push(window_page(
        &[window_issue(1, &hours_ago_text(1))],
        Some("more"),
        FEW,
    ));
    let harness = Harness::with_window("window-floor", replies);
    let mut syncs = syncing();
    let before = std::time::Instant::now();

    drop(run_until_asked(&mut syncs, &harness, "WindowIssues"));

    let ready = syncs.ready_at().unwrap();
    assert!(ready > before + std::time::Duration::from_secs(3000));
    harness.finish();
}

#[test]
fn a_first_sync_taken_up_again_keeps_when_it_started() {
    // GitHub's clock says two days ago for the first sync, and now for the one that takes it up.
    let long_ago = OffsetDateTime::now_utc() - Duration::days(2);
    let mut replies = up_to_the_queue();
    replies.insert(0, dated(signed_in_as("reviewer"), long_ago));
    replies.insert(
        2,
        dated(signed_in_as("reviewer"), OffsetDateTime::now_utc()),
    );
    let harness = Harness::with_window("window-started", replies);
    drop(harness.github.viewer().unwrap());
    let settings = plain(cpython());
    let mut first = UserWorkSync::new(&settings);
    let mut cursor = 0;
    let mut now = std::time::Instant::now;
    let mut deps = crate::sync::StepDeps {
        github: &harness.github,
        store: &harness.db.store,
        now: &mut now,
    };
    drop(
        first
            .step(
                &mut deps,
                (
                    &settings,
                    crate::sync::DisplayedProbe {
                        numbers: &[],
                        cursor: &mut cursor,
                    },
                ),
            )
            .unwrap(),
    );
    drop(harness.github.viewer().unwrap());

    let mut taken_up = UserWorkSync::new(&settings);
    drop(
        taken_up
            .step(
                &mut deps,
                (
                    &settings,
                    crate::sync::DisplayedProbe {
                        numbers: &[],
                        cursor: &mut cursor,
                    },
                ),
            )
            .unwrap(),
    );

    assert!((first.started_at - long_ago).abs() < Duration::minutes(1));
    assert_eq!(taken_up.started_at, first.started_at);
    assert_eq!(taken_up.first_sync().map(|sync| sync.pages), Some(2));
    harness.finish();
}

#[test]
fn a_finished_sync_has_no_place_to_come_back_to() {
    let mut replies = up_to_the_queue();
    replies.push(empty_window_page());
    replies.push(empty_window_page());
    let harness = Harness::with_window("window-finished", replies);
    let mut syncs = syncing();
    run_steps(&mut syncs, &harness, 1);
    assert!(
        harness
            .db
            .store
            .first_sync_place(&cpython())
            .unwrap()
            .is_some()
    );

    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(harness.db.store.first_sync_place(&cpython()).unwrap(), None);
    harness.finish();
}

#[test]
fn a_place_it_cant_read_starts_the_sync_over() {
    let mut replies = up_to_the_queue();
    replies.push(empty_window_page());
    replies.push(empty_window_page());
    let harness = Harness::with_window("window-unreadable", replies);
    harness
        .db
        .store
        .save_first_sync_place(&cpython(), FirstSyncPlace::new("{\"from\":0}".to_owned()))
        .unwrap();
    let mut syncs = syncing();

    drop(run_to_the_end(&mut syncs, &harness));

    let operations = harness.operations();
    assert_eq!(operations[0], "SearchReviewRequests");
    assert!(harness.db.store.sync_state(&cpython()).unwrap().is_some());
    harness.finish();
}

#[test]
fn the_queue_keeps_what_happened_on_its_items() {
    let at = hours_ago_text(1);
    let mut issue = window_issue_referencing(1, &at, &[2]);
    issue["timelineItems"] = json!({ "nodes": [comment_by("issue-author", &at)] });
    let mut pr = merged(2);
    pr["timelineItems"] = json!({ "nodes": [comment_by("some-author", &at)] });
    let mut replies = up_to_the_queue();
    replies.push(window_page(&[issue], None, RATE_LIMIT));
    replies.push(fetched_nodes(&[pr], RATE_LIMIT));
    replies.push(empty_window_page());
    let harness = Harness::with_window("window-activity", replies);
    let mut syncs = syncing();

    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(harness.activity_by(1), ["issue-author"]);
    assert_eq!(harness.activity_by(2), ["some-author"]);
    harness.finish();
}

#[test]
fn a_step_whose_place_cant_be_saved_keeps_its_news_for_the_next_try() {
    let mut replies = up_to_the_queue();
    replies.push(window_page(
        &[window_issue(1, &hours_ago_text(1))],
        None,
        RATE_LIMIT,
    ));
    let harness = Harness::with_window("window-unsaved", replies);
    let settings = plain(cpython());
    let mut sync = UserWorkSync::new(&settings);
    let mut cursor = 0;
    let mut now = std::time::Instant::now;
    // Four searches and the moves between them leave the page to read.
    while !matches!(
        sync.phase,
        crate::sync::Phase::Resumable(crate::sync::Resumable::Loading(_))
    ) {
        let probe = crate::sync::DisplayedProbe {
            numbers: &[],
            cursor: &mut cursor,
        };
        let mut deps = crate::sync::StepDeps {
            github: &harness.github,
            store: &harness.db.store,
            now: &mut now,
        };
        drop(sync.step(&mut deps, (&settings, probe)).unwrap());
    }
    // The count goes before the page.
    let probe = crate::sync::DisplayedProbe {
        numbers: &[],
        cursor: &mut cursor,
    };
    let mut deps = crate::sync::StepDeps {
        github: &harness.github,
        store: &harness.db.store,
        now: &mut now,
    };
    drop(sync.step(&mut deps, (&settings, probe)).unwrap());
    // Reading the frozen PRs, this page's save and the reads of what closed and opened land, but saving its
    // place doesn't.
    let (saves_once, _calls) = harness.db.store.failing_at_call(Some(4));

    let probe = crate::sync::DisplayedProbe {
        numbers: &[],
        cursor: &mut cursor,
    };
    let mut flaky = crate::sync::StepDeps {
        github: &harness.github,
        store: &saves_once,
        now: &mut now,
    };
    let failed = sync.step(&mut flaky, (&settings, probe));
    let probe = crate::sync::DisplayedProbe {
        numbers: &[],
        cursor: &mut cursor,
    };
    let again = sync.step(&mut flaky, (&settings, probe)).unwrap();

    saves_once.close();
    assert!(failed.is_err());
    assert!(matches!(again, Step::Saved { .. }));
    assert_eq!(harness.operations().len(), 5);
    harness.finish();
}

const LONG_AGO: &str = "2001-01-01T00:00:00Z";

/// Open PR `number`, naming no Issue.
fn open_pr(number: u32) -> Value {
    pr_node(number, &json!({ "title": format!("Fix it {number}") }))
}

/// A small Repository: Issue 10 open and Issue 11 closed inside the window, Issue 12 open since long ago,
/// PR 20 open inside the window and PR 21 open since long ago.
fn small_repository() -> (RepositoryCounts, Vec<Result<Reply, Unreachable>>) {
    let at = hours_ago_text(1);
    let counts = RepositoryCounts {
        open_issues: 2,
        open_prs: 2,
        updated_in_window: 3,
        closed_in_window: 1,
        disk_kb: 0,
    };
    let mut replies = searches_finding(&[]);
    replies.push(counted_as(counts));
    replies.push(window_page(
        &[window_issue(10, &at), window_issue(11, &at)],
        None,
        RATE_LIMIT,
    ));
    replies.push(window_page(
        &[window_pr(20, &at), window_pr(29, LONG_AGO)],
        Some("more"),
        RATE_LIMIT,
    ));
    replies.push(fetched_nodes(&[open_pr(20)], RATE_LIMIT));
    // Oldest first, so each list of older open items ends at the first item the window has.
    replies.push(window_page(
        &[window_issue(12, LONG_AGO), window_issue(10, &at)],
        Some("more"),
        RATE_LIMIT,
    ));
    replies.push(window_page(
        &[window_pr(21, LONG_AGO), window_pr(20, &at)],
        Some("more"),
        RATE_LIMIT,
    ));
    replies.push(fetched_nodes(&[open_pr(21)], RATE_LIMIT));
    (counts, replies)
}

#[test]
fn a_small_repository_loads_what_the_add_dialog_counted() {
    let (counts, replies) = small_repository();
    let harness = Harness::scripted("queue-small", replies);
    let mut syncs = syncing();

    drop(run_to_the_end(&mut syncs, &harness));

    let check = RepositoryCheck::new(FoundRepository {
        name: cpython(),
        counts,
    });
    let mut issues: Vec<u32> = harness
        .db
        .store
        .issues(&cpython())
        .unwrap()
        .iter()
        .map(|issue| issue.number)
        .collect();
    issues.sort_unstable();
    assert_eq!(issues, [10, 11, 12]);
    assert_eq!(harness.numbers(), [20, 21]);
    let loaded = issues.len() + harness.numbers().len();
    assert_eq!(u32::try_from(loaded).unwrap(), check.first_sync_items);
    let asked: Vec<(String, Value)> = harness.asked.try_iter().skip(4).collect();
    let operations: Vec<&str> = asked.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        operations,
        [
            "CheckRepository",
            "WindowIssues",
            "WindowPullRequests",
            "FetchTreePullRequests",
            "OlderOpenIssues",
            "OlderOpenPullRequests",
            "FetchTreePullRequests",
        ]
    );
    // GitHub can't list open items by a time they changed before, so these lists ask for none.
    assert_eq!(asked[4].1.get("since"), None);
    harness.finish();
}

#[test]
fn a_large_repository_reads_only_the_window() {
    let mut replies = searches_finding(&[]);
    replies.push(counted(LARGE));
    replies.push(empty_window_page());
    replies.push(empty_window_page());
    let harness = Harness::scripted("queue-large", replies);
    let mut syncs = syncing();

    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(
        queue_operations(&harness),
        ["CheckRepository", "WindowIssues", "WindowPullRequests"]
    );
    harness.finish();
}

#[test]
fn a_first_sync_keeps_what_github_counted_open_before_it_finishes_and_tells_its_page() {
    let (_, replies) = small_repository();
    let harness = Harness::scripted("queue-small-open-items", replies);
    let mut syncs = syncing();

    let mut told = None;
    while !harness
        .asked
        .try_iter()
        .any(|(name, _)| name == "CheckRepository")
    {
        told = syncs.step(&harness.github, &harness.db.store).unwrap();
    }
    let counted = harness.db.reader.repository_sync(&cpython()).unwrap();
    drop(run_to_the_end(&mut syncs, &harness));
    let finished = harness.db.reader.repository_sync(&cpython()).unwrap();

    let open = Some(OpenItems { issues: 2, prs: 2 });
    // Only its page in Settings shows the count, so no other screen hears of it.
    assert_eq!(told, Some(Progress::Recorded(cpython())));
    assert_eq!((counted.last_sync, counted.open), (None, open));
    assert!(finished.last_sync.is_some());
    assert_eq!(finished.open, open);
    harness.finish();
}

#[test]
fn the_status_bar_says_when_older_open_items_load() {
    let (_, replies) = small_repository();
    let harness = Harness::scripted("queue-small-status", replies);
    let mut syncs = syncing();

    drop(run_until_asked(&mut syncs, &harness, "WindowIssues"));
    let in_the_window = syncs.activity().unwrap().open.unwrap();
    drop(run_until_asked(
        &mut syncs,
        &harness,
        "FetchTreePullRequests",
    ));
    let after_the_window = syncs.activity().unwrap().open.unwrap();
    drop(run_until_asked(&mut syncs, &harness, "OlderOpenIssues"));
    let after_the_issues = syncs.activity().unwrap().open.unwrap();
    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(in_the_window.part, SyncPart::Window);
    // GitHub can't count the older open Issues, so there's no total until they're all in.
    assert_eq!(in_the_window.load.unwrap().issues_total, None);
    assert_eq!(after_the_window.part, SyncPart::OlderOpen);
    let load = after_the_issues.load.unwrap();
    assert_eq!((load.issues_read, load.issues_total), (3, Some(3)));
    harness.finish();
}

#[test]
fn a_small_repositorys_first_sync_recovers_from_a_failure_at_each_point() {
    let (_, posts) = small_repository();
    let scenario = Scenario {
        name: "small",
        settings: plain(cpython()),
        prepare: |_| {},
        posts,
        checks: Vec::new(),
    };

    let operations = recovers_from_each_failure(&scenario);
    resumes_after_each_step(&scenario);

    assert_eq!(operations.last().unwrap(), "FetchTreePullRequests");
    assert!(
        operations
            .iter()
            .any(|name| name == "OlderOpenPullRequests")
    );
}

fn window_page_with_total(
    number: u32,
    at: &str,
    cursor: Option<&str>,
    total: u32,
) -> Result<crate::github::Reply, crate::github::Unreachable> {
    let mut page = window_page(
        &[window_issue_referencing(number, at, &[])],
        cursor,
        RATE_LIMIT,
    );
    if let Ok(reply) = &mut page {
        reply.body = reply
            .body
            .replace(r#""totalCount":1"#, &format!(r#""totalCount":{total}"#));
    }
    page
}

fn step_until_window_issue(syncs: &mut Syncs, harness: &Harness, clock: &mut std::time::Instant) {
    loop {
        let before = harness.operations().len();
        // Advance 10 s between start and completion of each step so pace is exact and deterministic.
        let mut calls = 0u32;
        let mut read_now = || {
            calls += 1;
            if calls >= 4 {
                *clock += std::time::Duration::from_secs(10);
            }
            *clock
        };
        drop(
            syncs
                .step_with_clock(&harness.github, &harness.db.store, &mut read_now)
                .unwrap(),
        );
        if harness.operations()[before..]
            .iter()
            .any(|op| op == "WindowIssues")
        {
            return;
        }
    }
}

#[test]
fn first_sync_estimates_recent_issues_after_three_pages_and_handles_pause_and_completion() {
    use std::time::{Duration, Instant};

    use crate::status::{EstimateScope, PhaseEstimate};

    let at = hours_ago_text(1);
    let mut replies = up_to_the_queue();
    replies.push(window_page_with_total(10, &at, Some("c1"), 10));
    replies.push(window_page_with_total(11, &at, Some("c2"), 10));
    replies.push(window_page_with_total(12, &at, Some("c3"), 10));
    replies.push(window_page_with_total(13, &at, None, 10));
    replies.push(empty_window_page());
    let harness = Harness::with_window("queue-pace-estimate", replies);
    let mut syncs = syncing();

    // Queued sync has no active elapsed timer or estimate before work begins.
    let queued = syncs.activity().unwrap().open.unwrap();
    assert_eq!(queued.elapsed, None);
    assert_eq!(queued.estimate, None);

    let mut now = Instant::now();
    syncs.begin_step(now);

    // Pages 1 and 2 have too few samples for an estimate.
    step_until_window_issue(&mut syncs, &harness, &mut now);
    let page_1 = syncs.activity().unwrap().open.unwrap();
    assert!(page_1.elapsed.is_some());
    assert_eq!(page_1.estimate, None);

    step_until_window_issue(&mut syncs, &harness, &mut now);
    assert_eq!(syncs.activity().unwrap().open.unwrap().estimate, None);

    // Page 3 reaches 3 completed units (10 s each, 30 s for 3 issues) with 7 remaining -> 70 s.
    step_until_window_issue(&mut syncs, &harness, &mut now);
    assert_eq!(
        syncs.activity().unwrap().open.unwrap().estimate,
        Some(PhaseEstimate {
            scope: EstimateScope::RecentIssues,
            remaining_ms: 70_000,
        })
    );

    // Pausing hides both elapsed timer and estimate; resuming excludes the 5-minute pause.
    let paused_at = now;
    syncs.pause_all(paused_at);
    let paused = syncs.activity().unwrap().open.unwrap();
    assert_eq!(paused.elapsed, None);
    assert_eq!(paused.estimate, None);

    now = paused_at + Duration::from_secs(300);
    syncs.begin_step(now);
    let resumed = syncs.activity().unwrap().open.unwrap();
    assert!(resumed.elapsed.unwrap().prior >= Duration::from_secs(30));
    assert_eq!(
        resumed.estimate,
        Some(PhaseEstimate {
            scope: EstimateScope::RecentIssues,
            remaining_ms: 70_000,
        })
    );

    // Finishing the recent Issue list clears the estimate while PR loading still has work.
    step_until_window_issue(&mut syncs, &harness, &mut now);
    assert_eq!(syncs.activity().unwrap().open.unwrap().estimate, None);
    harness.finish();
}

#[test]
fn opening_an_issue_mid_window_switches_phase_and_discards_old_samples() {
    let at = hours_ago_text(1);
    let mut replies = up_to_the_queue();
    replies.push(window_page_with_total(20, &at, Some("c1"), 10));
    replies.push(window_page_with_total(21, &at, Some("c2"), 10));
    replies.push(window_page_with_total(22, &at, Some("c3"), 10));
    let harness = Harness::with_window("queue-pace-phase-change", replies);
    let mut syncs = syncing();
    let mut now = std::time::Instant::now();
    syncs.begin_step(now);
    for _ in 0..3 {
        step_until_window_issue(&mut syncs, &harness, &mut now);
    }
    assert!(syncs.activity().unwrap().open.unwrap().estimate.is_some());

    syncs.open_issue(&cpython(), 99);
    let switched = syncs.activity().unwrap().open.unwrap();
    assert_eq!(switched.part, SyncPart::Trees);
    assert_eq!(switched.estimate, None);
    harness.finish();
}
