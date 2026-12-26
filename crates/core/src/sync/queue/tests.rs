use super::*;
use crate::facts::issues::{IssueFacts, IssueState};
use crate::filters::{Filter, FilterQuery, OnWorkbench};
use crate::github::in_flight::Asking;
use crate::github::testing::{answer, dated, filter_page, in_flight_heard, reply_ok, signed_in_as};
use crate::github::{Reply, Unreachable};
use crate::repository::RepositoryName;
use crate::store::testing::pins_to_read;
use crate::sync::testing::{
    Harness, RATE_LIMIT, a_tree_over_two_pages, cpython, cross_references, fetched, fetched_nodes,
    fetched_titled, hours_ago_text, issue_references, issues, merged_node, nothing, plain, pr_node,
    run_to_the_end, search_page, searches_finding, soon, window_issue, window_page,
};
use serde_json::{Value, json};

fn limited_until(from_now: i64) -> Error {
    let resets_at = OffsetDateTime::now_utc().unix_timestamp() + from_now;
    let resets_at = Some(u32::try_from(resets_at).unwrap());
    Error::new(ErrorKind::RateLimited { resets_at }, "limited")
}

/// Whether a sync is still queued after `tries` failures for `problem`.
fn queued_after(tries: u8, problem: &Error) -> bool {
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    for _ in 0..tries {
        fails_telling_nothing(&mut syncs, &failed(problem.clone()), soon());
    }
    syncs.ready_at().is_some()
}

/// A failed step of CPython's sync.
fn failed(problem: Error) -> StepFailure {
    StepFailure {
        problem,
        turn: Turn::Sync(cpython()),
    }
}

fn broken() -> Error {
    Error::new(ErrorKind::Internal, "GitHub answered with status 500.")
}

/// Has `syncs` take in `failure` as the session does, and checks it told nothing new: a sync it gave up on
/// held no step whose place failed to save.
fn fails_telling_nothing(syncs: &mut Syncs, failure: &StepFailure, next_refresh: Instant) {
    assert_eq!(syncs.after_failure(failure, next_refresh), None);
}

/// CPython's first sync, with a large Repository's window, run until its next step counts the open items and
/// the one after reads the window's first page, which holds Issue 1.
fn at_the_count(name: &str) -> (Syncs, Harness) {
    let mut replies = searches_finding(&[]);
    replies.push(window_page(
        &[window_issue(1, &hours_ago_text(1))],
        None,
        RATE_LIMIT,
    ));
    let harness = Harness::with_window(name, replies);
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    // The sync is a refresh until its first step finds no sync finished, and the searches and the moves
    // between them go before the queue.
    while matches!(
        syncs.activity().unwrap().open.unwrap().part,
        SyncPart::Refresh | SyncPart::YourWork
    ) {
        drop(syncs.step(&harness.github, &harness.db.store).unwrap());
    }
    (syncs, harness)
}

/// The news the queue tells as it takes in `failure`, then failures of CPython's sync up to [`TRIES`].
fn told_giving_up(syncs: &mut Syncs, failure: &StepFailure) -> Vec<Progress> {
    let mut told: Vec<Progress> = syncs.after_failure(failure, soon()).into_iter().collect();
    for _ in 1..TRIES {
        told.extend(syncs.after_failure(&failed(broken()), soon()));
    }
    assert_eq!(syncs.ready_at(), None, "the queue gave up the sync");
    told
}

#[test]
fn a_filter_saved_while_a_sync_is_queued_searches_ahead_of_the_syncs_next_step() {
    let harness = Harness::new(
        "filter-saved-while-queued",
        vec![filter_page(0, &[], None, RATE_LIMIT)],
    );
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    let query: FilterQuery = "label:bug".to_owned().try_into().unwrap();

    // The queued sync was built with no Filters, so only the demand for the new one searches it.
    syncs.search_filter(&cpython(), query.clone());
    drop(syncs.step(&harness.github, &harness.db.store).unwrap());

    assert_eq!(harness.operations(), ["SearchFilter"]);
    assert!(
        harness
            .db
            .store
            .filter_results(&cpython())
            .unwrap()
            .contains_key(&query)
    );
    harness.finish();
}

#[test]
fn a_saved_filter_s_results_stay_when_the_refresh_queued_before_it_keeps_its_filters() {
    let (mut syncs, harness) = after_a_first_sync(
        "filter-kept",
        vec![filter_page(0, &[], None, RATE_LIMIT), polled_nothing()],
    );
    let query: FilterQuery = "label:bug".to_owned().try_into().unwrap();
    // The refresh is queued with no Filters, as one is before the user saves this one.
    syncs.add(cpython());
    let saved = RepositorySettings {
        filters: vec![Filter {
            name: "Bugs".to_owned().try_into().unwrap(),
            query: query.clone(),
            on_workbench: OnWorkbench::Off,
        }],
        ..plain(cpython())
    };
    syncs.list(saved);
    syncs.search_filter(&cpython(), query.clone());
    let kept = || (harness.db.store.filter_results(&cpython()).unwrap()).contains_key(&query);

    while !syncs.searches.is_empty() {
        drop(syncs.step(&harness.github, &harness.db.store).unwrap());
    }
    assert!(kept(), "the saved Filter's search saved its results");

    // The refresh now reaches its first phase, which keeps only the Filters the settings list now.
    drop(syncs.step(&harness.github, &harness.db.store).unwrap());

    assert!(kept(), "the queued refresh kept the saved Filter's results");
    harness.finish();
}

#[test]
fn a_saved_filter_s_search_marks_read_the_pin_trees_it_read() {
    let harness = Harness::new(
        "filter-search-pins",
        vec![
            filter_page(0, &[], None, RATE_LIMIT),
            issue_references(&[(7, &[30])], RATE_LIMIT),
            fetched_titled(&[30], RATE_LIMIT, |_| "gh-7: Fix it".to_owned()),
        ],
    );
    let store = &harness.db.store;
    store.save_issues(&cpython(), facts_of_issue(7)).unwrap();
    store.pin(&cpython(), 7).unwrap();
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    syncs.search_filter(&cpython(), "label:bug".to_owned().try_into().unwrap());

    while !syncs.searches.is_empty() {
        drop(syncs.step(&harness.github, store).unwrap());
    }

    let left = pins_to_read(store, &cpython());
    assert!(left.is_empty(), "the search read the tree: {left:?}");
    harness.finish();
}

#[test]
fn a_saved_filter_s_search_that_cant_mark_its_pins_read_leaves_them_for_the_next_sync() {
    let harness = Harness::new("filter-pins-unmarked", Vec::new());
    let store = &harness.db.store;
    store.save_issues(&cpython(), facts_of_issue(7)).unwrap();
    store.pin(&cpython(), 7).unwrap();
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    syncs.search_filter(&cpython(), "label:bug".to_owned().try_into().unwrap());
    let mut search = syncs.searches.pop_front().unwrap();
    // Nothing is left to ask GitHub, so the step's only work is to mark the pins read.
    search.sync.phase = crate::sync::Resumable::FetchingNamedIssues(Vec::new()).into();
    search.sync.pin_trees = pins_to_read(store, &cpython());
    syncs.searches.push_back(search);
    let broken = Store::stopped();

    assert!(matches!(syncs.step(&harness.github, &broken), Ok(None)));

    assert!(syncs.searches.is_empty());
    assert!(
        !pins_to_read(store, &cpython()).is_empty(),
        "the pins stay for the next sync"
    );
    broken.close();
    harness.finish();
}

#[test]
fn a_saved_filter_s_search_queues_nothing_for_a_repository_the_window_does_not_show() {
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    syncs.add_listed(plain(peps()));

    syncs.search_filter(&cpython(), "label:bug".to_owned().try_into().unwrap());

    assert!(syncs.searches.is_empty());
}

#[test]
fn a_saved_filter_s_search_retries_the_save_without_asking_github_again() {
    let harness = Harness::new(
        "filter-search-broken",
        vec![filter_page(0, &[], None, RATE_LIMIT)],
    );
    let broken = Store::stopped();
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    let query: FilterQuery = "label:bug".to_owned().try_into().unwrap();
    syncs.search_filter(&cpython(), query.clone());

    let failure = syncs.step(&harness.github, &broken).unwrap_err();
    assert_eq!(failure.problem.kind, ErrorKind::Internal);
    let later = soon();
    fails_telling_nothing(&mut syncs, &failure, later);
    assert!(syncs.ready_at().unwrap() < later);

    assert!(matches!(
        syncs.step(&harness.github, &harness.db.store),
        Ok(Some(Progress::Changed(_)))
    ));
    assert_eq!(harness.operations(), ["SearchFilter"]);
    assert!((harness.db.store.filter_results(&cpython()).unwrap()).contains_key(&query));
    broken.close();
    harness.finish();
}

#[test]
fn a_saved_filter_s_search_that_fails_its_retry_lets_the_sync_run() {
    let harness = Harness::new(
        "filter-retry-broken",
        vec![filter_page(0, &[], None, RATE_LIMIT)],
    );
    let broken = Store::stopped();
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    syncs.search_filter(&cpython(), "label:bug".to_owned().try_into().unwrap());
    let later = soon();

    for _ in 0..2 {
        let failure = syncs.step(&harness.github, &broken).unwrap_err();
        assert_eq!(failure.problem.kind, ErrorKind::Internal);
        fails_telling_nothing(&mut syncs, &failure, later);
    }
    assert!(syncs.searches.is_empty());
    assert!(syncs.ready_at().unwrap() < later);
    broken.close();
    harness.finish();
}

