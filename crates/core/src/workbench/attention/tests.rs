//! Each rule of Needs attention as a scenario in the glossary's words, read the way the window reads it.

mod archive;
mod mute;
mod mute_author;

use std::collections::BTreeMap;

use time::{Duration, OffsetDateTime};

use super::Attention;
use crate::facts::CommitSha;
use crate::facts::activity::{Activity, ActivityKind, ItemKey, PutAway};
use crate::facts::filters::FilterResults;
use crate::facts::issues::{IssueFacts, IssueState};
use crate::facts::patch_ids::{
    CantCheck, CommitPatches, FilePatch, PatchId, PatchesOf, UncheckedCommit,
};
use crate::facts::pull_request_content::{PullRequestContent, Review};
use crate::facts::pull_requests::{CiState, LatestReview, PrState, PullRequestFacts, ReviewState};
use crate::fetching::Marked;
use crate::filters::FilterQuery;
use crate::login::Login;
use crate::patch_ids::ChangedFile;
use crate::repository_settings::RepositorySettings;
use crate::session::{keep_checks, keep_mark};
use crate::settings::ListOrder;
use crate::store::Flagging;
use crate::store::testing::{World, seeing};
use crate::testing::{
    cpython, cpython_settings, empty_conversation, hours_ago, issue_facts, me, pr_facts, sha_of,
};
use crate::work::{SeenMark, Why, YourReview};
use crate::workbench::issue_view::IssueView;
use crate::workbench::{
    ListedItem, Seen, SeenState, TreeEntry, Workbench, WorkbenchItem, WorkbenchView,
};

fn colleague() -> Login {
    Login::new("some-author")
}

fn reviewer() -> Login {
    Login::new("some-reviewer")
}

/// A colleague's open PR that fixes no Issue, and has nothing to do with the user.
fn pull_request(number: u32) -> PullRequestFacts {
    PullRequestFacts {
        title: format!("Fix it {number}"),
        author: Some(colleague()),
        updated_at: hours_ago(100),
        ..pr_facts(number)
    }
}

fn own(number: u32) -> PullRequestFacts {
    PullRequestFacts {
        author: Some(me()),
        ..pull_request(number)
    }
}

fn reviewed_by_me(number: u32) -> PullRequestFacts {
    PullRequestFacts {
        latest_reviews: vec![LatestReview {
            author: me(),
            state: ReviewState::Commented,
        }],
        ..pull_request(number)
    }
}

/// Own PR `number`, its CI still running.
fn own_ci_pending(number: u32) -> PullRequestFacts {
    PullRequestFacts {
        ci: Some(CiState::Pending),
        ..own(number)
    }
}

fn requested(number: u32) -> PullRequestFacts {
    PullRequestFacts {
        review_requests: vec![me()],
        ..pull_request(number)
    }
}

/// A PR that fixes Issue `issue`, which the title says.
fn fixing(number: u32, issue: u32) -> PullRequestFacts {
    fixing_too(pull_request(number), issue)
}

/// `pull_request`, with a title that says it fixes Issue `issue`.
fn fixing_too(pull_request: PullRequestFacts, issue: u32) -> PullRequestFacts {
    PullRequestFacts {
        title: format!("gh-{issue}: Fix it"),
        ..pull_request
    }
}

fn issue(number: u32) -> IssueFacts {
    IssueFacts {
        author: Some(Login::new("issue-author")),
        updated_at: hours_ago(100),
        ..issue_facts(number)
    }
}

fn comment(who: &Login, at: OffsetDateTime) -> Activity {
    Activity {
        kind: ActivityKind::Comment,
        who: who.clone(),
        at,
    }
}

/// What the scenarios of Needs attention add to the shared world, and read from it the way the window does.
impl World {
    fn has_issues(&self, issues: Vec<IssueFacts>) {
        self.db.store.save_issues(&cpython(), issues).unwrap();
    }

    /// A sync that finds `pull_request`'s CI failed.
    fn ci_fails(&self, pull_request: PullRequestFacts) {
        self.has(vec![PullRequestFacts {
            ci: Some(CiState::Failure),
            ..pull_request
        }]);
    }

    fn marked_unseen(&self, number: u32, at: OffsetDateTime) {
        let flagging = Flagging::on(number);
        self.db.store.mark_unseen(&cpython(), flagging, at).unwrap();
    }

    /// The mark that Mark Seen on item `number`'s line of the Workbench sends, as the window drew it.
    fn seen(&self, number: u32) -> Seen {
        seen_of(&listed_at(&self.workbench(), number).item).unwrap()
    }

    /// The key of item `number`'s line of `view`, and the mark Mark Seen on it sends, as the window drew it.
    fn drawn_in(&self, view: &WorkbenchView, number: u32) -> (ItemKey, SeenMark) {
        let listed = self.listed_in(view, number);
        (listed.key, seen_of(&listed.item).unwrap().mark)
    }

    /// The Filter that searches `query` found `numbers`.
    fn found(&self, query: &FilterQuery, numbers: &[u32]) {
        let results = FilterResults {
            numbers: numbers.iter().copied().collect(),
            problem: None,
        };
        (self.db.store)
            .save_filter_results(&cpython(), query, results)
            .unwrap();
    }

    /// Item `number` as `view` lists it.
    fn listed_in(&self, view: &WorkbenchView, number: u32) -> ListedItem {
        listed_at(&self.view(view), number)
    }

    /// The Sidebar's count beside the Filter that searches `query`.
    fn count_of(&self, query: &FilterQuery) -> u32 {
        let lines = self.workbench().filters;
        let line = lines.iter().find(|line| line.query == *query).unwrap();
        line.count
    }

    /// Mark Seen with what the window drew in `seen`, as the session keeps it.
    fn mark_seen(&self, seen: Seen) {
        self.marks(Marked::Seen {
            repository: cpython(),
            mark: seen.mark,
        });
    }

    /// The session keeps `marked`.
    fn marks(&self, marked: Marked) {
        let (saved, _) = keep_mark(&self.db.store, &cpython_settings(), marked);
        drop(saved.unwrap());
    }

    fn view(&self, view: &WorkbenchView) -> Workbench {
        let settings = cpython_settings();
        Workbench::read(&self.db.reader, &settings, view, ListOrder::Attention).unwrap()
    }

    fn workbench(&self) -> Workbench {
        self.view(&WorkbenchView::Whole)
    }

    /// The reasons item `number`, wherever the Workbench lists it, Needs attention. None, if it doesn't.
    fn why(&self, number: u32) -> Vec<Why> {
        let workbench = self.workbench();
        let listed = listed_at(&workbench, number);
        listed
            .attention
            .map_or_else(Vec::new, |attention| attention.why)
    }

    /// True when `view` lists item `number`.
    fn lists(&self, view: &WorkbenchView, number: u32) -> bool {
        let items = self.view(view).items;
        items.iter().any(|listed| number_of(listed) == number)
    }

    fn on_workbench(&self, number: u32) -> bool {
        self.lists(&WorkbenchView::Whole, number)
    }

    /// The items `view` folds at its end behind "Show N muted" (#824), in its order.
    fn folded_in(&self, view: &WorkbenchView) -> Vec<u32> {
        numbers(&self.view(view).muted)
    }

    /// The reasons item `number` Needs attention, as `view` lists it.
    fn why_in(&self, view: &WorkbenchView, number: u32) -> Vec<Why> {
        let listed = listed_at(&self.view(view), number);
        listed
            .attention
            .map_or_else(Vec::new, |attention| attention.why)
    }

    fn since(&self, number: u32) -> OffsetDateTime {
        let workbench = self.workbench();
        let attention: Attention = listed_at(&workbench, number).attention.unwrap();
        attention.since
    }

    /// Own PR 1 with a colleague's comment, as [`World::has_a_flagged_comment_at`] makes it, two hours ago.
    /// Gives when the comment came.
    fn has_a_flagged_comment(&self) -> OffsetDateTime {
        let commented = hours_ago(2);
        self.has_a_flagged_comment_at(commented);
        commented
    }

    /// Own PR 1 with a colleague's comment at `commented`, which the user Marked unseen an hour ago.
    fn has_a_flagged_comment_at(&self, commented: OffsetDateTime) {
        self.has(vec![own(1)]);
        self.happened(1, vec![comment(&colleague(), commented)]);
        self.marked_unseen(1, hours_ago(1));
    }

