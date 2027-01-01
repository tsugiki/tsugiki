use time::OffsetDateTime;

use crate::facts::CommitSha;
use crate::facts::issue_content::{Comment, CommentId, IssueComment, IssueContent};
use crate::facts::pull_request_content::{
    Anchor, NewThreadStart, NewThreadTarget, Opening, Resolution, Side, Subject, Submission,
    ThreadComment, ThreadId, ThreadLine, ThreadPermissions,
};
use crate::facts::pull_requests::{NodeId, ReviewState};
use crate::facts::unsent::{
    DraftId, PendingCommentCheck, PendingWriteTarget, PostedId, SaveOutcome, SavedDraftUnsent,
    SavedPostedUnsent, SavedThreadUnsent, SavedUnsent, UnsentKey, UnsentPlace, UnsentRevision,
    UnsentState,
};
use crate::login::Login;
use crate::repository::RepositoryName;
use crate::store::testing::{OpenStore, draft_comment, temp_database};
use crate::store::{Store, reader, writer};
use crate::testing::{cpython, empty_conversation, gcmon};

fn rev(n: i64) -> UnsentRevision {
    UnsentRevision::new(n)
}

fn comment(id: u64, html: &str) -> IssueComment {
    IssueComment {
        id: Some(CommentId::new(id)),
        comment: Comment {
            author: Some(Login::new("octocat")),
            created_at: OffsetDateTime::UNIX_EPOCH,
            body_html: html.to_owned(),
            hidden: None,
        },
        body: String::new(),
        node: None,
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn all_composer_places_and_repositories_stay_separate_across_restarts() {
    let (path, _folder) = temp_database("unsent-places");
    let head = CommitSha::parse("0123abc").unwrap();
    let line_target = |start: Option<NewThreadStart>| NewThreadTarget::Line {
        path: "Lib/ast.py".to_owned(),
        side: Side::Right,
        line: 45,
        start,
        head: head.clone(),
    };
    let places = [
        (
            UnsentKey::conversation(cpython(), 42),
            "cpython #42 conversation",
        ),
        (
            UnsentKey::conversation(gcmon(), 42),
            "gcmon #42 conversation",
        ),
        (
            UnsentKey::reply(cpython(), 42, ThreadId::new("PRRT_1")),
            "reply body",
        ),
        (
            UnsentKey::reply(cpython(), 43, ThreadId::new("PRRT_1")),
            "reply on another PR",
        ),
        (
            UnsentKey::new_thread(
                cpython(),
                42,
                line_target(Some(NewThreadStart {
                    side: Side::Right,
                    line: 40,
                })),
            ),
            "range thread body",
        ),
        (
            UnsentKey::new_thread(
                cpython(),
                42,
                line_target(Some(NewThreadStart {
                    side: Side::Left,
                    line: 40,
                })),
            ),
            "mixed-side range body",
        ),
        (
            UnsentKey::new_thread(cpython(), 42, line_target(None)),
            "single line body",
        ),
        (
            UnsentKey::new_thread(
                cpython(),
                42,
                NewThreadTarget::File {
                    path: "Lib/ast.py".to_owned(),
                },
            ),
            "file thread body",
        ),
        (
            UnsentKey::new_thread(cpython(), 43, line_target(None)),
            "single line on another PR",
        ),
        (
            UnsentKey {
                repository: cpython(),
                place: UnsentPlace::DraftEdit {
                    draft: DraftId::new("PRRC_9"),
                },
            },
            "draft edit body",
        ),
        (
            UnsentKey {
                repository: cpython(),
                place: UnsentPlace::SubmitSummary { number: 42 },
            },
            "submit summary body",
        ),
    ];

    let store = Store::open(&path).unwrap();
    for (key, body) in &places {
        drop(
            store
                .save_unsent_text(key.clone(), Some((*body).to_owned()), rev(1), rev(0))
                .unwrap(),
        );
    }
    store.close();

    // Reopen the same database file to verify persistence across restarts.
    let reopened = Store::open(&path).unwrap();
    let (to_open, reader) = reader();
    let open = to_open.open(&path).unwrap();
    for (key, expected) in &places {
        let place = key.place.clone();
        let saved = reader
            .read_snapshot(&key.repository, move |snapshot| {
                snapshot.unsent_text(&place)
            })
            .unwrap();
        assert_eq!(
            saved,
            Some(SavedUnsent {
                revision: rev(1),
                state: UnsentState::Draft {
                    body: (*expected).to_owned(),
                    not_sent: false,
                },
            })
        );
    }
    // Repository names ignore letter case.
    let upper = RepositoryName::parse("PYTHON/CPYTHON").unwrap();
    let saved = reader
        .read_snapshot(&upper, |snapshot| {
            snapshot.unsent_text(&UnsentPlace::Conversation { number: 42 })
        })
        .unwrap();
    assert_eq!(
        saved.unwrap().state,
        UnsentState::Draft {
            body: "cpython #42 conversation".to_owned(),
            not_sent: false,
        }
    );
    open.close();
    reopened.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn new_thread_unsent_lists_each_target_of_one_pr_with_its_state() {
    let db = OpenStore::new("unsent-new-threads");
    let head = CommitSha::parse("0123abc").unwrap();
    let target = |line, path: &str| NewThreadTarget::Line {
        path: path.to_owned(),
        side: Side::Right,
        line,
        start: None,
        head: head.clone(),
    };
    let first = target(45, "Lib/ast.py");
    let second = target(50, "Lib/ast.py");
    let elsewhere = target(45, "Lib/os.py");
    let other_pr = target(45, "Lib/ast.py");
    let conversation = UnsentKey::conversation(cpython(), 42);
    let key = |repository, number, target| UnsentKey::new_thread(repository, number, target);

    drop(
        db.store
            .save_unsent_text(
                conversation,
                Some("Conversation".to_owned()),
                rev(1),
                rev(0),
            )
            .unwrap(),
    );
    assert_eq!(
        db.store
            .save_unsent_text(
                key(cpython(), 42, first.clone()),
                Some("First".to_owned()),
                rev(2),
                rev(0),
            )
            .unwrap(),
        SaveOutcome::Saved
    );
    assert_eq!(
        db.store
            .save_unsent_text(
                key(cpython(), 42, second.clone()),
                Some("Second".to_owned()),
                rev(3),
                rev(0),
            )
            .unwrap(),
        SaveOutcome::Saved
    );
    // Clearing leaves its tombstone, which the Files tab needs to know its revision.
    drop(
        db.store
            .save_unsent_text(key(cpython(), 42, second.clone()), None, rev(4), rev(3))
            .unwrap(),
    );
    drop(
        db.store
            .save_unsent_text(
                key(cpython(), 42, elsewhere.clone()),
                Some("Elsewhere".to_owned()),
                rev(1),
                rev(0),
            )
            .unwrap(),
    );
    drop(
        db.store
            .save_unsent_text(
                key(cpython(), 43, other_pr.clone()),
                Some("Other".to_owned()),
                rev(1),
                rev(0),
            )
            .unwrap(),
    );
    drop(
        db.store
            .save_unsent_text(
                key(gcmon(), 42, other_pr.clone()),
                Some("Other repo".to_owned()),
                rev(1),
                rev(0),
            )
            .unwrap(),
    );
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
    db.store
        .save_pending_comment_check(&PendingCommentCheck {
            key: key(cpython(), 42, elsewhere.clone()),
            revision: rev(5),
            subject: NodeId::new("PRRT_1".to_owned()),
            account: Some(Login::new("octocat")),
            since: now,
            sent_at: now,
            body: "Checking".to_owned(),
            close: None,
            target: PendingWriteTarget::Conversation,
        })
        .unwrap();

    let saved = db.reader.new_thread_unsent(&cpython(), 42).unwrap();
    assert_eq!(
        saved,
        vec![
            SavedThreadUnsent {
                target: first,
                saved: SavedUnsent {
                    revision: rev(2),
                    state: UnsentState::Draft {
                        body: "First".to_owned(),
                        not_sent: false,
                    },
                },
            },
            SavedThreadUnsent {
                target: second,
                saved: SavedUnsent {
                    revision: rev(4),
                    state: UnsentState::Empty,
                },
            },
            SavedThreadUnsent {
                target: elsewhere,
                saved: SavedUnsent {
                    revision: rev(5),
                    state: UnsentState::Checking {
                        body: "Checking".to_owned(),
                    },
                },
            },
        ]
    );
    let other = db.reader.new_thread_unsent(&cpython(), 43).unwrap();
    assert_eq!(
        other,
        vec![SavedThreadUnsent {
            target: other_pr,
            saved: SavedUnsent {
                revision: rev(1),
                state: UnsentState::Draft {
                    body: "Other".to_owned(),
                    not_sent: false,
                },
            },
        }]
    );
    assert_eq!(db.reader.new_thread_unsent(&cpython(), 7).unwrap().len(), 0);
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn draft_edits_list_each_edited_draft_of_one_pr_with_its_state() {
    use crate::facts::issue_content::IssueContent;
    use crate::facts::pull_request_content::{PullRequestContent, Review};

    let db = OpenStore::new("unsent-draft-edits");
    let at = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
    let thread = |id: &str, comments: Vec<ThreadComment>| ThreadLine {
        id: ThreadId::new(id),
        path: "Lib/ast.py".to_owned(),
        opening: Opening::Words {
            words: "Draft".to_owned(),
        },
        opening_comment: None,
        replies: 0,
        resolution: Resolution::Open,
        anchor: Anchor::Current,
        action: None,
        permissions: ThreadPermissions::default(),
        subject: Subject::File,
        comments,
        hunk: None,
        line_check: None,
    };
    let content =
        |number: u32, pending: Vec<ThreadLine>, reviews: Vec<Review>| PullRequestContent {
            conversation: IssueContent {
                id: Some(NodeId::new(format!("PR_{number}"))),
                ..empty_conversation()
            },
            reviews,
            earlier_reviews: 0,
            head: None,
            pending,
            pending_review_id: Some(NodeId::new(format!("PRR_{number}"))),
        };
    let (saved, review) = (Submission::Submitted, ReviewState::Commented);
    let draft = Submission::Pending;
    db.store
        .save_pull_request_content(
            &cpython(),
            8,
            (
                content(
                    8,
                    vec![
                        thread("P1", vec![draft_comment("PRRC_1", "First", draft)]),
                        thread("P2", vec![draft_comment("PRRC_2", "Second", draft)]),
                    ],
                    vec![Review {
                        id: None,
                        author: None,
                        state: review,
                        commit: None,
                        submitted_at: at,
                        body_html: String::new(),
                        hidden: None,
                        threads: vec![thread(
                            "T1",
                            vec![
                                draft_comment("PRRC_submitted", "Submitted", saved),
                                draft_comment("PRRC_3", "Reply", draft),
                            ],
                        )],
                    }],
                ),
                at,
            ),
        )
        .unwrap();
    db.store
        .save_pull_request_content(
            &cpython(),
            42,
            (
                content(
                    42,
                    vec![thread("P42", vec![draft_comment("PRRC_4", "Other", draft)])],
                    vec![],
                ),
                at,
            ),
        )
        .unwrap();
    let key = |draft: &str| UnsentKey {
        repository: cpython(),
        place: UnsentPlace::DraftEdit {
            draft: DraftId::new(draft),
        },
    };
    drop(
        db.store
            .save_unsent_text(key("PRRC_1"), Some("First".to_owned()), rev(1), rev(0))
            .unwrap(),
    );
    assert_eq!(
        db.store
            .save_unsent_text(key("PRRC_2"), Some("Second".to_owned()), rev(2), rev(0))
            .unwrap(),
        SaveOutcome::Saved
    );
    assert_eq!(
        db.store
            .save_unsent_text(key("PRRC_3"), Some("Reply".to_owned()), rev(3), rev(0))
            .unwrap(),
        SaveOutcome::Saved
    );
    drop(
        db.store
            .save_unsent_text(key("PRRC_4"), Some("Other".to_owned()), rev(1), rev(0))
            .unwrap(),
    );
    drop(
        db.store
            .save_unsent_text(key("PRRC_missing"), Some("Gone".to_owned()), rev(1), rev(0))
            .unwrap(),
    );
    drop(
        db.store
            .save_unsent_text(
                key("PRRC_submitted"),
                Some("Old".to_owned()),
                rev(1),
                rev(0),
            )
            .unwrap(),
    );
    let check = PendingCommentCheck {
        key: key("PRRC_1"),
        revision: rev(2),
        subject: NodeId::new("PR_8".to_owned()),
        account: Some(Login::new("octocat")),
        since: at,
        sent_at: at,
        body: "First".to_owned(),
        close: None,
        target: PendingWriteTarget::DraftEdit {
            draft: DraftId::new("PRRC_1"),
            review: NodeId::new("PRR_8".to_owned()),
        },
    };
    db.store.save_pending_comment_check(&check).unwrap();
    assert_eq!(db.store.pending_comment_checks().unwrap(), vec![check]);

    let saved = db.reader.draft_edit_unsent(&cpython(), 8).unwrap();

    assert_eq!(
        saved,
        [
            SavedDraftUnsent {
                draft: DraftId::new("PRRC_1"),
                saved: SavedUnsent {
                    revision: rev(2),
                    state: UnsentState::Checking {
                        body: "First".to_owned(),
                    },
                },
            },
            SavedDraftUnsent {
                draft: DraftId::new("PRRC_2"),
                saved: SavedUnsent {
                    revision: rev(2),
                    state: UnsentState::Draft {
                        body: "Second".to_owned(),
                        not_sent: false,
                    },
                },
            },
            SavedDraftUnsent {
                draft: DraftId::new("PRRC_3"),
                saved: SavedUnsent {
                    revision: rev(3),
                    state: UnsentState::Draft {
                        body: "Reply".to_owned(),
                        not_sent: false,
                    },
                },
            },
        ],
        "each draft of the PR is listed once, with its own saved state"
    );
    assert_eq!(
        db.reader.draft_edit_unsent(&cpython(), 43).unwrap().len(),
        0
    );
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn posted_and_submitted_edits_list_each_kept_comment_of_one_item_with_its_state() {
    use crate::facts::issue_content::IssueContent;
    use crate::facts::pull_request_content::{PullRequestContent, Review};

    let db = OpenStore::new("unsent-posted-edits");
    let at = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
    let posted_comment = |id: u64, node: &str, body: &str| IssueComment {
        id: Some(CommentId::new(id)),
        comment: Comment {
            author: Some(Login::new("octocat")),
            created_at: at,
            body_html: format!("<p>{body}</p>"),
            hidden: None,
        },
        body: body.to_owned(),
        node: Some(PostedId::new(node)),
    };
    db.store
        .save_issue_content(
            &cpython(),
            7,
            IssueContent {
                id: Some(NodeId::new("I_7".to_owned())),
                body: String::new(),
                can_edit: false,
                body_html: "<p>Issue</p>".to_owned(),
                comments: vec![
                    posted_comment(1, "IC_1", "First"),
                    posted_comment(2, "IC_2", "Second"),
                ],
                earlier_comments: 0,
                events: vec![],
                earlier_events: 0,
                opened_at: None,
            },
        )
        .unwrap();
    let submitted = |id: u64, posted: &str, body: &str| ThreadComment {
        id: Some(crate::facts::pull_request_content::ThreadCommentId::new(id)),
        comment: Comment {
            author: Some(Login::new("octocat")),
            created_at: at,
            body_html: format!("<p>{body}</p>"),
            hidden: None,
        },
        submission: Submission::Submitted,
        body: body.to_owned(),
        draft: None,
        posted: Some(PostedId::new(posted)),
        words: body.to_owned(),
    };
    let thread = |id: &str, comments: Vec<ThreadComment>| ThreadLine {
        id: ThreadId::new(id),
        path: "Lib/ast.py".to_owned(),
        opening: Opening::Words {
            words: "Note".to_owned(),
        },
        opening_comment: comments.first().cloned(),
        replies: 0,
        resolution: Resolution::Open,
        anchor: Anchor::Current,
        action: None,
        permissions: ThreadPermissions::default(),
        subject: Subject::File,
        comments,
        hunk: None,
        line_check: None,
    };
    db.store
        .save_pull_request_content(
            &cpython(),
            8,
            (
                PullRequestContent {
                    conversation: IssueContent {
                        id: Some(NodeId::new("PR_8".to_owned())),
                        body: String::new(),
                        can_edit: false,
                        body_html: String::new(),
                        comments: vec![],
                        earlier_comments: 0,
                        events: vec![],
                        earlier_events: 0,
                        opened_at: None,
                    },
                    reviews: vec![Review {
                        id: None,
                        author: Some(Login::new("some-reviewer")),
                        state: ReviewState::Commented,
                        commit: None,
                        submitted_at: at,
                        body_html: String::new(),
                        hidden: None,
                        threads: vec![thread(
                            "T1",
                            vec![
                                submitted(91, "PRRC_91", "First"),
                                submitted(92, "PRRC_92", "Second"),
                            ],
                        )],
                    }],
                    earlier_reviews: 0,
                    head: None,
                    pending: vec![],
                    pending_review_id: None,
                },
                at,
            ),
        )
        .unwrap();
    let posted_key = |comment: &str| UnsentKey {
        repository: cpython(),
        place: UnsentPlace::PostedEdit {
            comment: PostedId::new(comment),
        },
    };
    let submitted_key = |comment: &str| UnsentKey {
        repository: cpython(),
        place: UnsentPlace::SubmittedEdit {
            comment: PostedId::new(comment),
        },
    };
    assert_eq!(
        db.store
            .save_unsent_text(
                posted_key("IC_1"),
                Some("First edit".to_owned()),
                rev(2),
                rev(0),
            )
            .unwrap(),
        SaveOutcome::Saved
    );
    drop(
        db.store
            .save_unsent_text(
                posted_key("IC_2"),
                Some("Second edit".to_owned()),
                rev(1),
                rev(0),
            )
            .unwrap(),
    );
    drop(
        db.store
            .save_unsent_text(
                posted_key("IC_gone"),
                Some("Gone".to_owned()),
                rev(1),
                rev(0),
            )
            .unwrap(),
    );
    assert_eq!(
        db.store
            .save_unsent_text(
                submitted_key("PRRC_91"),
                Some("Submitted edit".to_owned()),
                rev(3),
                rev(0),
            )
            .unwrap(),
        SaveOutcome::Saved
    );
    db.store
        .save_pending_comment_check(&PendingCommentCheck {
            key: posted_key("IC_2"),
            revision: rev(4),
            subject: NodeId::new("I_7".to_owned()),
            account: Some(Login::new("octocat")),
            since: at,
            sent_at: at,
            body: "Second, sent".to_owned(),
            close: None,
            target: PendingWriteTarget::PostedEdit {
                comment: PostedId::new("IC_2"),
            },
        })
        .unwrap();
    db.store
        .save_pending_comment_check(&PendingCommentCheck {
            key: submitted_key("PRRC_92"),
            revision: rev(2),
            subject: NodeId::new("PR_8".to_owned()),
            account: Some(Login::new("octocat")),
            since: at,
            sent_at: at,
            body: "Second, sent".to_owned(),
            close: None,
            target: PendingWriteTarget::SubmittedEdit {
                comment: PostedId::new("PRRC_92"),
            },
        })
        .unwrap();

    assert_eq!(
        db.reader
            .read_snapshot(&cpython(), |snapshot| snapshot.posted_edit_unsent(7))
            .unwrap(),
        [
            SavedPostedUnsent {
                comment: PostedId::new("IC_1"),
                saved: SavedUnsent {
                    revision: rev(2),
                    state: UnsentState::Draft {
                        body: "First edit".to_owned(),
                        not_sent: false,
                    },
                },
            },
            SavedPostedUnsent {
                comment: PostedId::new("IC_2"),
                saved: SavedUnsent {
                    revision: rev(4),
                    state: UnsentState::Checking {
                        body: "Second, sent".to_owned(),
                    },
                },
            },
        ],
        "each kept posted comment is listed once, with its own saved state"
    );
    assert_eq!(
        db.reader.submitted_edit_unsent(&cpython(), 8).unwrap(),
        [
            SavedPostedUnsent {
                comment: PostedId::new("PRRC_91"),
                saved: SavedUnsent {
                    revision: rev(3),
                    state: UnsentState::Draft {
                        body: "Submitted edit".to_owned(),
                        not_sent: false,
                    },
                },
            },
            SavedPostedUnsent {
                comment: PostedId::new("PRRC_92"),
                saved: SavedUnsent {
                    revision: rev(2),
                    state: UnsentState::Checking {
                        body: "Second, sent".to_owned(),
                    },
                },
            },
        ],
        "each kept submitted comment is listed once, with its own saved state"
    );
    assert_eq!(
        db.reader
            .read_snapshot(&cpython(), |snapshot| snapshot.posted_edit_unsent(9))
            .unwrap()
            .len(),
        0
    );
    db.close();
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
fn delayed_saves_cannot_overwrite_newer_edits_or_restore_cleared_text() {
    let db = OpenStore::new("unsent-revisions");
    let key = UnsentKey::conversation(cpython(), 7);
    let read = || {
        db.reader
            .read_snapshot(&cpython(), |snapshot| {
                snapshot.unsent_text(&UnsentPlace::Conversation { number: 7 })
            })
            .unwrap()
    };

    assert_eq!(
        db.store
            .save_unsent_text(key.clone(), Some("newer".to_owned()), rev(2), rev(0))
            .unwrap(),
        SaveOutcome::Saved
    );
    // Delayed save with older revision is ignored.
    drop(
        db.store
            .save_unsent_text(key.clone(), Some("older".to_owned()), rev(1), rev(0))
            .unwrap(),
    );
    assert_eq!(
        read(),
        Some(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Draft {
                body: "newer".to_owned(),
                not_sent: false,
            },
        })
    );

    // Clearing the box stores an empty tombstone at revision 3.
    drop(
        db.store
            .save_unsent_text(key.clone(), Some(String::new()), rev(3), rev(2))
            .unwrap(),
    );
    assert_eq!(
        read(),
        Some(SavedUnsent {
            revision: rev(3),
            state: UnsentState::Empty,
        })
    );

    // A delayed save from before the clear cannot restore cleared text.
    drop(
        db.store
            .save_unsent_text(key.clone(), Some("ghost".to_owned()), rev(2), rev(1))
            .unwrap(),
    );
    assert_eq!(
        read(),
        Some(SavedUnsent {
            revision: rev(3),
            state: UnsentState::Empty,
        })
    );

    // A newer edit after the clear succeeds.
    drop(
        db.store
            .save_unsent_text(key, Some("fresh".to_owned()), rev(4), rev(3))
            .unwrap(),
    );
    assert_eq!(
        read(),
        Some(SavedUnsent {
            revision: rev(4),
            state: UnsentState::Draft {
                body: "fresh".to_owned(),
                not_sent: false,
            },
        })
    );
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn accepted_comment_clears_matching_revision_and_keeps_newer_edit_intact() {
    let db = OpenStore::new("unsent-accepted");
    let key = UnsentKey::conversation(cpython(), 1);
    let empty_content = IssueContent {
        id: None,
        body: String::new(),
        can_edit: false,
        body_html: "<p>Issue</p>".to_owned(),
        comments: vec![],
        earlier_comments: 0,
        events: vec![],
        earlier_events: 0,
        opened_at: None,
    };
    db.store
        .save_issue_content(&cpython(), 1, empty_content)
        .unwrap();
    assert_eq!(
        db.store
            .save_unsent_text(key.clone(), Some("First draft".to_owned()), rev(2), rev(0))
            .unwrap(),
        SaveOutcome::Saved
    );

    // Matching revision clears unsent text and bumps tombstone revision in the comment's transaction.
    db.store
        .save_accepted_comment(
            (&cpython(), 1),
            comment(10, "<p>First draft</p>"),
            (Some(rev(2)), OffsetDateTime::now_utc(), None),
        )
        .unwrap();
    let after_match = db
        .reader
        .read_snapshot(&cpython(), |snapshot| {
            snapshot.unsent_text(&UnsentPlace::Conversation { number: 1 })
        })
        .unwrap();
    assert_eq!(
        after_match,
        Some(SavedUnsent {
            revision: rev(3),
            state: UnsentState::Empty,
        })
    );

    // Save a newer edit at revision 4, then accept an older confirmation for revision 3.
    drop(
        db.store
            .save_unsent_text(key, Some("Newer edit".to_owned()), rev(4), rev(3))
            .unwrap(),
    );
    db.store
        .save_accepted_comment(
            (&cpython(), 1),
            comment(11, "<p>Older</p>"),
            (Some(rev(3)), OffsetDateTime::now_utc(), None),
        )
        .unwrap();
    let after_older = db
        .reader
        .read_snapshot(&cpython(), |snapshot| {
            snapshot.unsent_text(&UnsentPlace::Conversation { number: 1 })
        })
        .unwrap();
    assert_eq!(
        after_older,
        Some(SavedUnsent {
            revision: rev(4),
            state: UnsentState::Draft {
                body: "Newer edit".to_owned(),
                not_sent: false,
            },
        })
    );
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn pending_checks_persist_and_unmatched_marks_not_sent() {
    let (path, _folder) = temp_database("unsent-pending");
    let key = UnsentKey::conversation(cpython(), 9);
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
    let check = PendingCommentCheck {
        key: key.clone(),
        revision: rev(5),
        subject: NodeId::new("I_9".to_owned()),
        account: Some(Login::new("octocat")),
        since: now,
        sent_at: now,
        body: "Uncertain comment".to_owned(),
        close: None,
        target: PendingWriteTarget::Conversation,
    };

    let (to_open, unsent_writer) = writer();
    let store = to_open.open(&path).unwrap();
    assert_eq!(
        unsent_writer
            .save_unsent_text(
                key.clone(),
                Some("Uncertain comment".to_owned()),
                rev(5),
                rev(0),
            )
            .unwrap(),
        SaveOutcome::Saved
    );
    store.save_pending_comment_check(&check).unwrap();
    store.close();

    // After restart, both pending_comment_checks and view reads see the Checking state.
    let reopened = Store::open(&path).unwrap();
    let (r_open, reader) = reader();
    let open = r_open.open(&path).unwrap();
    assert_eq!(reopened.pending_comment_checks().unwrap(), vec![check]);
    let saved = reader
        .read_snapshot(&cpython(), |snapshot| {
            snapshot.unsent_text(&UnsentPlace::Conversation { number: 9 })
        })
        .unwrap();
    assert_eq!(
        saved,
        Some(SavedUnsent {
            revision: rev(5),
            state: UnsentState::Checking {
                body: "Uncertain comment".to_owned(),
            },
        })
    );

    // Completing as unmatched clears the pending check and marks the draft as not_sent.
    reopened
        .finish_unmatched_comment_check(key.clone(), rev(5))
        .unwrap();
    assert_eq!(reopened.pending_comment_checks().unwrap().len(), 0);
    let after = reader
        .read_snapshot(&cpython(), |snapshot| {
            snapshot.unsent_text(&UnsentPlace::Conversation { number: 9 })
        })
        .unwrap();
    assert_eq!(
        after,
        Some(SavedUnsent {
            revision: rev(5),
            state: UnsentState::Draft {
                body: "Uncertain comment".to_owned(),
                not_sent: true,
            },
        })
    );

    // A subsequent edit clears not_sent.
    drop(
        reopened
            .save_unsent_text(key, Some("Edited".to_owned()), rev(6), rev(5))
            .unwrap(),
    );
    let edited = reader
        .read_snapshot(&cpython(), |snapshot| {
            snapshot.unsent_text(&UnsentPlace::Conversation { number: 9 })
        })
        .unwrap();
    assert_eq!(
        edited,
        Some(SavedUnsent {
            revision: rev(6),
            state: UnsentState::Draft {
                body: "Edited".to_owned(),
                not_sent: false,
            },
        })
    );

    open.close();
    reopened.close();
}

#[test]
fn pending_checks_keep_review_targets_across_restart() {
    let (path, _folder) = temp_database("unsent-review-targets");
    let head = CommitSha::parse("0123abc").unwrap();
    let line_target = NewThreadTarget::Line {
        path: "Lib/ast.py".to_owned(),
        side: Side::Right,
        line: 45,
        start: Some(NewThreadStart {
            side: Side::Left,
            line: 40,
        }),
        head,
    };
    let at = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
    let thread_key = UnsentKey::new_thread(cpython(), 42, line_target.clone());
    let thread_check = PendingCommentCheck {
        key: thread_key.clone(),
        revision: rev(2),
        subject: NodeId::new("PR_42".to_owned()),
        account: Some(Login::new("octocat")),
        since: at,
        sent_at: at - time::Duration::seconds(1),
        body: "New thread".to_owned(),
        close: None,
        target: PendingWriteTarget::NewThread {
            target: line_target,
            target_branch: Some("main".to_owned()),
        },
    };
    let reply_key = UnsentKey::reply(cpython(), 42, ThreadId::new("PRRT_7"));
    let reply_check = PendingCommentCheck {
        key: reply_key,
        revision: rev(3),
        subject: NodeId::new("PR_42".to_owned()),
        account: Some(Login::new("octocat")),
        since: at,
        sent_at: at - time::Duration::seconds(2),
        body: "Reply".to_owned(),
        close: None,
        target: PendingWriteTarget::Reply {
            thread: ThreadId::new("PRRT_7"),
            review: Some(NodeId::new("PRR_7".to_owned())),
        },
    };

    let store = Store::open(&path).unwrap();
    store.save_pending_comment_check(&thread_check).unwrap();
    store.save_pending_comment_check(&reply_check).unwrap();
    assert_eq!(
        store.pending_comment_checks().unwrap(),
        vec![thread_check.clone(), reply_check.clone()]
    );
    store.close();

    let reopened = Store::open(&path).unwrap();
    assert_eq!(
        reopened.pending_comment_checks().unwrap(),
        vec![thread_check, reply_check]
    );
    reopened.close();
}

#[test]
fn a_reply_check_saved_before_its_review_was_recorded_still_loads() {
    let legacy: PendingWriteTarget =
        serde_json::from_str(r#"{"kind":"reply","thread":"PRRT_7"}"#).unwrap();
    assert_eq!(
        legacy,
        PendingWriteTarget::Reply {
            thread: ThreadId::new("PRRT_7"),
            review: None,
        }
    );
    let recorded: PendingWriteTarget =
        serde_json::from_str(r#"{"kind":"reply","thread":"PRRT_7","review":"PRR_7"}"#).unwrap();
    assert_eq!(
        recorded,
        PendingWriteTarget::Reply {
            thread: ThreadId::new("PRRT_7"),
            review: Some(NodeId::new("PRR_7".to_owned())),
        }
    );
}

#[test]
fn unsent_writer_reports_stopped_after_store_closes() {
    let (path, _folder) = temp_database("unsent-writer-stopped");
    let (to_open, unsent_writer) = writer();
    let store = to_open.open(&path).unwrap();
    store.close();
    let problem = unsent_writer
        .save_unsent_text(
            UnsentKey::conversation(cpython(), 1),
            Some("hi".to_owned()),
            rev(1),
            rev(0),
        )
        .unwrap_err();
    assert_eq!(problem.kind, crate::error::ErrorKind::Internal);
}

#[test]
fn sending_record_clears_on_refusal_and_keeps_unsent_text() {
    let db = OpenStore::new("unsent-clear-sending");
    let key = UnsentKey::conversation(cpython(), 12);
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
    let check = PendingCommentCheck {
        key: key.clone(),
        revision: rev(2),
        subject: NodeId::new("I_12".to_owned()),
        account: Some(Login::new("octocat")),
        since: now,
        sent_at: now - time::Duration::seconds(3),
        body: "Keep on refusal".to_owned(),
        close: Some(crate::facts::unsent::CloseAction::Completed),
        target: PendingWriteTarget::Conversation,
    };
    db.store.save_pending_comment_check(&check).unwrap();
    assert_eq!(db.store.pending_comment_checks().unwrap(), vec![check]);

    db.store.clear_sending_comment(key, rev(2)).unwrap();
    assert_eq!(db.store.pending_comment_checks().unwrap().len(), 0);
    let saved = db
        .reader
        .read_snapshot(&cpython(), |snapshot| {
            snapshot.unsent_text(&UnsentPlace::Conversation { number: 12 })
        })
        .unwrap();
    assert_eq!(
        saved,
        Some(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Draft {
                body: "Keep on refusal".to_owned(),
                not_sent: false,
            },
        })
    );
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn an_unmatched_item_edit_marks_both_places_not_sent_and_clears_its_check() {
    let db = OpenStore::new("unsent-item-edit-unmatched");
    let title_key = UnsentKey {
        repository: cpython(),
        place: UnsentPlace::ItemTitle { number: 3 },
    };
    let body_key = UnsentKey {
        repository: cpython(),
        place: UnsentPlace::ItemBody { number: 3 },
    };
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
    assert_eq!(
        db.store
            .save_unsent_text(
                title_key.clone(),
                Some("New title".to_owned()),
                rev(2),
                rev(0),
            )
            .unwrap(),
        SaveOutcome::Saved
    );
    assert_eq!(
        db.store
            .save_unsent_text(
                body_key.clone(),
                Some("New description".to_owned()),
                rev(3),
                rev(0),
            )
            .unwrap(),
        SaveOutcome::Saved
    );
    db.store
        .save_pending_comment_check(&PendingCommentCheck {
            key: body_key.clone(),
            revision: rev(3),
            subject: NodeId::new("I_3".to_owned()),
            account: Some(Login::new("octocat")),
            since: now,
            sent_at: now,
            body: "New description".to_owned(),
            close: None,
            target: PendingWriteTarget::ItemEdit {
                title: "New title".to_owned(),
                body: "New description".to_owned(),
                title_revision: rev(2),
                body_revision: rev(3),
            },
        })
        .unwrap();

    // Both places read under the item, the description's as the edit's check.
    let edits = db
        .reader
        .read_snapshot(&cpython(), |snapshot| snapshot.item_edit_unsent(3))
        .unwrap();
    assert_eq!(edits.len(), 2);
    assert_eq!(edits[0].0, title_key.place);
    assert_eq!(
        edits[1],
        (
            body_key.place.clone(),
            SavedUnsent {
                revision: rev(3),
                state: UnsentState::Checking {
                    body: "New description".to_owned(),
                },
            },
        )
    );

    db.store
        .finish_unmatched_item_edit(
            &cpython(),
            &title_key.place,
            rev(2),
            &body_key.place,
            rev(3),
        )
        .unwrap();
    assert_eq!(db.store.pending_comment_checks().unwrap().len(), 0);
    for (key, body, revision) in [
        (title_key, "New title", rev(2)),
        (body_key, "New description", rev(3)),
    ] {
        let saved = db
            .reader
            .read_snapshot(&cpython(), {
                let place = key.place.clone();
                move |snapshot| snapshot.unsent_text(&place)
            })
            .unwrap();
        assert_eq!(
            saved,
            Some(SavedUnsent {
                revision,
                state: UnsentState::Draft {
                    body: body.to_owned(),
                    not_sent: true,
                },
            })
        );
    }
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn pending_comment_closes_round_trip_all_phases_and_migration_50_keeps_legacy_checks() {
    use crate::facts::unsent::{
        CloseAction, PendingClosePhase, PendingCommentClose, ResolvedClose, SavedCommentClose,
    };

    let (path, _folder) = crate::store::testing::database_before(
        "unsent-migration-50",
        super::SENDING_RECOVERY,
        "INSERT INTO pending_comment_checks (repository, place, revision, subject, since, body)
         VALUES ('python/cpython', '{\"kind\":\"conversation\",\"number\":3}', 4, 'I_3', 1700000000, 'Legacy');",
    );
    let store = Store::open(&path).unwrap();
    let legacy = store.pending_comment_checks().unwrap();
    let at = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
    assert_eq!(
        legacy,
        vec![PendingCommentCheck {
            key: UnsentKey::conversation(cpython(), 3),
            revision: rev(4),
            subject: NodeId::new("I_3".to_owned()),
            account: None,
            since: at,
            sent_at: at,
            body: "Legacy".to_owned(),
            close: None,
            target: PendingWriteTarget::Conversation,
        }]
    );

    let duplicate = CloseAction::Duplicate {
        repository: gcmon(),
        number: 99,
    };
    let rows = [
        (
            1,
            CloseAction::Completed,
            PendingClosePhase::Ready,
            SavedCommentClose::Closing,
        ),
        (
            2,
            CloseAction::NotPlanned,
            PendingClosePhase::Checking {
                subject: NodeId::new("I_2".to_owned()),
                target: ResolvedClose::NotPlanned,
            },
            SavedCommentClose::Checking,
        ),
        (
            3,
            CloseAction::PullRequest,
            PendingClosePhase::Checking {
                subject: NodeId::new("PR_3".to_owned()),
                target: ResolvedClose::PullRequest,
            },
            SavedCommentClose::Checking,
        ),
        (
            4,
            duplicate.clone(),
            PendingClosePhase::Checking {
                subject: NodeId::new("I_4".to_owned()),
                target: ResolvedClose::Duplicate {
                    canonical: NodeId::new("I_99".to_owned()),
                },
            },
            SavedCommentClose::Checking,
        ),
        (
            5,
            CloseAction::Completed,
            PendingClosePhase::Checking {
                subject: NodeId::new("I_5".to_owned()),
                target: ResolvedClose::Completed,
            },
            SavedCommentClose::Checking,
        ),
        (
            6,
            duplicate,
            PendingClosePhase::Failed {
                message: "Rate limited".to_owned(),
                resets_at: Some(at + time::Duration::minutes(5)),
            },
            SavedCommentClose::Failed {
                action: CloseAction::Duplicate {
                    repository: gcmon(),
                    number: 99,
                },
                message: "Rate limited".to_owned(),
                resets_at: Some(at + time::Duration::minutes(5)),
            },
        ),
    ];
    for (number, action, phase, _) in &rows {
        store
            .save_pending_comment_close(&PendingCommentClose {
                repository: cpython(),
                number: *number,
                action: action.clone(),
                sent_at: at,
                phase: phase.clone(),
            })
            .unwrap();
    }
    // `pending_comment_closes` returns all persisted follow-up close rows in insertion order.
    let saved = store.pending_comment_closes().unwrap();
    assert_eq!(saved.len(), 6);
    assert_eq!(
        saved.iter().map(|row| row.number).collect::<Vec<_>>(),
        vec![1, 2, 3, 4, 5, 6]
    );
    let (to_open, reader) = reader();
    let open = to_open.open(&path).unwrap();
    for (number, _, _, expected) in &rows {
        let number = *number;
        let view = reader
            .read_snapshot(&cpython(), move |snapshot| {
                snapshot.pending_comment_close(number)
            })
            .unwrap();
        assert_eq!(view.as_ref(), Some(expected));
    }
    open.close();
    store.close();
}

#[test]
fn corrupt_pending_comment_close_rows_fail_to_read() {
    let db = OpenStore::new("unsent-corrupt-close");
    db.store
        .call(|connection| {
            connection.execute_batch(
                "INSERT INTO pending_comment_closes
                     (repository, number, action, sent_at, phase, subject, canonical, error, resets_at)
                 VALUES
                     ('python/cpython', 1, '{\"kind\":\"completed\"}', 1700000000, 'bogus', NULL, NULL, NULL, NULL),
                     ('python/cpython', 2, '{\"kind\":\"duplicate\",\"repository\":\"python/cpython\",\"number\":9}', 1700000000, 'checking', 'I_2', NULL, NULL, NULL);",
            )
        })
        .unwrap()
        .unwrap();
    assert!(db.store.pending_comment_close(&cpython(), 1).is_err());
    assert!(db.store.pending_comment_close(&cpython(), 2).is_err());
    db.close();
}

fn placement_keys() -> (UnsentKey, UnsentKey) {
    let head = CommitSha::parse("0123abc").unwrap();
    let target = |line| NewThreadTarget::Line {
        path: "Lib/ast.py".to_owned(),
        side: Side::Right,
        line,
        start: None,
        head: head.clone(),
    };
    let source = UnsentKey::new_thread(cpython(), 42, target(45));
    let destination = UnsentKey::new_thread(cpython(), 42, target(50));
    (source, destination)
}

fn read_place(db: &OpenStore, key: &UnsentKey) -> Option<SavedUnsent> {
    let repository = key.repository.clone();
    let place = key.place.clone();
    db.reader
        .read_snapshot(&repository, move |snapshot| snapshot.unsent_text(&place))
        .unwrap()
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn marking_needs_placement_persists_through_a_newer_save() {
    let db = OpenStore::new("unsent-mark-placement");
    let (source, _destination) = placement_keys();

    drop(
        db.store
            .save_unsent_text(source.clone(), Some("Stranded".to_owned()), rev(1), rev(0))
            .unwrap(),
    );
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(1),
            state: UnsentState::Draft {
                body: "Stranded".to_owned(),
                not_sent: false,
            },
        })
    );

    // Naming a stale revision marks nothing.
    db.unsent_writer
        .mark_needs_placement(source.clone(), rev(9))
        .unwrap();
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(1),
            state: UnsentState::Draft {
                body: "Stranded".to_owned(),
                not_sent: false,
            },
        })
    );

    db.unsent_writer
        .mark_needs_placement(source.clone(), rev(1))
        .unwrap();
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(1),
            state: UnsentState::Stranded {
                body: "Stranded".to_owned(),
                not_sent: false,
            },
        })
    );

    // A newer edit (another flush of the stranded composer) keeps the text and the mark, so the
    // composer stays stranded at its old anchor until the user places it again.
    drop(
        db.store
            .save_unsent_text(
                source.clone(),
                Some("Stranded, edited".to_owned()),
                rev(2),
                rev(1),
            )
            .unwrap(),
    );
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Stranded {
                body: "Stranded, edited".to_owned(),
                not_sent: false,
            },
        })
    );
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn moving_stranded_text_places_it_and_leaves_a_clearing_revision_behind() {
    let db = OpenStore::new("unsent-move-placement");
    let (source, destination) = placement_keys();

    drop(
        db.store
            .save_unsent_text(source.clone(), Some("Stranded".to_owned()), rev(1), rev(0))
            .unwrap(),
    );
    db.unsent_writer
        .mark_needs_placement(source.clone(), rev(1))
        .unwrap();

    let landed = db
        .unsent_writer
        .move_unsent_text(source.clone(), destination.clone(), rev(1))
        .unwrap()
        .unwrap();
    assert_eq!(landed, rev(2));
    assert_eq!(
        read_place(&db, &destination),
        Some(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Draft {
                body: "Stranded".to_owned(),
                not_sent: false,
            },
        })
    );
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Empty,
        })
    );

    // A save flushed from before the move can't recreate the old draft: based on the pre-move base,
    // it is refused against the tombstone the move left (#1400).
    assert_eq!(
        db.store
            .save_unsent_text(source.clone(), Some("ghost".to_owned()), rev(1), rev(0))
            .unwrap(),
        SaveOutcome::Kept(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Empty,
        })
    );
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Empty,
        })
    );

    // A send from the stranded composer then clears only the destination revision.
    drop(
        db.store
            .save_unsent_text(destination, None, rev(2), rev(1))
            .unwrap(),
    );
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Empty,
        })
    );
    db.close();
}

