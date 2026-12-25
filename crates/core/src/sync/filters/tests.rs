use super::*;
use crate::filters::{Filter, OnWorkbench};
use crate::github::testing::{filter_page, replied, reply_ok};
use crate::github::{Reply, Request, Transport, Unreachable};
use crate::repository_settings::RepositorySettings;
use crate::store::Store;
use crate::store::testing::pins_to_read;
use crate::sync::Syncs;
use crate::sync::recovery::{Scenario, recovers_from_each_failure, resumes_after_each_step};
use crate::sync::testing::{
    FEW, Harness, LARGE, RATE_LIMIT, counted, cpython, empty_window_page, fetched, fetched_nodes,
    fetched_titled, issue_references, issues, no_issue_references, nothing, pr_node,
    run_to_the_end, searches_finding,
};
use crate::testing::issue_facts;
use crate::token::Token;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tsugiki_test_git::pass_on;

/// A Repository with these searches as Filters.
fn filtering(queries: &[&str]) -> RepositorySettings {
    RepositorySettings {
        filters: queries
            .iter()
            .map(|text| Filter {
                name: format!("Named {text}").try_into().unwrap(),
                query: filter_query(text),
                on_workbench: OnWorkbench::On,
            })
            .collect(),
        ..RepositorySettings::new(cpython())
    }
}

fn filter_query(text: &str) -> FilterQuery {
    text.to_owned().try_into().unwrap()
}

fn issue_hit(number: u32) -> Value {
    json!({
        "__typename": "Issue",
        "number": number,
        "updatedAt": "2026-11-04T10:00:00Z",
        "repository": { "nameWithOwner": "python/cpython" },
    })
}

/// A PR the search says it last saw at `updated_at`.
fn pr_hit(number: u32, updated_at: &str) -> Value {
    json!({
        "__typename": "PullRequest",
        "id": format!("id{number}"),
        "number": number,
        "updatedAt": updated_at,
        "repository": { "nameWithOwner": "python/cpython" },
    })
}

fn all_of(nodes: &[Value]) -> Result<Reply, Unreachable> {
    filter_page(nodes.len(), nodes, None, RATE_LIMIT)
}

fn found_by(harness: &Harness, query: &str) -> Vec<u32> {
    let facts = harness.db.reader.work_facts(&cpython()).unwrap();
    facts
        .filters
        .get(&filter_query(query))
        .map(|results| results.numbers.iter().copied().collect())
        .unwrap_or_default()
}

fn filter_problem(harness: &Harness, query: &str) -> Option<String> {
    let facts = harness.db.reader.work_facts(&cpython()).unwrap();
    facts
        .filters
        .get(&filter_query(query))
        .and_then(|results| results.problem.clone())
        .map(|problem| problem.words().to_owned())
}

#[test]
fn a_filter_walk_recovers_from_a_failure_at_each_point() {
    let mut posts = searches_finding(&[]);
    posts.push(filter_page(2, &[issue_hit(1)], Some("more"), RATE_LIMIT));
    posts.push(filter_page(2, &[issue_hit(2)], None, RATE_LIMIT));
    posts.push(all_of(&[pr_hit(10, "2026-11-04T10:00:00Z")]));
    posts.push(reply_ok(
        r#"{"errors":[{"message":"That search is too long"}]}"#,
    ));
    posts.push(fetched(&[10], RATE_LIMIT));
    posts.push(issues(&[1, 2], RATE_LIMIT));
    posts.push(counted(LARGE));
    posts.push(no_issue_references(RATE_LIMIT));
    posts.push(empty_window_page());
    posts.push(empty_window_page());
    let scenario = Scenario {
        name: "recovery-filters",
        settings: filtering(&["a", "b", "c"]),
        prepare: |_| {},
        posts,
        checks: Vec::new(),
    };

    let operations = recovers_from_each_failure(&scenario);
    resumes_after_each_step(&scenario);

    assert_eq!(
        operations[4..],
        [
            "SearchFilter",
            "SearchFilter",
            "SearchFilter",
            "SearchFilter",
            "FetchPullRequests",
            "FetchIssues",
            "CheckRepository",
            "FetchIssueReferences",
            "WindowIssues",
            "WindowPullRequests",
        ]
    );
}