    /// Fails unless the user saw PR 1 up to `at`, and nothing is Marked unseen.
    fn assert_seen_up_to(&self, at: OffsetDateTime) {
        let facts = self.db.reader.work_facts(&cpython()).unwrap().activity;
        assert_eq!(facts.marked_unseen, BTreeMap::new());
        assert_eq!(facts.last_seen.get(&1), Some(&at));
    }

    /// PR 1, which asks the user for a review from five hours ago, and the "Involved" Filter finds. Gives the
    /// PR, for `request_ends`.
    fn has_a_requested_pr_involved_finds(&self) -> PullRequestFacts {
        let pull_request = requested(1);
        self.has(vec![pull_request.clone()]);
        self.happened(1, vec![review_requested(hours_ago(5))]);
        self.found(&involved(), &[1]);
        pull_request
    }

    /// The Review request on `pull_request` ends, and fails unless Review requests drop it.
    fn request_ends(&self, pull_request: PullRequestFacts) {
        self.has(vec![PullRequestFacts {
            review_requests: vec![],
            updated_at: hours_ago(4),
            ..pull_request
        }]);
        assert!(!self.lists(&WorkbenchView::ReviewRequests, 1));
    }
}

/// The part in Mark Seen of `item`'s own line, which a placeholder lacks.
fn seen_of(item: &WorkbenchItem) -> Option<Seen> {
    match item {
        WorkbenchItem::Issue(issue) => Some(issue.seen.clone()),
        WorkbenchItem::StandalonePr(tree) => Some(tree.row.seen.clone()),
        WorkbenchItem::StandaloneBackport(backport) => Some(backport.row.seen.clone()),
        WorkbenchItem::Placeholder(_) => None,
    }
}

/// The starter Filters: "Mine", on the Workbench, and "Involved", off it.
fn mine() -> FilterQuery {
    cpython_settings().filters[0].query.clone()
}

fn involved() -> FilterQuery {
    cpython_settings().filters[1].query.clone()
}

fn filter(query: FilterQuery) -> WorkbenchView {
    WorkbenchView::Filter { query }
}

fn number_of(listed: &ListedItem) -> u32 {
    listed.item.updated_at_and_number().1
}

fn listed_at(workbench: &Workbench, number: u32) -> ListedItem {
    let mut found = workbench
        .items
        .iter()
        .filter(|listed| number_of(listed) == number);
    found.next().unwrap().clone()
}

fn numbers(list: &[ListedItem]) -> Vec<u32> {
    list.iter().map(number_of).collect()
}

#[test]
fn a_review_request_needs_attention_from_when_it_was_asked() {
    let world = World::new("attention-review-request");
    world.has(vec![requested(1)]);
    let asked = hours_ago(5);
    world.happened(
        1,
        vec![Activity {
            kind: ActivityKind::ReviewRequested,
            who: me(),
            at: asked,
        }],
    );

    assert_eq!(world.why(1), [Why::ReviewRequested]);
    assert_eq!(world.since(1), asked);
    world.finish();
}

#[test]
fn a_review_request_on_a_colleagues_draft_needs_attention() {
    let world = World::new("attention-draft-request");
    world.has(vec![PullRequestFacts {
        is_draft: true,
        ..requested(1)
    }]);

    assert_eq!(world.why(1), [Why::ReviewRequested]);
    world.finish();
}

fn review_requested(at: OffsetDateTime) -> Activity {
    Activity {
        kind: ActivityKind::ReviewRequested,
        who: me(),
        at,
    }
}

#[test]
fn mark_seen_takes_a_review_request_out_of_needs_attention_and_a_new_request_brings_it_back() {
    let world = World::new("attention-request-seen");
    world.has(vec![requested(1)]);
    world.happened(1, vec![review_requested(hours_ago(5))]);

    world.mark_seen(world.seen(1));
    // It was on the Workbench only because it Needed attention.
    assert!(!world.on_workbench(1));
    let requests = WorkbenchView::ReviewRequests;
    assert_eq!(world.why_in(&requests, 1), []);
    assert_eq!(world.view(&requests).review_requests, 1);

    let asked_again = hours_ago(1);
    world.happened(1, vec![review_requested(asked_again)]);
    assert_eq!(world.why(1), [Why::ReviewRequested]);
    assert_eq!(world.since(1), asked_again);
    world.finish();
}

#[test]
fn a_write_that_moves_only_last_seen_leaves_a_review_request_waiting() {
    let world = World::new("attention-request-write");
    world.has(vec![requested(1)]);
    world.happened(1, vec![review_requested(hours_ago(5))]);
    let mut facts = world.db.reader.work_facts(&cpython()).unwrap();
    // A write to GitHub moves Last seen alone (#395).
    facts.activity.last_seen.extend([(1, hours_ago(1))]);

    let workbench = Workbench::from_facts(facts, &cpython_settings(), &WorkbenchView::Whole);

    let attention = listed_at(&workbench, 1).attention.unwrap();
    assert_eq!(attention.why, [Why::ReviewRequested]);
    world.finish();
}

#[test]
fn a_review_request_with_no_event_left_on_the_timeline_counts_from_the_last_update() {
    let world = World::new("attention-request-no-event");
    let updated_at = hours_ago(9);
    world.has(vec![PullRequestFacts {
        updated_at,
        ..requested(1)
    }]);

    assert_eq!(world.since(1), updated_at);
    world.finish();
}

#[test]
fn mark_seen_acknowledges_a_review_request_with_no_event_whatever_updates_the_pr_later() {
    let world = World::new("attention-request-no-event-seen");
    let pull_request = PullRequestFacts {
        updated_at: hours_ago(9),
        ..requested(1)
    };
    world.has(vec![pull_request.clone()]);
    world.mark_seen(world.seen(1));

    // A colleague's label or comment moves the last update, and asks nothing new of the user.
    world.has(vec![PullRequestFacts {
        updated_at: hours_ago(1),
        ..pull_request
    }]);

    assert_eq!(world.why_in(&WorkbenchView::ReviewRequests, 1), []);
    world.finish();
}

#[test]
fn someone_elses_review_request_is_no_time_for_the_users() {
    let world = World::new("attention-request-other");
    let updated_at = hours_ago(9);
    world.has(vec![PullRequestFacts {
        updated_at,
        ..requested(1)
    }]);
    world.happened(
        1,
        vec![Activity {
            kind: ActivityKind::ReviewRequested,
            who: reviewer(),
            at: hours_ago(2),
        }],
    );

    assert_eq!(world.since(1), updated_at);
    world.finish();
}

#[test]
fn an_assignee_has_a_review_request_until_they_submit_a_review() {
    let world = World::new("attention-assignee");
    let assigned = PullRequestFacts {
        assignees: vec![me()],
        ..pull_request(1)
    };
    world.has(vec![assigned.clone()]);
    let at = hours_ago(6);
    let event = Activity {
        kind: ActivityKind::Assigned,
        who: me(),
        at,
    };
    world.happened(1, vec![event]);
    assert_eq!(world.why(1), [Why::ReviewRequested]);
    assert_eq!(world.since(1), at);

    world.has(vec![PullRequestFacts {
        latest_reviews: vec![LatestReview {
            author: me(),
            state: ReviewState::Approved,
        }],
        ..assigned
    }]);

    assert_eq!(world.why(1), []);
    world.finish();
}

#[test]
fn assigning_yourself_to_your_own_pr_asks_nothing_of_you() {
    let world = World::new("attention-self-assigned");
    world.has(vec![PullRequestFacts {
        assignees: vec![me()],
        ..own(1)
    }]);

    assert_eq!(world.why(1), []);
    assert_eq!(world.workbench().review_requests, 0);
    world.finish();
}

#[test]
fn mark_seen_takes_failed_ci_on_an_own_pr_out_of_needs_attention_and_keeps_the_row() {
    let world = World::new("attention-own-ci");
    world.has(vec![PullRequestFacts {
        ci: Some(CiState::Failure),
        ..own(1)
    }]);
    assert_eq!(world.why(1), [Why::CiFailed { checks: vec![] }]);

    world.mark_seen(world.seen(1));

    assert_eq!(world.why(1), []);
    world.finish();
}

#[test]
fn ci_that_fails_after_mark_seen_needs_attention() {
    let world = World::new("attention-own-ci-after");
    let pending = own_ci_pending(1);
    world.has(vec![pending.clone()]);
    world.mark_seen(world.seen(1));

    world.ci_fails(pending);

    assert_eq!(world.why(1), [Why::CiFailed { checks: vec![] }]);
    world.finish();
}