#[test]
fn a_save_on_an_absent_place_applies_only_from_the_empty_base() {
    let db = OpenStore::new("unsent-absent-base");
    let key = UnsentKey::conversation(cpython(), 21);

    // The place holds no row, so it holds revision 0: a save based on any other revision is refused
    // against the empty state, and the place stays absent (#1400).
    assert_eq!(
        db.store
            .save_unsent_text(key.clone(), Some("Words".to_owned()), rev(2), rev(1))
            .unwrap(),
        SaveOutcome::Kept(SavedUnsent {
            revision: rev(0),
            state: UnsentState::Empty,
        })
    );
    assert_eq!(read_place(&db, &key), None);

    assert_eq!(
        db.store
            .save_unsent_text(key, Some("Words".to_owned()), rev(2), rev(0))
            .unwrap(),
        SaveOutcome::Saved
    );
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_save_never_lands_over_text_an_uncertain_send_is_checking() {
    let db = OpenStore::new("unsent-checking-save");
    let key = UnsentKey::conversation(cpython(), 22);
    let at = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();

    assert_eq!(
        db.store
            .save_unsent_text(key.clone(), Some("Sending".to_owned()), rev(1), rev(0))
            .unwrap(),
        SaveOutcome::Saved
    );
    db.store
        .save_pending_comment_check(&PendingCommentCheck {
            key: key.clone(),
            revision: rev(2),
            subject: NodeId::new("IC_22".to_owned()),
            account: Some(Login::new("octocat")),
            since: at,
            sent_at: at,
            body: "Sending".to_owned(),
            close: None,
            target: PendingWriteTarget::Conversation,
        })
        .unwrap();

    // While the check stands the place holds its revision, so a save based on the saved row's
    // revision is refused against the checking state, and the checked text is untouched (#1400).
    assert_eq!(
        db.store
            .save_unsent_text(
                key.clone(),
                Some("Edited meanwhile".to_owned()),
                rev(3),
                rev(1)
            )
            .unwrap(),
        SaveOutcome::Kept(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Checking {
                body: "Sending".to_owned(),
            },
        })
    );
    assert_eq!(
        read_place(&db, &key),
        Some(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Checking {
                body: "Sending".to_owned(),
            },
        })
    );

    // A save based on the held revision is refused too: no save lands while a check stands.
    assert_eq!(
        db.store
            .save_unsent_text(
                key.clone(),
                Some("Edited meanwhile".to_owned()),
                rev(3),
                rev(2)
            )
            .unwrap(),
        SaveOutcome::Kept(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Checking {
                body: "Sending".to_owned(),
            },
        })
    );

    // Once the check resolves, a save based on the kept revision saves again.
    db.store
        .finish_unmatched_comment_check(key.clone(), rev(2))
        .unwrap();
    assert_eq!(
        db.store
            .save_unsent_text(key, Some("Edited meanwhile".to_owned()), rev(3), rev(2))
            .unwrap(),
        SaveOutcome::Saved
    );
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_late_save_based_before_a_move_cannot_resurrect_the_source_but_a_fresh_edit_saves() {
    let db = OpenStore::new("unsent-move-late-save");
    let (source, destination) = placement_keys();

    drop(
        db.store
            .save_unsent_text(source.clone(), Some("Stranded".to_owned()), rev(1), rev(0))
            .unwrap(),
    );
    db.unsent_writer
        .mark_needs_placement(source.clone(), rev(1))
        .unwrap();

    // The composer edits during the move's flight: its debounced save is based on revision 1 and
    // carries revision 3, above the tombstone revision 2 the move will leave at the source.
    let landed = db
        .unsent_writer
        .move_unsent_text(source.clone(), destination.clone(), rev(1))
        .unwrap()
        .unwrap();
    assert_eq!(landed, rev(2));

    // Processed after the move transaction, that late save is refused against the kept tombstone
    // instead of writing the old text back at the source (#1400).
    assert_eq!(
        db.store
            .save_unsent_text(
                source.clone(),
                Some("Edited in flight".to_owned()),
                rev(3),
                rev(1)
            )
            .unwrap(),
        SaveOutcome::Kept(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Empty,
        })
    );
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Empty,
        })
    );
    assert_eq!(
        read_place(&db, &destination),
        Some(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Draft {
                body: "Stranded".to_owned(),
                not_sent: false,
            },
        })
    );

    // A new edit at the source, based on the tombstone it adopts, still saves.
    assert_eq!(
        db.store
            .save_unsent_text(
                source.clone(),
                Some("Fresh words".to_owned()),
                rev(3),
                rev(2)
            )
            .unwrap(),
        SaveOutcome::Saved
    );
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(3),
            state: UnsentState::Draft {
                body: "Fresh words".to_owned(),
                not_sent: false,
            },
        })
    );
    db.close();
}