#[test]
fn a_save_that_failed_goes_again_with_no_new_search() {
    let mut replies = searches_finding(&[]);
    replies.push(all_of(&[issue_hit(1)]));
    replies.push(issues(&[1], RATE_LIMIT));
    replies.push(no_issue_references(RATE_LIMIT));
    let harness = Harness::new("filter-save-again", replies);
    let broken = Store::stopped();
    let mut syncs = Syncs::default();
    syncs.add_listed(filtering(&["a"]));

    // Four searches and a move.
    for _ in 0..5 {
        drop(syncs.step(&harness.github, &harness.db.store).unwrap());
    }
    let failed = syncs.step(&harness.github, &broken).unwrap_err();
    assert_eq!(failed.problem.kind, ErrorKind::Internal);
    assert_eq!(found_by(&harness, "a"), [0_u32; 0]);
    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(found_by(&harness, "a"), [1]);
    let asked = harness.operations();
    assert_eq!(
        asked[4..],
        ["SearchFilter", "FetchIssues", "FetchIssueReferences"]
    );
    broken.close();
    harness.finish();
}

#[test]
fn a_filter_runs_after_the_users_work_and_fetches_what_it_found() {
    let mut replies = searches_finding(&[]);
    replies.push(all_of(&[issue_hit(1), pr_hit(10, "2026-11-04T10:00:00Z")]));
    replies.push(fetched(&[10], RATE_LIMIT));
    replies.push(issues(&[1], RATE_LIMIT));
    replies.push(no_issue_references(RATE_LIMIT));
    let harness = Harness::new("filter-first", replies);
    let mut syncs = Syncs::default();
    syncs.add_listed(filtering(&["a"]));

    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(
        harness.operations()[4..],
        [
            "SearchFilter",
            "FetchPullRequests",
            "FetchIssues",
            "FetchIssueReferences"
        ]
    );
    assert_eq!(found_by(&harness, "a"), [1, 10]);
    assert_eq!(harness.numbers(), [10]);
    harness.finish();
}

#[test]
fn a_first_sync_fetches_each_pinned_issue_and_reads_its_whole_tree_with_the_users_work() {
    let mut replies = searches_finding(&[]);
    replies.push(issues(&[8], RATE_LIMIT));
    replies.push(issue_references(&[(7, &[30]), (8, &[])], RATE_LIMIT));
    replies.push(fetched_titled(&[30], RATE_LIMIT, |_| {
        "gh-7: Fix it".to_owned()
    }));
    let harness = Harness::new("filter-pinned", replies);
    let store = &harness.db.store;
    // Tsugiki holds Issue 7 already, so the sync only reads its tree.
    store.save_issues(&cpython(), vec![issue_facts(7)]).unwrap();
    store.pin(&cpython(), 7).unwrap();
    store.pin(&cpython(), 8).unwrap();
    let mut syncs = Syncs::default();
    syncs.add_listed(filtering(&[]));

    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(
        harness.operations()[4..],
        [
            "FetchIssues",
            "FetchIssueReferences",
            "FetchTreePullRequests"
        ]
    );
    assert_eq!(harness.issue_numbers(), [7, 8]);
    assert_eq!(harness.numbers(), [30]);
    let left = pins_to_read(&harness.db.store, &cpython());
    assert!(left.is_empty(), "the sync read both trees: {left:?}");
    harness.finish();
}