#[test]
fn ci_that_fails_again_after_a_push_needs_attention_though_no_pending_state_came_between() {
    let world = World::new("attention-own-ci-again");
    world.has(vec![PullRequestFacts {
        ci: Some(CiState::Failure),
        ..own(1)
    }]);
    let mut facts = world.db.reader.work_facts(&cpython()).unwrap();
    // The store keeps whole seconds, so the moments are set apart by hand.
    let activity = &mut facts.activity;
    activity.ci_finished.extend([(1, hours_ago(5))]);
    activity.acknowledged.extend([(1, hours_ago(4))]);
    let push = Activity {
        kind: ActivityKind::Commit,
        who: me(),
        at: hours_ago(1),
    };
    activity.events.extend([(1, vec![push])]);

    let workbench = Workbench::from_facts(facts, &cpython_settings(), &WorkbenchView::Whole);

    let attention = listed_at(&workbench, 1).attention.unwrap();
    assert_eq!(attention.why, [Why::CiFailed { checks: vec![] }]);
    world.finish();
}

#[test]
fn failed_ci_names_the_checks_once_tsugiki_has_asked() {
    let world = World::new("attention-own-ci-names");
    world.has(vec![PullRequestFacts {
        ci: Some(CiState::Failure),
        ..own(1)
    }]);
    let names = vec!["Tests / Ubuntu".to_owned()];
    world
        .db
        .store
        .save_failed_checks(&cpython(), vec![(1, names.clone())])
        .unwrap();

    assert_eq!(world.why(1), [Why::CiFailed { checks: names }]);
    world.finish();
}

#[test]
fn failed_ci_on_a_merged_own_pr_waits_on_nobody() {
    let world = World::new("attention-merged-ci");
    world.has(vec![
        own(2),
        PullRequestFacts {
            state: PrState::Merged,
            ci: Some(CiState::Failure),
            updated_at: hours_ago(100),
            ..own(1)
        },
    ]);

    let workbench = world.workbench();

    assert_eq!(numbers(&workbench.items), [2]);
    world.finish();
}

#[test]
fn failed_ci_on_a_colleagues_pr_doesnt_list_it() {
    let world = World::new("attention-colleague-ci");
    world.has(vec![PullRequestFacts {
        ci: Some(CiState::Failure),
        ..pull_request(1)
    }]);

    assert_eq!(world.workbench().items, []);
    world.finish();
}

#[test]
fn a_passing_run_on_an_own_pr_is_new_activity_until_it_is_marked_seen() {
    let world = World::new("attention-own-ci-pass");
    world.has(vec![PullRequestFacts {
        ci: Some(CiState::Success),
        ..own(1)
    }]);
    assert_eq!(world.why(1), [Why::CiPassed]);

    world.marked_seen(1, OffsetDateTime::now_utc() + Duration::hours(1));

    assert_eq!(world.why(1), []);
    world.finish();
}

#[test]
fn new_activity_on_a_pr_the_user_wrote_or_reviewed_needs_attention() {
    let world = World::new("attention-wrote-or-reviewed");
    world.has(vec![own(1), reviewed_by_me(2)]);
    let by_colleague = |kind| Activity {
        kind,
        who: colleague(),
        at: hours_ago(2),
    };
    world.happened(1, vec![by_colleague(ActivityKind::Commit)]);
    world.happened(2, vec![by_colleague(ActivityKind::ReadyForReview)]);

    assert_eq!(world.why(1), [Why::Commits { by: colleague() }]);
    assert_eq!(world.why(2), [Why::ReadyForReview { by: colleague() }]);
    world.finish();
}

#[test]
fn a_review_on_an_own_pr_says_what_the_reviewer_decided() {
    let world = World::new("attention-review-words");
    let review = |author: Login, state| LatestReview { author, state };
    let approver = Login::new("another-account");
    let commenter = Login::new("some-assignee");
    world.has(vec![PullRequestFacts {
        latest_reviews: vec![
            review(reviewer(), ReviewState::ChangesRequested),
            review(approver.clone(), ReviewState::Approved),
            review(commenter.clone(), ReviewState::Commented),
        ],
        ..own(1)
    }]);
    let submitted = |who: &Login, hours| Activity {
        kind: ActivityKind::Review,
        who: who.clone(),
        at: hours_ago(hours),
    };
    world.happened(
        1,
        vec![
            submitted(&reviewer(), 1),
            submitted(&approver, 2),
            submitted(&commenter, 3),
        ],
    );

    assert_eq!(
        world.why(1),
        [
            Why::ChangesRequested { by: reviewer() },
            Why::Approved { by: approver },
            Why::Reviewed { by: commenter },
        ]
    );
    world.finish();
}

#[test]
fn a_failed_bot_backport_needs_attention_on_a_merged_origin_pr() {
    let world = World::new("attention-backport-conflict");
    world.has(vec![PullRequestFacts {
        state: PrState::Merged,
        ..own(1)
    }]);
    world.happened(
        1,
        vec![Activity {
            kind: ActivityKind::BackportFailed {
                target: "3.14".to_owned(),
            },
            who: Login::new("miss-islington-app"),
            at: hours_ago(1),
        }],
    );

    assert_eq!(
        world.why(1),
        [Why::BackportFailed {
            target: "3.14".to_owned()
        }]
    );
    world.finish();
}

#[test]
fn an_unreviewed_colleagues_pr_is_not_listed_as_waiting() {
    let world = World::new("attention-unreviewed");
    world.has(vec![pull_request(1)]);
    world.happened(1, vec![comment(&reviewer(), hours_ago(1))]);

    assert_eq!(world.workbench().items, []);
    world.finish();
}

#[test]
fn a_colleagues_draft_with_new_activity_waits_for_a_review_request() {
    let world = World::new("attention-draft");
    world.has(vec![
        PullRequestFacts {
            is_draft: true,
            ..reviewed_by_me(1)
        },
        own(2),
    ]);
    world.happened(1, vec![comment(&reviewer(), hours_ago(1))]);

    assert_eq!(world.why(1), []);
    world.finish();
}

#[test]
fn someone_posting_on_a_pr_the_user_commented_on_needs_attention() {
    let world = World::new("attention-pr-conversation");
    world.has(vec![pull_request(1)]);
    world.happened(
        1,
        vec![
            comment(&me(), hours_ago(100)),
            comment(&colleague(), hours_ago(1)),
        ],
    );

    assert_eq!(world.why(1), [Why::Comment { by: colleague() }]);
    world.finish();
}

#[test]
fn a_mention_of_the_user_on_a_pr_needs_attention() {
    let world = World::new("attention-pr-mention");
    world.has(vec![pull_request(1)]);
    world.happened(
        1,
        vec![Activity {
            kind: ActivityKind::Mentioned,
            who: me(),
            at: hours_ago(1),
        }],
    );

    assert_eq!(world.why(1), [Why::Mentioned]);
    world.finish();
}

#[test]
fn someone_posting_on_an_issue_the_user_opened_is_assigned_or_commented_on_needs_attention() {
    let world = World::new("attention-issue-conversation");
    world.has_issues(vec![
        IssueFacts {
            author: Some(me()),
            ..issue(1)
        },
        IssueFacts {
            assignees: vec![me()],
            ..issue(2)
        },
        issue(3),
    ]);
    let post = comment(&colleague(), hours_ago(1));
    world.happened(1, vec![post.clone()]);
    world.happened(2, vec![post.clone()]);
    world.happened(3, vec![comment(&me(), hours_ago(100)), post]);

    for number in [1, 2, 3] {
        assert_eq!(
            world.why(number),
            [Why::Comment { by: colleague() }],
            "{number}"
        );
    }
    world.finish();
}

#[test]
fn an_issue_the_user_was_unassigned_from_is_no_longer_their_conversation() {
    let world = World::new("attention-issue-unassigned");
    world.has_issues(vec![issue(1), issue(2)]);
    world.found(&involved(), &[1, 2]);
    let assigned = Activity {
        kind: ActivityKind::Assigned,
        who: me(),
        at: hours_ago(5),
    };
    let post = comment(&colleague(), hours_ago(1));
    world.happened(1, vec![assigned, post.clone()]);
    world.happened(2, vec![post]);

    let view = filter(involved());
    assert_eq!(world.why_in(&view, 1), []);
    let state = |number| seen_of(&world.listed_in(&view, number).item).unwrap().state;
    assert_eq!(
        state(1),
        state(2),
        "the old assignment reads as no involvement"
    );
    world.finish();
}

