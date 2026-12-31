use time::OffsetDateTime;

use super::testing::reviewed;
use super::*;
use crate::facts::activity::ItemKey;
use crate::facts::checks::{Check, CheckOutcome, PrChecks};
use crate::facts::issue_content::{Comment, HiddenReason};
use crate::facts::pull_request_content::{
    NewThreadTarget, Opening, Side, Subject, Submission, ThreadComment, ThreadCommentId, ThreadId,
};
use crate::facts::pull_requests::{CiState, NodeId, PrTotals, PullRequestFacts};
use crate::facts::unsent::{
    DraftId, SaveOutcome, SavedDraftUnsent, SavedReplyUnsent, SavedThreadUnsent, SavedUnsent,
    UnsentKey, UnsentPlace, UnsentRevision, UnsentState,
};
use crate::login::Login;
use crate::store::testing::OpenStore;
use crate::testing::{cpython, cpython_settings, sha_of};
use crate::workbench::issue_view::IssueView;
use crate::workbench::testing::{
    ViewWorld, backport, bots_backport, fixing, grouped_whole, issue, someone, stranger, under_each,
};

fn view(world: &ViewWorld, number: u32) -> Option<PrView> {
    PrView::read(&world.db.reader, &ViewWorld::settings(), number).unwrap()
}

#[test]
fn a_pr_tsugiki_doesnt_hold_has_no_view() {
    let world = ViewWorld::new("pr-view-none");
    world.has(vec![], vec![issue(1)]);

    assert_eq!(view(&world, 1), None, "an Issue is no PR");
    assert_eq!(view(&world, 5), None);
    world.finish();
}

#[test]
fn neither_view_shows_anything_before_anyone_signs_in() {
    let db = OpenStore::new("views-no-viewer");
    db.store
        .save_pull_requests(&cpython(), vec![fixing(5, 1)])
        .unwrap();
    db.store.save_issues(&cpython(), vec![issue(1)]).unwrap();

    let pr = PrView::read(&db.reader, &cpython_settings(), 5).unwrap();
    let issue = IssueView::read(&db.reader, &cpython_settings(), 1).unwrap();

    db.close();
    assert_eq!((pr, issue), (None, None));
}

#[test]
fn a_pr_in_an_issues_tree_shows_its_row_before_tsugiki_has_read_its_conversation() {
    let world = ViewWorld::new("pr-view-before-reading");
    world.has(vec![fixing(5, 1)], vec![issue(1)]);

    let view = view(&world, 5).unwrap();

    assert_eq!(view.row.number, 5);
    assert_eq!(view.row.title, "gh-1: Fix it");
    assert_eq!(view.content, None);
    world.finish();
}

#[test]
fn a_pr_shows_githubs_totals_or_none_when_they_were_never_saved() {
    let world = ViewWorld::new("pr-view-totals");
    let totals = PrTotals {
        additions: 120,
        deletions: 48,
        changed_files: 7,
    };
    world.has(
        vec![
            PullRequestFacts {
                totals: Some(totals),
                ..fixing(5, 1)
            },
            PullRequestFacts {
                number: 6,
                title: "PR 6".to_owned(),
                ..stranger()
            },
        ],
        vec![issue(1)],
    );

    let shown = view(&world, 5).unwrap().totals;
    let absent = view(&world, 6).unwrap().totals;
    world.finish();

    assert_eq!(shown, Some(totals));
    assert_eq!(absent, None);
}

#[test]
fn a_pr_keeps_the_checks_of_the_head_its_facts_keep() {
    let world = ViewWorld::new("pr-view-checks");
    let facts = PullRequestFacts {
        head: Some(sha_of('a')),
        ..fixing(5, 1)
    };
    world.has(vec![facts], vec![issue(1)]);
    let checks = |head: char| PrChecks {
        head: sha_of(head),
        headline: "Fix the crash".to_owned(),
        parents: 1,
        state: Some(CiState::Pending),
        checks: vec![Check {
            name: "Tests".to_owned(),
            outcome: CheckOutcome::Running,
            details_url: None,
            started_at: None,
            completed_at: None,
        }],
    };
    world
        .db
        .store
        .save_pull_request_checks(&cpython(), 5, checks('a'))
        .unwrap();
    assert_eq!(view(&world, 5).unwrap().checks, Some(checks('a')));
    world
        .db
        .store
        .save_pull_request_checks(&cpython(), 5, checks('b'))
        .unwrap();
    assert_eq!(view(&world, 5).unwrap().checks, Some(checks('a')));
    world.finish();
}