#[test]
fn moving_onto_a_cleared_place_lands_above_its_tombstone() {
    let db = OpenStore::new("unsent-move-tombstone");
    let (source, destination) = placement_keys();

    // The destination once held text, cleared at a revision far above the source's.
    assert_eq!(
        db.store
            .save_unsent_text(
                destination.clone(),
                Some("Once here".to_owned()),
                rev(9),
                rev(0),
            )
            .unwrap(),
        SaveOutcome::Saved
    );
    drop(
        db.store
            .save_unsent_text(destination.clone(), None, rev(10), rev(9))
            .unwrap(),
    );
    drop(
        db.store
            .save_unsent_text(source.clone(), Some("Stranded".to_owned()), rev(1), rev(0))
            .unwrap(),
    );
    db.unsent_writer
        .mark_needs_placement(source.clone(), rev(1))
        .unwrap();

    assert_eq!(
        db.unsent_writer
            .move_unsent_text(source.clone(), destination.clone(), rev(1)),
        Ok(Ok(rev(11)))
    );
    assert_eq!(
        read_place(&db, &destination),
        Some(SavedUnsent {
            revision: rev(11),
            state: UnsentState::Draft {
                body: "Stranded".to_owned(),
                not_sent: false,
            },
        })
    );
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Empty,
        })
    );
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "one scenario walks the source from nothing, to unstranded, to stranded, to stale"
)]
#[test]
fn a_stale_or_unstranded_move_refuses_and_keeps_both_places() {
    let db = OpenStore::new("unsent-move-stale");
    let (source, destination) = placement_keys();

    // Nothing waits at the source at all.
    let problem = db
        .unsent_writer
        .move_unsent_text(source.clone(), destination.clone(), rev(1))
        .unwrap()
        .unwrap_err();
    assert_eq!(problem.kind, crate::error::ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "This comment is no longer waiting to be placed."
    );
    assert_eq!(read_place(&db, &destination), None);

    // Text that was never stranded can't move either.
    drop(
        db.store
            .save_unsent_text(
                source.clone(),
                Some("Not stranded".to_owned()),
                rev(1),
                rev(0),
            )
            .unwrap(),
    );
    let problem = db
        .unsent_writer
        .move_unsent_text(source.clone(), destination.clone(), rev(1))
        .unwrap()
        .unwrap_err();
    assert_eq!(
        problem.message,
        "This comment is no longer waiting to be placed."
    );

    // A newer edit clears strandedness; asking with the pre-edit revision is stale.
    db.unsent_writer
        .mark_needs_placement(source.clone(), rev(1))
        .unwrap();
    drop(
        db.store
            .save_unsent_text(source.clone(), Some("Edited".to_owned()), rev(2), rev(1))
            .unwrap(),
    );
    let problem = db
        .unsent_writer
        .move_unsent_text(source.clone(), destination.clone(), rev(1))
        .unwrap()
        .unwrap_err();
    assert_eq!(
        problem.message,
        "This comment was already placed or edited. Pick a line again."
    );
    assert_eq!(read_place(&db, &destination), None);

    // Stranded again at revision 2, but the window asks with the old revision: stale, both intact.
    db.unsent_writer
        .mark_needs_placement(source.clone(), rev(2))
        .unwrap();
    let problem = db
        .unsent_writer
        .move_unsent_text(source.clone(), destination.clone(), rev(1))
        .unwrap()
        .unwrap_err();
    assert_eq!(
        problem.message,
        "This comment was already placed or edited. Pick a line again."
    );
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Stranded {
                body: "Edited".to_owned(),
                not_sent: false,
            },
        })
    );
    assert_eq!(read_place(&db, &destination), None);
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "both occupiers, text and a pending check, refuse the same way in one scenario"
)]
#[test]
fn an_occupied_destination_refuses_with_the_text_and_its_check_kept() {
    let db = OpenStore::new("unsent-move-occupied");
    let (source, destination) = placement_keys();

    drop(
        db.store
            .save_unsent_text(source.clone(), Some("Stranded".to_owned()), rev(1), rev(0))
            .unwrap(),
    );
    db.unsent_writer
        .mark_needs_placement(source.clone(), rev(1))
        .unwrap();
    drop(
        db.store
            .save_unsent_text(
                destination.clone(),
                Some("Already here".to_owned()),
                rev(1),
                rev(0),
            )
            .unwrap(),
    );

    let problem = db
        .unsent_writer
        .move_unsent_text(source.clone(), destination.clone(), rev(1))
        .unwrap()
        .unwrap_err();
    assert_eq!(
        problem.message,
        "That line already holds Unsent text or a comment being checked. Pick a different line."
    );
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(1),
            state: UnsentState::Stranded {
                body: "Stranded".to_owned(),
                not_sent: false,
            },
        })
    );
    assert_eq!(
        read_place(&db, &destination),
        Some(SavedUnsent {
            revision: rev(1),
            state: UnsentState::Draft {
                body: "Already here".to_owned(),
                not_sent: false,
            },
        })
    );

    // A pending write at the destination occupies it even with no Unsent text of its own.
    drop(
        db.store
            .save_unsent_text(destination.clone(), None, rev(2), rev(1))
            .unwrap(),
    );
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
    db.store
        .save_pending_comment_check(&PendingCommentCheck {
            key: destination.clone(),
            revision: rev(3),
            subject: NodeId::new("PRRT_9".to_owned()),
            account: Some(Login::new("octocat")),
            since: now,
            sent_at: now,
            body: "Being checked".to_owned(),
            close: None,
            target: PendingWriteTarget::Conversation,
        })
        .unwrap();
    let problem = db
        .unsent_writer
        .move_unsent_text(source.clone(), destination.clone(), rev(1))
        .unwrap()
        .unwrap_err();
    assert_eq!(
        problem.message,
        "That line already holds Unsent text or a comment being checked. Pick a different line."
    );
    assert_eq!(
        read_place(&db, &destination),
        Some(SavedUnsent {
            revision: rev(3),
            state: UnsentState::Checking {
                body: "Being checked".to_owned(),
            },
        })
    );
    db.close();
}