#[test]
fn a_mention_in_a_new_post_on_an_issue_needs_attention() {
    let world = World::new("attention-issue-mention");
    world.has_issues(vec![issue(1)]);
    world.happened(
        1,
        vec![
            comment(&colleague(), hours_ago(1)),
            Activity {
                kind: ActivityKind::Mentioned,
                who: me(),
                at: hours_ago(1),
            },
        ],
    );

    let why = world.why(1);
    assert!(why.contains(&Why::Mentioned), "{why:?}");
    world.finish();
}

#[test]
fn a_mention_of_someone_else_leaves_an_issue_the_user_only_follows_alone() {
    let world = World::new("attention-issue-only-follows");
    world.has_issues(vec![issue(1)]);
    world.happened(
        1,
        vec![
            comment(&colleague(), hours_ago(1)),
            Activity {
                kind: ActivityKind::Mentioned,
                who: reviewer(),
                at: hours_ago(1),
            },
        ],
    );

    assert_eq!(world.workbench().items, []);
    world.finish();
}

#[test]
fn an_issue_needs_attention_when_a_pr_in_its_tree_does_and_says_why_with_the_newest_first() {
    let world = World::new("attention-tree");
    world.has_issues(vec![issue(5)]);
    world.has(vec![
        PullRequestFacts {
            review_requests: vec![me()],
            ..fixing(1, 5)
        },
        PullRequestFacts {
            author: Some(me()),
            ci: Some(CiState::Failure),
            ..fixing(2, 5)
        },
    ]);
    let asked = hours_ago(8);
    world.happened(
        1,
        vec![Activity {
            kind: ActivityKind::ReviewRequested,
            who: me(),
            at: asked,
        }],
    );

    let attention = listed_at(&world.workbench(), 5).attention.unwrap();

    assert_eq!(attention.since, asked);
    assert_eq!(
        attention.why,
        [Why::CiFailed { checks: vec![] }, Why::ReviewRequested]
    );
    world.finish();
}

#[test]
fn the_same_reason_on_two_prs_of_a_tree_is_said_once() {
    let world = World::new("attention-said-once");
    world.has_issues(vec![issue(5)]);
    let asked = |pr: PullRequestFacts| PullRequestFacts {
        review_requests: vec![me()],
        ..pr
    };
    world.has(vec![asked(fixing(1, 5)), asked(fixing(2, 5))]);

    assert_eq!(world.why(5), [Why::ReviewRequested]);
    world.finish();
}

#[test]
fn what_needs_attention_comes_first_newest_first_then_the_rest_in_one_list() {
    let world = World::new("attention-order");
    world.has_issues(vec![
        IssueFacts {
            updated_at: hours_ago(1),
            ..issue(10)
        },
        IssueFacts {
            updated_at: hours_ago(2),
            ..issue(11)
        },
    ]);
    let order_of = |at| PullRequestFacts {
        updated_at: at,
        ..requested(0)
    };
    world.has(vec![
        PullRequestFacts {
            number: 1,
            ..order_of(hours_ago(30))
        },
        PullRequestFacts {
            number: 2,
            ..order_of(hours_ago(20))
        },
        PullRequestFacts {
            updated_at: hours_ago(3),
            ..own(3)
        },
        PullRequestFacts {
            updated_at: hours_ago(4),
            ..own(4)
        },
        PullRequestFacts {
            updated_at: hours_ago(5),
            author: Some(me()),
            ..fixing(5, 10)
        },
        PullRequestFacts {
            updated_at: hours_ago(5),
            author: Some(me()),
            ..fixing(6, 11)
        },
    ]);

    let workbench = world.workbench();
    let by_update = Workbench::read(
        &world.db.reader,
        &cpython_settings(),
        &WorkbenchView::Whole,
        ListOrder::LastUpdate,
    )
    .unwrap();

    assert_eq!(numbers(&workbench.items), [2, 1, 10, 11, 3, 4]);
    assert_eq!(numbers(&by_update.items), [10, 11, 3, 4, 2, 1]);
    world.finish();
}

#[test]
fn the_sidebar_counts_what_needs_attention_and_review_requests_lists_those_prs() {
    let world = World::new("attention-counts");
    world.has_issues(vec![issue(5)]);
    world.has(vec![
        requested(1),
        own(2),
        PullRequestFacts {
            review_requests: vec![me()],
            ..fixing(3, 5)
        },
        PullRequestFacts {
            author: Some(me()),
            ci: Some(CiState::Failure),
            ..own(4)
        },
    ]);

    let whole = world.workbench();
    assert_eq!(whole.count, 3);
    assert_eq!(whole.review_requests, 2);

    let requests = world.view(&WorkbenchView::ReviewRequests);
    assert_eq!(numbers(&requests.items), [5, 1]);
    assert_eq!(requests.count, 3);
    world.finish();
}

#[test]
fn an_item_marked_unseen_needs_attention_from_the_moment_of_the_flag() {
    let world = World::new("attention-marked-unseen");
    // An Issue the user only follows, a colleague's PR and a colleague's Draft PR need nothing of the user
    // until they flag them.
    world.has_issues(vec![issue(1)]);
    world.has(vec![
        pull_request(2),
        PullRequestFacts {
            is_draft: true,
            ..pull_request(3)
        },
    ]);
    let flagged = hours_ago(1);
    for number in [1, 2, 3] {
        world.marked_unseen(number, flagged);
    }

    for number in [1, 2, 3] {
        assert_eq!(world.why(number), [Why::MarkedUnseen], "{number}");
        assert_eq!(world.since(number), flagged, "{number}");
    }
    world.finish();
}

#[test]
fn a_pr_marked_unseen_brings_its_issue_back_with_it() {
    let world = World::new("attention-marked-unseen-tree");
    world.has_issues(vec![issue(5)]);
    world.has(vec![fixing(1, 5)]);

    world.marked_unseen(1, hours_ago(1));

    assert_eq!(numbers(&world.workbench().items), [5]);
    assert_eq!(world.why(5), [Why::MarkedUnseen]);
    world.finish();
}

#[test]
fn by_attention_sorts_a_fresh_flag_first() {
    let world = World::new("attention-marked-unseen-order");
    world.has_issues(vec![issue(2)]);
    world.has(vec![requested(1)]);
    world.happened(
        1,
        vec![Activity {
            kind: ActivityKind::ReviewRequested,
            who: me(),
            at: hours_ago(5),
        }],
    );

    world.marked_unseen(2, hours_ago(1));

    assert_eq!(numbers(&world.workbench().items), [2, 1]);
    world.finish();
}

#[test]
fn mark_seen_clears_the_flag_and_what_stood_before_it() {
    let world = World::new("attention-mark-seen-clears");
    world.has(vec![
        requested(1),
        PullRequestFacts {
            ci: Some(CiState::Success),
            ..own(2)
        },
    ]);
    world.marked_unseen(1, hours_ago(1));
    world.marked_unseen(2, hours_ago(1));

    world.mark_seen(world.seen(1));
    world.mark_seen(world.seen(2));

    assert_eq!(world.why_in(&WorkbenchView::ReviewRequests, 1), []);
    assert_eq!(world.why(2), []);
    world.finish();
}

#[test]
fn mark_seen_with_nothing_new_clears_the_flag_and_moves_last_seen_to_the_last_update() {
    let world = World::new("attention-mark-seen-flag-only");
    let updated = hours_ago(100);
    world.has(vec![PullRequestFacts {
        updated_at: updated,
        ..own(1)
    }]);
    world.marked_unseen(1, hours_ago(1));
    let seen = world.seen(1);
    assert_eq!(seen.mark.up_to, Some(updated));
    assert_eq!(seen.state, SeenState::MarkedUnseen);

    world.mark_seen(seen);
    // A colleague's commit from before now that a sync brings later is still news.
    world.happened(
        1,
        vec![Activity {
            kind: ActivityKind::Commit,
            who: colleague(),
            at: hours_ago(1),
        }],
    );

    assert_eq!(world.why(1), [Why::Commits { by: colleague() }]);
    assert_eq!(world.seen(1).state, SeenState::NewActivity);
    world.finish();
}

#[test]
fn a_comment_a_sync_brings_after_the_window_drew_the_item_stays_new_after_mark_seen() {
    let world = World::new("attention-mark-seen-drawn");
    world.has(vec![own(1)]);
    let read = hours_ago(3);
    world.happened(1, vec![comment(&colleague(), read)]);
    let drawn = world.seen(1);
    assert_eq!(drawn.mark.up_to, Some(read));
    assert_eq!(drawn.state, SeenState::NewActivity);

    let later = hours_ago(1);
    world.happened(1, vec![comment(&reviewer(), later)]);
    world.mark_seen(drawn);

    assert_eq!(world.why(1), [Why::Comment { by: reviewer() }]);
    assert_eq!(world.since(1), later);
    world.finish();
}