#[test]
fn a_pr_says_whether_the_item_that_holds_it_is_muted() {
    let world = ViewWorld::new("pr-view-muted");
    world.has(vec![fixing(5, 1)], vec![issue(1)]);
    assert_eq!(view(&world, 5).unwrap().hidden, None);

    world.mute_issue(1, vec![1, 5]);

    assert_eq!(view(&world, 5).unwrap().hidden, Some(Hidden::Muted));
    world.finish();
}

#[test]
fn a_pr_names_each_issue_that_holds_it_and_whether_it_is_pinned() {
    let world = ViewWorld::new("pr-view-pinned");
    let both = PullRequestFacts {
        closing_issues: vec![3],
        ..fixing(5, 1)
    };
    let alone = PullRequestFacts {
        number: 6,
        title: "PR 6".to_owned(),
        ..stranger()
    };
    world.has(vec![both, alone], vec![issue(1), issue(3)]);
    world.db.store.pin(&cpython(), 3).unwrap();

    let holding = view(&world, 5).unwrap().issues;
    let standalone = view(&world, 6).unwrap().issues;

    world.finish();
    let held = |number, pinned| HoldingIssue { number, pinned };
    assert_eq!(holding, [held(1, false), held(3, true)]);
    assert_eq!(standalone, [], "only an Issue takes a pin");
}

#[test]
fn a_pr_names_the_item_that_holds_it_and_its_part_in_mark_seen() {
    let world = ViewWorld::new("pr-view-holding");
    let title = "A lone change";
    let alone = PullRequestFacts {
        number: 6,
        title: title.to_owned(),
        ..stranger()
    };
    world.has(
        vec![
            fixing(5, 1),
            alone,
            bots_backport(7, &format!("[3.14] {title} (GH-6)")),
            backport(8, &format!("[3.14] {title} (GH-6)"), vec![Some(someone())]),
        ],
        vec![issue(1)],
    );

    let in_issue = view(&world, 5).unwrap();
    let own = view(&world, 6).unwrap();
    let under = view(&world, 7).unwrap();
    let manual = view(&world, 8).unwrap();

    world.finish();
    assert_eq!(in_issue.holding.key, ItemKey::Issue { number: 1 });
    assert_eq!(
        in_issue.holding.mark.numbers,
        [1, 5],
        "the Issue's whole tree"
    );
    assert_eq!(own.holding.key, ItemKey::PullRequest { number: 6 });
    assert_eq!(own.holding.mark.numbers, [6]);
    assert_eq!(
        under.holding.key,
        ItemKey::PullRequest { number: 6 },
        "a Bot backport acts on the Standalone PR above it"
    );
    assert_eq!(
        under.holding.mark.numbers,
        [6],
        "the mark is the Standalone PR's, not the backport's"
    );
    assert_eq!(
        manual.holding.key,
        ItemKey::PullRequest { number: 6 },
        "a Manual backport acts on the Standalone PR above it"
    );
    assert_eq!(
        manual.holding.mark.numbers,
        [6],
        "the mark is the Standalone PR's, not the backport's"
    );
}

#[test]
fn a_bot_backport_names_the_origin_pr_whose_review_state_it_shares() {
    let world = ViewWorld::new("pr-view-shared-review");
    let manual = backport(3, "[3.14] gh-1: Fix it (GH-1)", vec![Some(someone())]);
    world.has(
        vec![
            stranger(),
            bots_backport(2, "[3.14] gh-1: Fix it (GH-1)"),
            manual,
        ],
        vec![issue(1)],
    );

    assert_eq!(view(&world, 2).unwrap().shares_review_of, Some(1));
    assert_eq!(
        view(&world, 3).unwrap().shares_review_of,
        None,
        "a Manual backport"
    );
    assert_eq!(
        view(&world, 1).unwrap().shares_review_of,
        None,
        "the Origin PR"
    );
    world.finish();
}

