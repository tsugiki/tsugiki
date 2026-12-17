use serde_json::{Value, json};

use super::*;
use crate::github::pull_request_content::ChecksRead;
use crate::github::testing::{self, RATE_LIMIT, Scripted, github, pr_content, pull_request_answer};
use crate::testing::cpython;

fn run(name: &str, conclusion: Option<&str>, workflow: Option<&str>) -> Value {
    let run = workflow.map(|name| json!({ "workflow": { "name": name } }));
    json!({
        "__typename": "CheckRun",
        "name": name,
        "conclusion": conclusion,
        "checkSuite": { "workflowRun": run },
    })
}

fn status(context: &str, state: &str) -> Value {
    json!({ "__typename": "StatusContext", "context": context, "state": state })
}

/// A `GitHub` that gives one `answer`.
fn answering(data: &Value) -> GitHub {
    let (script, _asked) = Scripted::new(vec![testing::answer(data.clone(), RATE_LIMIT)]);
    github(script)
}

fn answer(contexts: &[Value]) -> Value {
    json!({ "repository": { "p1": {
            "number": 1,
            "lastCommit": { "nodes": [{ "commit": { "statusCheckRollup": {
                "contexts": { "nodes": contexts },
            } } }] },
        } } })
}

fn names_in(contexts: &[Value]) -> Vec<String> {
    let github = answering(&answer(contexts));
    let read = github.failed_checks(&cpython(), &[1], 50).unwrap();
    assert_eq!(read.found.len(), 1);
    read.found[0].1.clone()
}

#[test]
fn a_failed_job_is_named_by_its_workflow_and_a_status_by_its_context() {
    let names = names_in(&[
        run("Ubuntu", Some("FAILURE"), Some("Tests")),
        run("Docs", Some("TIMED_OUT"), None),
        run("Lint", Some("CANCELLED"), None),
        run("Setup", Some("STARTUP_FAILURE"), None),
        run("Deploy", Some("ACTION_REQUIRED"), None),
        status("netlify", "ERROR"),
        status("readthedocs", "FAILURE"),
    ]);

    assert_eq!(
        names,
        [
            "Deploy",
            "Docs",
            "Lint",
            "Setup",
            "Tests / Ubuntu",
            "netlify",
            "readthedocs"
        ]
    );
}

#[test]
fn what_passed_is_still_running_or_was_skipped_is_left_out() {
    let names = names_in(&[
        run("Ubuntu", Some("SUCCESS"), Some("Tests")),
        run("Windows", None, Some("Tests")),
        run("macOS", Some("SKIPPED"), Some("Tests")),
        status("netlify", "SUCCESS"),
    ]);

    assert_eq!(names, [""; 0]);
}

#[test]
fn a_job_that_failed_on_several_triggers_is_named_once() {
    let failed = run("Ubuntu", Some("FAILURE"), Some("Tests"));

    assert_eq!(names_in(&[failed.clone(), failed]), ["Tests / Ubuntu"]);
}

#[test]
fn a_pr_with_no_rollup_and_a_pr_github_no_longer_has_name_no_checks() {
    let answer = json!({ "repository": {
            "p1": {
                "number": 1,
                "lastCommit": { "nodes": [{ "commit": { "statusCheckRollup": null } }] },
            },
            "p2": null,
        } });
    let github = answering(&answer);

    let read = github.failed_checks(&cpython(), &[1, 2], 50).unwrap();

    assert_eq!(read.found, [(1, vec![]), (2, vec![])]);
}

const HEAD: &str = "0123abcdef0123abcdef0123abcdef0123abcdef";

fn detailed(contexts: Vec<Value>, next: Option<&str>) -> Nodes<DetailedLastCommitWire> {
    serde_json::from_value(json!({ "nodes": [{ "commit": {
        "oid": HEAD,
        "messageHeadline": "Fix the crash",
        "parents": { "totalCount": 1 },
        "statusCheckRollup": {
            "state": "PENDING",
            "contexts": { "pageInfo": testing::page_info(next), "nodes": contexts },
        },
    } }] }))
    .unwrap()
}

fn check_run(name: &str, status: &str, conclusion: Option<&str>) -> Value {
    json!({
        "__typename": "CheckRun",
        "name": name,
        "status": status,
        "conclusion": conclusion,
        "detailsUrl": "https://github.com/tsugiki/tsugiki/actions/runs/1/job/2",
        "startedAt": "2026-11-04T10:00:00Z",
        "completedAt": null,
        "checkSuite": { "workflowRun": { "workflow": { "name": "Tests" } } },
    })
}