#[test]
fn a_saved_filter_s_search_waits_for_github_as_a_sync_does() {
    let harness = Harness::new(
        "filter-search-offline",
        vec![
            Err(Unreachable::Offline),
            Err(Unreachable::Offline),
            filter_page(0, &[], None, RATE_LIMIT),
        ],
    );
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    let query: FilterQuery = "label:bug".to_owned().try_into().unwrap();
    syncs.search_filter(&cpython(), query.clone());

    let failed = syncs.step(&harness.github, &harness.db.store).unwrap_err();

    assert_eq!(failed.problem.kind, ErrorKind::Offline);
    assert_eq!(syncs.searches.len(), 1, "the search waits for the next try");
    assert_eq!(syncs.after_failure(&failed, soon()), None);

    while !syncs.searches.is_empty() {
        drop(syncs.step(&harness.github, &harness.db.store).unwrap());
    }

    assert!(
        (harness.db.store.filter_results(&cpython()).unwrap()).contains_key(&query),
        "the search saved its results once GitHub answered"
    );
    harness.finish();
}

#[test]
fn a_saved_filter_s_search_counts_no_try_when_github_answers_unauthorized() {
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    syncs.search_filter(&cpython(), "label:bug".to_owned().try_into().unwrap());
    let signed_out = StepFailure {
        problem: Error::new(ErrorKind::Unauthorized, "Bad credentials."),
        turn: Turn::Filter,
    };

    for _ in 0..TRIES {
        assert_eq!(syncs.after_failure(&signed_out, soon()), None);
    }

    assert_eq!(
        syncs.searches.len(),
        1,
        "the search waits for GitHub, not a try"
    );
}

#[test]
fn a_saved_filter_s_search_waits_for_its_repository_to_open_again() {
    let harness = Harness::new("filter-switch", vec![filter_page(0, &[], None, RATE_LIMIT)]);
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    let query: FilterQuery = "label:bug".to_owned().try_into().unwrap();
    syncs.search_filter(&cpython(), query.clone());
    assert_eq!(
        syncs.activity().unwrap().open.unwrap().repository,
        cpython()
    );

    // Another Repository opens: its sync takes the steps, and the search waits, set aside.
    syncs.add_listed(plain(peps()));
    assert_eq!(syncs.activity().unwrap().open.unwrap().repository, peps());

    // CPython opens again, and the search it was saved in runs ahead of the queue.
    syncs.add(cpython());
    while !syncs.searches.is_empty() {
        drop(syncs.step(&harness.github, &harness.db.store).unwrap());
    }

    assert_eq!(harness.operations(), ["SearchFilter"]);
    assert!(
        (harness.db.store.filter_results(&cpython()).unwrap()).contains_key(&query),
        "the search saved its results once its Repository opened again"
    );
    harness.finish();
}

#[test]
fn a_failed_step_keeps_its_place_and_runs_again() {
    let harness = Harness::new(
        "failure",
        vec![
            search_page(&["a"], Some("next"), RATE_LIMIT),
            Err(Unreachable::Offline),
            Err(Unreachable::Offline),
            search_page(&["b"], None, RATE_LIMIT),
        ],
    );
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    assert_eq!(
        syncs.step(&harness.github, &harness.db.store).unwrap(),
        None
    );

    let failed = syncs.step(&harness.github, &harness.db.store).unwrap_err();
    drop(syncs.step(&harness.github, &harness.db.store).unwrap());

    assert_eq!(failed.problem.kind, ErrorKind::Offline);
    let asked: Vec<(String, Value)> = harness.asked.try_iter().collect();
    assert_eq!(asked[3].1["after"], "next");
    harness.finish();
}

#[test]
fn a_held_back_step_says_when() {
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    let later = Instant::now() + Duration::from_secs(60);

    syncs.wait_until(later);

    assert_eq!(syncs.ready_at(), Some(later));
}

#[test]
fn nothing_queued_means_nothing_to_do() {
    let harness = Harness::new("empty", vec![]);
    let mut syncs = Syncs::default();

    assert_eq!(syncs.ready_at(), None);
    assert_eq!(
        syncs.step(&harness.github, &harness.db.store).unwrap(),
        None
    );
    assert_eq!(harness.operations(), [""; 0]);
    harness.finish();
}

#[test]
fn a_repository_already_queued_isnt_queued_twice() {
    let harness = Harness::new(
        "dedupe",
        vec![
            nothing(RATE_LIMIT),
            nothing(RATE_LIMIT),
            nothing(RATE_LIMIT),
            nothing(RATE_LIMIT),
        ],
    );
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    syncs.add_listed(plain(RepositoryName::parse("Python/CPython").unwrap()));

    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(harness.operations().len(), 4);
    harness.finish();
}

fn peps() -> RepositoryName {
    RepositoryName::parse("python/peps").unwrap()
}

fn devguide() -> RepositoryName {
    RepositoryName::parse("python/devguide").unwrap()
}

/// The Repository each request asked about: a search names it in its query, a poll by owner and name.
fn repositories_asked(harness: &Harness) -> Vec<String> {
    harness
        .asked
        .try_iter()
        .map(|(_, sent)| match sent["query"].as_str() {
            Some(query) => query
                .strip_prefix("repo:")
                .and_then(|rest| rest.split(' ').next())
                .unwrap_or(query)
                .to_owned(),
            None => format!(
                "{}/{}",
                sent["owner"].as_str().unwrap(),
                sent["name"].as_str().unwrap()
            ),
        })
        .collect()
}

#[test]
fn repositories_take_turns_and_the_open_one_has_every_other_step() {
    let harness = Harness::new(
        "turns",
        std::iter::repeat_with(|| nothing(RATE_LIMIT))
            .take(6)
            .collect(),
    );
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    syncs.add_listed(plain(devguide()));
    syncs.add_listed(plain(peps()));

    for _ in 0..6 {
        drop(syncs.step(&harness.github, &harness.db.store).unwrap());
    }

    assert_eq!(
        repositories_asked(&harness),
        [
            "python/peps",
            "python/devguide",
            "python/peps",
            "python/cpython",
            "python/peps",
            "python/devguide"
        ]
    );
    harness.finish();
}

#[test]
fn a_sync_carries_on_from_its_place_between_turns() {
    let harness = Harness::new(
        "between-turns",
        vec![
            search_page(&["a"], Some("next"), RATE_LIMIT),
            nothing(RATE_LIMIT),
            search_page(&[], None, RATE_LIMIT),
        ],
    );
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    drop(syncs.step(&harness.github, &harness.db.store).unwrap());
    syncs.add_listed(plain(peps()));

    for _ in 0..2 {
        drop(syncs.step(&harness.github, &harness.db.store).unwrap());
    }

    let asked: Vec<(String, Value)> = harness.asked.try_iter().collect();
    assert!(
        asked[1].1["query"]
            .as_str()
            .unwrap()
            .starts_with("repo:python/peps ")
    );
    assert!(
        asked[2].1["query"]
            .as_str()
            .unwrap()
            .starts_with("repo:python/cpython ")
    );
    assert_eq!(asked[2].1["after"], "next");
    harness.finish();
}

#[test]
fn a_refresh_of_the_open_repository_takes_the_next_turn_beside_another_sync() {
    let mut replies = searches_finding(&[]);
    replies.push(nothing(RATE_LIMIT));
    // The test asks only who is asked, so GitHub turns the refresh down.
    replies.push(refused());
    let harness = Harness::new("refresh-next", replies);
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    drop(run_to_the_end(&mut syncs, &harness));
    syncs.add_listed(plain(peps()));
    syncs.add_listed(plain(cpython()));
    syncs
        .queue
        .retain(|queued| queued.sync.repository == peps());
    drop(syncs.step(&harness.github, &harness.db.store).unwrap());

    syncs.refresh_open(&harness.db.store);
    drop(syncs.step(&harness.github, &harness.db.store).unwrap_err());

    let asked = repositories_asked(&harness);
    assert_eq!(asked[4..], ["python/peps", "python/cpython"]);
    harness.finish();
}

#[test]
fn a_failure_of_one_repository_holds_back_only_that_one() {
    let harness = Harness::new(
        "held-alone",
        vec![refused(), nothing(RATE_LIMIT), nothing(RATE_LIMIT)],
    );
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(peps()));
    syncs.add_listed(plain(cpython()));
    let problem = syncs.step(&harness.github, &harness.db.store).unwrap_err();
    assert!(!problem.problem.kind.speaks_for_all_of_github());

    fails_telling_nothing(&mut syncs, &problem, soon());
    assert!(syncs.ready_at().unwrap() <= Instant::now());
    for _ in 0..2 {
        drop(syncs.step(&harness.github, &harness.db.store).unwrap());
    }

    assert_eq!(
        repositories_asked(&harness),
        ["python/cpython", "python/peps", "python/peps"]
    );
    harness.finish();
}