#[test]
fn a_failed_transaction_keeps_the_stranded_text_at_its_source() {
    let db = OpenStore::new("unsent-move-failed");
    let (source, destination) = placement_keys();

    drop(
        db.store
            .save_unsent_text(source.clone(), Some("Stranded".to_owned()), rev(1), rev(0))
            .unwrap(),
    );
    db.unsent_writer
        .mark_needs_placement(source.clone(), rev(1))
        .unwrap();
    crate::store::testing::refuse_unsent_text(&db.store);

    let problem = db
        .unsent_writer
        .move_unsent_text(source.clone(), destination.clone(), rev(1))
        .unwrap_err();
    assert_eq!(problem.kind, crate::error::ErrorKind::Internal);
    assert_eq!(problem.message, "Tsugiki can't write to its database");
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(1),
            state: UnsentState::Stranded {
                body: "Stranded".to_owned(),
                not_sent: false,
            },
        })
    );
    assert_eq!(read_place(&db, &destination), None);
    db.close();
}

/// A pending check at `revision` carrying `body`, as a send commits before transport (#394). `key` is a
/// new-thread place, so the check's target is that thread, as recovery writes it (#401);
/// `target_branch` stays `None` because the store paths under test never read it back.
fn check_at(key: UnsentKey, revision: UnsentRevision, body: &str) -> PendingCommentCheck {
    let UnsentPlace::NewThread { target, .. } = key.place.clone() else {
        panic!("check_at only builds new-thread checks");
    };
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
    PendingCommentCheck {
        key,
        revision,
        subject: NodeId::new("PR_42".to_owned()),
        account: Some(Login::new("octocat")),
        since: now,
        sent_at: now,
        body: body.to_owned(),
        close: None,
        target: PendingWriteTarget::NewThread {
            target: target.clone(),
            target_branch: None,
        },
    }
}