#[test]
fn mark_seen_covers_what_wasnt_news_yet_when_the_window_drew_it() {
    let world = World::new("attention-mark-seen-not-news-yet");
    let passed = |pr: PullRequestFacts| PullRequestFacts {
        ci: Some(CiState::Success),
        ..pr
    };
    world.has(vec![passed(pull_request(1))]);
    world.happened(
        1,
        vec![
            comment(&me(), hours_ago(4)),
            comment(&colleague(), hours_ago(3)),
        ],
    );
    world.mark_seen(world.seen(1));

    // CI passed before the user marked the PR seen, though it was no news to them until they reviewed it.
    world.has(vec![passed(reviewed_by_me(1))]);

    assert_eq!(world.why(1), []);
    world.finish();
}

#[test]
fn mark_seen_on_an_issue_marks_every_pr_in_its_tree_and_on_a_pr_only_that_pr() {
    let world = World::new("attention-mark-seen-tree");
    world.has_issues(vec![issue(5)]);
    world.has(vec![
        PullRequestFacts {
            author: Some(me()),
            ..fixing(1, 5)
        },
        PullRequestFacts {
            author: Some(me()),
            ..fixing(2, 5)
        },
    ]);
    let (older, newer) = (hours_ago(3), hours_ago(2));
    world.happened(1, vec![comment(&colleague(), older)]);
    world.happened(2, vec![comment(&colleague(), newer)]);

    let workbench = world.workbench();
    let WorkbenchItem::Issue(drawn) = &listed_at(&workbench, 5).item else {
        panic!("Issue 5 is an Issue");
    };
    let mut marked = drawn.seen.mark.numbers.clone();
    marked.sort_unstable();
    assert_eq!(marked, [1, 2, 5]);
    assert_eq!(drawn.seen.mark.up_to, Some(newer));
    let rows = drawn.rows();
    let pr_1: &SeenMark = &rows.iter().find(|row| row.number == 1).unwrap().seen.mark;
    assert_eq!(
        pr_1,
        &SeenMark {
            numbers: vec![1],
            up_to: Some(older),
            findings: vec![],
        }
    );

    world
        .db
        .store
        .mark_seen(&cpython(), seeing(pr_1.numbers.clone(), pr_1.up_to))
        .unwrap();
    assert_eq!(world.why(5), [Why::Comment { by: colleague() }]);
    assert_eq!(world.since(5), newer);

    world.mark_seen(world.seen(5));
    assert_eq!(world.why(5), []);
    assert_eq!(numbers(&world.workbench().items), [5]);
    world.finish();
}

#[test]
fn mark_seen_on_an_issue_acknowledges_what_stands_across_its_tree() {
    let world = World::new("attention-mark-seen-tree-standing");
    world.has_issues(vec![issue(5)]);
    world.has(vec![
        fixing_too(requested(1), 5),
        PullRequestFacts {
            ci: Some(CiState::Failure),
            ..fixing_too(own(2), 5)
        },
    ]);
    let standing = [Why::CiFailed { checks: vec![] }, Why::ReviewRequested];
    assert_eq!(world.why(5), standing);

    world.mark_seen(world.seen(5));

    assert_eq!(world.why(5), []);
    world.finish();
}

/// `Lib/ast.py` changed in the way `digit` names.
fn ast_changed(digit: char) -> Vec<FilePatch> {
    let id = PatchId::parse(&digit.to_string().repeat(40)).unwrap();
    vec![FilePatch {
        path: "Lib/ast.py".to_owned(),
        verbatim: id.clone(),
        loose: id,
        generated: false,
    }]
}

impl World {
    /// The user reviewed PR `number` at commit 1, which has moved on to commit 2 since, and the check read
    /// the change at commit 1 as `reviewed` and at commit 2 as `head`.
    fn reviewed_and_moved(&self, pull_request: PullRequestFacts, reviewed: char, head: char) {
        self.reviewed_and_moved_unread(pull_request);
        self.check_read([(sha_of('1'), reviewed), (sha_of('2'), head)]);
    }

    /// The check read the change at each commit of `read` in the way its digit names.
    fn check_read<const N: usize>(&self, read: [(CommitSha, char); N]) {
        let patches = read.map(|(commit, digit)| CommitPatches {
            of: on_main(commit),
            files: ast_changed(digit),
        });
        self.db
            .store
            .save_patch_ids(&cpython(), patches.to_vec())
            .unwrap();
    }

    /// The session keeps what the checks found, as it does after each read and sync, at `now`.
    fn checks_kept(&self, now: OffsetDateTime) {
        let store = &self.db.store;
        let facts = store.work_facts(&cpython()).unwrap();
        keep_checks(store, &cpython(), &facts, now).unwrap();
    }

    /// A colleague pushed a commit made three hours ago to PR `number`. Tsugiki counts the push from when
    /// it noticed it, which is now.
    fn pushed(&self, number: u32) {
        let pushed = Activity {
            kind: ActivityKind::Commit,
            who: colleague(),
            at: hours_ago(3),
        };
        self.happened(number, vec![pushed]);
    }
}

/// A minute after anything a test has made happen so far, as when a check finds a Review stale after Mark
/// Seen.
fn a_minute_on() -> OffsetDateTime {
    hours_ago(0) + Duration::minutes(1)
}

impl World {
    /// The user reviewed PR `number` at commit 1, which has moved on to commit 2 since, and the check has
    /// read neither.
    fn reviewed_and_moved_unread(&self, pull_request: PullRequestFacts) {
        let number = pull_request.number;
        self.has(vec![PullRequestFacts {
            head: Some(sha_of('2')),
            ..pull_request
        }]);
        let content = PullRequestContent {
            conversation: empty_conversation(),
            reviews: vec![Review {
                id: None,
                author: Some(me()),
                state: ReviewState::Commented,
                commit: Some(sha_of('1')),
                submitted_at: hours_ago(50),
                body_html: String::new(),
                hidden: None,
                threads: vec![],
            }],
            earlier_reviews: 0,
            head: Some(sha_of('2')),
            pending: vec![],
            pending_review_id: None,
        };
        self.db
            .store
            .save_pull_request_content(&cpython(), number, (content, OffsetDateTime::UNIX_EPOCH))
            .unwrap();
    }
}

fn on_main(commit: CommitSha) -> PatchesOf {
    PatchesOf {
        commit,
        target_branch: "main".to_owned(),
    }
}

#[test]
fn a_review_whose_check_cant_run_needs_attention_as_a_stale_review() {
    let world = World::new("attention-stale-unchecked");
    world.reviewed_and_moved_unread(reviewed_by_me(1));
    let cloning = UncheckedCommit {
        of: on_main(sha_of('2')),
        reason: CantCheck::Cloning,
    };
    world
        .db
        .store
        .save_unchecked(&cpython(), vec![cloning])
        .unwrap();

    assert_eq!(world.why(1), [Why::StaleReview]);
    world.finish();
}

#[test]
fn a_stale_review_needs_attention_and_counts() {
    let world = World::new("attention-stale");
    let reviewed = reviewed_by_me(1);
    let updated_at = reviewed.updated_at;
    world.reviewed_and_moved(reviewed, 'a', 'b');

    assert_eq!(world.why(1), [Why::StaleReview]);
    assert_eq!(world.since(1), updated_at);
    assert_eq!(world.workbench().count, 1);
    world.finish();
}

#[test]
fn mark_seen_takes_a_stale_review_out_of_needs_attention_until_a_later_push() {
    let world = World::new("attention-stale-seen");
    world.reviewed_and_moved(reviewed_by_me(1), 'a', 'b');
    // The check's finding is later than anything GitHub said of the PR.
    world.checks_kept(a_minute_on());

    world.mark_seen(world.seen(1));
    // The user's Review holds it on the Workbench, as a plain row.
    assert_eq!(world.why(1), []);
    let stale = WorkbenchView::StaleReviews;
    assert!(world.lists(&stale, 1));
    assert_eq!(world.view(&stale).stale_reviews, 1);

    world.pushed(1);
    assert!(world.why(1).contains(&Why::StaleReview));
    world.finish();
}