#[test]
fn a_problem_with_all_of_github_holds_back_every_repository() {
    let harness = Harness::new("held-all", vec![Err(Unreachable::Offline)]);
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(peps()));
    syncs.add_listed(plain(cpython()));
    let problem = syncs.step(&harness.github, &harness.db.store).unwrap_err();
    let later = soon();

    fails_telling_nothing(&mut syncs, &problem, later);

    assert_eq!(syncs.ready_at(), Some(later));
    harness.finish();
}

#[test]
fn the_activity_is_the_open_repositorys_and_names_the_others_syncing_by_name() {
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(peps()));
    syncs.add_listed(plain(devguide()));
    syncs.add_listed(plain(cpython()));

    let activity = syncs.activity().unwrap();

    assert_eq!(activity.open.unwrap().repository, cpython());
    assert_eq!(activity.elsewhere, [devguide(), peps()]);
}

#[test]
fn with_the_open_repository_idle_the_activity_only_names_the_others() {
    let harness = Harness::new("idle-open", searches_finding(&[]));
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    drop(run_to_the_end(&mut syncs, &harness));
    syncs.add_listed(plain(peps()));
    syncs.add_listed(plain(cpython()));
    syncs
        .queue
        .retain(|queued| queued.sync.repository == peps());

    let activity = syncs.activity().unwrap();

    assert_eq!(activity.open, None);
    assert_eq!(activity.elsewhere, [peps()]);
    harness.finish();
}

#[test]
fn the_others_turns_dont_change_the_names_in_the_activity() {
    let harness = Harness::new(
        "names-stay",
        std::iter::repeat_with(|| nothing(RATE_LIMIT))
            .take(4)
            .collect(),
    );
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(devguide()));
    syncs.add_listed(plain(peps()));
    syncs.add_listed(plain(cpython()));

    let mut names = Vec::new();
    for _ in 0..4 {
        drop(syncs.step(&harness.github, &harness.db.store).unwrap());
        names.push(syncs.activity().unwrap().elsewhere);
    }

    assert_eq!(names, vec![vec![devguide(), peps()]; 4]);
    harness.finish();
}

#[test]
fn another_repositorys_failure_names_it() {
    let harness = Harness::new("names-failure", vec![nothing(RATE_LIMIT), refused()]);
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(peps()));
    syncs.add_listed(plain(cpython()));
    drop(syncs.step(&harness.github, &harness.db.store).unwrap());

    let failure = syncs.step(&harness.github, &harness.db.store).unwrap_err();

    assert!(
        failure.problem.message.starts_with("python/peps: "),
        "{}",
        failure.problem.message
    );
    harness.finish();
}

#[test]
fn a_failed_fetch_of_an_issue_holds_back_no_sync_unless_all_of_github_is_out() {
    let later = soon();
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));

    for _ in 0..TRIES {
        syncs.after_fetch_failure(&Error::new(ErrorKind::NotFound, "No such Issue."), later);
    }
    assert!(syncs.ready_at().unwrap() <= Instant::now());

    let offline = Error::new(ErrorKind::Offline, "No network.");
    syncs.after_fetch_failure(&offline, later);
    assert_eq!(syncs.ready_at(), Some(later));
}

#[test]
fn a_rate_limit_with_nothing_queued_holds_back_the_next_sync() {
    let mut syncs = Syncs::default();

    syncs.after_fetch_failure(&limited_until(3000), soon());
    syncs.add_listed(plain(cpython()));

    assert!(syncs.ready_at().unwrap() > soon());
}

#[test]
fn with_nothing_open_a_refresh_queues_nothing() {
    let harness = Harness::new("refresh-nothing", Vec::new());
    let mut syncs = Syncs::default();
    syncs.refresh_open(&harness.db.store);
    syncs.refresh_now();
    assert_eq!(syncs.ready_at(), None);
    harness.finish();
}

#[test]
fn the_timer_leaves_a_first_sync_that_gave_up_and_a_click_starts_it_again() {
    let harness = Harness::new("gave-up", Vec::new());
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    for _ in 0..TRIES {
        fails_telling_nothing(&mut syncs, &failed(broken()), soon());
    }
    assert_eq!(syncs.ready_at(), None);

    syncs.refresh_open(&harness.db.store);
    assert_eq!(syncs.ready_at(), None);

    syncs.refresh_now();
    assert_eq!(syncs.queue.len(), 1);
    harness.finish();
}

#[test]
fn a_sync_given_up_after_its_place_failed_to_save_tells_the_window_of_the_issues_its_step_saved() {
    let (mut syncs, harness) = at_the_count("gave-up-unsaved-issues");
    drop(syncs.step(&harness.github, &harness.db.store).unwrap());
    // Reading the frozen PRs, this page's save and the reads of what closed and opened land, but saving its
    // place doesn't.
    let (saves_once, _calls) = harness.db.store.failing_at_call(Some(4));
    let failure = syncs.step(&harness.github, &saves_once).unwrap_err();
    saves_once.close();

    let told = told_giving_up(&mut syncs, &failure);

    let change = Change {
        repository: cpython(),
        items: vec![1],
    };
    assert_eq!(told, [Progress::Changed(change)]);
    assert_eq!(harness.issue_numbers(), [1]);
    harness.finish();
}

#[test]
fn a_sync_given_up_after_its_place_failed_to_save_tells_its_page_of_the_count_its_step_saved() {
    let (mut syncs, harness) = at_the_count("gave-up-unsaved-count");
    // The count's save lands, but saving its place doesn't.
    let (saves_once, _calls) = harness.db.store.failing_at_call(Some(1));
    let failure = syncs.step(&harness.github, &saves_once).unwrap_err();
    saves_once.close();

    let told = told_giving_up(&mut syncs, &failure);

    assert_eq!(told, [Progress::Recorded(cpython())]);
    let saved = harness.db.reader.repository_sync(&cpython()).unwrap();
    assert!(saved.open.is_some(), "the count was saved");
    harness.finish();
}

#[test]
fn a_sync_given_up_after_its_retry_told_the_unsaved_step_tells_nothing_new() {
    let (mut syncs, harness) = at_the_count("gave-up-told");
    let (saves_once, _calls) = harness.db.store.failing_at_call(Some(1));
    let failure = syncs.step(&harness.github, &saves_once).unwrap_err();
    saves_once.close();
    fails_telling_nothing(&mut syncs, &failure, soon());
    let retried = syncs.step(&harness.github, &harness.db.store).unwrap();

    // Each failure counted comes after the retry that worked.
    let told = told_giving_up(&mut syncs, &failed(broken()));

    assert_eq!(retried, Some(Progress::Recorded(cpython())));
    assert_eq!(told, []);
    harness.finish();
}

#[test]
fn a_click_ends_a_wait_for_the_network_and_keeps_a_wait_for_points() {
    let later = Instant::now() + Duration::from_secs(3600);
    let offline = Error::new(ErrorKind::Offline, "No network.");
    let spent = Error::new(ErrorKind::RateLimited { resets_at: None }, "No points.");
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));

    fails_telling_nothing(&mut syncs, &failed(offline.clone()), later);
    syncs.refresh_now();
    assert!(syncs.ready_at().unwrap() < later);

    fails_telling_nothing(&mut syncs, &failed(spent.clone()), later);
    syncs.refresh_now();
    assert_eq!(syncs.ready_at(), Some(later));
}

#[test]
fn a_click_while_github_stays_away_queues_the_open_repository_behind_the_wait() {
    let harness = Harness::new("click-offline", Vec::new());
    let later = Instant::now() + Duration::from_secs(3600);
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    for _ in 0..TRIES {
        fails_telling_nothing(&mut syncs, &failed(broken()), soon());
    }
    syncs.wait_until(later);

    syncs.put_open_first();

    assert_eq!(syncs.queue.len(), 1);
    assert_eq!(syncs.ready_at(), Some(later));
    harness.finish();
}

#[test]
fn the_last_sync_says_when_it_finished_and_the_next_asks_from_when_it_started() {
    // GitHub's clock is an hour behind, so the sync starts an hour before it ends by the local clock.
    let began = OffsetDateTime::now_utc() - time::Duration::hours(1);
    let mut replies = vec![dated(signed_in_as("reviewer"), began)];
    replies.extend(searches_finding(&[]));
    let harness = Harness::new("finish-time", replies);
    drop(harness.github.viewer().unwrap());
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));

    let mut finished = None;
    while syncs.ready_at().is_some() {
        if let Some(Progress::Finished(last_sync)) =
            syncs.step(&harness.github, &harness.db.store).unwrap()
        {
            finished = last_sync.at;
        }
    }

    let state = harness.db.store.sync_state(&cpython()).unwrap().unwrap();
    assert_eq!(finished, Some(state.finished_at));
    assert!((state.started_at - began).abs() < time::Duration::seconds(2));
    assert!(state.finished_at > began + time::Duration::minutes(59));
    harness.finish();
}

#[test]
fn a_refresh_of_the_open_repository_joins_the_queue_once() {
    let harness = Harness::new("refresh-open", searches_finding(&[]));
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    drop(run_to_the_end(&mut syncs, &harness));
    let operations = harness.operations().len();
    assert_eq!(operations, 4, "one sync's four searches");

    syncs.refresh_open(&harness.db.store);
    syncs.refresh_open(&harness.db.store);

    assert_eq!(syncs.queue.len(), 1);
    harness.finish();
}

