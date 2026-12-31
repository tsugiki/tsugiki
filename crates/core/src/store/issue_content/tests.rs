use time::OffsetDateTime;

use super::*;
use crate::facts::issue_content::{CommentId, IssueEventKind, Reference};
use crate::facts::labels::Label;
use crate::login::Login;
use crate::store::testing::OpenStore;
use crate::testing::cpython;

fn comment(id: Option<u64>, body_html: &str) -> IssueComment {
    IssueComment {
        id: id.map(CommentId::new),
        comment: Comment {
            author: Some(Login::new("some-reviewer")),
            created_at: OffsetDateTime::UNIX_EPOCH,
            body_html: body_html.to_owned(),
            hidden: None,
        },
        body: String::new(),
        node: None,
    }
}

fn content(body_html: &str, comments: Vec<IssueComment>) -> IssueContent {
    IssueContent {
        id: Some(NodeId::new(format!("I_{body_html}"))),
        body: String::new(),
        can_edit: false,
        body_html: body_html.to_owned(),
        comments,
        earlier_comments: 2,
        events: vec![],
        earlier_events: 2,
        opened_at: OffsetDateTime::from_unix_timestamp(1_700_000_000).ok(),
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn an_accepted_comment_joins_the_conversation_once() {
    let db = OpenStore::new("accepted-comment");
    let original = comment(Some(1), "<p>Original</p>");
    let added = comment(Some(2), "<p>Reply</p>");
    db.store
        .save_issue_content(
            &cpython(),
            1,
            content("<p>Issue</p>", vec![original.clone()]),
        )
        .unwrap();
    let sent_at = OffsetDateTime::from_unix_timestamp(1_700_000_100).unwrap();
    let earlier = OffsetDateTime::from_unix_timestamp(1_700_000_050).unwrap();
    let later = OffsetDateTime::from_unix_timestamp(1_700_000_200).unwrap();
    db.store
        .mark_seen(
            &cpython(),
            crate::store::Seeing {
                numbers: vec![1, 2],
                up_to: Some(earlier),
                findings: vec![],
            },
        )
        .unwrap();
    db.store
        .mark_unseen(&cpython(), crate::store::Flagging::on(1), earlier)
        .unwrap();
    db.store
        .mark_unseen(&cpython(), crate::store::Flagging::on(2), earlier)
        .unwrap();
    for _ in 0..2 {
        db.store
            .save_accepted_comment((&cpython(), 1), added.clone(), (None, sent_at, None))
            .unwrap();
    }

    let saved = db.reader.issue_content(&cpython(), 1).unwrap().unwrap();
    assert_eq!(saved.comments, vec![original, added]);
    let facts = db.reader.work_facts(&cpython()).unwrap().activity;
    assert_eq!(facts.last_seen.get(&1), Some(&sent_at));
    assert_eq!(facts.last_seen.get(&2), Some(&earlier));
    assert_eq!(facts.acknowledged.get(&1), Some(&earlier));
    assert!(!facts.marked_unseen.contains_key(&1));
    assert_eq!(facts.marked_unseen.get(&2), Some(&earlier));

    // A late confirmation keeps a later Last seen.
    db.store
        .mark_seen(
            &cpython(),
            crate::store::Seeing {
                numbers: vec![1],
                up_to: Some(later),
                findings: vec![],
            },
        )
        .unwrap();
    db.store
        .save_accepted_comment(
            (&cpython(), 1),
            comment(Some(3), "<p>Late</p>"),
            (None, sent_at, None),
        )
        .unwrap();
    let after = db.reader.work_facts(&cpython()).unwrap().activity;
    assert_eq!(after.last_seen.get(&1), Some(&later));
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[expect(
    clippy::cognitive_complexity,
    reason = "each phase saves, checks, then saves again, in sequence"
)]
#[test]
fn an_accepted_posted_edit_replaces_the_comment_and_clears_only_its_revision() {
    use crate::facts::unsent::{PostedId, UnsentKey, UnsentPlace, UnsentRevision, UnsentState};

    let db = OpenStore::new("accepted-posted-edit");
    let posted = PostedId::new("IC_1");
    let place = UnsentPlace::PostedEdit {
        comment: posted.clone(),
    };
    let mut original = comment(Some(1), "<p>Old text</p>");
    original.body = "Old text".to_owned();
    original.node = Some(posted.clone());
    let mut other = comment(Some(2), "<p>Untouched</p>");
    other.body = "Untouched".to_owned();
    other.node = Some(PostedId::new("IC_2"));
    db.store
        .save_issue_content(
            &cpython(),
            1,
            content("<p>Issue</p>", vec![original.clone(), other.clone()]),
        )
        .unwrap();
    drop(
        db.store
            .save_unsent_text(
                UnsentKey {
                    repository: cpython(),
                    place: place.clone(),
                },
                Some("New text".to_owned()),
                UnsentRevision::new(1),
                UnsentRevision::new(0),
            )
            .unwrap(),
    );
    let earlier = OffsetDateTime::from_unix_timestamp(1_700_000_050).unwrap();
    let sent_at = OffsetDateTime::from_unix_timestamp(1_700_000_100).unwrap();
    db.store
        .mark_unseen(&cpython(), crate::store::Flagging::on(1), earlier)
        .unwrap();

    let mut edited = original.clone();
    edited.body = "New text".to_owned();
    edited.comment.body_html = "<p>New text</p>".to_owned();
    db.store
        .save_accepted_posted_edit(
            (&cpython(), 1),
            edited.clone(),
            (&place, UnsentRevision::new(1), sent_at),
        )
        .unwrap();

    let saved = db.reader.issue_content(&cpython(), 1).unwrap().unwrap();
    assert_eq!(saved.comments.len(), 2);
    assert_eq!(saved.comments[0].body, "New text");
    assert_eq!(saved.comments[0].comment.body_html, "<p>New text</p>");
    assert_eq!(saved.comments[0].node, Some(posted.clone()));
    assert_eq!(saved.comments[1], other);
    let text = db
        .reader
        .read_snapshot(&cpython(), {
            let place = place.clone();
            move |snapshot| snapshot.unsent_text(&place)
        })
        .unwrap()
        .unwrap();
    assert_eq!(text.revision, UnsentRevision::new(2));
    assert_eq!(text.state, UnsentState::Empty);
    let facts = db.reader.work_facts(&cpython()).unwrap().activity;
    assert_eq!(facts.last_seen.get(&1), Some(&sent_at));
    assert!(!facts.marked_unseen.contains_key(&1));

    // A newer local edit survives an older confirmation.
    drop(
        db.store
            .save_unsent_text(
                UnsentKey {
                    repository: cpython(),
                    place: place.clone(),
                },
                Some("Newer edit".to_owned()),
                UnsentRevision::new(3),
                UnsentRevision::new(2),
            )
            .unwrap(),
    );
    let mut older_edit = edited.clone();
    older_edit.body = "Older edit".to_owned();
    db.store
        .save_accepted_posted_edit(
            (&cpython(), 1),
            older_edit,
            (&place, UnsentRevision::new(2), sent_at),
        )
        .unwrap();
    let kept = db
        .reader
        .read_snapshot(&cpython(), {
            let place = place.clone();
            move |snapshot| snapshot.unsent_text(&place)
        })
        .unwrap()
        .unwrap();
    assert_eq!(kept.revision, UnsentRevision::new(3));
    assert_eq!(
        kept.state,
        UnsentState::Draft {
            body: "Newer edit".to_owned(),
            not_sent: false,
        }
    );

    // A comment Tsugiki no longer holds refuses the save.
    let gone = db
        .store
        .save_accepted_posted_edit(
            (&cpython(), 1),
            IssueComment {
                node: Some(PostedId::new("IC_gone")),
                ..edited.clone()
            },
            (&place, UnsentRevision::new(3), sent_at),
        )
        .unwrap_err();
    assert_eq!(gone.kind, crate::error::ErrorKind::Conflict);
    assert_eq!(
        gone.message,
        "Tsugiki no longer holds this comment. Reopen the item to read it again."
    );
    db.close();
}

#[test]
fn each_event_comes_back_in_order_with_what_it_names() {
    let db = OpenStore::new("issue-content-events");
    let at = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
    let events = vec![
        IssueEvent {
            actor: Some(Login::new("some-author")),
            created_at: at,
            kind: IssueEventKind::Labeled {
                label: Label::new("type-bug"),
            },
        },
        IssueEvent {
            actor: None,
            created_at: at,
            kind: IssueEventKind::CrossReferenced {
                reference: Reference {
                    repository: crate::testing::cpython(),
                    number: 12,
                    title: "Fix it".to_owned(),
                    url: "https://github.com/python/cpython/pull/12".to_owned(),
                },
            },
        },
    ];
    let read = IssueContent {
        events: events.clone(),
        earlier_events: 3,
        ..content("<p>One</p>", vec![])
    };
    db.store
        .save_issue_content(&crate::testing::cpython(), 1, read.clone())
        .unwrap();

    assert_eq!(
        db.reader
            .issue_content(&crate::testing::cpython(), 1)
            .unwrap(),
        Some(read)
    );
    db.close();
}

#[test]
fn each_read_replaces_the_last_and_other_issues_keep_theirs() {
    let db = OpenStore::new("issue-content");
    let first = content(
        "<p>One</p>",
        vec![comment(Some(1), "<p>a</p>"), comment(Some(2), "<p>b</p>")],
    );
    db.store.save_issue_content(&cpython(), 1, first).unwrap();
    // SQLite's integers stop at i64::MAX, and GitHub's numbers don't.
    let other = content(
        "<p>Other</p>",
        vec![
            comment(Some(6_065_108_504), "<p>c</p>"),
            comment(Some(u64::MAX), "<p>e</p>"),
        ],
    );
    db.store
        .save_issue_content(&cpython(), 2, other.clone())
        .unwrap();
    // A read kept from before Tsugiki asked when an Issue was opened has no time for it, one from before it
    // asked for GitHub's numbers has none for its comments, and one from before it asked for the Issue's ID
    // has none for the Issue.
    let second = IssueContent {
        id: None,
        opened_at: None,
        ..content("<p>Two</p>", vec![comment(None, "<p>d</p>")])
    };
    db.store
        .save_issue_content(&cpython(), 1, second.clone())
        .unwrap();

    let read = |number| db.reader.issue_content(&cpython(), number).unwrap();

    assert_eq!(read(1), Some(second));
    assert_eq!(read(2), Some(other));
    assert_eq!(read(3), None);
    db.close();
}

#[test]
fn an_items_id_comes_from_its_last_read_in_its_own_repository() {
    let db = OpenStore::new("issue-content-node-ids");
    let gcmon = crate::testing::gcmon();
    db.store
        .save_issue_content(&cpython(), 1, content("<p>One</p>", vec![]))
        .unwrap();
    db.store
        .save_issue_content(&gcmon, 1, content("<p>Elsewhere</p>", vec![]))
        .unwrap();
    let kept_from_before = IssueContent {
        id: None,
        ..content("<p>Two</p>", vec![])
    };
    db.store
        .save_issue_content(&cpython(), 2, kept_from_before)
        .unwrap();

    let id = |repository: &RepositoryName, number| db.reader.node_id(repository, number).unwrap();
    let named = |id: &str| Some(NodeId::new(id.to_owned()));

    assert_eq!(id(&cpython(), 1), named("I_<p>One</p>"));
    assert_eq!(id(&gcmon, 1), named("I_<p>Elsewhere</p>"));
    assert_eq!(id(&cpython(), 2), None);
    assert_eq!(id(&cpython(), 3), None);
    let number = |repository: &RepositoryName, node: &str| {
        db.store
            .number_for_node(repository, &NodeId::new(node.to_owned()))
            .unwrap()
    };
    assert_eq!(number(&cpython(), "I_<p>One</p>"), Some(1));
    assert_eq!(number(&gcmon, "I_<p>One</p>"), None);
    assert_eq!(number(&cpython(), "I_missing"), None);
    db.close();
}

/// A description-bearing content, as a read of an item Tsugiki may edit holds it (#1328).
fn editable(body_html: &str, body: &str) -> IssueContent {
    IssueContent {
        body: body.to_owned(),
        can_edit: true,
        ..content(body_html, vec![])
    }
}

#[expect(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn an_accepted_item_edit_replaces_the_title_and_description_and_clears_both_revisions() {
    use crate::facts::issues::IssueFacts;
    use crate::facts::unsent::{UnsentKey, UnsentPlace, UnsentRevision, UnsentState};
    use crate::testing::issue_facts;

    let db = OpenStore::new("accepted-item-edit");
    let title_place = UnsentPlace::ItemTitle { number: 1 };
    let body_place = UnsentPlace::ItemBody { number: 1 };
    db.store
        .save_issues(
            &cpython(),
            vec![IssueFacts {
                title: "Old title".to_owned(),
                updated_at: OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap(),
                ..issue_facts(1)
            }],
        )
        .unwrap();
    db.store
        .save_issue_content(
            &cpython(),
            1,
            editable("<p>Old description</p>", "Old description"),
        )
        .unwrap();
    for (place, text) in [
        (&title_place, "New title"),
        (&body_place, "New description"),
    ] {
        drop(
            db.store
                .save_unsent_text(
                    UnsentKey {
                        repository: cpython(),
                        place: place.clone(),
                    },
                    Some(text.to_owned()),
                    UnsentRevision::new(1),
                    UnsentRevision::new(0),
                )
                .unwrap(),
        );
    }
    let earlier = OffsetDateTime::from_unix_timestamp(1_700_000_050).unwrap();
    let sent_at = OffsetDateTime::from_unix_timestamp(1_700_000_100).unwrap();
    db.store
        .mark_unseen(&cpython(), crate::store::Flagging::on(1), earlier)
        .unwrap();
    let answered_at = OffsetDateTime::from_unix_timestamp(1_700_000_200).unwrap();

    db.store
        .save_accepted_item_edit(
            (&cpython(), 1),
            AcceptedItemEdit {
                title: "New title".to_owned(),
                body: "New description".to_owned(),
                body_html: "<p>New description</p>".to_owned(),
                can_edit: true,
                updated_at: answered_at,
            },
            (&title_place, UnsentRevision::new(1)),
            (&body_place, UnsentRevision::new(1)),
            sent_at,
        )
        .unwrap();

    let saved = db.reader.issue_content(&cpython(), 1).unwrap().unwrap();
    assert_eq!(saved.body, "New description");
    assert!(saved.can_edit);
    let text_of = |place: &UnsentPlace| {
        let place = place.clone();
        db.reader
            .read_snapshot(&cpython(), move |snapshot| snapshot.unsent_text(&place))
            .unwrap()
            .unwrap()
    };
    for place in [&title_place, &body_place] {
        let text = text_of(place);
        assert_eq!(text.revision, UnsentRevision::new(2));
        assert_eq!(text.state, UnsentState::Empty);
    }
    let held = db
        .reader
        .read_snapshot(&cpython(), |snapshot| {
            snapshot.issues_numbered(&std::collections::BTreeSet::from([1]))
        })
        .unwrap();
    assert_eq!(held[0].title, "New title");
    assert_eq!(held[0].updated_at, answered_at);
    let facts = db.reader.work_facts(&cpython()).unwrap().activity;
    assert_eq!(facts.last_seen.get(&1), Some(&sent_at));
    assert!(!facts.marked_unseen.contains_key(&1));

    // A stale sync that brings the old title back does not overwrite the confirmed rename.
    db.store
        .save_issues(
            &cpython(),
            vec![IssueFacts {
                title: "Old title".to_owned(),
                updated_at: OffsetDateTime::from_unix_timestamp(1_700_000_010).unwrap(),
                ..issue_facts(1)
            }],
        )
        .unwrap();
    let held = db
        .reader
        .read_snapshot(&cpython(), |snapshot| {
            snapshot.issues_numbered(&std::collections::BTreeSet::from([1]))
        })
        .unwrap();
    assert_eq!(held[0].title, "New title");

    // A newer local edit survives an older confirmation.
    drop(
        db.store
            .save_unsent_text(
                UnsentKey {
                    repository: cpython(),
                    place: title_place.clone(),
                },
                Some("Newer title".to_owned()),
                UnsentRevision::new(3),
                UnsentRevision::new(2),
            )
            .unwrap(),
    );
    db.store
        .save_accepted_item_edit(
            (&cpython(), 1),
            AcceptedItemEdit {
                title: "New title".to_owned(),
                body: "New description".to_owned(),
                body_html: "<p>New description</p>".to_owned(),
                can_edit: true,
                updated_at: answered_at,
            },
            (&title_place, UnsentRevision::new(2)),
            (&body_place, UnsentRevision::new(2)),
            sent_at,
        )
        .unwrap();
    let kept = text_of(&title_place);
    assert_eq!(kept.revision, UnsentRevision::new(3));
    assert_eq!(
        kept.state,
        UnsentState::Draft {
            body: "Newer title".to_owned(),
            not_sent: false,
        }
    );

    // An item Tsugiki no longer holds refuses the save.
    let gone = db
        .store
        .save_accepted_item_edit(
            (&cpython(), 99),
            AcceptedItemEdit {
                title: "New title".to_owned(),
                body: "New description".to_owned(),
                body_html: "<p>New description</p>".to_owned(),
                can_edit: true,
                updated_at: answered_at,
            },
            (&title_place, UnsentRevision::new(3)),
            (&body_place, UnsentRevision::new(3)),
            sent_at,
        )
        .unwrap_err();
    assert_eq!(gone.kind, crate::error::ErrorKind::Conflict);
    assert_eq!(
        gone.message,
        "Tsugiki no longer holds this item. Reopen it to read it again."
    );
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn an_accepted_pr_item_edit_replaces_the_facts_title_and_recomputes_its_links() {
    use crate::facts::pull_requests::{OffDefault, PullRequestFacts};
    use crate::facts::unsent::{UnsentKey, UnsentPlace, UnsentRevision};
    use crate::testing::pr_facts;

    let db = OpenStore::new("accepted-pr-item-edit");
    let title_place = UnsentPlace::ItemTitle { number: 1 };
    let body_place = UnsentPlace::ItemBody { number: 1 };
    db.store
        .save_pull_requests(
            &cpython(),
            vec![PullRequestFacts {
                title: "Old title".to_owned(),
                updated_at: OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap(),
                off_default: Some(OffDefault::described("Old description")),
                ..pr_facts(1)
            }],
        )
        .unwrap();
    db.store
        .save_pull_request_content(
            &cpython(),
            1,
            (
                crate::facts::pull_request_content::PullRequestContent {
                    conversation: editable("<p>Old description</p>", "Old description"),
                    reviews: vec![],
                    earlier_reviews: 0,
                    head: None,
                    pending: vec![],
                    pending_review_id: None,
                },
                OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap(),
            ),
        )
        .unwrap();
    for (place, text) in [
        (&title_place, "gh-9: Rework the parser"),
        (&body_place, "New description"),
    ] {
        drop(
            db.store
                .save_unsent_text(
                    UnsentKey {
                        repository: cpython(),
                        place: place.clone(),
                    },
                    Some(text.to_owned()),
                    UnsentRevision::new(1),
                    UnsentRevision::new(0),
                )
                .unwrap(),
        );
    }
    let answered_at = OffsetDateTime::from_unix_timestamp(1_700_000_200).unwrap();
    let sent_at = OffsetDateTime::from_unix_timestamp(1_700_000_100).unwrap();

    db.store
        .save_accepted_item_edit(
            (&cpython(), 1),
            AcceptedItemEdit {
                title: "gh-9: Rework the parser".to_owned(),
                body: "New description".to_owned(),
                body_html: "<p>New description</p>".to_owned(),
                can_edit: true,
                updated_at: answered_at,
            },
            (&title_place, UnsentRevision::new(1)),
            (&body_place, UnsentRevision::new(1)),
            sent_at,
        )
        .unwrap();

    let held = db
        .reader
        .read_snapshot(&cpython(), |snapshot| {
            snapshot.pull_requests_numbered(&std::collections::BTreeSet::from([1]))
        })
        .unwrap();
    assert_eq!(held[0].title, "gh-9: Rework the parser");
    assert_eq!(held[0].updated_at, answered_at);
    assert_eq!(
        held[0]
            .off_default
            .as_ref()
            .map(|off_default| off_default.description.as_str()),
        Some("New description")
    );
    // The new title's `gh-9` prefix names Issue 9 under CPython's Conventions, as a facts save keeps it.
    let fixing = db
        .reader
        .read_snapshot(&cpython(), |snapshot| {
            snapshot.prs_fixing(
                &std::collections::BTreeSet::from([9]),
                crate::conventions::Conventions::Cpython,
            )
        })
        .unwrap();
    assert_eq!(fixing, std::collections::BTreeSet::from([1]));
    let saved = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert_eq!(saved.conversation.body, "New description");

    // An item with content but no Issue or PR facts row refuses the save, like an item read only here.
    db.store
        .save_issue_content(&cpython(), 2, editable("<p>Orphan</p>", "Orphan"))
        .unwrap();
    let orphan_place = UnsentPlace::ItemTitle { number: 2 };
    let orphan_body_place = UnsentPlace::ItemBody { number: 2 };
    let orphan = db
        .store
        .save_accepted_item_edit(
            (&cpython(), 2),
            AcceptedItemEdit {
                title: "New title".to_owned(),
                body: "New description".to_owned(),
                body_html: "<p>New description</p>".to_owned(),
                can_edit: true,
                updated_at: answered_at,
            },
            (&orphan_place, UnsentRevision::new(1)),
            (&orphan_body_place, UnsentRevision::new(1)),
            sent_at,
        )
        .unwrap_err();
    assert_eq!(orphan.kind, crate::error::ErrorKind::Conflict);
    assert_eq!(
        orphan.message,
        "Tsugiki no longer holds this item. Reopen it to read it again."
    );

    stale_guards(&db, answered_at, sent_at);
    db.close();
}

/// A stale Issue page after an accepted edit keeps the new title and lands its state change, and a
/// PR read older than the accepted edit keeps the edited description while a newer read replaces it
/// (#1328).
fn stale_guards(db: &OpenStore, answered_at: OffsetDateTime, sent_at: OffsetDateTime) {
    use crate::facts::unsent::{UnsentPlace, UnsentRevision};

    db.store
        .save_issues(
            &cpython(),
            vec![crate::facts::issues::IssueFacts {
                title: "Old issue title".to_owned(),
                updated_at: OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap(),
                ..crate::testing::issue_facts(3)
            }],
        )
        .unwrap();
    db.store
        .save_issue_content(&cpython(), 3, editable("<p>Old</p>", "Old"))
        .unwrap();
    let issue_title_place = UnsentPlace::ItemTitle { number: 3 };
    let issue_body_place = UnsentPlace::ItemBody { number: 3 };
    db.store
        .save_accepted_item_edit(
            (&cpython(), 3),
            AcceptedItemEdit {
                title: "New issue title".to_owned(),
                body: "New issue description".to_owned(),
                body_html: "<p>New issue description</p>".to_owned(),
                can_edit: true,
                updated_at: answered_at,
            },
            (&issue_title_place, UnsentRevision::new(1)),
            (&issue_body_place, UnsentRevision::new(1)),
            sent_at,
        )
        .unwrap();
    db.store
        .save_issues(
            &cpython(),
            vec![crate::facts::issues::IssueFacts {
                title: "Old issue title".to_owned(),
                updated_at: OffsetDateTime::from_unix_timestamp(1_700_000_050).unwrap(),
                state: Some(crate::facts::issues::IssueState::Closed),
                ..crate::testing::issue_facts(3)
            }],
        )
        .unwrap();
    let held_issue = db
        .reader
        .read_snapshot(&cpython(), |snapshot| {
            snapshot.issues_numbered(&std::collections::BTreeSet::from([3]))
        })
        .unwrap();
    assert_eq!(held_issue[0].title, "New issue title");
    assert_eq!(
        held_issue[0].state,
        Some(crate::facts::issues::IssueState::Closed)
    );
    stale_reads(db);
}

/// A PR read older than the accepted edit keeps the edited description; one taken after it
/// replaces it (#1328).
fn stale_reads(db: &OpenStore) {
    save_pr_read(db, "Old description", 1_700_000_050);
    let kept = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert_eq!(kept.conversation.body, "New description");
    save_pr_read(db, "Later description", 1_700_000_300);
    let later = db
        .reader
        .pull_request_content(&cpython(), 1)
        .unwrap()
        .unwrap();
    assert_eq!(later.conversation.body, "Later description");
}

/// Saves PR 1's content with description `body`, read at `read_at`.
fn save_pr_read(db: &OpenStore, body: &str, read_at: i64) {
    db.store
        .save_pull_request_content(
            &cpython(),
            1,
            (
                crate::facts::pull_request_content::PullRequestContent {
                    conversation: editable(&format!("<p>{body}</p>"), body),
                    reviews: vec![],
                    earlier_reviews: 0,
                    head: None,
                    pending: vec![],
                    pending_review_id: None,
                },
                OffsetDateTime::from_unix_timestamp(read_at).unwrap(),
            ),
        )
        .unwrap();
}