#[test]
fn mark_seen_on_a_stale_review_leaves_a_comment_github_hadnt_sent_new() {
    let world = World::new("attention-stale-seen-comment");
    let pull_request = reviewed_by_me(1);
    world.reviewed_and_moved(pull_request.clone(), 'a', 'b');
    world.checks_kept(a_minute_on());
    world.mark_seen(world.seen(1));

    // A colleague commented an hour ago, before the check found the Review stale, and the comment syncs
    // after the mark.
    let commented = hours_ago(1);
    world.has(vec![PullRequestFacts {
        head: Some(sha_of('2')),
        updated_at: commented,
        ..pull_request
    }]);
    world.happened(1, vec![comment(&colleague(), commented)]);

    assert_eq!(world.why(1), [Why::Comment { by: colleague() }]);
    world.finish();
}

#[test]
fn a_stale_review_the_check_finds_after_mark_seen_needs_attention() {
    let world = World::new("attention-stale-found-after-seen");
    world.reviewed_and_moved_unread(reviewed_by_me(1));
    world.pushed(1);
    // The row says Reviewed while the check waits, and the push is all the window shows.
    assert_eq!(world.why(1), [Why::Commits { by: colleague() }]);
    world.mark_seen(world.seen(1));

    world.check_read([(sha_of('1'), 'a'), (sha_of('2'), 'b')]);
    let found = a_minute_on();
    world.checks_kept(found);

    assert_eq!(world.why(1), [Why::StaleReview]);
    assert_eq!(world.since(1), found);
    world.finish();
}

#[test]
fn a_review_whose_check_cant_run_after_mark_seen_needs_attention_until_marked_seen() {
    let world = World::new("attention-unchecked-after-seen");
    world.reviewed_and_moved_unread(reviewed_by_me(1));
    world.pushed(1);
    world.mark_seen(world.seen(1));

    let cloning = UncheckedCommit {
        of: on_main(sha_of('2')),
        reason: CantCheck::Cloning,
    };
    world
        .db
        .store
        .save_unchecked(&cpython(), vec![cloning])
        .unwrap();
    world.checks_kept(a_minute_on());
    let found = world.why(1);
    world.mark_seen(world.seen(1));

    assert_eq!(found, [Why::StaleReview]);
    assert_eq!(world.why(1), []);
    world.finish();
}

impl World {
    /// A colleague pushed commit `head` to PR `pull_request`, which GitHub updated `updated_at`.
    fn moved_to(&self, pull_request: &PullRequestFacts, head: char, updated_at: OffsetDateTime) {
        self.has(vec![PullRequestFacts {
            head: Some(sha_of(head)),
            updated_at,
            ..pull_request.clone()
        }]);
        self.pushed(pull_request.number);
    }

    /// The check of the head of each PR couldn't read commit `commit`, as `reason` says.
    fn cant_read(&self, commit: char, reason: CantCheck) {
        let unchecked = UncheckedCommit {
            of: on_main(sha_of(commit)),
            reason,
        };
        let store = &self.db.store;
        store.save_unchecked(&cpython(), vec![unchecked]).unwrap();
    }
}

#[test]
fn a_stale_review_the_check_finds_against_a_newer_head_after_mark_seen_needs_attention() {
    let world = World::new("attention-stale-newer-head");
    let pull_request = reviewed_by_me(1);
    world.reviewed_and_moved(pull_request.clone(), 'a', 'b');
    world.checks_kept(hours_ago(5));
    // A push to commit 3, whose check waits: the row keeps the last check's Stale review.
    world.moved_to(&pull_request, '3', hours_ago(4));
    world.mark_seen(world.seen(1));

    world.check_read([(sha_of('3'), 'c')]);
    let found = a_minute_on();
    world.checks_kept(found);

    assert_eq!(world.why(1), [Why::StaleReview]);
    assert_eq!(world.since(1), found);
    world.finish();
}

#[test]
fn an_acknowledgement_of_a_review_that_cant_be_checked_doesnt_carry_over_to_a_later_push() {
    let world = World::new("attention-unchecked-later-push");
    let pull_request = reviewed_by_me(1);
    world.reviewed_and_moved_unread(pull_request.clone());
    world.check_read([(sha_of('1'), 'a')]);
    world.cant_read('2', CantCheck::Cloning);
    world.checks_kept(hours_ago(5));
    world.mark_seen(world.seen(1));
    assert_eq!(world.why(1), []);

    // A push to commit 3, whose check waits with no reason: the row says Reviewed, and the user marks it.
    world.moved_to(&pull_request, '3', hours_ago(4));
    world.db.store.save_unchecked(&cpython(), vec![]).unwrap();
    world.checks_kept(hours_ago(0));
    assert!(!world.lists(&WorkbenchView::StaleReviews, 1));
    world.mark_seen(world.seen(1));

    world.check_read([(sha_of('3'), 'c')]);
    world.checks_kept(a_minute_on());

    assert_eq!(world.why(1), [Why::StaleReview]);
    world.finish();
}

impl World {
    /// The user reviewed PR 1, whose head moved on, and the window drew the page while the check waited.
    /// The check then found the Review stale, after Mark Seen moved past the push. Returns the PR's line as
    /// the window drew it, before the finding.
    fn found_after_drawn(&self) -> (ItemKey, SeenMark) {
        self.reviewed_and_moved_unread(reviewed_by_me(1));
        self.pushed(1);
        let drawn = self.drawn_in(&WorkbenchView::Whole, 1);
        self.check_read([(sha_of('1'), 'a'), (sha_of('2'), 'b')]);
        self.checks_kept(a_minute_on());
        drawn
    }
}

#[test]
fn mark_seen_drawn_before_the_check_found_a_stale_review_leaves_it_in_needs_attention() {
    let world = World::new("attention-stale-found-after-drawn");
    let (_, drawn) = world.found_after_drawn();

    world.marks(Marked::Seen {
        repository: cpython(),
        mark: drawn,
    });

    assert_eq!(world.why(1), [Why::StaleReview]);
    world.finish();
}

#[test]
fn archive_drawn_before_the_check_found_a_stale_review_leaves_it_in_needs_attention() {
    let world = World::new("attention-stale-found-after-drawn-archive");
    let (key, mark) = world.found_after_drawn();

    world.marks(Marked::Archived {
        repository: cpython(),
        key,
        mark,
        put_away: PutAway::Now,
        at: hours_ago(0),
    });

    assert_eq!(world.why(1), [Why::StaleReview]);
    assert!(world.on_workbench(1));
    world.finish();
}

#[test]
fn mute_drawn_before_the_check_found_a_stale_review_leaves_it_found_for_after_the_unmute() {
    let world = World::new("attention-stale-found-after-drawn-mute");
    let (key, mark) = world.found_after_drawn();
    world.marks(Marked::Muted {
        repository: cpython(),
        key,
        mark,
        at: hours_ago(0),
    });

    world.db.store.unmute(&cpython(), key).unwrap();

    assert_eq!(world.why(1), [Why::StaleReview]);
    world.finish();
}

#[test]
fn mute_author_acknowledges_no_stale_review() {
    let world = World::new("attention-stale-mute-author");
    world.reviewed_and_moved(reviewed_by_me(1), 'a', 'b');
    world.checks_kept(a_minute_on());
    assert_eq!(world.why(1), [Why::StaleReview]);
    world.marks(Marked::AuthorMuted {
        repository: cpython(),
        author: colleague(),
        at: hours_ago(0),
    });

    world
        .db
        .store
        .unmute_author(&cpython(), &colleague())
        .unwrap();

    assert_eq!(world.why(1), [Why::StaleReview]);
    world.finish();
}

#[test]
fn a_stale_review_whose_finding_the_store_couldnt_keep_goes_by_the_push_alone() {
    let world = World::new("attention-stale-unkept");
    world.reviewed_and_moved_unread(reviewed_by_me(1));
    world.pushed(1);
    world.mark_seen(world.seen(1));

    // The check finds the Review stale, and the store fails to keep the finding: the push came before the
    // mark, so the Stale review waits in its view alone, until a later save keeps the finding.
    world.check_read([(sha_of('1'), 'a'), (sha_of('2'), 'b')]);
    let unkept = world.why(1);
    let listed = world.lists(&WorkbenchView::StaleReviews, 1);
    world.checks_kept(a_minute_on());

    assert_eq!(unkept, []);
    assert!(listed);
    assert_eq!(world.why(1), [Why::StaleReview]);
    world.finish();
}