#[test]
fn a_filters_search_says_the_repository_and_follows_its_pages() {
    let mut replies = searches_finding(&[]);
    replies.push(filter_page(2, &[issue_hit(1)], Some("more"), RATE_LIMIT));
    replies.push(filter_page(2, &[issue_hit(2)], None, RATE_LIMIT));
    replies.push(issues(&[1, 2], RATE_LIMIT));
    replies.push(no_issue_references(RATE_LIMIT));
    let harness = Harness::new("filter-pages", replies);
    let mut syncs = Syncs::default();
    syncs.add_listed(filtering(&["label:bug"]));

    drop(run_to_the_end(&mut syncs, &harness));

    let asked: Vec<(String, Value)> = harness.asked.try_iter().collect();
    assert_eq!(asked[4].1["query"], "repo:python/cpython (label:bug)");
    assert_eq!(asked[4].1["after"], Value::Null);
    assert_eq!(asked[5].1["after"], "more");
    assert_eq!(found_by(&harness, "label:bug"), [1, 2]);
    harness.finish();
}

#[test]
fn each_filter_keeps_its_own_results_and_a_shared_item_is_fetched_once() {
    let mut replies = searches_finding(&[]);
    replies.push(all_of(&[issue_hit(1), issue_hit(2)]));
    replies.push(all_of(&[issue_hit(2), issue_hit(3)]));
    replies.push(issues(&[1, 2, 3], RATE_LIMIT));
    replies.push(no_issue_references(RATE_LIMIT));
    let harness = Harness::new("filter-shared", replies);
    let mut syncs = Syncs::default();
    syncs.add_listed(filtering(&["a", "b"]));

    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(found_by(&harness, "a"), [1, 2]);
    assert_eq!(found_by(&harness, "b"), [2, 3]);
    harness.finish();
}

#[test]
fn two_filters_with_one_search_run_it_once() {
    let mut replies = searches_finding(&[]);
    replies.push(all_of(&[]));
    let harness = Harness::new("filter-twice", replies);
    let mut syncs = Syncs::default();
    syncs.add_listed(filtering(&["a", "a"]));

    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(harness.operations().len(), 5);
    harness.finish();
}