#[test]
fn detailed_checks_keep_each_outcome_its_name_and_its_link() {
    let contexts = vec![
        check_run("Ubuntu", "IN_PROGRESS", None),
        check_run("macOS", "COMPLETED", Some("SUCCESS")),
        check_run("Docs", "COMPLETED", Some("TIMED_OUT")),
        check_run("Lint", "COMPLETED", Some("SKIPPED")),
        check_run("Windows", "QUEUED", None),
        check_run("Setup", "COMPLETED", Some("CANCELLED")),
        status("netlify", "PENDING"),
        status("readthedocs", "SUCCESS"),
    ];
    let read = first_page(HEAD, detailed(contexts, None)).unwrap();

    assert_eq!(read.checks.head.as_str(), HEAD);
    assert_eq!(read.checks.headline, "Fix the crash");
    assert_eq!(read.checks.parents, 1);
    assert_eq!(read.checks.state, Some(CiState::Pending));
    let outcomes: Vec<(&str, CheckOutcome)> = read
        .checks
        .checks
        .iter()
        .map(|check| (check.name.as_str(), check.outcome))
        .collect();
    assert_eq!(
        outcomes,
        [
            ("netlify", CheckOutcome::Pending),
            ("readthedocs", CheckOutcome::Passed),
            ("Tests / Docs", CheckOutcome::TimedOut),
            ("Tests / Lint", CheckOutcome::Skipped),
            ("Tests / macOS", CheckOutcome::Passed),
            ("Tests / Setup", CheckOutcome::Cancelled),
            ("Tests / Ubuntu", CheckOutcome::Running),
            ("Tests / Windows", CheckOutcome::Queued),
        ]
    );
    let ubuntu = &read.checks.checks[6];
    assert!(ubuntu.details_url.is_some());
    assert!(ubuntu.started_at.is_some());
    assert_eq!(ubuntu.completed_at, None);
}

#[test]
fn a_prs_conversation_read_follows_every_page_of_its_checks() {
    let first = pr_content(&json!({
        "lastCommit": { "nodes": [{ "commit": {
            "oid": HEAD,
            "messageHeadline": "Fix the crash",
            "parents": { "totalCount": 1 },
            "statusCheckRollup": {
                "state": "PENDING",
                "contexts": {
                    "pageInfo": testing::page_info(Some("cursor-2")),
                    "nodes": [check_run("Ubuntu", "IN_PROGRESS", None)],
                },
            },
        } }] },
    }));
    let second = testing::answer(
        json!({ "repository": { "pullRequest": { "lastCommit": { "nodes": [{ "commit": {
            "oid": HEAD,
            "statusCheckRollup": {
                "state": "PENDING",
                "contexts": {
                    "pageInfo": testing::page_info(None),
                    "nodes": [check_run("Windows", "QUEUED", None)],
                },
            },
        } }] } } } }),
        RATE_LIMIT,
    );
    let (script, asked) = Scripted::new(vec![pull_request_answer(first, RATE_LIMIT), second]);

    let read = github(script).pull_request_content(&cpython(), 7).unwrap();

    let checks = match read.checks {
        ChecksRead::Known(checks) => checks,
        ChecksRead::Unavailable => panic!("expected known checks"),
        ChecksRead::NotAsked => panic!("expected known checks"),
    };
    let names: Vec<&str> = checks
        .checks
        .iter()
        .map(|check| check.name.as_str())
        .collect();
    assert_eq!(names, ["Tests / Ubuntu", "Tests / Windows"]);
    let asked: Vec<(String, Value)> = asked.try_iter().collect();
    assert_eq!(asked[0].0, "FetchPullRequestContent");
    assert_eq!(asked[0].1["withChecks"], true);
    assert_eq!(asked[1].0, "FetchPullRequestChecks");
    assert_eq!(asked[1].1["after"], "cursor-2");
}

#[test]
fn a_read_ahead_skips_the_checks() {
    let first = pr_content(&json!({}));
    let (script, asked) = Scripted::new(vec![pull_request_answer(first, RATE_LIMIT)]);

    let read = github(script)
        .pull_request_conversation(&cpython(), 7)
        .unwrap();

    assert_eq!(read.checks, ChecksRead::NotAsked);
    let asked: Vec<(String, Value)> = asked.try_iter().collect();
    assert_eq!(asked[0].0, "FetchPullRequestContent");
    assert_eq!(asked[0].1["withChecks"], false);
}