#[test]
fn a_pr_shows_its_reviews_oldest_first_with_their_threads_as_last_read() {
    let world = ViewWorld::new("pr-view-after-reading");
    let standalone = PullRequestFacts {
        number: 9,
        ..stranger()
    };
    world.has(vec![standalone], vec![]);
    world
        .db
        .store
        .save_pull_request_content(
            &ViewWorld::settings().name,
            9,
            (reviewed(), OffsetDateTime::UNIX_EPOCH),
        )
        .unwrap();

    let view = view(&world, 9).unwrap();

    assert_eq!(view.row.number, 9);
    assert_eq!(view.content, Some(reviewed()));
    world.finish();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_pr_shows_its_pending_review_and_each_draft_in_its_threads() {
    let world = ViewWorld::new("pr-view-pending-review");
    world.has(
        vec![PullRequestFacts {
            number: 9,
            ..stranger()
        }],
        vec![],
    );
    let mut content = reviewed();
    let replied = content.reviews[0].threads[0].id.clone();
    content.pending_review_id = Some(NodeId::new("PRR_pending".to_owned()));
    let draft = |id: u64, words: &str, submission| ThreadComment {
        id: Some(ThreadCommentId::new(id)),
        comment: Comment {
            author: Some(Login::new("octocat")),
            created_at: OffsetDateTime::UNIX_EPOCH,
            body_html: format!("<p>{words}</p>"),
            hidden: None,
        },
        submission,
        body: words.to_owned(),
        draft: (submission == Submission::Pending).then(|| DraftId::new(&format!("PRRC_{id}"))),
        posted: None,
        words: words.to_owned(),
    };
    let mut pending = content.reviews[0].threads[0].clone();
    pending.id = ThreadId::new("T_draft");
    pending.opening = Opening::Words {
        words: "A draft".to_owned(),
    };
    pending.subject = Subject::Line {
        side: Side::Right,
        line: Some(14),
        original: Some(14),
        start: None,
    };
    pending.comments = vec![draft(77, "A draft", Submission::Pending)];
    content.pending = vec![pending];
    content.reviews[0].threads[0]
        .comments
        .push(draft(91, "A reply", Submission::Pending));
    world
        .db
        .store
        .save_pull_request_content(
            &ViewWorld::settings().name,
            9,
            (content.clone(), OffsetDateTime::UNIX_EPOCH),
        )
        .unwrap();

    let shown = view(&world, 9).unwrap().pending_review.unwrap();

    assert_eq!(shown.id.as_ref().map(NodeId::as_str), Some("PRR_pending"));
    assert_eq!(
        shown.drafts,
        [
            PendingDraft {
                thread: ThreadId::new("T_draft"),
                path: "Lib/ast.py".to_owned(),
                subject: Subject::Line {
                    side: Side::Right,
                    line: Some(14),
                    original: Some(14),
                    start: None,
                },
                words: "A draft".to_owned(),
                id: Some(DraftId::new("PRRC_77")),
            },
            PendingDraft {
                thread: replied,
                path: "Lib/ast.py".to_owned(),
                subject: Subject::Line {
                    side: Side::Right,
                    line: Some(12),
                    original: Some(7),
                    start: None,
                },
                words: "A reply".to_owned(),
                id: Some(DraftId::new("PRRC_91")),
            },
        ]
    );
    // An empty Pending review GitHub holds open still shows, with no drafts.
    content.pending.clear();
    content.reviews[0].threads[0].comments.truncate(1);
    content.pending_review_id = Some(NodeId::new("PRR_empty".to_owned()));
    world
        .db
        .store
        .save_pull_request_content(
            &ViewWorld::settings().name,
            9,
            (content.clone(), OffsetDateTime::UNIX_EPOCH),
        )
        .unwrap();
    let empty = view(&world, 9).unwrap().pending_review.unwrap();
    assert_eq!(empty.id.as_ref().map(NodeId::as_str), Some("PRR_empty"));
    assert_eq!(empty.drafts.len(), 0);
    // A PR with no Pending review shows none, and a PR Tsugiki hasn't read does too.
    content.pending_review_id = None;
    world
        .db
        .store
        .save_pull_request_content(
            &ViewWorld::settings().name,
            9,
            (content, OffsetDateTime::UNIX_EPOCH),
        )
        .unwrap();
    assert_eq!(view(&world, 9).unwrap().pending_review, None);
    world.finish();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_draft_without_its_own_words_shows_its_threads_opening() {
    let world = ViewWorld::new("pr-view-pending-opening");
    world.has(
        vec![PullRequestFacts {
            number: 9,
            ..stranger()
        }],
        vec![],
    );
    let mut content = reviewed();
    content.pending_review_id = Some(NodeId::new("PRR_words".to_owned()));
    let template = content.reviews[0].threads[0].clone();
    let draft = |id: u64, opening| ThreadLine {
        id: ThreadId::new(&format!("T{id}")),
        opening,
        replies: 0,
        comments: vec![ThreadComment {
            id: Some(ThreadCommentId::new(id)),
            comment: Comment {
                author: Some(Login::new("octocat")),
                created_at: OffsetDateTime::UNIX_EPOCH,
                body_html: "<p>Old draft</p>".to_owned(),
                hidden: None,
            },
            submission: Submission::Pending,
            body: "Old draft".to_owned(),
            draft: Some(DraftId::new(&format!("PRRC_{id}"))),
            posted: None,
            words: String::new(),
        }],
        ..template.clone()
    };
    content.pending = vec![
        draft(
            1,
            Opening::Words {
                words: "From the opening".to_owned(),
            },
        ),
        draft(
            2,
            Opening::Hidden {
                reason: HiddenReason::Abuse,
            },
        ),
    ];
    world
        .db
        .store
        .save_pull_request_content(
            &ViewWorld::settings().name,
            9,
            (content, OffsetDateTime::UNIX_EPOCH),
        )
        .unwrap();

    let shown = view(&world, 9).unwrap().pending_review.unwrap();

    assert_eq!(
        shown
            .drafts
            .iter()
            .map(|draft| draft.words.as_str())
            .collect::<Vec<_>>(),
        ["From the opening", ""]
    );
    world.finish();
}

#[test]
fn a_pr_shows_the_unsent_title_and_description_edits_of_its_composers() {
    let world = ViewWorld::new("pr-view-unsent-item-edit");
    world.has(
        vec![PullRequestFacts {
            number: 9,
            ..stranger()
        }],
        vec![],
    );
    world.has_item_edit_text(9);

    let view = view(&world, 9).unwrap();

    ViewWorld::assert_item_edit_text(view.unsent_title, view.unsent_body);
    world.finish();
}

#[test]
fn a_pr_shows_the_unsent_text_of_each_new_thread_composer() {
    let world = ViewWorld::new("pr-view-unsent-threads");
    world.has(
        vec![PullRequestFacts {
            number: 9,
            ..stranger()
        }],
        vec![],
    );
    let target = NewThreadTarget::File {
        path: "Lib/ast.py".to_owned(),
    };
    let key = UnsentKey::new_thread(ViewWorld::settings().name.clone(), 9, target.clone());
    drop(
        world
            .db
            .store
            .save_unsent_text(
                key,
                Some("A draft".to_owned()),
                UnsentRevision::new(1),
                UnsentRevision::new(0),
            )
            .unwrap(),
    );

    let view = view(&world, 9).unwrap();

    assert_eq!(
        view.unsent_threads,
        [SavedThreadUnsent {
            target,
            saved: SavedUnsent {
                revision: UnsentRevision::new(1),
                state: UnsentState::Draft {
                    body: "A draft".to_owned(),
                    not_sent: false,
                },
            },
        }]
    );
    world.finish();
}

#[test]
fn a_pr_shows_the_unsent_text_of_each_reply_composer() {
    let world = ViewWorld::new("pr-view-unsent-replies");
    world.has(
        vec![PullRequestFacts {
            number: 9,
            ..stranger()
        }],
        vec![],
    );
    let place = UnsentPlace::Reply {
        number: 9,
        thread: ThreadId::new("T1"),
    };
    let key = UnsentKey {
        repository: ViewWorld::settings().name.clone(),
        place,
    };
    drop(
        world
            .db
            .store
            .save_unsent_text(
                key,
                Some("A reply".to_owned()),
                UnsentRevision::new(1),
                UnsentRevision::new(0),
            )
            .unwrap(),
    );

    let view = view(&world, 9).unwrap();

    assert_eq!(
        view.unsent_replies,
        [SavedReplyUnsent {
            thread: ThreadId::new("T1"),
            saved: SavedUnsent {
                revision: UnsentRevision::new(1),
                state: UnsentState::Draft {
                    body: "A reply".to_owned(),
                    not_sent: false,
                },
            },
        }]
    );
    world.finish();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_pr_shows_the_unsent_text_of_each_draft_edit() {
    let world = ViewWorld::new("pr-view-unsent-edits");
    world.has(
        vec![PullRequestFacts {
            number: 9,
            ..stranger()
        }],
        vec![],
    );
    let mut content = reviewed();
    let mut pending = content.reviews[0].threads[0].clone();
    pending.id = ThreadId::new("T_draft");
    pending.comments = vec![ThreadComment {
        id: Some(ThreadCommentId::new(77)),
        comment: Comment {
            author: Some(Login::new("octocat")),
            created_at: OffsetDateTime::UNIX_EPOCH,
            body_html: "<p>A draft</p>".to_owned(),
            hidden: None,
        },
        submission: Submission::Pending,
        body: "A draft".to_owned(),
        draft: Some(DraftId::new("PRRC_77")),
        posted: None,
        words: "A draft".to_owned(),
    }];
    content.pending = vec![pending];
    content.pending_review_id = Some(NodeId::new("PRR_pending".to_owned()));
    let name = ViewWorld::settings().name;
    world
        .db
        .store
        .save_pull_request_content(&name, 9, (content, OffsetDateTime::UNIX_EPOCH))
        .unwrap();
    let draft = DraftId::new("PRRC_77");
    let key = UnsentKey {
        repository: name,
        place: UnsentPlace::DraftEdit {
            draft: draft.clone(),
        },
    };
    assert_eq!(
        world
            .db
            .store
            .save_unsent_text(
                key,
                Some("Edited draft".to_owned()),
                UnsentRevision::new(2),
                UnsentRevision::new(0),
            )
            .unwrap(),
        SaveOutcome::Saved
    );

    let view = view(&world, 9).unwrap();

    assert_eq!(
        view.unsent_edits,
        [SavedDraftUnsent {
            draft,
            saved: SavedUnsent {
                revision: UnsentRevision::new(2),
                state: UnsentState::Draft {
                    body: "Edited draft".to_owned(),
                    not_sent: false,
                },
            },
        }]
    );
    world.finish();
}

#[test]
fn a_pr_shows_the_unsent_text_of_the_submit_summary() {
    let world = ViewWorld::new("pr-view-unsent-submit");
    world.has(
        vec![PullRequestFacts {
            number: 9,
            ..stranger()
        }],
        vec![],
    );
    let key = UnsentKey {
        repository: ViewWorld::settings().name.clone(),
        place: UnsentPlace::SubmitSummary { number: 9 },
    };
    drop(
        world
            .db
            .store
            .save_unsent_text(
                key,
                Some("Looks good".to_owned()),
                UnsentRevision::new(1),
                UnsentRevision::new(0),
            )
            .unwrap(),
    );

    let view = view(&world, 9).unwrap();

    assert_eq!(
        view.unsent_submit,
        Some(SavedUnsent {
            revision: UnsentRevision::new(1),
            state: UnsentState::Draft {
                body: "Looks good".to_owned(),
                not_sent: false,
            },
        })
    );
    world.finish();
}

#[test]
fn a_pr_says_whether_the_viewer_wrote_it() {
    let world = ViewWorld::new("pr-view-own");
    world.has(
        vec![
            fixing(5, 1),
            PullRequestFacts {
                number: 6,
                ..stranger()
            },
        ],
        vec![issue(1)],
    );

    let own = view(&world, 5).unwrap().own;
    let other = view(&world, 6).unwrap().own;

    assert_eq!((own, other), (true, false));
    world.finish();
}

#[test]
fn the_window_gets_githubs_number_for_each_comment_and_review() {
    let world = ViewWorld::new("pr-view-numbers");
    world.has(
        vec![PullRequestFacts {
            number: 9,
            ..stranger()
        }],
        vec![],
    );
    world
        .db
        .store
        .save_pull_request_content(
            &ViewWorld::settings().name,
            9,
            (reviewed(), OffsetDateTime::UNIX_EPOCH),
        )
        .unwrap();

    let sent = serde_json::to_value(view(&world, 9).unwrap()).unwrap();

    let content = &sent["content"];
    assert_eq!(
        content["comments"][0]["id"],
        serde_json::json!(6_065_108_504_u64)
    );
    assert_eq!(
        content["reviews"][0]["id"],
        serde_json::json!(5_481_796_336_u64)
    );
    assert_eq!(content["reviews"][1]["id"], serde_json::Value::Null);
    world.finish();
}

#[test]
fn each_read_of_a_pr_replaces_its_reviews() {
    let world = ViewWorld::new("pr-view-read-again");
    world.has(
        vec![PullRequestFacts {
            number: 9,
            ..stranger()
        }],
        vec![],
    );
    let name = ViewWorld::settings().name;
    world
        .db
        .store
        .save_pull_request_content(&name, 9, (reviewed(), OffsetDateTime::UNIX_EPOCH))
        .unwrap();
    let mut again = reviewed();
    // The read again lacks the first Review.
    again.reviews = again.reviews.split_off(1);
    again.earlier_reviews = 0;

    world
        .db
        .store
        .save_pull_request_content(&name, 9, (again.clone(), OffsetDateTime::UNIX_EPOCH))
        .unwrap();

    assert_eq!(view(&world, 9).unwrap().content, Some(again));
    world.finish();
}

#[test]
fn a_pr_read_before_tsugiki_read_reviews_has_none_until_the_next_read() {
    let world = ViewWorld::new("pr-view-no-reviews-yet");
    world.has(
        vec![PullRequestFacts {
            number: 9,
            ..stranger()
        }],
        vec![],
    );
    let conversation = reviewed().conversation;
    world
        .db
        .store
        .save_issue_content(&ViewWorld::settings().name, 9, conversation.clone())
        .unwrap();

    let content = view(&world, 9).unwrap().content.unwrap();

    assert_eq!(content.conversation, conversation);
    assert_eq!((content.reviews, content.earlier_reviews), (vec![], 0));
    world.finish();
}

#[test]
fn a_pr_shows_the_row_the_grouping_of_every_pr_gives_it_under_each_conventions() {
    let world = ViewWorld::new("pr-view-whole");
    world.has_crossed_links();

    for settings in under_each(&ViewWorld::settings()) {
        let (items, causes) = grouped_whole(&world, &settings);
        let facts = world.db.reader.work_facts(&settings.name).unwrap();
        let shared = SharedReviews::of(&facts.pull_requests, settings.conventions);
        for number in facts.pull_requests.iter().map(|pr| pr.number) {
            let conventions = settings.conventions;
            let shown = PrView::read(&world.db.reader, &settings, number)
                .unwrap()
                .unwrap();
            let holding = (items.iter())
                .find(|item| item.rows().iter().any(|row| row.number == number))
                .unwrap();

            let row = holding.rows().into_iter().find(|row| row.number == number);
            assert_eq!(Some(&shown.row), row, "PR {number} under {conventions:?}");
            let hidden = Hidden::of(&causes, holding.key(), &holding.numbers());
            assert_eq!(shown.hidden, hidden, "PR {number} under {conventions:?}");
            assert_eq!(shown.shares_review_of, shared.origin_of(number));
        }
    }
    world.finish();
}