#[test]
fn saving_what_a_filter_found_tells_the_window() {
    let mut replies = searches_finding(&[]);
    replies.push(all_of(&[]));
    let harness = Harness::new("filter-announced", replies);
    let mut syncs = Syncs::default();
    syncs.add_listed(filtering(&["a"]));

    let changed = run_to_the_end(&mut syncs, &harness);

    assert_eq!(changed, [cpython()]);
    harness.finish();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_second_sync_fetches_only_what_changed_and_still_reads_each_tree() {
    const SAVED: &str = "2026-11-04T10:00:00Z";
    const LATER: &str = "2026-11-05T10:00:00Z";
    let later_issue = {
        let mut hit = issue_hit(2);
        hit["updatedAt"] = json!(LATER);
        hit
    };
    let mut replies = searches_finding(&[]);
    replies.push(all_of(&[
        issue_hit(1),
        issue_hit(2),
        pr_hit(10, SAVED),
        pr_hit(11, SAVED),
        pr_hit(12, SAVED),
    ]));
    replies.push(fetched_nodes(
        &[
            pr_node(10, &json!({ "updatedAt": SAVED, "title": "gh-3: Fix it" })),
            pr_node(11, &json!({ "updatedAt": SAVED, "title": "PR 11" })),
            pr_node(
                12,
                &json!({
                    "updatedAt": SAVED,
                    "title": "PR 12",
                    "state": "MERGED",
                    "mergeCommit": { "oid": "0".repeat(40) },
                }),
            ),
        ],
        RATE_LIMIT,
    ));
    replies.push(issues(&[1, 2, 3], RATE_LIMIT));
    replies.push(no_issue_references(RATE_LIMIT));
    replies.extend(searches_finding(&[]));
    replies.push(all_of(&[
        issue_hit(1),
        later_issue,
        pr_hit(10, SAVED),
        pr_hit(11, LATER),
        pr_hit(12, LATER),
    ]));
    replies.push(fetched(&[11], RATE_LIMIT));
    replies.push(issues(&[2, 3], RATE_LIMIT));
    replies.push(no_issue_references(RATE_LIMIT));
    let harness = Harness::new("filter-missing", replies);
    let mut syncs = Syncs::default();
    syncs.add_listed(filtering(&["a"]));
    drop(run_to_the_end(&mut syncs, &harness));
    drop(harness.operations());

    harness.forget_the_last_sync();
    syncs.add_listed(filtering(&["a"]));
    // All three trees are owed, Issue 1's among them.
    let mut owed = Value::Null;
    while syncs.ready_at().is_some() {
        drop(syncs.step(&harness.github, &harness.db.store).unwrap());
        if let Some(place) = harness.db.store.first_sync_place(&cpython()).unwrap() {
            let place: Value = serde_json::from_str(place.as_str()).unwrap();
            let issues = &place["place"]["Loading"]["urgent_issues"];
            if owed.is_null() && !issues.is_null() {
                owed = issues.clone();
            }
        }
    }

    let asked: Vec<(String, Value)> = harness.asked.try_iter().collect();
    // Only #11 changed and can change: #10 didn't, and #12 has merged.
    let batch = asked.iter().find(|(name, _)| name == "FetchPullRequests");
    assert_eq!(batch.unwrap().1["ids"], json!(["id11"]));
    assert_eq!(owed, json!([1, 2, 3]));
    harness.finish();
}

#[test]
fn an_issue_a_filter_found_as_tsugiki_has_it_isnt_fetched_again() {
    let mut replies = searches_finding(&[]);
    replies.push(all_of(&[issue_hit(1)]));
    replies.push(issues(&[1], RATE_LIMIT));
    replies.push(no_issue_references(RATE_LIMIT));
    replies.extend(searches_finding(&[]));
    replies.push(all_of(&[issue_hit(1)]));
    replies.push(no_issue_references(RATE_LIMIT));
    let harness = Harness::new("filter-held-issue", replies);
    let mut syncs = Syncs::default();
    syncs.add_listed(filtering(&["a"]));
    drop(run_to_the_end(&mut syncs, &harness));
    drop(harness.operations());

    harness.forget_the_last_sync();
    syncs.add_listed(filtering(&["a"]));
    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(
        harness.operations()[4..],
        ["SearchFilter", "FetchIssueReferences"]
    );
    harness.finish();
}

#[test]
fn a_closed_pr_that_changed_is_fetched_again_as_it_may_have_reopened() {
    const SAVED: &str = "2026-11-04T10:00:00Z";
    const LATER: &str = "2026-11-05T10:00:00Z";
    let mut replies = searches_finding(&[]);
    replies.push(all_of(&[pr_hit(10, SAVED)]));
    replies.push(fetched_nodes(
        &[pr_node(
            10,
            &json!({ "updatedAt": SAVED, "title": "PR 10", "state": "CLOSED" }),
        )],
        RATE_LIMIT,
    ));
    replies.extend(searches_finding(&[]));
    replies.push(all_of(&[pr_hit(10, LATER)]));
    replies.push(fetched_nodes(
        &[pr_node(
            10,
            &json!({ "updatedAt": LATER, "title": "PR 10" }),
        )],
        RATE_LIMIT,
    ));
    let harness = Harness::new("filter-reopened", replies);
    let mut syncs = Syncs::default();
    syncs.add_listed(filtering(&["a"]));
    drop(run_to_the_end(&mut syncs, &harness));

    harness.forget_the_last_sync();
    syncs.add_listed(filtering(&["a"]));
    drop(run_to_the_end(&mut syncs, &harness));

    let facts = harness.db.reader.work_facts(&cpython()).unwrap();
    assert_eq!(
        facts.pull_requests[0].state,
        crate::facts::pull_requests::PrState::Open
    );
    harness.finish();
}

#[test]
fn a_tree_fetches_again_an_open_pr_a_filter_found_unchanged_as_its_ci_may_have_moved() {
    const SAVED: &str = "2026-11-04T10:00:00Z";
    let mut replies = searches_finding(&[]);
    replies.push(all_of(&[pr_hit(10, SAVED)]));
    replies.push(fetched_nodes(
        &[pr_node(
            10,
            &json!({ "updatedAt": SAVED, "title": "gh-1: Fix it" }),
        )],
        RATE_LIMIT,
    ));
    replies.push(issues(&[1], RATE_LIMIT));
    replies.push(issue_references(&[(1, &[10])], RATE_LIMIT));
    replies.extend(searches_finding(&[]));
    replies.push(all_of(&[pr_hit(10, SAVED)]));
    replies.push(issues(&[1], RATE_LIMIT));
    replies.push(issue_references(&[(1, &[10])], RATE_LIMIT));
    replies.push(fetched_nodes(
        &[pr_node(
            10,
            &json!({ "updatedAt": SAVED, "title": "gh-1: Fix it" }),
        )],
        RATE_LIMIT,
    ));
    let harness = Harness::new("filter-tree", replies);
    let mut syncs = Syncs::default();
    syncs.add_listed(filtering(&["a"]));
    drop(run_to_the_end(&mut syncs, &harness));
    drop(harness.operations());

    harness.forget_the_last_sync();
    syncs.add_listed(filtering(&["a"]));
    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(
        harness.operations()[4..],
        [
            "SearchFilter",
            "FetchIssues",
            "FetchIssueReferences",
            "FetchTreePullRequests"
        ]
    );
    harness.finish();
}

#[test]
fn a_pr_the_users_searches_and_a_filter_both_found_is_fetched_once() {
    let mut replies = searches_finding(&["id10"]);
    replies.push(all_of(&[pr_hit(10, "2026-11-04T10:00:00Z")]));
    replies.push(fetched(&[10], RATE_LIMIT));
    let harness = Harness::new("filter-and-work", replies);
    let mut syncs = Syncs::default();
    syncs.add_listed(filtering(&["a"]));

    drop(run_to_the_end(&mut syncs, &harness));

    let asked: Vec<(String, Value)> = harness.asked.try_iter().collect();
    assert_eq!(asked[5].1["ids"], json!(["id10"]));
    harness.finish();
}

#[test]
fn a_search_the_user_edited_away_loses_its_results_at_the_next_sync() {
    let mut replies = searches_finding(&[]);
    replies.push(all_of(&[issue_hit(1)]));
    replies.push(issues(&[1], RATE_LIMIT));
    replies.push(no_issue_references(RATE_LIMIT));
    replies.extend(searches_finding(&[]));
    replies.push(all_of(&[]));
    let harness = Harness::new("filter-edited", replies);
    let mut syncs = Syncs::default();
    syncs.add_listed(filtering(&["old"]));
    drop(run_to_the_end(&mut syncs, &harness));

    harness.forget_the_last_sync();
    syncs.add_listed(filtering(&["new"]));
    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(found_by(&harness, "old"), [0_u32; 0]);
    harness.finish();
}

#[test]
fn a_filter_github_wont_answer_says_why_and_stops_nothing_else() {
    let mut replies = searches_finding(&[]);
    replies.push(all_of(&[issue_hit(1)]));
    replies.push(issues(&[1], RATE_LIMIT));
    replies.push(no_issue_references(RATE_LIMIT));
    replies.extend(searches_finding(&[]));
    replies.push(reply_ok(
        r#"{"errors":[{"message":"That search is too long"}]}"#,
    ));
    replies.push(all_of(&[issue_hit(2)]));
    replies.push(issues(&[2], RATE_LIMIT));
    replies.push(no_issue_references(RATE_LIMIT));
    let harness = Harness::new("filter-refused", replies);
    let mut syncs = Syncs::default();
    syncs.add_listed(filtering(&["a"]));
    drop(run_to_the_end(&mut syncs, &harness));

    harness.forget_the_last_sync();
    syncs.add_listed(filtering(&["a", "b"]));
    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(
        filter_problem(&harness, "a").as_deref(),
        Some("GitHub said: That search is too long")
    );
    assert_eq!(found_by(&harness, "a"), [1]);
    assert_eq!(found_by(&harness, "b"), [2]);
    harness.finish();
}

#[test]
fn a_filter_github_wont_answer_tells_the_window() {
    let mut replies = searches_finding(&[]);
    replies.push(reply_ok(
        r#"{"errors":[{"message":"That search is too long"}]}"#,
    ));
    let harness = Harness::new("filter-refused-announced", replies);
    let mut syncs = Syncs::default();
    syncs.add_listed(filtering(&["a"]));

    let changed = run_to_the_end(&mut syncs, &harness);

    assert_eq!(changed, [cpython()]);
    harness.finish();
}

#[test]
fn an_outage_or_no_network_blames_no_filter_and_its_search_runs_again() {
    let outage = replied(503, "");
    // With no network, the search gets a second try at half the size.
    let offline = vec![Err(Unreachable::Offline), Err(Unreachable::Offline)];
    let cases = [
        ("filter-outage", vec![outage], ErrorKind::Internal),
        ("filter-offline", offline, ErrorKind::Offline),
    ];
    for (name, failures, kind) in cases {
        let mut replies = searches_finding(&[]);
        replies.extend(failures);
        replies.push(all_of(&[issue_hit(1)]));
        replies.push(issues(&[1], RATE_LIMIT));
        replies.push(no_issue_references(RATE_LIMIT));
        let harness = Harness::new(name, replies);
        let mut syncs = Syncs::default();
        syncs.add_listed(filtering(&["a"]));

        // Four searches and a move.
        for _ in 0..5 {
            drop(syncs.step(&harness.github, &harness.db.store).unwrap());
        }
        let failed = syncs.step(&harness.github, &harness.db.store).unwrap_err();
        assert_eq!(filter_problem(&harness, "a"), None, "{name}");
        drop(run_to_the_end(&mut syncs, &harness));

        assert_eq!(failed.problem.kind, kind, "{name}");
        assert_eq!(filter_problem(&harness, "a"), None, "{name}");
        assert_eq!(found_by(&harness, "a"), [1], "{name}");
        harness.finish();
    }
}

#[test]
fn a_filter_search_below_the_floor_holds_the_next_step_back() {
    let mut replies = searches_finding(&[]);
    replies.push(filter_page(0, &[], Some("more"), FEW));
    let harness = Harness::new("filter-floor", replies);
    let mut syncs = Syncs::default();
    syncs.add_listed(filtering(&["a"]));
    let now = Instant::now();

    // Four searches and a move, then the first page.
    for _ in 0..6 {
        drop(syncs.step(&harness.github, &harness.db.store).unwrap());
    }
    assert!(syncs.ready_at().unwrap() > now + Duration::from_secs(60));
    drop(harness.operations());
    // A step taken anyway asks GitHub nothing until the reset.
    let held = syncs.step(&harness.github, &harness.db.store).unwrap_err();
    assert!(matches!(held.problem.kind, ErrorKind::RateLimited { .. }));
    assert_eq!(harness.operations(), Vec::<String>::new());
    harness.finish();
}

/// Answers as GitHub would for a Repository with these items, listing at most 1,000 for one search.
/// `crowded_day` holds 1,500 more items that the search counts and never lists.
struct ByCreated {
    items: Vec<(u32, &'static str)>,
    crowded_day: Option<&'static str>,
    asked: std::sync::mpsc::Sender<Value>,
}

impl Transport for ByCreated {
    fn post(&self, _: &Token, request: &Request<'_>) -> Result<Reply, Unreachable> {
        match request.operation {
            "SearchFilter" => {
                pass_on(&self.asked, request.variables.clone());
                Ok(self.answer(request.variables["query"].as_str().unwrap_or_default()))
            }
            "FetchIssues" => issues(&[], RATE_LIMIT),
            "FetchIssueReferences" => no_issue_references(RATE_LIMIT),
            "WindowIssues" | "WindowPullRequests" => empty_window_page(),
            "CheckRepository" => counted(LARGE),
            _ => nothing(RATE_LIMIT),
        }
    }
}

impl ByCreated {
    fn answer(&self, query: &str) -> Reply {
        let range = query.split_once("created:").map(|(_, range)| {
            let (from, to) = range.split_once("..").unwrap();
            (from.to_owned(), to.to_owned())
        });
        let within = |day: &str| {
            range
                .as_ref()
                .is_none_or(|(from, to)| from.as_str() <= day && day <= to.as_str())
        };
        let nodes: Vec<Value> = self
            .items
            .iter()
            .filter(|(_, day)| within(day))
            .map(|(number, _)| issue_hit(*number))
            .collect();
        let crowd = self
            .crowded_day
            .filter(|day| within(day))
            .map_or(0, |_| 1500);
        let total = nodes.len() + crowd;
        let total = total.max(usize::from(range.is_none()) * 1001);
        filter_page(total, &nodes, None, RATE_LIMIT).unwrap()
    }
}

fn walking(name: &str, github: ByCreated) -> Harness {
    Harness::answering(name, Box::new(github))
}

#[test]
fn a_filter_over_the_cap_is_read_through_ranges_of_days_and_finds_everything() {
    let (asked, seen) = std::sync::mpsc::channel();
    let harness = walking(
        "filter-cap",
        ByCreated {
            items: vec![(1, "2001-02-03"), (2, "2019-06-07"), (3, "2026-01-02")],
            crowded_day: None,
            asked,
        },
    );
    let mut syncs = Syncs::default();
    syncs.add_listed(filtering(&["a"]));

    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(found_by(&harness, "a"), [1, 2, 3]);
    assert_eq!(filter_problem(&harness, "a"), None);
    let first: Vec<Value> = seen.try_iter().collect();
    assert_eq!(first[0]["query"], "repo:python/cpython (a)");
    // Halving stops as soon as a range fits: no range below the whole is over the cap.
    assert_eq!(first.len(), 3);
    harness.finish();
}

#[test]
fn a_narrowed_search_github_cuts_off_removes_nothing_and_counts_as_a_change() {
    let (asked, _seen) = std::sync::mpsc::channel();
    let harness = walking(
        "filter-narrow-crowded",
        ByCreated {
            items: vec![(9, "2019-06-07")],
            crowded_day: Some("2019-06-07"),
            asked,
        },
    );
    let held = FilterResults {
        numbers: BTreeSet::from([8, 9]),
        problem: None,
    };
    let search = filter_query("a");
    harness
        .db
        .store
        .save_filter_results(&cpython(), &search, held)
        .unwrap();
    let mut walk = FilterWalk::of_refresh(RefreshWalk {
        narrowed: vec![search],
        since: Some(OffsetDateTime::UNIX_EPOCH),
        changed: BTreeSet::from([8]),
        ..RefreshWalk::default()
    });
    let repository = cpython();
    let link = Link {
        github: &harness.github,
        store: &harness.db.store,
        repository: &repository,
        filters: &[],
        keep_filters: Vec::new(),
        window_since: None,
    };

    let mut said_nothing_new = false;
    loop {
        let (step, next) = walk_filters(&link, &mut walk, &mut BTreeMap::new()).unwrap();
        if let Step::Saved { touched, .. } = step {
            said_nothing_new = touched.is_empty();
        }
        if next.is_some() {
            break;
        }
    }

    assert!(said_nothing_new);
    assert_eq!(found_by(&harness, "a"), [8, 9]);
    assert_eq!(
        filter_problem(&harness, "a").as_deref(),
        Some(FilterProblem::CutOff.words())
    );
    harness.finish();
}

#[test]
fn one_day_over_the_cap_is_read_as_far_as_github_lists_and_the_filter_says_so() {
    let (asked, _seen) = std::sync::mpsc::channel();
    let harness = walking(
        "filter-crowded",
        ByCreated {
            items: vec![(1, "2019-06-07"), (2, "2019-06-08")],
            crowded_day: Some("2019-06-07"),
            asked,
        },
    );
    let mut syncs = Syncs::default();
    syncs.add_listed(filtering(&["a"]));

    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(found_by(&harness, "a"), [1, 2]);
    assert_eq!(
        filter_problem(&harness, "a").as_deref(),
        Some(FilterProblem::CutOff.words())
    );
    harness.finish();
}