/// Seeds a stranded new-thread draft at revision 1 cleared at revision 2, with the placement flag still
/// set on the empty tombstone, as a clear wrote it before the flag was dropped on empty text (#1332).
/// The flagged tombstone is a row only the old build could write, so the seed sets the flag on the
/// tombstone row directly; every write since then leaves a cleared place unflagged.
fn seed_cleared_stranded(db: &OpenStore, source: &UnsentKey) {
    drop(
        db.store
            .save_unsent_text(source.clone(), Some("Stranded".to_owned()), rev(1), rev(0))
            .unwrap(),
    );
    db.unsent_writer
        .mark_needs_placement(source.clone(), rev(1))
        .unwrap();
    drop(
        db.store
            .save_unsent_text(source.clone(), None, rev(2), rev(1))
            .unwrap(),
    );
    let repository = source.repository.clone();
    let place = serde_json::to_string(&source.place).unwrap();
    let flagged = db
        .store
        .call(move |connection| {
            connection.execute(
                "UPDATE unsent_text SET needs_placement = 1
                 WHERE repository = :repository AND place = :place AND revision = 2",
                rusqlite::named_params! { ":repository": repository, ":place": place },
            )
        })
        .unwrap()
        .unwrap();
    assert_eq!(flagged, 1);
}