#[test]
fn after_a_switch_the_timer_refreshes_only_the_repository_opened_last() {
    let mut replies = searches_finding(&[]);
    replies.extend(searches_finding(&[]));
    let harness = Harness::new("switch-refresh", replies);
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    drop(run_to_the_end(&mut syncs, &harness));
    syncs.add_listed(plain(peps()));
    drop(run_to_the_end(&mut syncs, &harness));

    syncs.refresh_open(&harness.db.store);

    let queued: Vec<&RepositoryName> = syncs
        .queue
        .iter()
        .map(|queued| &queued.sync.repository)
        .collect();
    assert_eq!(queued, [&peps()]);
    harness.finish();
}

#[test]
fn only_the_open_repository_tells_the_status_bar_its_sync_finished_and_the_other_tells_its_page() {
    let peps = RepositoryName::parse("python/peps").unwrap();
    let mut replies = searches_finding(&[]);
    replies.extend(searches_finding(&[]));
    let harness = Harness::new("finished", replies);
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(peps.clone()));
    syncs.add_listed(plain(cpython()));

    let mut finished = Vec::new();
    let mut peps_finished = None;
    while syncs.ready_at().is_some() {
        let had_synced = harness.db.store.sync_state(&peps).unwrap().is_some();
        let progress = syncs.step(&harness.github, &harness.db.store).unwrap();
        if !had_synced && harness.db.store.sync_state(&peps).unwrap().is_some() {
            peps_finished = Some(progress);
        } else if let Some(Progress::Finished(last_sync)) = progress {
            finished.push(last_sync.repository);
        }
    }

    assert_eq!(finished, [cpython()]);
    assert_eq!(peps_finished, Some(Some(Progress::Recorded(peps))));
    harness.finish();
}

#[test]
fn a_first_sync_that_gave_way_keeps_the_cross_references_it_had_listed() {
    let harness = Harness::new("gave-way-listed", a_tree_over_two_pages());
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    let mut before_it_gave_way = Vec::new();
    while !before_it_gave_way
        .iter()
        .any(|(operation, _)| operation == "FetchIssueReferences")
    {
        drop(syncs.step(&harness.github, &harness.db.store).unwrap());
        before_it_gave_way.extend(harness.asked.try_iter());
    }

    for _ in 0..TRIES {
        fails_telling_nothing(&mut syncs, &failed(broken()), soon());
    }
    assert_eq!(syncs.ready_at(), None);
    syncs.refresh_now();
    drop(run_to_the_end(&mut syncs, &harness));

    let next_page: Vec<Value> = harness
        .asked
        .try_iter()
        .filter(|(operation, _)| operation == "FetchCrossReferences")
        .map(|(_, sent)| sent["before"].clone())
        .collect();
    assert_eq!(next_page, [json!("older")]);
    assert_eq!(harness.numbers(), [1, 2, 3]);
    harness.finish();
}

#[test]
fn a_step_that_keeps_failing_gives_way_to_the_next_sync() {
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(peps()));
    syncs.add_listed(plain(cpython()));

    // Each try comes once the last one's wait is over.
    for _ in 0..TRIES {
        fails_telling_nothing(&mut syncs, &failed(broken()), Instant::now());
    }

    assert_eq!(syncs.queue.len(), 1);
    assert_eq!(syncs.queue.front().unwrap().sync.repository, peps());
    assert_eq!(syncs.queue.front().unwrap().failures, 0);
}

#[test]
fn failures_with_nothing_queued_change_nothing() {
    let mut syncs = Syncs::default();
    for _ in 0..TRIES {
        fails_telling_nothing(&mut syncs, &failed(broken()), soon());
    }
    assert_eq!(syncs.ready_at(), None);
}

#[test]
fn an_outage_shorter_than_the_tries_doesnt_end_a_sync() {
    assert!(queued_after(TRIES - 1, &broken()));
    assert!(!queued_after(TRIES, &broken()));
}

#[test]
fn a_step_that_works_starts_the_count_again() {
    let harness = Harness::new("recovers", vec![nothing(RATE_LIMIT)]);
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    for _ in 0..TRIES - 1 {
        fails_telling_nothing(&mut syncs, &failed(broken()), soon());
    }

    drop(syncs.step(&harness.github, &harness.db.store).unwrap());
    fails_telling_nothing(&mut syncs, &failed(broken()), soon());

    assert_eq!(syncs.queue.len(), 1);
    harness.finish();
}

#[test]
fn asking_again_starts_the_count_again() {
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    for _ in 0..TRIES - 1 {
        fails_telling_nothing(&mut syncs, &failed(broken()), soon());
    }

    syncs.add_listed(plain(cpython()));
    fails_telling_nothing(&mut syncs, &failed(broken()), soon());

    assert_eq!(syncs.queue.len(), 1);
}

#[test]
fn no_network_a_rate_limit_or_a_wrong_clock_never_ends_a_sync() {
    let kinds = [
        ErrorKind::Offline,
        ErrorKind::RateLimited { resets_at: None },
        ErrorKind::CertificateDates,
    ];
    let ended: Vec<ErrorKind> = kinds
        .into_iter()
        .filter(|&kind| !queued_after(u8::MAX, &Error::new(kind, "waits")))
        .collect();
    assert!(ended.is_empty(), "{ended:?}");
}

#[test]
fn a_sync_held_by_a_certificate_outside_its_dates_carries_on_from_its_place() {
    let mut replies = searches_finding(&[]);
    replies.insert(1, Err(Unreachable::CertificateDates));
    let harness = Harness::new("certificate-dates", replies);
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    drop(syncs.step(&harness.github, &harness.db.store).unwrap());

    let problem = syncs.step(&harness.github, &harness.db.store).unwrap_err();
    fails_telling_nothing(&mut syncs, &problem, Instant::now());
    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(problem.problem.kind, ErrorKind::CertificateDates);
    assert_eq!(
        harness.operations().len(),
        5,
        "the failed search, asked once, and the four"
    );
    assert!(harness.db.store.sync_state(&cpython()).unwrap().is_some());
    harness.finish();
}

#[test]
fn a_failure_waits_for_the_next_refresh() {
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    let next_refresh = soon();

    fails_telling_nothing(&mut syncs, &failed(broken()), next_refresh);

    assert_eq!(syncs.ready_at(), Some(next_refresh));
}

#[test]
fn a_rate_limit_waits_for_its_reset() {
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));

    fails_telling_nothing(&mut syncs, &failed(limited_until(3000)), soon());

    let wait = syncs.ready_at().unwrap() - Instant::now();
    assert!(wait > Duration::from_secs(2900), "{wait:?}");
    assert!(wait <= Duration::from_secs(3001), "{wait:?}");
}

#[test]
fn a_rate_limit_whose_reset_has_passed_still_waits_for_the_next_refresh() {
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    let next_refresh = soon();

    fails_telling_nothing(&mut syncs, &failed(limited_until(-10)), next_refresh);

    assert_eq!(syncs.ready_at(), Some(next_refresh));
}

#[test]
fn a_save_that_fails_is_the_steps_failure() {
    let harness = Harness::new(
        "save-fails",
        vec![
            search_page(&["a"], None, RATE_LIMIT),
            nothing(RATE_LIMIT),
            nothing(RATE_LIMIT),
            nothing(RATE_LIMIT),
            fetched(&[1], RATE_LIMIT),
        ],
    );
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    for _ in 0..5 {
        drop(syncs.step(&harness.github, &harness.db.store).unwrap());
    }
    let stopped = Store::stopped();

    let failed = syncs.step(&harness.github, &stopped).unwrap_err();
    stopped.close();

    assert_eq!(failed.problem.kind, ErrorKind::Internal);
    harness.finish();
}

mod activity {
    use super::*;
    use crate::status::{SyncActivity, SyncPart};
    use crate::sync::testing::{FEW, empty_window_page, hours_ago_text, window_issue, window_page};

    fn part_and_pages(syncs: &Syncs) -> (SyncPart, u32) {
        let activity = syncs.activity().unwrap().open.unwrap();
        (activity.part, activity.pages)
    }

    #[test]
    fn an_empty_queue_is_doing_nothing() {
        assert_eq!(Syncs::default().activity(), None);
    }

    #[test]
    fn a_first_sync_says_its_part_and_the_pages_it_has_read() {
        let mut replies = searches_finding(&[]);
        replies.push(window_page(
            &[window_issue(1, &hours_ago_text(1))],
            Some("more"),
            RATE_LIMIT,
        ));
        replies.push(empty_window_page());
        replies.push(empty_window_page());
        let harness = Harness::with_window("activity-parts", replies);
        let mut syncs = Syncs::default();
        syncs.add_listed(plain(cpython()));

        let mut seen = Vec::new();
        while syncs.ready_at().is_some() {
            drop(syncs.step(&harness.github, &harness.db.store).unwrap());
            // The fill that follows the sync isn't part of it, and shows nothing.
            if syncs.activity().is_some() {
                seen.push(part_and_pages(&syncs));
            }
        }

        seen.dedup();
        assert_eq!(
            seen,
            [
                (SyncPart::YourWork, 1),
                (SyncPart::YourWork, 2),
                (SyncPart::YourWork, 3),
                (SyncPart::YourWork, 4),
                (SyncPart::Window, 4),
                (SyncPart::Window, 5),
                (SyncPart::Window, 6),
                (SyncPart::Window, 7),
                (SyncPart::Window, 8),
            ]
        );
        harness.finish();
    }