#[test]
fn a_stale_review_acknowledged_before_its_pr_closed_stays_acknowledged_once_it_reopens() {
    let world = World::new("attention-stale-reopened");
    let pull_request = reviewed_by_me(1);
    world.reviewed_and_moved(pull_request.clone(), 'a', 'b');
    world.checks_kept(a_minute_on());
    world.mark_seen(world.seen(1));
    let with_state = |state| PullRequestFacts {
        head: Some(sha_of('2')),
        state,
        ..pull_request.clone()
    };

    world.has(vec![with_state(PrState::Closed)]);
    world.checks_kept(a_minute_on());
    world.has(vec![with_state(PrState::Open)]);
    world.checks_kept(a_minute_on());

    assert_eq!(world.why(1), []);
    world.finish();
}

#[test]
fn a_restart_leaves_a_stale_review_whose_check_cant_run_acknowledged() {
    let world = World::new("attention-unchecked-restart");
    let pull_request = reviewed_by_me(1);
    world.reviewed_and_moved(pull_request.clone(), 'a', 'b');
    world.checks_kept(hours_ago(6));
    // A push to commit 3, which the worker can't read, and the user marks the Stale review it shows.
    world.moved_to(&pull_request, '3', hours_ago(5));
    world.cant_read('3', CantCheck::Cloning);
    world.checks_kept(hours_ago(4));
    world.mark_seen(world.seen(1));
    let kept = || {
        world
            .db
            .store
            .work_facts(&cpython())
            .unwrap()
            .reviews
            .stale_found
    };
    let marked = kept();

    // A restart forgets why the worker couldn't read commit 3, and the row falls back on the last check.
    world.db.store.forget_unchecked().unwrap();
    world.checks_kept(a_minute_on());
    let restarted = world.why(1);
    world.cant_read('3', CantCheck::Cloning);
    world.checks_kept(a_minute_on());

    assert_eq!(restarted, []);
    assert_eq!(world.why(1), []);
    assert_eq!(kept(), marked);
    assert_eq!(marked[&1].head, sha_of('3'));
    assert!(marked[&1].acknowledged);
    world.finish();
}

#[test]
fn a_comment_after_mark_seen_leaves_a_stale_review_acknowledged() {
    let world = World::new("attention-stale-comment");
    let pull_request = reviewed_by_me(1);
    world.reviewed_and_moved(pull_request.clone(), 'a', 'b');
    world.mark_seen(world.seen(1));

    let later = hours_ago(1);
    world.has(vec![PullRequestFacts {
        head: Some(sha_of('2')),
        updated_at: later,
        ..pull_request
    }]);
    world.happened(1, vec![comment(&colleague(), later)]);

    assert_eq!(world.why(1), [Why::Comment { by: colleague() }]);
    world.finish();
}

#[test]
fn a_review_whose_diff_is_the_same_at_the_new_head_waits_on_nobody() {
    let world = World::new("attention-not-stale");
    world.reviewed_and_moved(reviewed_by_me(1), 'a', 'a');

    assert_eq!(world.why(1), []);
    assert_eq!(world.workbench().count, 0);
    world.finish();
}

#[test]
fn a_stale_review_of_a_colleagues_draft_waits_for_a_review_request() {
    let world = World::new("attention-stale-draft");
    let draft = PullRequestFacts {
        is_draft: true,
        ..reviewed_by_me(1)
    };
    world.reviewed_and_moved(draft, 'a', 'b');

    assert_eq!(world.why(1), []);
    world.finish();
}

#[test]
fn a_stale_review_of_a_merged_pr_waits_on_nobody() {
    let world = World::new("attention-stale-merged");
    let merged = PullRequestFacts {
        state: PrState::Merged,
        ..reviewed_by_me(1)
    };
    world.reviewed_and_moved(merged, 'a', 'b');

    assert_eq!(world.workbench().count, 0);
    world.finish();
}

impl World {
    /// The review state of PR `number` in the tree of Issue 10, which PR 2's Review request keeps on the
    /// Workbench.
    fn review_in_issue(&self, number: u32) -> YourReview {
        let workbench = self.workbench();
        let WorkbenchItem::Issue(issue) = listed_at(&workbench, 10).item else {
            panic!("Issue 10 isn't on the Workbench");
        };
        let mut rows = issue.pull_requests.iter().flat_map(TreeEntry::rows);
        let row = rows.find(|row| row.number == number).unwrap();
        row.your_review.clone()
    }
}

#[test]
fn a_merged_prs_stale_review_keeps_its_files_and_adds_nothing_to_needs_attention() {
    let world = World::new("attention-stale-merged-row");
    world.has_issues(vec![issue(10)]);
    let merged = PullRequestFacts {
        state: PrState::Merged,
        ..reviewed_by_me(1)
    };
    world.reviewed_and_moved(fixing_too(merged, 10), 'a', 'b');
    world.has(vec![fixing_too(requested(2), 10)]);

    assert_eq!(
        world.review_in_issue(1),
        YourReview::StaleReview {
            reviewed: sha_of('1'),
            head: sha_of('2'),
            files: vec![ChangedFile {
                path: "Lib/ast.py".to_owned(),
                whitespace_only: false,
            }],
        }
    );
    assert_eq!(world.why(10), [Why::ReviewRequested]);
    world.finish();
}

#[test]
fn a_closed_pr_whose_check_cant_run_shows_why_and_waits_on_nobody() {
    let world = World::new("attention-unchecked-closed");
    world.has_issues(vec![issue(10)]);
    let closed = PullRequestFacts {
        state: PrState::Closed,
        ..reviewed_by_me(1)
    };
    world.reviewed_and_moved_unread(fixing_too(closed, 10));
    world.has(vec![fixing_too(requested(2), 10)]);
    let refused = UncheckedCommit {
        of: on_main(sha_of('1')),
        reason: CantCheck::Refused,
    };
    world
        .db
        .store
        .save_unchecked(&cpython(), vec![refused])
        .unwrap();

    assert_eq!(
        world.review_in_issue(1),
        YourReview::CantCheck {
            reviewed: sha_of('1'),
            reason: CantCheck::Refused
        }
    );
    assert_eq!(world.why(10), [Why::ReviewRequested]);
    world.finish();
}