#[test]
fn retyping_on_a_pre_fix_flagged_tombstone_saves_a_plain_draft() {
    let db = OpenStore::new("unsent-retype-tombstone");
    let (source, destination) = placement_keys();
    seed_cleared_stranded(&db, &source);

    // The tombstone still carries the old build's flag, but the place held no text when the fresh text
    // landed on it, so the save drops the flag instead of stranding the retype (#1332).
    drop(
        db.store
            .save_unsent_text(
                source.clone(),
                Some("Fresh words".to_owned()),
                rev(3),
                rev(2),
            )
            .unwrap(),
    );
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(3),
            state: UnsentState::Draft {
                body: "Fresh words".to_owned(),
                not_sent: false,
            },
        })
    );

    // Undo's restore onto the same kind of tombstone goes through that save, so it strands nothing either.
    seed_cleared_stranded(&db, &destination);
    let restored = db
        .unsent_writer
        .restore_text(destination.clone(), "Restored words".to_owned())
        .unwrap();
    assert_eq!(restored, rev(3));
    assert_eq!(
        read_place(&db, &destination),
        Some(SavedUnsent {
            revision: rev(3),
            state: UnsentState::Draft {
                body: "Restored words".to_owned(),
                not_sent: false,
            },
        })
    );
    db.close();
}

