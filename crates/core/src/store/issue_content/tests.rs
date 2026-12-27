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
    db.store
        .save_unsent_text(
            UnsentKey {
                repository: cpython(),
                place: place.clone(),
            },
            Some("New text".to_owned()),
            UnsentRevision::new(1),
        )
        .unwrap();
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
    db.store
        .save_unsent_text(
            UnsentKey {
                repository: cpython(),
                place: place.clone(),
            },
            Some("Newer edit".to_owned()),
            UnsentRevision::new(3),
        )
        .unwrap();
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
            needs_placement: false,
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