fn post_accepted_comments(
    world: &World,
    numbers: &[u32],
    posted_at: OffsetDateTime,
    sent_at: OffsetDateTime,
) {
    use crate::facts::issue_content::{Comment, CommentId, IssueComment, IssueContent};
    use crate::facts::pull_requests::NodeId;

    for &number in numbers {
        world
            .db
            .store
            .save_issue_content(
                &cpython(),
                number,
                IssueContent {
                    id: Some(NodeId::new(format!("PR_{number}"))),
                    body_html: String::new(),
                    comments: vec![],
                    earlier_comments: 0,
                    events: vec![],
                    earlier_events: 0,
                    opened_at: None,
                },
            )
            .unwrap();
        let comment = IssueComment {
            id: Some(CommentId::new(u64::from(number) + 100)),
            comment: Comment {
                author: Some(me()),
                created_at: posted_at,
                body_html: "<p>Replied</p>".to_owned(),
                hidden: None,
            },
            body: String::new(),
            node: None,
        };
        world
            .db
            .store
            .save_accepted_comment((&cpython(), number), comment, (None, sent_at, None))
            .unwrap();
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn an_accepted_write_clears_earlier_news_keeps_later_news_and_preserves_standing_causes() {
    let world = World::new("attention-accepted-write");
    let (before_write, sent_at, posted_at, after_write) =
        (hours_ago(4), hours_ago(3), hours_ago(2), hours_ago(1));

    world.has_issues(vec![issue(10)]);
    let pr3 = PullRequestFacts {
        ci: Some(CiState::Failure),
        ..own(3)
    };
    world.has(vec![
        fixing_too(requested(1), 10),
        fixing_too(own(2), 10),
        pr3,
        requested(5),
        requested(6),
    ]);
    world.reviewed_and_moved(reviewed_by_me(4), 'a', 'b');
    world.happened(5, vec![review_requested(hours_ago(5))]);
    world.happened(6, vec![review_requested(hours_ago(5))]);
    world.mark_seen(world.seen(6));
    world.happened(
        5,
        vec![
            Activity {
                kind: ActivityKind::Comment,
                who: colleague(),
                at: before_write,
            },
            Activity {
                kind: ActivityKind::Comment,
                who: colleague(),
                at: after_write,
            },
            Activity {
                kind: ActivityKind::Mentioned,
                who: me(),
                at: posted_at,
            },
        ],
    );
    for number in [1, 2, 5, 10] {
        world.marked_unseen(number, before_write);
    }

    post_accepted_comments(&world, &[1, 3, 4, 5, 6], posted_at, sent_at);

    assert_eq!(
        world.why(5),
        [Why::Comment { by: colleague() }, Why::ReviewRequested]
    );
    let facts = world.db.reader.work_facts(&cpython()).unwrap().activity;
    assert_eq!(
        (
            facts.last_seen.get(&1),
            facts.marked_unseen.contains_key(&1),
            facts.last_seen.get(&2),
            facts.last_seen.get(&10),
            facts.marked_unseen.contains_key(&2),
            facts.marked_unseen.contains_key(&10),
        ),
        (Some(&sent_at), false, None, None, true, true)
    );
    assert!(world.why(10).contains(&Why::MarkedUnseen));
    assert!(
        world
            .why(3)
            .iter()
            .any(|why| matches!(why, Why::CiFailed { .. }))
    );
    assert!(world.why(4).contains(&Why::StaleReview));
    assert_eq!(world.why_in(&WorkbenchView::ReviewRequests, 6), []);
    world.finish();
}

/// Settings for `cpython` with no matching Filters, maintained or not.
fn unmaintained_settings() -> RepositorySettings {
    RepositorySettings {
        filters: vec![],
        ..cpython_settings()
    }
}

fn maintained_settings() -> RepositorySettings {
    RepositorySettings {
        maintained: true,
        ..unmaintained_settings()
    }
}

fn workbench_under(world: &World, settings: &RepositorySettings) -> Workbench {
    Workbench::read(
        &world.db.reader,
        settings,
        &WorkbenchView::Whole,
        ListOrder::Attention,
    )
    .unwrap()
}

#[test]
fn a_fresh_open_issue_from_the_user_needs_attention_at_creation_and_counts_on_the_workbench() {
    let world = World::new("attention-new-own-issue");
    let created = hours_ago(2);
    world.has_issues(vec![IssueFacts {
        author: Some(me()),
        created_at: Some(created),
        updated_at: created,
        ..issue(10)
    }]);

    let workbench = workbench_under(&world, &unmaintained_settings());
    let listed = listed_at(&workbench, 10);
    let attention = listed.attention.as_ref().unwrap();
    assert_eq!(numbers(&workbench.items), [10]);
    assert_eq!(workbench.count, 1);
    assert_eq!(attention.why, [Why::NewIssue]);
    assert_eq!(attention.since, created);
    assert_eq!(seen_of(&listed.item).unwrap().state, SeenState::NewActivity);
    world.finish();
}

#[test]
fn a_colleagues_fresh_open_issue_counts_only_in_a_maintained_repository() {
    let world = World::new("attention-new-maintained-issue");
    let created = hours_ago(3);
    world.has_issues(vec![
        IssueFacts {
            author: Some(colleague()),
            created_at: Some(created),
            updated_at: created,
            ..issue(11)
        },
        IssueFacts {
            author: Some(me()),
            created_at: Some(hours_ago(2)),
            updated_at: hours_ago(2),
            ..issue(12)
        },
    ]);

    let off = workbench_under(&world, &unmaintained_settings());
    assert_eq!(numbers(&off.items), [12]);
    assert_eq!(off.count, 1);
    assert_eq!(
        listed_at(&off, 12).attention.as_ref().unwrap().why,
        [Why::NewIssue]
    );

    let on = workbench_under(&world, &maintained_settings());
    assert_eq!(numbers(&on.items), [12, 11]);
    assert_eq!(on.count, 2);
    let colleague_attention = listed_at(&on, 11).attention.unwrap();
    assert_eq!(colleague_attention.why, [Why::NewIssue]);
    assert_eq!(colleague_attention.since, created);
    world.finish();
}

#[test]
fn issues_before_or_at_first_sync_closed_or_without_creation_time_stay_quiet_for_creation() {
    let synced_at = hours_ago(72);
    let world = World::before_its_first_sync("attention-new-issue-boundaries");
    world.finishes_its_first_sync_at(synced_at);
    let edited = hours_ago(1);
    let fresh = hours_ago(2);
    world.has_issues(vec![
        // Created before first sync (72h ago), edited later.
        IssueFacts {
            author: Some(me()),
            created_at: Some(hours_ago(73)),
            updated_at: edited,
            ..issue(1)
        },
        // Created at first sync (72h ago), edited later.
        IssueFacts {
            author: Some(me()),
            created_at: Some(synced_at),
            updated_at: edited,
            ..issue(2)
        },
        // Closed fresh Issue.
        IssueFacts {
            author: Some(me()),
            created_at: Some(fresh),
            updated_at: fresh,
            state: Some(IssueState::Closed),
            ..issue(3)
        },
        // Cached row without creation time.
        IssueFacts {
            author: Some(me()),
            created_at: None,
            updated_at: edited,
            ..issue(4)
        },
    ]);

    let workbench = workbench_under(&world, &maintained_settings());
    assert_eq!(numbers(&workbench.items), Vec::<u32>::new());
    assert_eq!(workbench.count, 0);
    world.finish();

    let unsynced = World::before_its_first_sync("attention-new-issue-before-sync");
    unsynced.has_issues(vec![IssueFacts {
        author: Some(me()),
        created_at: Some(fresh),
        updated_at: fresh,
        ..issue(5)
    }]);
    let before_sync = workbench_under(&unsynced, &maintained_settings());
    assert_eq!(numbers(&before_sync.items), Vec::<u32>::new());
    assert_eq!(before_sync.count, 0);
    unsynced.finish();
}

#[test]
fn reading_a_new_issue_keeps_the_reason_mark_seen_clears_it_and_later_comments_count() {
    let world = World::new("attention-new-issue-mark-seen");
    let created = hours_ago(4);
    let own_issue = IssueFacts {
        author: Some(me()),
        created_at: Some(created),
        updated_at: created,
        ..issue(20)
    };
    world.has_issues(vec![own_issue.clone()]);

    // Reading the Issue leaves New Issue in place and offers Mark Seen.
    let view = IssueView::read(&world.db.reader, &unmaintained_settings(), 20)
        .unwrap()
        .unwrap();
    assert_eq!(view.issue.seen.state, SeenState::NewActivity);
    assert_eq!(world.why(20), [Why::NewIssue]);

    // Mark Seen clears it, and a later refresh/edit does not restore it.
    world.mark_seen(view.issue.seen);
    world.has_issues(vec![IssueFacts {
        title: "Edited title".to_owned(),
        updated_at: hours_ago(2),
        ..own_issue
    }]);
    assert!(!world.on_workbench(20));
    let after_edit = IssueView::read(&world.db.reader, &unmaintained_settings(), 20)
        .unwrap()
        .unwrap();
    assert_eq!(after_edit.issue.seen.state, SeenState::Seen);

    // A later qualifying comment still counts under the usual rule.
    let commented = hours_ago(1);
    world.happened(20, vec![comment(&colleague(), commented)]);
    assert_eq!(world.why(20), [Why::Comment { by: colleague() }]);
    assert_eq!(world.since(20), commented);
    world.finish();
}

#[test]
fn archive_and_mute_apply_to_a_new_issue_in_a_maintained_repository() {
    let world = World::new("attention-new-issue-archive-mute");
    let created = hours_ago(2);
    world.has_issues(vec![
        IssueFacts {
            author: Some(colleague()),
            created_at: Some(created),
            updated_at: created,
            ..issue(30)
        },
        IssueFacts {
            author: Some(reviewer()),
            created_at: Some(created),
            updated_at: created,
            ..issue(31)
        },
    ]);
    let settings = maintained_settings();
    let before = workbench_under(&world, &settings);
    assert_eq!(numbers(&before.items), [31, 30]);

    let mark_30 = seen_of(&listed_at(&before, 30).item).unwrap().mark;
    let mark_31 = seen_of(&listed_at(&before, 31).item).unwrap().mark;
    let now = hours_ago(1);
    world.marks(Marked::Archived {
        repository: cpython(),
        key: ItemKey::Issue { number: 30 },
        mark: mark_30,
        put_away: PutAway::Now,
        at: now,
    });
    world.marks(Marked::Muted {
        repository: cpython(),
        key: ItemKey::Issue { number: 31 },
        mark: mark_31,
        at: now,
    });

    let after = workbench_under(&world, &settings);
    assert_eq!(numbers(&after.items), Vec::<u32>::new());
    assert_eq!(after.count, 0);
    world.finish();
}