#[test]
fn restoring_onto_a_place_with_a_pending_check_conflicts_explicitly() {
    let db = OpenStore::new("unsent-restore-checking");
    let key = UnsentKey::conversation(cpython(), 23);
    let at = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();

    // The place holds no saved row, so no draft text collides; a pending check stands (a draft
    // delete's check never writes the place's text), and no save may land over it (#1400).
    db.store
        .save_pending_comment_check(&PendingCommentCheck {
            key: key.clone(),
            revision: rev(3),
            subject: NodeId::new("IC_23".to_owned()),
            account: Some(Login::new("octocat")),
            since: at,
            sent_at: at,
            body: "Checking words".to_owned(),
            close: None,
            target: PendingWriteTarget::DraftDelete {
                review: NodeId::new("PRR_23".to_owned()),
            },
        })
        .unwrap();
    // The read reports the standing check; the saved row beneath it is absent.
    assert_eq!(
        read_place(&db, &key),
        Some(SavedUnsent {
            revision: rev(3),
            state: UnsentState::Checking {
                body: "Checking words".to_owned(),
            },
        })
    );

    let refused = db
        .unsent_writer
        .restore_text(key.clone(), "Restored words".to_owned())
        .unwrap_err();
    assert_eq!(refused.kind, crate::error::ErrorKind::Conflict);
    assert_eq!(
        refused.message,
        "The original place already has Unsent text. Your deleted draft is available to copy."
    );
    assert_eq!(db.store.pending_comment_checks().unwrap().len(), 1);

    // Once the check resolves unmatched, the restore lands on the empty place.
    db.store
        .finish_unmatched_comment_check(key.clone(), rev(3))
        .unwrap();
    assert_eq!(
        db.unsent_writer
            .restore_text(key, "Restored words".to_owned())
            .unwrap(),
        rev(1)
    );
    db.close();
}

#[test]
fn restoring_onto_a_place_that_holds_unsent_text_conflicts_without_overwriting_it() {
    let db = OpenStore::new("unsent-restore-occupied");
    let key = UnsentKey::conversation(cpython(), 24);

    assert_eq!(
        db.store
            .save_unsent_text(key.clone(), Some("Kept words".to_owned()), rev(1), rev(0))
            .unwrap(),
        SaveOutcome::Saved
    );

    let refused = db
        .unsent_writer
        .restore_text(key.clone(), "Restored words".to_owned())
        .unwrap_err();
    assert_eq!(refused.kind, crate::error::ErrorKind::Conflict);
    assert_eq!(
        refused.message,
        "The original place already has Unsent text. Your deleted draft is available to copy."
    );
    assert_eq!(
        read_place(&db, &key),
        Some(SavedUnsent {
            revision: rev(1),
            state: UnsentState::Draft {
                body: "Kept words".to_owned(),
                not_sent: false,
            },
        })
    );
    db.close();
}

#[test]
fn restoring_onto_a_place_at_the_largest_revision_conflicts_without_landing() {
    let db = OpenStore::new("unsent-restore-max-revision");
    let key = UnsentKey::conversation(cpython(), 24);

    // A cleared tombstone at the largest revision the Store holds: free as a place, but the restore's
    // own revision saturates onto it, so its save — which lands only above the held revision — is
    // refused against the kept tombstone and the restore conflicts without landing anything.
    assert_eq!(
        db.store
            .save_unsent_text(key.clone(), None, rev(i64::MAX), rev(0))
            .unwrap(),
        SaveOutcome::Saved
    );
    let refused = db
        .unsent_writer
        .restore_text(key.clone(), "Restored words".to_owned())
        .unwrap_err();
    assert_eq!(refused.kind, crate::error::ErrorKind::Conflict);
    assert_eq!(
        refused.message,
        "The original place has reached its edit limit. Your deleted draft is available to copy."
    );
    assert_eq!(
        read_place(&db, &key),
        Some(SavedUnsent {
            revision: rev(i64::MAX),
            state: UnsentState::Empty,
        })
    );
    db.close();
}