#[test]
fn a_failed_check_page_leaves_the_details_unavailable() {
    let first = pr_content(&json!({
        "lastCommit": { "nodes": [{ "commit": {
            "oid": HEAD,
            "statusCheckRollup": {
                "state": "PENDING",
                "contexts": {
                    "pageInfo": testing::page_info(Some("cursor-2")),
                    "nodes": [check_run("Ubuntu", "IN_PROGRESS", None)],
                },
            },
        } }] },
    }));
    let second = testing::answer(json!({ "repository": { "pullRequest": null } }), RATE_LIMIT);
    let (script, _asked) = Scripted::new(vec![pull_request_answer(first, RATE_LIMIT), second]);

    let read = github(script).pull_request_content(&cpython(), 7).unwrap();

    assert_eq!(read.checks, ChecksRead::Unavailable);
}

#[test]
fn a_repeated_checks_cursor_leaves_the_details_unavailable() {
    let first = pr_content(&json!({
        "lastCommit": { "nodes": [{ "commit": {
            "oid": HEAD,
            "statusCheckRollup": {
                "state": "PENDING",
                "contexts": {
                    "pageInfo": testing::page_info(Some("same")),
                    "nodes": [check_run("Ubuntu", "IN_PROGRESS", None)],
                },
            },
        } }] },
    }));
    let second = testing::answer(
        json!({ "repository": { "pullRequest": { "lastCommit": { "nodes": [{ "commit": {
            "oid": HEAD,
            "statusCheckRollup": {
                "state": "PENDING",
                "contexts": {
                    "pageInfo": testing::page_info(Some("same")),
                    "nodes": [check_run("Windows", "QUEUED", None)],
                },
            },
        } }] } } } }),
        RATE_LIMIT,
    );
    let third = testing::answer(
        json!({ "repository": { "pullRequest": { "lastCommit": { "nodes": [{ "commit": {
            "oid": HEAD,
            "statusCheckRollup": {
                "state": "PENDING",
                "contexts": {
                    "pageInfo": testing::page_info(None),
                    "nodes": [check_run("macOS", "QUEUED", None)],
                },
            },
        } }] } } } }),
        RATE_LIMIT,
    );
    let (script, _asked) =
        Scripted::new(vec![pull_request_answer(first, RATE_LIMIT), second, third]);

    let read = github(script).pull_request_content(&cpython(), 7).unwrap();

    assert_eq!(read.checks, ChecksRead::Unavailable);
}

#[test]
fn a_conversation_without_a_last_commit_has_no_checks() {
    let first = pr_content(&json!({}));
    let (script, _asked) = Scripted::new(vec![pull_request_answer(first, RATE_LIMIT)]);

    let read = github(script).pull_request_content(&cpython(), 7).unwrap();

    assert_eq!(read.checks, ChecksRead::Unavailable);
}

#[test]
fn a_last_commit_without_a_rollup_has_no_checks() {
    let first = pr_content(&json!({
        "lastCommit": { "nodes": [{ "commit": { "oid": HEAD, "statusCheckRollup": null } }] },
    }));
    let (script, _asked) = Scripted::new(vec![pull_request_answer(first, RATE_LIMIT)]);

    let read = github(script).pull_request_content(&cpython(), 7).unwrap();

    assert_eq!(
        read.checks,
        ChecksRead::Known(PrChecks {
            head: crate::testing::sha(HEAD),
            headline: String::new(),
            parents: 0,
            state: None,
            checks: Vec::new(),
        })
    );
}