    #[test]
    fn a_sync_below_the_floor_says_when_it_goes_on() {
        let harness = Harness::new("activity-floor", vec![nothing(FEW)]);
        let mut syncs = Syncs::default();
        syncs.add_listed(plain(cpython()));

        drop(syncs.step(&harness.github, &harness.db.store).unwrap());

        let Some(SyncActivity { paused_until, .. }) = syncs.activity() else {
            panic!("the sync is under way");
        };
        let wait = paused_until.unwrap() - time::OffsetDateTime::now_utc();
        assert!(wait > time::Duration::minutes(30));
        harness.finish();
    }

    #[test]
    fn a_wait_for_the_network_isnt_a_wait_for_points() {
        let mut syncs = Syncs::default();
        syncs.add_listed(plain(cpython()));

        syncs.wait_until(Instant::now() + Duration::from_secs(60));

        assert_eq!(syncs.activity().unwrap().paused_until, None);
    }
}

/// Syncs and a harness after a first sync that found nothing, with `replies` for what comes next.
fn after_a_first_sync(name: &str, replies: Vec<Result<Reply, Unreachable>>) -> (Syncs, Harness) {
    let mut all = searches_finding(&[]);
    all.extend(replies);
    let harness = Harness::new(name, all);
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    drop(run_to_the_end(&mut syncs, &harness));
    drop(harness.operations());
    (syncs, harness)
}

#[test]
fn opening_an_issue_after_a_first_sync_reads_its_whole_tree_once() {
    let (mut syncs, harness) = after_a_first_sync(
        "tree-open",
        vec![
            cross_references(&[20], Some("older"), RATE_LIMIT),
            cross_references(&[21], None, RATE_LIMIT),
            fetched_nodes(&[merged_node(20), merged_node(21)], RATE_LIMIT),
            issues(&[1], RATE_LIMIT),
        ],
    );
    let last_sync = harness.db.store.sync_state(&cpython()).unwrap();

    syncs.open_issue(&cpython(), 7);
    syncs.open_issue(&cpython(), 7);

    assert_eq!(
        syncs.activity().unwrap().open.unwrap().part,
        SyncPart::Trees
    );
    assert_eq!(run_to_the_end(&mut syncs, &harness), [cpython(), cpython()]);
    assert_eq!(harness.numbers(), [20, 21]);
    assert_eq!(harness.db.store.sync_state(&cpython()).unwrap(), last_sync);
    // A view on screen asks about once a minute, and by now the tree has been read.
    syncs.open_issue(&cpython(), 7);
    assert_eq!(syncs.ready_at(), None);
    assert_eq!(
        harness.operations(),
        [
            "FetchCrossReferences",
            "FetchCrossReferences",
            "FetchTreePullRequests",
            "FetchIssues"
        ]
    );
    harness.finish();
}

#[test]
fn a_click_on_refresh_waits_behind_a_tree_and_still_runs() {
    let (mut syncs, harness) =
        after_a_first_sync("tree-click", vec![cross_references(&[], None, RATE_LIMIT)]);

    syncs.open_issue(&cpython(), 7);
    syncs.refresh_now();

    assert_eq!(
        syncs.activity().unwrap().open.unwrap().part,
        SyncPart::Trees
    );
    while !syncs.trees.is_empty() {
        drop(syncs.step(&harness.github, &harness.db.store).unwrap());
    }
    assert_eq!(
        syncs.activity().unwrap().open.unwrap().part,
        SyncPart::Refresh
    );
    assert_eq!(syncs.queue.len(), 1);
    harness.finish();
}

#[test]
fn opening_an_issue_with_no_queue_to_join_reads_its_tree_alone() {
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));

    syncs.open_issue(&cpython(), 7);

    assert_eq!(syncs.trees.len(), 1);
    assert_eq!(syncs.queue.len(), 1);
}

#[test]
fn only_the_open_repository_reads_an_opened_tree() {
    let mut syncs = Syncs::default();
    syncs.open_issue(&cpython(), 7);
    syncs.add_listed(plain(RepositoryName::parse("python/peps").unwrap()));
    syncs.open_issue(&cpython(), 7);

    assert!(syncs.trees.is_empty());
}

#[test]
fn coming_back_to_a_repository_reads_an_opened_tree_again() {
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    syncs.open_issue(&cpython(), 7);
    syncs.add_listed(plain(RepositoryName::parse("python/peps").unwrap()));
    syncs.add_listed(plain(cpython()));

    syncs.open_issue(&cpython(), 7);

    assert_eq!(syncs.trees.len(), 1);
}

#[test]
fn another_repository_doesnt_wait_behind_an_opened_tree() {
    let peps = RepositoryName::parse("python/peps").unwrap();
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    syncs.open_issue(&cpython(), 7);

    syncs.add_listed(plain(peps.clone()));

    assert_eq!(syncs.activity().unwrap().open.unwrap().repository, peps);
}

fn facts_of_issue(number: u32) -> Vec<IssueFacts> {
    vec![IssueFacts {
        number,
        title: format!("Issue {number}"),
        author: None,
        assignees: Vec::new(),
        labels: Vec::new(),
        created_at: None,
        updated_at: OffsetDateTime::now_utc(),
        state: Some(IssueState::Open),
    }]
}

