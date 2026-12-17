use crate::facts::checks::{Check, CheckOutcome, PrChecks};
use crate::facts::pull_requests::{CiState, PullRequestFacts};
use crate::store::testing::OpenStore;
use crate::testing::{cpython, hours_ago, moment, pr_facts, sha_of};
use crate::web::WebAddress;

fn checks(head: char, names: &[(&str, CheckOutcome)]) -> PrChecks {
    PrChecks {
        head: sha_of(head),
        headline: "Fix the crash".to_owned(),
        parents: 1,
        state: Some(CiState::Pending),
        checks: names
            .iter()
            .map(|(name, outcome)| Check {
                name: (*name).to_owned(),
                outcome: *outcome,
                details_url: WebAddress::parse("https://github.com/tsugiki/tsugiki/actions/runs/1")
                    .ok(),
                started_at: Some(moment("2026-11-04T10:00:00Z")),
                completed_at: Some(moment("2026-11-04T10:05:00Z")),
            })
            .collect(),
    }
}

fn pr(number: u32, head: char) -> PullRequestFacts {
    PullRequestFacts {
        head: Some(sha_of(head)),
        ..pr_facts(number)
    }
}

fn save(store: &OpenStore, number: u32, head: char) -> PrChecks {
    let kept = checks(head, &[("Tests", CheckOutcome::Running)]);
    store
        .store
        .save_pull_request_checks(&cpython(), number, kept.clone())
        .unwrap();
    kept
}

fn kept(store: &OpenStore, number: u32) -> Option<PrChecks> {
    store
        .reader
        .pull_request_checks(&cpython(), number)
        .unwrap()
}

#[test]
fn saved_checks_read_back_as_written() {
    let db = OpenStore::new("checks-round-trip");
    db.store
        .save_pull_requests(&cpython(), vec![pr(1, 'a')])
        .unwrap();
    let saved = save(&db, 1, 'a');
    assert_eq!(kept(&db, 1), Some(saved));
}

#[test]
fn a_new_read_replaces_the_checks_of_the_old_one() {
    let db = OpenStore::new("checks-replace");
    db.store
        .save_pull_requests(&cpython(), vec![pr(1, 'a')])
        .unwrap();
    let _ = save(&db, 1, 'a');
    let then = checks('a', &[("Tests", CheckOutcome::Passed)]);
    db.store
        .save_pull_request_checks(&cpython(), 1, then.clone())
        .unwrap();
    assert_eq!(kept(&db, 1), Some(then));
}

#[test]
fn a_head_move_forgets_the_checks_of_the_old_head() {
    let db = OpenStore::new("checks-head-move");
    db.store
        .save_pull_requests(&cpython(), vec![pr(1, 'a')])
        .unwrap();
    let _ = save(&db, 1, 'a');
    db.store
        .save_pull_requests(
            &cpython(),
            vec![PullRequestFacts {
                updated_at: hours_ago(0),
                ..pr(1, 'b')
            }],
        )
        .unwrap();
    assert_eq!(kept(&db, 1), None);
}

#[test]
fn checks_for_another_head_than_the_facts_keep_are_not_saved() {
    let db = OpenStore::new("checks-other-head");
    db.store
        .save_pull_requests(&cpython(), vec![pr(1, 'b')])
        .unwrap();
    let _ = save(&db, 1, 'a');
    assert_eq!(kept(&db, 1), None);
}

#[test]
fn forgetting_checks_removes_them() {
    let db = OpenStore::new("checks-forget");
    db.store
        .save_pull_requests(&cpython(), vec![pr(1, 'a')])
        .unwrap();
    let _ = save(&db, 1, 'a');
    db.store.forget_pull_request_checks(&cpython(), 1).unwrap();
    assert_eq!(kept(&db, 1), None);
}