#[test]
fn marking_placement_needs_saved_new_thread_text() {
    let db = OpenStore::new("unsent-mark-guards");
    let (source, _destination) = placement_keys();
    let conversation = UnsentKey::conversation(cpython(), 42);

    // A cleared tombstone holds no text to strand, so marking its revision flags nothing.
    assert_eq!(
        db.store
            .save_unsent_text(source.clone(), None, rev(2), rev(0))
            .unwrap(),
        SaveOutcome::Saved
    );
    db.unsent_writer
        .mark_needs_placement(source.clone(), rev(2))
        .unwrap();
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Empty,
        })
    );

    // A Conversation place cannot strand either: marking its text leaves a plain draft.
    drop(
        db.store
            .save_unsent_text(
                conversation.clone(),
                Some("A comment".to_owned()),
                rev(1),
                rev(0),
            )
            .unwrap(),
    );
    db.unsent_writer
        .mark_needs_placement(conversation.clone(), rev(1))
        .unwrap();
    assert_eq!(
        read_place(&db, &conversation),
        Some(SavedUnsent {
            revision: rev(1),
            state: UnsentState::Draft {
                body: "A comment".to_owned(),
                not_sent: false,
            },
        })
    );
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn clearing_stranded_text_then_retyping_saves_a_plain_draft() {
    let db = OpenStore::new("unsent-clear-stranded");
    let (source, _destination) = placement_keys();

    drop(
        db.store
            .save_unsent_text(source.clone(), Some("Stranded".to_owned()), rev(1), rev(0))
            .unwrap(),
    );
    db.unsent_writer
        .mark_needs_placement(source.clone(), rev(1))
        .unwrap();
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(1),
            state: UnsentState::Stranded {
                body: "Stranded".to_owned(),
                not_sent: false,
            },
        })
    );

    // A clear at the same revision is a delayed duplicate: it changes nothing, so the text stays stranded.
    drop(
        db.store
            .save_unsent_text(source.clone(), None, rev(1), rev(0))
            .unwrap(),
    );
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(1),
            state: UnsentState::Stranded {
                body: "Stranded".to_owned(),
                not_sent: false,
            },
        })
    );

    // Clearing at a newer revision drops the flag with the text, so fresh text at the same place composes
    // instead of reading as still waiting for placement (#1332).
    drop(
        db.store
            .save_unsent_text(source.clone(), None, rev(2), rev(1))
            .unwrap(),
    );
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Empty,
        })
    );
    drop(
        db.store
            .save_unsent_text(
                source.clone(),
                Some("Fresh words".to_owned()),
                rev(3),
                rev(2),
            )
            .unwrap(),
    );
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(3),
            state: UnsentState::Draft {
                body: "Fresh words".to_owned(),
                not_sent: false,
            },
        })
    );
    db.close();
}

#[test]
fn a_stranded_draft_left_untouched_still_reads_stranded_after_restart() {
    let (path, _folder) = temp_database("unsent-stranded-restart");
    let (source, _destination) = placement_keys();

    let (to_open, unsent_writer) = writer();
    let store = to_open.open(&path).unwrap();
    drop(
        unsent_writer
            .save_unsent_text(source.clone(), Some("Stranded".to_owned()), rev(1), rev(0))
            .unwrap(),
    );
    unsent_writer
        .mark_needs_placement(source.clone(), rev(1))
        .unwrap();
    store.close();

    // Reopen the same database file: the stranded draft still waits for placement (#420, #1332).
    let reopened = Store::open(&path).unwrap();
    let (r_open, reader) = reader();
    let open = r_open.open(&path).unwrap();
    let place = source.place.clone();
    let saved = reader
        .read_snapshot(&source.repository, move |snapshot| {
            snapshot.unsent_text(&place)
        })
        .unwrap();
    assert_eq!(
        saved,
        Some(SavedUnsent {
            revision: rev(1),
            state: UnsentState::Stranded {
                body: "Stranded".to_owned(),
                not_sent: false,
            },
        })
    );
    open.close();
    reopened.close();
}

#[test]
fn a_check_resaving_cleared_stranded_text_at_the_same_revision_leaves_no_flag() {
    let db = OpenStore::new("unsent-check-cleared-same");
    let (source, _destination) = placement_keys();
    seed_cleared_stranded(&db, &source);

    // A check re-saving its text at the tombstone's revision finds no Unsent text there, so nothing it
    // writes can keep or resurrect the placement flag (#1332).
    db.store
        .save_pending_comment_check(&check_at(source.clone(), rev(2), "Being checked"))
        .unwrap();
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Checking {
                body: "Being checked".to_owned(),
            },
        })
    );
    db.store
        .finish_unmatched_comment_check(source.clone(), rev(2))
        .unwrap();
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Empty,
        })
    );
    drop(
        db.store
            .save_unsent_text(
                source.clone(),
                Some("Fresh words".to_owned()),
                rev(3),
                rev(2),
            )
            .unwrap(),
    );
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(3),
            state: UnsentState::Draft {
                body: "Fresh words".to_owned(),
                not_sent: false,
            },
        })
    );
    db.close();
}

#[test]
fn a_check_resaving_cleared_stranded_text_at_a_newer_revision_leaves_no_flag() {
    let db = OpenStore::new("unsent-check-cleared-newer");
    let (source, _destination) = placement_keys();
    seed_cleared_stranded(&db, &source);

    // A check at a newer revision rewrites the place with the text it sent, placed by that send: the draft
    // it leaves behind is a plain draft, not a stranded one (#1332).
    db.store
        .save_pending_comment_check(&check_at(source.clone(), rev(3), "Being checked"))
        .unwrap();
    db.store
        .finish_unmatched_comment_check(source.clone(), rev(3))
        .unwrap();
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(3),
            state: UnsentState::Draft {
                body: "Being checked".to_owned(),
                not_sent: true,
            },
        })
    );
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_check_resaving_resent_stranded_text_leaves_no_flag() {
    let db = OpenStore::new("unsent-check-resent");
    let (source, _destination) = placement_keys();

    drop(
        db.store
            .save_unsent_text(source.clone(), Some("Stranded".to_owned()), rev(1), rev(0))
            .unwrap(),
    );
    db.store
        .save_pending_comment_check(&check_at(source.clone(), rev(1), "Stranded"))
        .unwrap();
    db.unsent_writer
        .mark_needs_placement(source.clone(), rev(1))
        .unwrap();

    // The send is accepted, so its revision clears in its transaction and the check goes with it.
    let (repository, place) = (source.repository.clone(), source.place.clone());
    db.store
        .call(move |connection| {
            let transaction = connection.transaction()?;
            super::clear_accepted(&transaction, &repository, &place, rev(1))?;
            transaction.commit()
        })
        .unwrap()
        .unwrap();
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Empty,
        })
    );

    // Recovery re-committing the pre-send check at its older revision resurrects no flag: the place holds
    // no Unsent text, and fresh text typed there is a plain draft (#1332).
    db.store
        .save_pending_comment_check(&check_at(source.clone(), rev(1), "Stranded"))
        .unwrap();
    db.store
        .finish_unmatched_comment_check(source.clone(), rev(1))
        .unwrap();
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(2),
            state: UnsentState::Empty,
        })
    );
    drop(
        db.store
            .save_unsent_text(
                source.clone(),
                Some("Fresh words".to_owned()),
                rev(3),
                rev(2),
            )
            .unwrap(),
    );
    assert_eq!(
        read_place(&db, &source),
        Some(SavedUnsent {
            revision: rev(3),
            state: UnsentState::Draft {
                body: "Fresh words".to_owned(),
                not_sent: false,
            },
        })
    );
    db.close();
}

#[test]
fn migration_65_starts_existing_drafts_unflagged() {
    let (_, destination) = placement_keys();
    let place = serde_json::to_string(&destination.place).unwrap();
    let rows = format!(
        "INSERT INTO unsent_text (repository, place, body, revision)
         VALUES ('python/cpython', '{place}', 'Existing', 1);"
    );
    let (path, folder) = crate::store::testing::database_before(
        "unsent-migration-65",
        super::NEEDS_PLACEMENT,
        &rows,
    );
    let db = OpenStore::of(path, folder);
    assert_eq!(
        read_place(&db, &destination),
        Some(SavedUnsent {
            revision: rev(1),
            state: UnsentState::Draft {
                body: "Existing".to_owned(),
                not_sent: false,
            },
        })
    );
    db.close();
}