fn refused() -> Result<Reply, Unreachable> {
    reply_ok(r#"{"data":null,"errors":[{"type":"FORBIDDEN","message":"No."}]}"#)
}

/// GitHub's answer to a refresh's first look, with nothing changed.
fn polled_nothing() -> Result<Reply, Unreachable> {
    let page = json!({ "pageInfo": { "hasNextPage": false, "endCursor": null }, "nodes": [] });
    answer(
        json!({ "repository": {
            "openIssues": { "totalCount": 0 },
            "openPrs": { "totalCount": 0 },
            "issues": page.clone(),
            "pullRequests": page,
        }}),
        RATE_LIMIT,
    )
}

#[test]
fn a_tree_github_refuses_leaves_at_once_and_can_be_asked_for_again() {
    let (mut syncs, harness) = after_a_first_sync("tree-refused", vec![refused()]);
    syncs.open_issue(&cpython(), 7);
    syncs.refresh_now();

    assert!(matches!(
        syncs.step(&harness.github, &harness.db.store),
        Ok(None)
    ));

    assert!(syncs.trees.is_empty());
    assert_eq!(
        syncs.activity().unwrap().open.unwrap().part,
        SyncPart::Refresh
    );
    syncs.open_issue(&cpython(), 7);
    assert_eq!(syncs.trees.len(), 1);
    harness.finish();
}

#[test]
fn a_tree_waits_while_github_cant_be_reached() {
    let (mut syncs, harness) = after_a_first_sync("tree-offline", vec![Err(Unreachable::Offline)]);
    syncs.open_issue(&cpython(), 7);

    let problem = syncs.step(&harness.github, &harness.db.store).unwrap_err();

    assert_eq!(problem.problem.kind, ErrorKind::Offline);
    assert_eq!(syncs.trees.len(), 1);
    harness.finish();
}

#[test]
fn a_tree_brings_only_the_issues_its_prs_name_that_tsugiki_lacks() {
    let named = |number: u32, title: &str| {
        pr_node(
            number,
            &json!({ "title": title, "state": "MERGED", "mergeCommit": { "oid": format!("{number:040x}") } }),
        )
    };
    let (mut syncs, harness) = after_a_first_sync(
        "tree-named",
        vec![
            cross_references(&[20, 21], None, RATE_LIMIT),
            fetched_nodes(
                &[named(20, "gh-5: Fix it"), named(21, "gh-7: Fix it")],
                RATE_LIMIT,
            ),
            issues(&[5], RATE_LIMIT),
        ],
    );
    harness
        .db
        .store
        .save_fetched_issues(&cpython(), facts_of_issue(7), Vec::new())
        .unwrap();
    syncs.open_issue(&cpython(), 7);

    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(
        harness.operations(),
        [
            "FetchCrossReferences",
            "FetchTreePullRequests",
            "FetchIssues"
        ]
    );
    let held = harness.db.store.issues(&cpython()).unwrap();
    let mut numbers: Vec<u32> = held.iter().map(|issue| issue.number).collect();
    numbers.sort_unstable();
    assert_eq!(numbers, [5, 7]);
    harness.finish();
}

#[test]
fn a_tree_whose_prs_name_issues_tsugiki_has_asks_for_no_more() {
    let (mut syncs, harness) = after_a_first_sync(
        "tree-named-held",
        vec![
            cross_references(&[20], None, RATE_LIMIT),
            fetched_nodes(
                &[pr_node(20, &json!({ "title": "gh-7: Fix it" }))],
                RATE_LIMIT,
            ),
        ],
    );
    harness
        .db
        .store
        .save_fetched_issues(&cpython(), facts_of_issue(7), Vec::new())
        .unwrap();
    syncs.open_issue(&cpython(), 7);

    drop(run_to_the_end(&mut syncs, &harness));

    assert_eq!(
        harness.operations(),
        ["FetchCrossReferences", "FetchTreePullRequests"]
    );
    harness.finish();
}

#[test]
fn a_tree_that_keeps_failing_gives_way_to_the_sync_behind_it() {
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    syncs.open_issue(&cpython(), 7);

    // A tree's own trouble ends its read at once, so only a failure of all of GitHub counts here.
    let signed_out = StepFailure {
        problem: Error::new(ErrorKind::Unauthorized, "Bad credentials."),
        turn: Turn::Tree,
    };
    for _ in 0..TRIES {
        fails_telling_nothing(&mut syncs, &signed_out, soon());
    }

    assert!(syncs.trees.is_empty());
    assert_eq!(syncs.queue.len(), 1);
    syncs.open_issue(&cpython(), 7);
    assert_eq!(syncs.trees.len(), 1);
}

#[test]
fn a_fill_that_fails_for_all_of_github_waits_and_tries_again() {
    let mut replies = searches_finding(&["a"]);
    replies.push(fetched(&[1], RATE_LIMIT));
    replies.extend([
        Err(Unreachable::Offline),
        Err(Unreachable::Offline),
        issues(&[7], RATE_LIMIT),
    ]);
    let harness = Harness::new("fill-offline", replies);
    let issue = IssueFacts {
        number: 7,
        title: "Issue 7".to_owned(),
        author: None,
        assignees: vec![],
        labels: vec![],
        created_at: None,
        updated_at: OffsetDateTime::UNIX_EPOCH,
        state: None,
    };
    harness
        .db
        .store
        .save_issues(&cpython(), vec![issue])
        .unwrap();
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    while !matches!(
        syncs.step(&harness.github, &harness.db.store).unwrap(),
        Some(Progress::Finished(_))
    ) {}
    // The fill's first step asks the store which Issues to fetch.
    assert_eq!(
        syncs.step(&harness.github, &harness.db.store).unwrap(),
        None
    );

    let failure = syncs.step(&harness.github, &harness.db.store).unwrap_err();
    fails_telling_nothing(&mut syncs, &failure, soon());
    let held = syncs.ready_at().unwrap();
    // A failure that counts towards giving up doesn't end a fill.
    let refused = StepFailure {
        problem: Error::new(ErrorKind::Unauthorized, "refused"),
        turn: Turn::Fill,
    };
    for _ in 0..TRIES {
        fails_telling_nothing(&mut syncs, &refused, soon());
    }
    let retried = syncs.step(&harness.github, &harness.db.store).unwrap();

    assert_eq!(failure.problem.kind, ErrorKind::Offline);
    assert!(held > Instant::now(), "{held:?}");
    assert!(matches!(retried, Some(Progress::Changed(_))), "{retried:?}");
    assert_eq!(syncs.ready_at(), None);
    let stored = harness.db.store.issues(&cpython()).unwrap();
    assert_eq!(stored[0].state, Some(IssueState::Open));
    harness.finish();
}

#[test]
fn the_syncs_know_each_repository_opened_since_launch_in_any_case() {
    let mut syncs = Syncs::default();
    syncs.list(plain(cpython()));
    let not_yet = syncs.was_opened(&cpython());

    syncs.add_listed(plain(cpython()));
    syncs.add_listed(plain(peps()));

    assert!(!not_yet, "listed, but not opened");
    let upper = RepositoryName::parse("Python/CPython").unwrap();
    assert!(syncs.was_opened(&upper));
    assert!(syncs.was_opened(&peps()));
    assert!(!syncs.was_opened(&devguide()));
}

#[test]
fn a_sync_of_a_repository_the_settings_no_longer_list_goes_on_under_the_defaults() {
    let harness = Harness::new("settings-unlisted", vec![]);
    let mut syncs = Syncs::default();
    syncs.add(cpython());

    let failure = syncs.step(&harness.github, &harness.db.store).unwrap_err();

    // GitHub, which has no answer scripted, is asked, where a sync that lost its settings would stop.
    assert_eq!(failure.problem.kind, ErrorKind::Offline);
    assert_ne!(harness.operations().len(), 0);
    harness.finish();
}

#[test]
fn requests_are_in_flight_as_a_first_sync_until_it_finishes_and_as_a_refresh_after() {
    let mut replies = searches_finding(&[]);
    replies.push(refused());
    let mut harness = Harness::new("in-flight", replies);
    let (announce, heard) = in_flight_heard();
    harness.github.announce_in_flight(announce);
    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));

    drop(run_to_the_end(&mut syncs, &harness));
    let first: Vec<_> = heard.try_iter().collect();
    syncs.refresh_open(&harness.db.store);
    drop(syncs.step(&harness.github, &harness.db.store).unwrap_err());
    let refresh: Vec<_> = heard.try_iter().collect();

    // The sync asks the store which it is before its first request, which then goes as a first sync's.
    let sync = Asking::Sync {
        repository: cpython(),
    };
    assert_eq!(first.first(), Some(&Some(sync.clone())));
    assert!(
        first.iter().flatten().all(|asked| *asked == sync),
        "{first:?}"
    );
    let refreshing = Asking::Refresh {
        repository: cpython(),
    };
    assert_eq!(refresh.first(), Some(&Some(refreshing.clone())));
    assert!(
        refresh.iter().flatten().all(|asked| *asked == refreshing),
        "{refresh:?}"
    );
    assert_eq!(refresh.last(), Some(&None));
    harness.finish();
}

#[test]
fn an_opened_trees_requests_are_in_flight_as_its_repositorys_sync() {
    let (mut syncs, mut harness) = after_a_first_sync(
        "tree-in-flight",
        vec![cross_references(&[], None, RATE_LIMIT)],
    );
    let (announce, heard) = in_flight_heard();
    harness.github.announce_in_flight(announce);
    syncs.open_issue(&cpython(), 7);

    drop(syncs.step(&harness.github, &harness.db.store).unwrap());

    let sync = Asking::Sync {
        repository: cpython(),
    };
    assert_eq!(heard.try_iter().collect::<Vec<_>>(), [Some(sync), None]);
    harness.finish();
}

#[test]
fn open_refresh_reports_queued_behind_a_tree_held_after_failure_and_paused_at_rate_limit() {
    let (mut syncs, harness) = after_a_first_sync(
        "open-refresh-states",
        vec![cross_references(&[], None, RATE_LIMIT), refused()],
    );

    assert_eq!(syncs.open_repository(), Some(&cpython()));
    assert_eq!(syncs.open_refresh(), None);
    assert!(!syncs.will_step_open_refresh());
    assert!(!syncs.is_paused());

    // A refresh queued behind an opened Issue's tree waits to run.
    syncs.open_issue(&cpython(), 7);
    syncs.refresh_open(&harness.db.store);
    assert_eq!(syncs.open_refresh(), Some(OpenRefresh::Queued));
    assert!(!syncs.will_step_open_refresh());

    // Once the tree finishes, the open Repository's refresh is next to step.
    while !syncs.trees.is_empty() {
        drop(syncs.step(&harness.github, &harness.db.store).unwrap());
    }
    assert_eq!(syncs.open_refresh(), Some(OpenRefresh::Queued));
    assert!(syncs.will_step_open_refresh());

    // A transient error holds the refresh back until its retry, so it reads as queued.
    let failure = syncs.step(&harness.github, &harness.db.store).unwrap_err();
    drop(syncs.after_failure(&failure, Instant::now() + Duration::from_secs(60)));
    assert_eq!(syncs.open_refresh(), Some(OpenRefresh::Queued));

    // A rate-limit hold pauses the queue.
    let reset = (OffsetDateTime::now_utc() + time::Duration::minutes(5)).unix_timestamp();
    let limited = Error::new(
        ErrorKind::RateLimited {
            resets_at: Some(u32::try_from(reset).unwrap()),
        },
        "Rate limit",
    );
    syncs.after_fetch_failure(&limited, Instant::now() + Duration::from_secs(60));
    assert!(syncs.is_paused());
    harness.finish();
}

#[test]
fn open_refresh_reports_running_while_a_multi_step_refresh_is_under_way() {
    let (mut syncs, harness) = after_a_first_sync(
        "open-refresh-running",
        vec![answer(
            serde_json::json!({
                "repository": {
                    "openIssues": { "totalCount": 1 },
                    "openPrs": { "totalCount": 0 },
                    "issues": {
                        "pageInfo": { "hasNextPage": true, "endCursor": "c1" },
                        "nodes": []
                    },
                    "pullRequests": {
                        "pageInfo": { "hasNextPage": false, "endCursor": null },
                        "nodes": []
                    }
                }
            }),
            RATE_LIMIT,
        )],
    );

    syncs.refresh_open(&harness.db.store);
    assert_eq!(syncs.open_refresh(), Some(OpenRefresh::Queued));
    assert!(syncs.will_step_open_refresh());
    drop(syncs.step(&harness.github, &harness.db.store).unwrap());
    let Some(OpenRefresh::Running(started)) = syncs.open_refresh() else {
        panic!("expected open refresh to be running after first step");
    };
    assert_eq!(started.prior, Duration::ZERO);

    // An opened Issue's tree or a saved Filter's search steps ahead of the queue, so an already-started
    // refresh waits behind it as queued.
    syncs.open_issue(&cpython(), 7);
    assert_eq!(syncs.open_refresh(), Some(OpenRefresh::Queued));
    syncs.trees.clear();
    assert_eq!(syncs.open_refresh(), Some(OpenRefresh::Running(started)));

    syncs.search_filter(
        &cpython(),
        FilterQuery::try_from("label:bug".to_owned()).unwrap(),
    );
    assert_eq!(syncs.open_refresh(), Some(OpenRefresh::Queued));
    syncs.searches.clear();
    assert_eq!(syncs.open_refresh(), Some(OpenRefresh::Running(started)));
    harness.finish();
}