#[test]
fn every_check_status_and_conclusion_maps_to_an_outcome() {
    let mut no_status = check_run("no-status", "", None);
    no_status["status"] = Value::Null;
    let contexts = vec![
        check_run("queued", "QUEUED", None),
        check_run("waiting", "WAITING", None),
        check_run("pending", "PENDING", None),
        check_run("requested", "REQUESTED", None),
        check_run("unknown-status", "NEW", None),
        no_status,
        check_run("failure", "COMPLETED", Some("FAILURE")),
        check_run("action-required", "COMPLETED", Some("ACTION_REQUIRED")),
        check_run("startup-failure", "COMPLETED", Some("STARTUP_FAILURE")),
        check_run("neutral", "COMPLETED", Some("NEUTRAL")),
        check_run("stale", "COMPLETED", Some("STALE")),
        check_run("unknown-conclusion", "COMPLETED", Some("WEIRD")),
        check_run("no-conclusion", "COMPLETED", None),
        status("Netlify", "SUCCESS"),
        status("expected", "EXPECTED"),
        status("error", "ERROR"),
        status("failure", "FAILURE"),
        status("netlify", "PENDING"),
        status("success", "SUCCESS"),
        status("unknown-state", "WEIRD"),
    ];
    let read = first_page(HEAD, detailed(contexts, None)).unwrap();

    let outcomes: Vec<(&str, CheckOutcome)> = read
        .checks
        .checks
        .iter()
        .map(|check| (check.name.as_str(), check.outcome))
        .collect();
    assert_eq!(
        outcomes,
        [
            ("error", CheckOutcome::Error),
            ("expected", CheckOutcome::Expected),
            ("failure", CheckOutcome::Failed),
            ("Netlify", CheckOutcome::Passed),
            ("netlify", CheckOutcome::Pending),
            ("success", CheckOutcome::Passed),
            ("Tests / action-required", CheckOutcome::ActionRequired),
            ("Tests / failure", CheckOutcome::Failed),
            ("Tests / neutral", CheckOutcome::Neutral),
            ("Tests / no-conclusion", CheckOutcome::Neutral),
            ("Tests / no-status", CheckOutcome::Pending),
            ("Tests / pending", CheckOutcome::Pending),
            ("Tests / queued", CheckOutcome::Queued),
            ("Tests / requested", CheckOutcome::Requested),
            ("Tests / stale", CheckOutcome::Stale),
            ("Tests / startup-failure", CheckOutcome::StartupFailure),
            ("Tests / unknown-conclusion", CheckOutcome::Neutral),
            ("Tests / unknown-status", CheckOutcome::Pending),
            ("Tests / waiting", CheckOutcome::Waiting),
            ("unknown-state", CheckOutcome::Pending),
        ]
    );
}

#[test]
fn a_check_page_without_a_rollup_adds_no_checks() {
    let first = pr_content(&json!({
        "lastCommit": { "nodes": [{ "commit": {
            "oid": HEAD,
            "statusCheckRollup": {
                "state": "PENDING",
                "contexts": {
                    "pageInfo": testing::page_info(Some("cursor-2")),
                    "nodes": [check_run("Ubuntu", "IN_PROGRESS", None)],
                },
            },
        } }] },
    }));
    let second = testing::answer(
        json!({ "repository": { "pullRequest": { "lastCommit": { "nodes": [{ "commit": {
            "oid": HEAD,
            "statusCheckRollup": null,
        } }] } } } }),
        RATE_LIMIT,
    );
    let (script, _asked) = Scripted::new(vec![pull_request_answer(first, RATE_LIMIT), second]);

    let read = github(script).pull_request_content(&cpython(), 7).unwrap();

    let checks = match read.checks {
        ChecksRead::Known(checks) => checks,
        ChecksRead::Unavailable => panic!("expected known checks"),
        ChecksRead::NotAsked => panic!("expected known checks"),
    };
    let names: Vec<&str> = checks
        .checks
        .iter()
        .map(|check| check.name.as_str())
        .collect();
    assert_eq!(names, ["Tests / Ubuntu"]);
    assert_eq!(checks.state, Some(CiState::Pending));
}

#[test]
fn checks_of_another_head_than_the_conversations_are_dropped() {
    let first = pr_content(&json!({
        "lastCommit": { "nodes": [{ "commit": {
            "oid": HEAD,
            "statusCheckRollup": {
                "state": "PENDING",
                "contexts": {
                    "pageInfo": testing::page_info(Some("cursor-2")),
                    "nodes": [check_run("Ubuntu", "IN_PROGRESS", None)],
                },
            },
        } }] },
    }));
    let second = testing::answer(
        json!({ "repository": { "pullRequest": { "lastCommit": { "nodes": [{ "commit": {
            "oid": "1111111111111111111111111111111111111111",
            "statusCheckRollup": {
                "state": "PENDING",
                "contexts": {
                    "pageInfo": testing::page_info(None),
                    "nodes": [check_run("Windows", "QUEUED", None)],
                },
            },
        } }] } } } }),
        RATE_LIMIT,
    );
    let (script, _asked) = Scripted::new(vec![pull_request_answer(first, RATE_LIMIT), second]);

    let read = github(script).pull_request_content(&cpython(), 7).unwrap();

    assert_eq!(read.checks, ChecksRead::Unavailable);
}