#[test]
fn displayed_prs_prioritizes_open_issues_and_active_list_without_dropping_tail() {
    use crate::testing::gcmon;

    let mut syncs = Syncs::default();
    syncs.add_listed(plain(cpython()));
    // Another Repository's displayed PRs are ignored while cpython is open.
    syncs.set_displayed_workbench(&gcmon(), vec![999]);
    syncs.set_displayed_inbox(&gcmon(), InboxDisplay::Replace, vec![998]);
    syncs.set_displayed_issue(&gcmon(), 7, vec![997]);
    assert_eq!(syncs.displayed.numbers().len(), 0);

    syncs.set_displayed_workbench(&cpython(), vec![1, 2, 2]);
    assert_eq!(syncs.displayed.numbers(), vec![1, 2]);

    // Switching to Inbox replaces the active list, and appending extends it.
    syncs.set_displayed_inbox(&cpython(), InboxDisplay::Replace, vec![10, 11]);
    syncs.set_displayed_inbox(&cpython(), InboxDisplay::Append, vec![11, 12]);
    assert_eq!(syncs.displayed.numbers(), vec![10, 11, 12]);

    // Open Issue rows take priority over the list, and closing the Issue removes them.
    syncs.set_displayed_issue(&cpython(), 7, vec![30, 31]);
    assert_eq!(syncs.displayed.numbers(), vec![30, 31, 10, 11, 12]);
    syncs.closed_issue(&gcmon(), 7);
    assert_eq!(syncs.displayed.numbers()[0], 30);
    syncs.closed_issue(&cpython(), 7);
    assert_eq!(syncs.displayed.numbers(), vec![10, 11, 12]);

    // Returning from Inbox to the Workbench replaces Inbox and keeps all deduplicated entries
    // so refresh can drop already-tracked PRs before applying its probe cap.
    let many: Vec<u32> = (100..200).collect();
    syncs.set_displayed_workbench(&cpython(), many.clone());
    assert_eq!(syncs.displayed.numbers(), many);

    // Clearing displayed PRs drops all surfaces.
    syncs.clear_displayed();
    assert_eq!(syncs.displayed.numbers().len(), 0);
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn begin_step_and_pause_all_track_active_refresh_elapsed_and_ignore_queued_work() {
    let (mut syncs, harness) = after_a_first_sync(
        "open-refresh-elapsed",
        vec![
            cross_references(&[], None, RATE_LIMIT),
            answer(
                serde_json::json!({
                    "repository": {
                        "openIssues": { "totalCount": 1 },
                        "openPrs": { "totalCount": 0 },
                        "issues": {
                            "pageInfo": { "hasNextPage": true, "endCursor": "c1" },
                            "nodes": []
                        },
                        "pullRequests": {
                            "pageInfo": { "hasNextPage": false, "endCursor": null },
                            "nodes": []
                        }
                    }
                }),
                RATE_LIMIT,
            ),
        ],
    );
    let t0 = Instant::now();

    // An empty queue has no sync to start.
    Syncs::default().begin_step(t0);

    // Refresh queued behind an opened Issue's tree stays without an elapsed timer.
    syncs.open_issue(&cpython(), 7);
    syncs.refresh_open(&harness.db.store);
    syncs.begin_step(t0);
    assert_eq!(syncs.open_elapsed(), None);
    assert_eq!(syncs.open_refresh(), Some(OpenRefresh::Queued));

    while !syncs.trees.is_empty() {
        drop(syncs.step(&harness.github, &harness.db.store).unwrap());
    }
    assert_eq!(syncs.open_elapsed(), None);

    // Starting the refresh step starts its active timer from t0.
    syncs.begin_step(t0);
    assert_eq!(
        syncs.open_elapsed(),
        Some(crate::status::ActiveElapsed {
            prior: Duration::ZERO,
            since: t0,
        })
    );
    drop(syncs.step(&harness.github, &harness.db.store).unwrap());
    assert_eq!(
        syncs.open_refresh(),
        Some(OpenRefresh::Running(crate::status::ActiveElapsed {
            prior: Duration::ZERO,
            since: t0,
        }))
    );

    // Pausing freezes accumulated elapsed time and clears the active timer until resumed.
    syncs.pause_all(t0 + Duration::from_secs(5));
    assert_eq!(syncs.open_elapsed(), None);
    assert_eq!(syncs.open_refresh(), Some(OpenRefresh::Queued));

    // Resuming past a queue-wide hold clears the expired hold and restores the running timer.
    syncs.wait_until(t0 + Duration::from_secs(60));
    let resumed = t0 + Duration::from_secs(65);
    syncs.begin_step(resumed);
    assert_eq!(
        syncs.open_elapsed(),
        Some(crate::status::ActiveElapsed {
            prior: Duration::from_secs(5),
            since: resumed,
        })
    );
    assert_eq!(
        syncs.open_refresh(),
        Some(OpenRefresh::Running(crate::status::ActiveElapsed {
            prior: Duration::from_secs(5),
            since: resumed,
        }))
    );
    harness.finish();
}

/// Lines the capture logger collected, serialized with the other tests that read the log.
static CAPTURED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
static CAPTURE_ORDER: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct CaptureLogger;

impl log::Log for CaptureLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Info
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata())
            && let Ok(mut lines) = CAPTURED.lock()
        {
            lines.push(record.args().to_string());
        }
    }

    fn flush(&self) {}
}

/// Runs `run` while recording the log's lines, and answers with what `run` returned and those lines.
fn capturing<T>(run: impl FnOnce() -> T) -> (T, Vec<String>) {
    static INSTALL: std::sync::Once = std::sync::Once::new();
    INSTALL.call_once(|| {
        let _installed = log::set_logger(&CaptureLogger);
        log::set_max_level(log::LevelFilter::Info);
    });
    let _order = CAPTURE_ORDER.lock().unwrap();
    CAPTURED.lock().unwrap().clear();
    let result = run();
    let lines = CAPTURED.lock().unwrap().clone();
    (result, lines)
}

/// The refresh summaries the capture logger holds.
fn refresh_summaries(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .filter(|line| line.starts_with("refresh python/cpython "))
        .cloned()
        .collect()
}

/// A clock that advances by the step's tick once each phase completes, leaving pauses to the test.
struct TestClock {
    now: Instant,
    calls: u32,
    tick: Duration,
}

impl TestClock {
    fn new() -> Self {
        Self {
            now: Instant::now(),
            calls: 0,
            tick: Duration::ZERO,
        }
    }

    fn read(&mut self) -> Instant {
        self.calls += 1;
        if self.calls >= 4 {
            self.now += self.tick;
        }
        self.now
    }

    fn begin(&mut self, tick: Duration) {
        self.calls = 0;
        self.tick = tick;
    }

    fn step(
        &mut self,
        syncs: &mut Syncs,
        github: &crate::github::GitHub,
        store: &Store,
    ) -> Result<Option<Progress>, StepFailure> {
        let mut read_now = || self.read();
        syncs.step_with_clock(github, store, &mut read_now)
    }
}

/// A poll of a large Repository that says nothing changed.
fn quiet_refresh_poll() -> Result<Reply, Unreachable> {
    let page = || json!({ "pageInfo": { "hasNextPage": false, "endCursor": null }, "nodes": [] });
    answer(
        json!({ "repository": {
            "openIssues": { "totalCount": 10 },
            "openPrs": { "totalCount": 0 },
            "issues": page(),
            "pullRequests": page(),
        } }),
        RATE_LIMIT,
    )
}

/// A harness whose Repository finished a sync, so the next sync is a refresh with these replies.
fn refreshable(name: &str, replies: Vec<Result<Reply, Unreachable>>) -> Harness {
    let harness = Harness::new(name, replies);
    harness
        .db
        .store
        .save_sync_state(
            &cpython(),
            crate::store::SyncState {
                started_at: crate::testing::moment("2026-11-04T10:00:00Z"),
                finished_at: crate::testing::moment("2026-11-04T10:00:00Z"),
                check: crate::store::ChangeCheck::Skipped,
                refresh_under_way: false,
            },
        )
        .unwrap();
    harness
}

/// Runs `syncs` to the end, ticking each step by `tick(step)`.
fn run_clocked(
    syncs: &mut Syncs,
    harness: &Harness,
    clock: &mut TestClock,
    mut tick: impl FnMut(usize) -> Duration,
) -> Vec<Progress> {
    let mut progress = Vec::new();
    let mut step = 0;
    while syncs.ready_at().is_some() {
        clock.begin(tick(step));
        if let Some(reported) = clock
            .step(syncs, &harness.github, &harness.db.store)
            .unwrap()
        {
            progress.push(reported);
        }
        step += 1;
    }
    progress
}

/// A summary line's `key=value` part.
fn summary_part<'a>(line: &'a str, key: &str) -> &'a str {
    line.split(' ')
        .find(|part| part.starts_with(&format!("{key}=")))
        .unwrap_or_else(|| panic!("{key} missing from {line}"))
}

#[test]
fn a_refresh_at_30_seconds_writes_one_summary_and_a_shorter_one_writes_none() {
    let (_slow, slow_lines) = capturing(|| {
        let harness = refreshable("slow-refresh-threshold", vec![quiet_refresh_poll()]);
        let mut syncs = Syncs::default();
        syncs.add_listed(plain(cpython()));
        let mut clock = TestClock::new();
        drop(run_clocked(&mut syncs, &harness, &mut clock, |_| {
            Duration::from_secs(2)
        }));
        harness.finish();
    });

    let slow = refresh_summaries(&slow_lines);
    assert_eq!(slow.len(), 1, "{slow_lines:?}");
    assert!(
        slow[0].starts_with("refresh python/cpython active=30.0s rebuild_filters=0 "),
        "{}",
        slow[0]
    );
    assert_eq!(summary_part(&slow[0], "poll"), "poll=6.0s/1req");

    let (_fast, fast_lines) = capturing(|| {
        let harness = refreshable("quick-refresh-threshold", vec![quiet_refresh_poll()]);
        let mut syncs = Syncs::default();
        syncs.add_listed(plain(cpython()));
        let mut clock = TestClock::new();
        drop(run_clocked(&mut syncs, &harness, &mut clock, |_| {
            Duration::from_secs(1)
        }));
        harness.finish();
    });

    assert!(refresh_summaries(&fast_lines).is_empty(), "{fast_lines:?}");
}

#[test]
fn a_long_pause_does_not_make_a_short_refresh_qualify_and_a_first_sync_never_logs() {
    let (_paused, paused_lines) = capturing(|| {
        let harness = refreshable("paused-refresh-threshold", vec![quiet_refresh_poll()]);
        let mut syncs = Syncs::default();
        syncs.add_listed(plain(cpython()));
        let mut clock = TestClock::new();
        let mut steps = 0;
        while syncs.ready_at().is_some() {
            if steps == 3 {
                syncs.pause_all(clock.now);
                clock.now += Duration::from_secs(300);
            }
            clock.begin(Duration::from_secs(1));
            drop(
                clock
                    .step(&mut syncs, &harness.github, &harness.db.store)
                    .unwrap(),
            );
            steps += 1;
        }
        harness.finish();
    });

    assert!(
        refresh_summaries(&paused_lines).is_empty(),
        "{paused_lines:?}"
    );

    let (wall, first_lines) = capturing(|| {
        let harness = Harness::new("slow-first-sync-threshold", searches_finding(&[]));
        let mut syncs = Syncs::default();
        syncs.add_listed(plain(cpython()));
        let mut clock = TestClock::new();
        let start = clock.now;
        drop(run_clocked(&mut syncs, &harness, &mut clock, |_| {
            Duration::from_secs(10)
        }));
        let wall = clock.now.saturating_duration_since(start);
        harness.finish();
        wall
    });

    assert!(wall >= Duration::from_secs(30), "{wall:?}");
    assert!(
        refresh_summaries(&first_lines).is_empty(),
        "{first_lines:?}"
    );
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_slow_refresh_counts_both_filter_searches_once_each_and_keeps_same_turn_phases_apart() {
    use crate::facts::filters::FilterResults;
    use crate::github::testing::{pr_content, pull_request_answer};
    use crate::store::testing::store_before_filter_rebuild;

    let query_a: FilterQuery = "a".to_owned().try_into().unwrap();
    let query_b: FilterQuery = "b".to_owned().try_into().unwrap();
    let db = store_before_filter_rebuild("slow-filter-summary", |store| {
        store
            .save_filter_results(
                &cpython(),
                &query_a,
                FilterResults {
                    numbers: BTreeSet::from([2]),
                    problem: None,
                },
            )
            .unwrap();
    });
    let mut pr = crate::testing::pr_facts(2);
    pr.author = Some(crate::testing::me());
    pr.updated_at = crate::testing::moment("2026-11-01T10:00:00Z");
    db.store.save_pull_requests(&cpython(), vec![pr]).unwrap();
    let probe = json!({
        "number": 2,
        "reviewRequests": { "nodes": [] },
        "timelineItems": { "nodes": [] },
        "latestReviews": { "nodes": [] },
        "lastCommit": { "nodes": [
            { "commit": { "statusCheckRollup": { "state": "SUCCESS" } } }
        ] },
    });
    let replies = vec![
        quiet_refresh_poll(),
        answer(json!({ "repository": { "p2": probe } }), RATE_LIMIT),
        filter_page(0, &[], None, RATE_LIMIT),
        filter_page(0, &[], None, RATE_LIMIT),
        pull_request_answer(pr_content(&json!({})), RATE_LIMIT),
    ];
    let harness = Harness::over_db(db, replies);
    harness
        .db
        .store
        .save_sync_state(
            &cpython(),
            crate::store::SyncState {
                started_at: crate::testing::moment("2026-11-04T10:00:00Z"),
                finished_at: crate::testing::moment("2026-11-04T10:00:00Z"),
                check: crate::store::ChangeCheck::Skipped,
                refresh_under_way: false,
            },
        )
        .unwrap();
    harness
        .db
        .store
        .remember_login(&crate::testing::me())
        .unwrap();
    harness
        .db
        .store
        .owe_read_ahead(&cpython(), vec![2])
        .unwrap();
    let settings = RepositorySettings {
        filters: vec![
            Filter {
                name: "A".to_owned().try_into().unwrap(),
                query: query_a,
                on_workbench: OnWorkbench::On,
            },
            Filter {
                name: "B".to_owned().try_into().unwrap(),
                query: query_b,
                on_workbench: OnWorkbench::On,
            },
        ],
        ..plain(cpython())
    };

    let (_reported, lines) = capturing(|| {
        let mut syncs = Syncs::default();
        syncs.add_listed(settings);
        let mut clock = TestClock::new();
        drop(run_clocked(&mut syncs, &harness, &mut clock, |_| {
            Duration::from_secs(2)
        }));
        harness.finish();
    });

    let summaries = refresh_summaries(&lines);
    assert_eq!(summaries.len(), 1, "{lines:?}");
    let line = &summaries[0];
    assert!(line.contains("rebuild_filters=1"), "{line}");
    assert_eq!(summary_part(line, "filters"), "filters=6.0s/2req");
    assert_eq!(
        summary_part(line, "lacking_issues"),
        "lacking_issues=2.0s/0req"
    );
    assert_eq!(summary_part(line, "read_ahead"), "read_ahead=4.0s/1req");
}

#[test]
fn a_failed_finish_retried_logs_one_summary() {
    let (_reported, lines) = capturing(|| {
        let harness = refreshable("failed-finish-retried", vec![quiet_refresh_poll()]);
        let mut syncs = Syncs::default();
        syncs.add_listed(plain(cpython()));
        let mut clock = TestClock::new();
        let mut failed = false;
        while syncs.ready_at().is_some() {
            let final_step = syncs.queue.front().is_some_and(|queued| {
                matches!(
                    queued.sync.phase,
                    crate::sync::Phase::Resumable(crate::sync::Resumable::FetchingOrigins {
                        why: crate::github::pull_requests::PrFetch::Tree,
                        ..
                    })
                )
            });
            clock.begin(Duration::from_secs(3));
            if final_step && !failed {
                let (flaky, _calls) = harness.db.store.failing_at_call(Some(2));
                let failure = clock.step(&mut syncs, &harness.github, &flaky).unwrap_err();
                flaky.close();
                assert_eq!(failure.problem.kind, ErrorKind::Internal);
                failed = true;
            } else {
                drop(
                    clock
                        .step(&mut syncs, &harness.github, &harness.db.store)
                        .unwrap(),
                );
            }
        }
        assert!(failed, "the finish was tried once and failed");
        harness.finish();
    });

    let summaries = refresh_summaries(&lines);
    assert_eq!(summaries.len(), 1, "{lines:?}");
    assert!(
        summaries[0].starts_with("refresh python/cpython active="),
        "{}",
        summaries[0]
    );
}

#[test]
fn a_send_that_fails_and_its_retry_are_both_counted() {
    let (_reported, lines) = capturing(|| {
        let harness = refreshable(
            "failed-send-retried",
            vec![Err(Unreachable::Offline), quiet_refresh_poll()],
        );
        let mut syncs = Syncs::default();
        syncs.add_listed(plain(cpython()));
        let mut clock = TestClock::new();
        drop(run_clocked(&mut syncs, &harness, &mut clock, |_| {
            Duration::from_secs(2)
        }));
        harness.finish();
    });

    let summaries = refresh_summaries(&lines);
    assert_eq!(summaries.len(), 1, "{lines:?}");
    assert!(
        summaries[0].starts_with("refresh python/cpython active=30.0s "),
        "{}",
        summaries[0]
    );
    assert_eq!(summary_part(&summaries[0], "poll"), "poll=6.0s/2req");
}
