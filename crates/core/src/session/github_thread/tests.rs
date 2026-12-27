//! The GitHub thread's own turns: what it does with a typed search's answer (#465).

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};

use super::*;
use crate::facts::CommitSha;
use crate::facts::checks::{Check, CheckOutcome, PrChecks};
use crate::facts::pull_request_content::{Viewed, ViewedSnapshot};
use crate::facts::pull_requests::CiState;
use crate::github::pull_request_content::ChecksRead;
use crate::github::testing::{
    RATE_LIMIT, Scripted, files_page, filter_page, github, pull_request_missing,
    viewed_conversation, viewed_snapshot,
};
use crate::github::{Reply, Request, Transport, Unreachable};
use crate::mirror::HeardRequests;
use crate::status::testing::quiet_board;
use crate::store::testing::{OpenStore, refuse_bad_viewed_file, refuse_check_delete};
use crate::testing::{cpython, cpython_settings, listed};
use crate::token::Token;

/// An hour between each of the thread's questions, so only the search it is handed runs.
const AN_HOUR: Duration = Duration::from_secs(3600);

#[test]
fn a_direct_baseline_without_an_account_is_unknown() {
    let content = PullRequestContent {
        conversation: crate::testing::empty_conversation(),
        reviews: vec![],
        earlier_reviews: 0,
        head: None,
        pending: vec![],
        pending_review_id: None,
    };
    assert!(matches!(
        direct_baseline(&content, None),
        DirectBaseline::Unknown
    ));
    assert!(matches!(
        direct_baseline(&content, Some(&Login::new("octocat"))),
        DirectBaseline::Known(None)
    ));
}

#[test]
fn closing_rejects_an_answer_for_another_repository_or_a_failed_save() {
    let fetching = Fetching::new(
        mpsc::channel().0,
        HeardRequests::new().0,
        Headless::default(),
    );
    let (refreshes, _) = Refreshes::new(
        Intervals {
            status: AN_HOUR,
            repository: AN_HOUR,
            on_screen: AN_HOUR,
        },
        mpsc::channel().1,
        fetching,
        listed(vec![]),
    );
    let context = WriteContext {
        refreshes: &refreshes,
        syncs: &mut Syncs::default(),
        status_due: Instant::now(),
    };
    let item = Item {
        repository: cpython(),
        number: 7,
    };
    let store = Store::stopped();
    let mut board = quiet_board();
    let failure = |repository, board: &mut StatusBoard| {
        let observed = CloseFacts::Issue {
            facts: crate::testing::issue_facts(7),
            activity: crate::facts::activity::ItemActivity {
                number: 7,
                events: vec![],
            },
            duplicate: None,
            repository,
        };
        let error = keep_close(
            board,
            &store,
            &context,
            (
                &item,
                observed,
                Some(OffsetDateTime::now_utc()),
                CloseRowUpdate::Clear,
            ),
        )
        .unwrap_err();
        assert_eq!(error.kind, ErrorKind::WriteOutcomeUnknown);
        error.message
    };
    assert!(failure(crate::testing::gcmon(), &mut board).contains("different item"));
    assert!(failure(cpython(), &mut board).contains("couldn't save the result"));
}

#[test]
fn an_answer_to_a_search_typed_past_changes_nothing() {
    let db = OpenStore::new("github-thread-stale-search");
    let (to_github, incoming) = mpsc::channel();
    let fetching = Fetching::new(
        mpsc::channel().0,
        HeardRequests::new().0,
        Headless::default(),
    );
    let (refreshes, _done) = Refreshes::new(
        Intervals {
            status: AN_HOUR,
            repository: AN_HOUR,
            on_screen: AN_HOUR,
        },
        incoming,
        fetching,
        listed(vec![cpython_settings()]),
    );
    // A query typed after the one GitHub is answering waits in the thread's queue.
    to_github.send(GitHubMessage::Refresh).unwrap();
    to_github
        .send(GitHubMessage::Search(InboxSearchAsk {
            repository: cpython(),
            text: "newer".to_owned(),
            reply: mpsc::channel().0,
        }))
        .unwrap();
    let (script, _asked) = Scripted::new(vec![filter_page(0, &[], None, RATE_LIMIT)]);
    let github = github(script);
    let mut board = quiet_board();
    let mut syncs = Syncs::default();
    let due = Due::starting_at(Instant::now(), refreshes.intervals);

    searched(Searching {
        board: &mut board,
        store: &db.store,
        github: &github,
        queue: &refreshes,
        syncs: &mut syncs,
        due: &due,
        request: &InboxSearchAsk {
            repository: cpython(),
            text: "older".to_owned(),
            reply: mpsc::channel().0,
        },
    })
    .unwrap();

    let answer = db
        .reader
        .read_snapshot(&cpython(), |snapshot| snapshot.inbox_search("older"))
        .unwrap();
    db.close();
    assert!(answer.is_none(), "the newer query's answer alone counts");
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn waiting_writes_go_ahead_of_refresh_and_conversation_reads_in_order() {
    let db = OpenStore::new("github-thread-comment-priority");
    let (to_github, incoming) = mpsc::channel();
    let fetching = Fetching::new(
        mpsc::channel().0,
        HeardRequests::new().0,
        Headless::default(),
    );
    let (refreshes, _) = Refreshes::new(
        Intervals {
            status: AN_HOUR,
            repository: AN_HOUR,
            on_screen: AN_HOUR,
        },
        incoming,
        fetching,
        listed(vec![]),
    );
    let item = |number| Item {
        repository: cpython(),
        number,
    };
    let reply = || mpsc::channel().0;
    to_github.send(GitHubMessage::Refresh).unwrap();
    to_github
        .send(GitHubMessage::FetchUnstored {
            item: item(1),
            reply: mpsc::channel().0,
        })
        .unwrap();
    for number in [2, 3] {
        let comment = WriteAsk {
            item: item(number),
            action: WriteAction::Comment {
                body: "Thanks".to_owned(),
                revision: UnsentRevision::new(1),
                close: None,
            },
            sent_at: OffsetDateTime::now_utc(),
            wait: WriteWait {
                reply: reply(),
                checking: crate::fetching::CheckingWrite::default(),
            },
        };
        to_github
            .send(GitHubMessage::Write(comment, db.reader.clone()))
            .unwrap();
    }
    let (script, _) = Scripted::new(Vec::new());
    let github = github(script);
    let mut syncs = Syncs::default();
    let due = Due::starting_at(Instant::now(), refreshes.intervals);
    let mut turn = || refreshes.next_turn(&github, &mut syncs, due);

    let [
        Turn::Write(first, _),
        Turn::Write(second, _),
        Turn::RefreshNow,
        Turn::FetchUnstored(read, _),
    ] = [turn(), turn(), turn(), turn()]
    else {
        panic!("expected the writes first, then refresh, then read");
    };
    assert_eq!(
        [first.item.number, second.item.number, read.number],
        [2, 3, 1]
    );
    to_github.send(GitHubMessage::Stop).unwrap();
    let late = WriteAsk {
        item: item(4),
        action: WriteAction::Close(crate::fetching::CloseAction::PullRequest),
        sent_at: OffsetDateTime::now_utc(),
        wait: WriteWait {
            reply: reply(),
            checking: crate::fetching::CheckingWrite::default(),
        },
    };
    to_github
        .send(GitHubMessage::Write(late, db.reader.clone()))
        .unwrap();
    assert!(matches!(turn(), Turn::Stop));
    db.close();
}

#[test]
fn a_saved_filter_s_search_queues_between_turns() {
    let db = OpenStore::new("github-thread-filter-search");
    let (to_github, incoming) = mpsc::channel();
    let fetching = Fetching::new(
        mpsc::channel().0,
        HeardRequests::new().0,
        Headless::default(),
    );
    let (refreshes, _done) = Refreshes::new(
        Intervals {
            status: AN_HOUR,
            repository: AN_HOUR,
            on_screen: AN_HOUR,
        },
        incoming,
        fetching,
        listed(vec![cpython_settings()]),
    );
    let mut syncs = Syncs::default();
    syncs.add(cpython());
    let query: FilterQuery = "label:bug".to_owned().try_into().unwrap();
    to_github
        .send(GitHubMessage::FilterSearch {
            repository: cpython(),
            query: query.clone(),
        })
        .unwrap();
    let (script, _asked) = Scripted::new(Vec::new());
    let github = github(script);
    let due = Due::starting_at(Instant::now(), refreshes.intervals);

    let turn = refreshes.next_turn(&github, &mut syncs, due);

    assert!(matches!(turn, Turn::SyncStep), "{turn:?}");
    let open = syncs.activity().unwrap().open.unwrap();
    assert_eq!(open.repository, cpython());
    assert!(
        (syncs.activity().unwrap().elsewhere).is_empty(),
        "the search belongs to the open Repository, ahead of the syncs"
    );
    db.close();
}

#[test]
fn a_saved_filter_s_search_waits_with_the_syncs_for_a_token() {
    let db = OpenStore::new("github-thread-filter-search-no-token");
    let (to_github, incoming) = mpsc::channel();
    let fetching = Fetching::new(
        mpsc::channel().0,
        HeardRequests::new().0,
        Headless::default(),
    );
    let (refreshes, _done) = Refreshes::new(
        Intervals {
            status: Duration::ZERO,
            repository: AN_HOUR,
            on_screen: AN_HOUR,
        },
        incoming,
        fetching,
        listed(vec![cpython_settings()]),
    );
    let mut syncs = Syncs::default();
    syncs.add(cpython());
    to_github
        .send(GitHubMessage::FilterSearch {
            repository: cpython(),
            query: "label:bug".to_owned().try_into().unwrap(),
        })
        .unwrap();
    let mut board = quiet_board();

    let read = refreshes.wait_for_token(&mut board, &db.store, &mut syncs);

    assert!(matches!(read, Some(TokenRead::Due)));
    let open = syncs.activity().unwrap().open.unwrap();
    assert_eq!(open.repository, cpython());
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn pending_comment_checks_skip_other_places_and_report_store_errors() {
    use serde_json::json;
    use time::OffsetDateTime;

    use crate::facts::issue_content::IssueContent;
    use crate::facts::pull_requests::NodeId;
    use crate::fetching::CheckingWrite;
    use crate::github::testing::reply_ok;

    // Non-conversation places persisted in pending_comment_checks are skipped on load.
    let db = OpenStore::new("github-thread-pending-other-place");
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
    db.store
        .save_pending_comment_check(&PendingCommentCheck {
            key: UnsentKey {
                repository: cpython(),
                place: UnsentPlace::SubmitSummary { number: 7 },
            },
            revision: UnsentRevision::new(1),
            subject: NodeId::new("PR_7".to_owned()),
            account: None,
            since: now,
            sent_at: now,
            body: "Summary".to_owned(),
            close: None,
            target: PendingWriteTarget::Conversation,
        })
        .unwrap();
    db.store
        .save_issue_content(
            &cpython(),
            7,
            IssueContent {
                id: Some(NodeId::new("I_7".to_owned())),
                body_html: String::new(),
                comments: vec![],
                earlier_comments: 0,
                events: vec![],
                earlier_events: 0,
                opened_at: None,
            },
        )
        .unwrap();

    let mut board = quiet_board();
    let loaded = ReadBackQueue::load_persisted(&db.store, &mut board);
    assert!(loaded.writes.is_empty());

    // A stopped Store reports its problem when loading, saving, or finishing pending checks.
    let stopped = Store::stopped();
    let from_stopped = ReadBackQueue::load_persisted(&stopped, &mut board);
    assert!(from_stopped.writes.is_empty());

    let fetching = Fetching::new(
        mpsc::channel().0,
        HeardRequests::new().0,
        Headless::default(),
    );
    let (refreshes, _done) = Refreshes::new(
        Intervals {
            status: AN_HOUR,
            repository: AN_HOUR,
            on_screen: AN_HOUR,
        },
        mpsc::channel().1,
        fetching,
        listed(vec![cpython_settings()]),
    );
    let mut syncs = Syncs::default();
    let empty_read_back = reply_ok(
        &json!({
            "data": {"node": {"comments": {
                "nodes": [],
                "pageInfo": {"hasPreviousPage": false, "startCursor": null}
            }}}
        })
        .to_string(),
    );
    let (script, asked) = Scripted::new(vec![empty_read_back]);
    let github = github(script);
    let (reply, answer) = mpsc::channel();
    // A failed Store commit of Sending sends zero mutations and reports the failure (#397).
    let pending = send_write(
        ThreadParts {
            board: &mut board,
            store: &stopped,
            github: &github,
        },
        WriteContext {
            refreshes: &refreshes,
            syncs: &mut syncs,
            status_due: Instant::now(),
        },
        (
            &db.reader,
            WriteAsk {
                item: Item {
                    repository: cpython(),
                    number: 7,
                },
                action: WriteAction::Comment {
                    body: "Lost".to_owned(),
                    revision: UnsentRevision::new(2),
                    close: None,
                },
                sent_at: now,
                wait: WriteWait {
                    reply,
                    checking: CheckingWrite(None),
                },
            },
        ),
    );
    assert!(pending.is_none());
    assert!(asked.try_recv().is_err());
    assert_eq!(
        answer.recv().unwrap().unwrap_err().kind,
        ErrorKind::Internal
    );

    let pending = PendingWrite {
        item: Item {
            repository: cpython(),
            number: 7,
        },
        sent_at: now,
        wait: None,
        read_back: ReadBack::Comment {
            revision: UnsentRevision::new(2),
            subject: NodeId::new("I_7".to_owned()),
            account: None,
            since: now,
            body: "Lost".to_owned(),
            close: None,
        },
    };
    let checked = pending
        .check(super::ActiveWrite {
            parts: ThreadParts {
                board: &mut board,
                store: &stopped,
                github: &github,
            },
            context: &WriteContext {
                refreshes: &refreshes,
                syncs: &mut syncs,
                status_due: Instant::now(),
            },
            reader: &db.reader,
        })
        .unwrap();
    let super::CheckOutcome::Done { result, .. } = checked else {
        panic!("the comment check should finish");
    };
    assert_eq!(result.unwrap_err().message, "Not sent");
    db.close();
}

#[test]
fn loading_draft_edit_checks_skips_one_without_its_pr_node_or_a_readable_store() {
    use time::OffsetDateTime;

    for (name, break_store, subject, refuse_settle) in [
        (
            "github-thread-draft-check-missing-node",
            false,
            "PR_missing",
            false,
        ),
        ("github-thread-draft-check-unreadable", true, "PR_8", false),
        (
            "github-thread-draft-check-settle-refused",
            false,
            "PR_missing",
            true,
        ),
    ] {
        let db = OpenStore::new(name);
        let now = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
        let draft = DraftId::new("PRRC_1");
        db.store
            .save_pending_comment_check(&PendingCommentCheck {
                key: UnsentKey {
                    repository: cpython(),
                    place: UnsentPlace::DraftEdit {
                        draft: draft.clone(),
                    },
                },
                revision: UnsentRevision::new(1),
                subject: NodeId::new(subject.to_owned()),
                account: None,
                since: now,
                sent_at: now,
                body: "Edited draft".to_owned(),
                close: None,
                target: PendingWriteTarget::DraftEdit {
                    draft,
                    review: NodeId::new("PRR_1".to_owned()),
                },
            })
            .unwrap();
        if break_store {
            crate::store::testing::refuse_node_lookup(&db.store);
        }
        if refuse_settle {
            refuse_check_delete(&db.store);
        }
        let mut board = quiet_board();
        let loaded = ReadBackQueue::load_persisted(&db.store, &mut board);

        assert!(loaded.writes.is_empty(), "{name}");
        let left = db.store.pending_comment_checks().unwrap();
        assert_eq!(left.is_empty(), !break_store && !refuse_settle, "{name}");
        db.close();
    }
}

#[test]
fn loading_posted_edit_checks_skips_one_whose_comment_the_store_does_not_hold() {
    use crate::facts::unsent::PostedId;
    use time::OffsetDateTime;

    for (name, break_store, refuse_settle) in [
        ("github-thread-posted-check-missing", false, false),
        ("github-thread-posted-check-unreadable", true, false),
        ("github-thread-posted-check-settle-refused", false, true),
    ] {
        let db = OpenStore::new(name);
        let now = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
        let comment = PostedId::new("IC_gone");
        db.store
            .save_pending_comment_check(&PendingCommentCheck {
                key: UnsentKey {
                    repository: cpython(),
                    place: UnsentPlace::PostedEdit {
                        comment: comment.clone(),
                    },
                },
                revision: UnsentRevision::new(1),
                subject: NodeId::new("I_7".to_owned()),
                account: None,
                since: now,
                sent_at: now,
                body: "Edited".to_owned(),
                close: None,
                target: PendingWriteTarget::PostedEdit { comment },
            })
            .unwrap();
        if break_store {
            crate::store::testing::refuse_posted_lookup(&db.store);
        }
        if refuse_settle {
            refuse_check_delete(&db.store);
        }
        let mut board = quiet_board();
        let loaded = ReadBackQueue::load_persisted(&db.store, &mut board);

        assert!(loaded.writes.is_empty(), "{name}");
        let left = db.store.pending_comment_checks().unwrap();
        assert_eq!(left.is_empty(), !break_store && !refuse_settle, "{name}");
        db.close();
    }
}

#[test]
fn loading_submitted_edit_checks_skips_one_whose_comment_the_store_does_not_hold() {
    use crate::facts::unsent::PostedId;
    use time::OffsetDateTime;

    for (name, break_store, refuse_settle) in [
        ("github-thread-submitted-check-missing", false, false),
        ("github-thread-submitted-check-unreadable", true, false),
        ("github-thread-submitted-check-settle-refused", false, true),
    ] {
        let db = OpenStore::new(name);
        let now = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
        let comment = PostedId::new("PRRC_gone");
        db.store
            .save_pending_comment_check(&PendingCommentCheck {
                key: UnsentKey {
                    repository: cpython(),
                    place: UnsentPlace::SubmittedEdit {
                        comment: comment.clone(),
                    },
                },
                revision: UnsentRevision::new(1),
                subject: NodeId::new("PR_8".to_owned()),
                account: None,
                since: now,
                sent_at: now,
                body: "Edited".to_owned(),
                close: None,
                target: PendingWriteTarget::SubmittedEdit { comment },
            })
            .unwrap();
        if break_store {
            crate::store::testing::refuse_submitted_lookup(&db.store);
        }
        if refuse_settle {
            refuse_check_delete(&db.store);
        }
        let mut board = quiet_board();
        let loaded = ReadBackQueue::load_persisted(&db.store, &mut board);

        assert!(loaded.writes.is_empty(), "{name}");
        let left = db.store.pending_comment_checks().unwrap();
        assert_eq!(left.is_empty(), !break_store && !refuse_settle, "{name}");
        db.close();
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn resolved_close_round_trips_and_local_close_validation_checks_targets() {
    use crate::facts::pull_requests::PrState;
    use crate::facts::unsent::ResolvedClose;

    for target in [
        ResolvedClose::Completed,
        ResolvedClose::NotPlanned,
        ResolvedClose::Duplicate {
            canonical: NodeId::new("I_99".to_owned()),
        },
        ResolvedClose::PullRequest,
    ] {
        assert_eq!(Close::from_resolved(&target).to_resolved(), target);
    }

    let db = OpenStore::new("github-thread-validate-close");
    let mut open_pr = crate::testing::pr_facts(12);
    open_pr.state = PrState::Open;
    let mut closed_pr = crate::testing::pr_facts(13);
    closed_pr.state = PrState::Closed;
    db.store
        .save_pull_requests(&cpython(), vec![open_pr, closed_pr])
        .unwrap();

    let pr12 = Item {
        repository: cpython(),
        number: 12,
    };
    let pr13 = Item {
        repository: cpython(),
        number: 13,
    };
    write::validate_local_close(&db.reader, &pr12, &CloseAction::PullRequest).unwrap();
    assert_eq!(
        write::validate_local_close(&db.reader, &pr13, &CloseAction::PullRequest)
            .unwrap_err()
            .kind,
        ErrorKind::Conflict
    );
    assert_eq!(
        write::validate_local_close(
            &db.reader,
            &pr12,
            &CloseAction::Duplicate {
                repository: cpython(),
                number: 12,
            },
        )
        .unwrap_err()
        .kind,
        ErrorKind::Conflict
    );
    assert_eq!(
        write::validate_local_close(
            &db.reader,
            &pr12,
            &CloseAction::Duplicate {
                repository: cpython(),
                number: 0,
            },
        )
        .unwrap_err()
        .kind,
        ErrorKind::QueryRefused
    );

    let limited = Error::new(
        ErrorKind::RateLimited {
            resets_at: Some(1_700_000_000),
        },
        "Limited",
    );
    assert_eq!(
        error_resets_at(&limited),
        Some(OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap())
    );
    assert_eq!(
        error_resets_at(&Error::new(
            ErrorKind::RateLimited { resets_at: None },
            "Limited",
        )),
        None
    );
    db.close();
}

fn make_refreshes(rx: mpsc::Receiver<GitHubMessage>) -> Refreshes {
    let fetching = Fetching::new(
        mpsc::channel().0,
        HeardRequests::new().0,
        Headless::default(),
    );
    let (refreshes, _done) = Refreshes::new(
        Intervals {
            status: AN_HOUR,
            repository: AN_HOUR,
            on_screen: AN_HOUR,
        },
        rx,
        fetching,
        listed(vec![cpython_settings()]),
    );
    refreshes
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn pending_stop_and_offline_write_guard_work() {
    use crate::fetching::CheckingWrite;
    use crate::github::Unreachable;

    let (tx, rx) = mpsc::channel();
    let refreshes = make_refreshes(rx);
    let mut board = quiet_board();
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
    let mut stop_queue = ReadBackQueue::default();
    assert!(!stop_queue.stop_if_requested(&mut board, &refreshes));
    stop_queue.follow_ups.push_back(PendingFollowUpClose {
        item: Item {
            repository: cpython(),
            number: 7,
        },
        action: CloseAction::Completed,
        sent_at: now,
    });
    assert!(!stop_queue.stop_if_requested(&mut board, &refreshes));
    tx.send(GitHubMessage::Stop).unwrap();
    assert!(stop_queue.stop_if_requested(&mut board, &refreshes));
    tx.send(GitHubMessage::Stopped(Error::new(
        ErrorKind::Internal,
        "Store closed",
    )))
    .unwrap();
    assert!(stop_queue.stop_if_requested(&mut board, &refreshes));

    let db = OpenStore::new("github-thread-offline-write-guard");
    db.store
        .save_pending_comment_close(&PendingCommentClose {
            repository: cpython(),
            number: 7,
            action: CloseAction::Completed,
            sent_at: now,
            phase: PendingClosePhase::Failed {
                message: "Still open".to_owned(),
                resets_at: None,
            },
        })
        .unwrap();

    let mut board = quiet_board();
    let mut queue = ReadBackQueue::load_persisted(&db.store, &mut board);
    assert!(queue.writes.is_empty());
    assert!(queue.follow_ups.is_empty());

    let item = Item {
        repository: cpython(),
        number: 7,
    };
    let mut syncs = Syncs::default();
    let (script, _asked) = Scripted::new(vec![Err(Unreachable::Offline)]);
    let github = github(script);

    // A close write conflicts with an already-queued follow-up close for the same item.
    queue.follow_ups.push_back(PendingFollowUpClose {
        item: item.clone(),
        action: CloseAction::Completed,
        sent_at: now,
    });
    let (reply1, answer1) = mpsc::channel();
    queue.write(
        ThreadParts {
            board: &mut board,
            store: &db.store,
            github: &github,
        },
        WriteContext {
            refreshes: &refreshes,
            syncs: &mut syncs,
            status_due: Instant::now(),
        },
        (
            &db.reader,
            WriteAsk {
                item: item.clone(),
                action: WriteAction::Close(CloseAction::Completed),
                sent_at: now,
                wait: WriteWait {
                    reply: reply1,
                    checking: CheckingWrite(None),
                },
            },
        ),
    );
    assert_eq!(
        answer1.recv().unwrap().unwrap_err().kind,
        ErrorKind::WriteOutcomeUnknown
    );

    // While offline with a pending read-back, a new write on another item is refused as Offline.
    queue.writes.push_back(PendingWrite {
        item,
        sent_at: now,
        wait: None,
        read_back: ReadBack::Close {
            subject: NodeId::new("I_7".to_owned()),
            close: Close::PullRequest,
            comment_close: None,
        },
    });
    board.set(crate::status::Status::from(crate::status::Account::Offline));
    let (reply2, answer2) = mpsc::channel();
    queue.write(
        ThreadParts {
            board: &mut board,
            store: &db.store,
            github: &github,
        },
        WriteContext {
            refreshes: &refreshes,
            syncs: &mut syncs,
            status_due: Instant::now(),
        },
        (
            &db.reader,
            WriteAsk {
                item: Item {
                    repository: cpython(),
                    number: 8,
                },
                action: WriteAction::Close(CloseAction::Completed),
                sent_at: now,
                wait: WriteWait {
                    reply: reply2,
                    checking: CheckingWrite(None),
                },
            },
        ),
    );
    assert_eq!(
        answer2.recv().unwrap().unwrap_err().kind,
        ErrorKind::Offline
    );
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn follow_up_close_queue_handles_unknown_offline_and_store_errors() {
    use crate::github::Unreachable;

    let (_tx, rx) = mpsc::channel();
    let refreshes = make_refreshes(rx);
    let db = OpenStore::new("github-thread-follow-up-errors");
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
    db.store
        .save_issues(&cpython(), vec![crate::testing::issue_facts(7)])
        .unwrap();
    db.store
        .save_issue_content(
            &cpython(),
            7,
            IssueContent {
                id: Some(NodeId::new("I_7".to_owned())),
                body_html: String::new(),
                comments: vec![],
                earlier_comments: 0,
                events: vec![],
                earlier_events: 0,
                opened_at: None,
            },
        )
        .unwrap();

    let item = Item {
        repository: cpython(),
        number: 7,
    };
    let mut board = quiet_board();
    let mut queue = ReadBackQueue::default();
    let mut syncs = Syncs::default();
    let (script, _asked) = Scripted::new(vec![
        Err(Unreachable::WriteOutcomeUnknown),
        Err(Unreachable::Offline),
    ]);
    let github = github(script);

    // Continuing a follow-up close that gets WriteOutcomeUnknown queues ReadBack::Close.
    queue.follow_ups.push_back(PendingFollowUpClose {
        item: item.clone(),
        action: CloseAction::Completed,
        sent_at: now,
    });
    assert!(queue.continue_next_close(
        ThreadParts {
            board: &mut board,
            store: &db.store,
            github: &github,
        },
        WriteContext {
            refreshes: &refreshes,
            syncs: &mut syncs,
            status_due: Instant::now(),
        },
        &db.reader,
    ));
    assert_eq!(queue.writes.len(), 1);

    // Continuing a follow-up close that hits Offline reports the global failure.
    queue.writes.clear();
    queue.follow_ups.push_back(PendingFollowUpClose {
        item: item.clone(),
        action: CloseAction::Completed,
        sent_at: now,
    });
    assert!(queue.continue_next_close(
        ThreadParts {
            board: &mut board,
            store: &db.store,
            github: &github,
        },
        WriteContext {
            refreshes: &refreshes,
            syncs: &mut syncs,
            status_due: Instant::now(),
        },
        &db.reader,
    ));
    assert!(board.is_offline());

    // Refusing the Sending close commit returns Internal without calling transport or overwriting state.
    crate::store::testing::refuse_sending_close(&db.store);
    let err = send_close_action(
        ThreadParts {
            board: &mut board,
            store: &db.store,
            github: &github,
        },
        &WriteContext {
            refreshes: &refreshes,
            syncs: &mut syncs,
            status_due: Instant::now(),
        },
        &db.reader,
        (
            &item,
            CloseAction::Completed,
            now,
            super::CloseTracked::Tracked,
        ),
    )
    .err()
    .unwrap();
    assert_eq!(err.kind, ErrorKind::Internal);

    // A resolve_close failure calls record_failure, which reports any Store error on the board.
    let err = send_close_action(
        ThreadParts {
            board: &mut board,
            store: &db.store,
            github: &github,
        },
        &WriteContext {
            refreshes: &refreshes,
            syncs: &mut syncs,
            status_due: Instant::now(),
        },
        &db.reader,
        (
            &item,
            CloseAction::Duplicate {
                repository: cpython(),
                number: 7,
            },
            now,
            super::CloseTracked::Tracked,
        ),
    )
    .err()
    .unwrap();
    assert_eq!(err.kind, ErrorKind::Conflict);
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn online_write_drains_pending_read_backs_first() {
    use crate::fetching::CheckingWrite;
    use crate::github::testing::reply_ok;
    use serde_json::json;

    let (_tx, rx) = mpsc::channel();
    let refreshes = make_refreshes(rx);
    let db = OpenStore::new("github-thread-drain-read-backs");
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
    let empty_read_back = reply_ok(
        &json!({
            "data": {"node": {"comments": {
                "nodes": [],
                "pageInfo": {"hasPreviousPage": false, "startCursor": null}
            }}}
        })
        .to_string(),
    );
    let (script, asked) = Scripted::new(vec![empty_read_back]);
    let github = github(script);
    let mut board = quiet_board();
    let mut syncs = Syncs::default();
    let mut queue = ReadBackQueue::default();
    queue.writes.push_back(PendingWrite {
        item: Item {
            repository: cpython(),
            number: 7,
        },
        sent_at: now,
        wait: None,
        read_back: ReadBack::Comment {
            revision: UnsentRevision::new(1),
            subject: NodeId::new("I_7".to_owned()),
            account: None,
            since: now,
            body: "Waiting".to_owned(),
            close: None,
        },
    });
    let (reply, answer) = mpsc::channel();
    queue.write(
        ThreadParts {
            board: &mut board,
            store: &db.store,
            github: &github,
        },
        WriteContext {
            refreshes: &refreshes,
            syncs: &mut syncs,
            status_due: Instant::now(),
        },
        (
            &db.reader,
            WriteAsk {
                item: Item {
                    repository: cpython(),
                    number: 8,
                },
                action: WriteAction::Close(CloseAction::Completed),
                sent_at: now,
                wait: WriteWait {
                    reply,
                    checking: CheckingWrite(None),
                },
            },
        ),
    );
    assert!(queue.writes.is_empty());
    assert_eq!(asked.recv().unwrap().0, "ReadBackComment");
    // Item 8 has no stored node ID, so the write fails locally after draining #7's read-back.
    assert_eq!(
        answer.recv().unwrap().unwrap_err().kind,
        ErrorKind::Conflict
    );
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_prs_later_viewed_pages_run_as_turns_and_save_only_the_complete_snapshot() {
    let db = OpenStore::new("github-thread-viewed");
    let item = Item {
        repository: cpython(),
        number: 7,
    };
    let head = "1111111111111111111111111111111111111111";
    let first = viewed_conversation(head, &[("a.py", "VIEWED")], Some("c1"));
    let second = files_page(
        head,
        json!([{ "path": "b.py", "viewerViewedState": "DISMISSED" }]),
        Some("c2"),
        RATE_LIMIT,
    );
    let third = files_page(
        head,
        json!([{ "path": "c.py", "viewerViewedState": "UNVIEWED" }]),
        None,
        RATE_LIMIT,
    );
    let (script, asked) = Scripted::new(vec![first, second, third]);
    let github = github(script);
    let (_to_github, incoming) = mpsc::channel();
    let fetching = Fetching::new(
        mpsc::channel().0,
        HeardRequests::new().0,
        Headless::default(),
    );
    let (refreshes, _done) = Refreshes::new(
        Intervals {
            status: AN_HOUR,
            repository: AN_HOUR,
            on_screen: AN_HOUR,
        },
        incoming,
        fetching,
        listed(vec![cpython_settings()]),
    );
    let mut board = quiet_board();
    let mut syncs = Syncs::default();
    let fetched = Fetched::PullRequest(item);
    {
        let read = Reading {
            github: &github,
            queue: &refreshes,
            syncs: &syncs,
        };
        read_conversation(&mut board, &db.store, &read, &fetched).unwrap();
    }

    assert_eq!(
        db.reader.pull_request_viewed(&cpython(), 7).unwrap(),
        None,
        "a partial first page isn't saved"
    );
    let due = Due::starting_at(Instant::now(), refreshes.intervals);
    let turn = refreshes.next_turn(&github, &mut syncs, due);
    let Turn::ViewedPage(job) = turn else {
        panic!("expected a Viewed page turn, got {turn:?}");
    };
    {
        let read = Reading {
            github: &github,
            queue: &refreshes,
            syncs: &syncs,
        };
        read_viewed_page(&mut board, &db.store, &read, job).unwrap();
    }
    assert_eq!(
        db.reader.pull_request_viewed(&cpython(), 7).unwrap(),
        None,
        "a middle page keeps the snapshot open"
    );
    let turn = refreshes.next_turn(&github, &mut syncs, due);
    let Turn::ViewedPage(job) = turn else {
        panic!("expected a second Viewed page turn, got {turn:?}");
    };
    let read = Reading {
        github: &github,
        queue: &refreshes,
        syncs: &syncs,
    };
    read_viewed_page(&mut board, &db.store, &read, job).unwrap();

    assert_eq!(
        db.reader.pull_request_viewed(&cpython(), 7).unwrap(),
        Some(viewed_snapshot(
            head,
            &[
                ("a.py", Viewed::Viewed),
                ("b.py", Viewed::ChangedSinceViewed),
                ("c.py", Viewed::Unviewed),
            ]
        ))
    );
    let asked: Vec<(String, Value)> = asked.try_iter().collect();
    assert_eq!(asked[0].0, "FetchPullRequestContent");
    assert_eq!(asked[1].0, "FetchPullRequestFiles");
    assert_eq!(asked[1].1["after"], json!("c1"));
    assert_eq!(asked[2].0, "FetchPullRequestFiles");
    assert_eq!(asked[2].1["after"], json!("c2"));
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_later_viewed_page_that_fails_leaves_the_last_complete_snapshot_readable() {
    let db = OpenStore::new("github-thread-viewed-fails");
    let item = Item {
        repository: cpython(),
        number: 7,
    };
    let head = "1111111111111111111111111111111111111111";
    let old = ViewedSnapshot {
        head: CommitSha::parse(head).unwrap(),
        files: BTreeMap::from([("a.py".to_owned(), Viewed::Viewed)]),
    };
    db.store
        .save_pull_request_content(
            &cpython(),
            7,
            (
                crate::workbench::pr_view::testing::reviewed(),
                OffsetDateTime::UNIX_EPOCH,
            ),
        )
        .unwrap();
    db.store
        .save_pull_request_viewed(&cpython(), 7, old.clone())
        .unwrap();
    let first = viewed_conversation(head, &[("a.py", "UNVIEWED")], Some("c1"));
    let failing = pull_request_missing();
    let (script, _asked) = Scripted::new(vec![first, failing]);
    let github = github(script);
    let (_to_github, incoming) = mpsc::channel();
    let fetching = Fetching::new(
        mpsc::channel().0,
        HeardRequests::new().0,
        Headless::default(),
    );
    let (refreshes, _done) = Refreshes::new(
        Intervals {
            status: AN_HOUR,
            repository: AN_HOUR,
            on_screen: AN_HOUR,
        },
        incoming,
        fetching,
        listed(vec![cpython_settings()]),
    );
    let mut board = quiet_board();
    let mut syncs = Syncs::default();
    let fetched = Fetched::PullRequest(item);
    {
        let read = Reading {
            github: &github,
            queue: &refreshes,
            syncs: &syncs,
        };
        read_conversation(&mut board, &db.store, &read, &fetched).unwrap();
    }
    let due = Due::starting_at(Instant::now(), refreshes.intervals);
    let turn = refreshes.next_turn(&github, &mut syncs, due);
    let Turn::ViewedPage(job) = turn else {
        panic!("expected a Viewed page turn, got {turn:?}");
    };
    let read = Reading {
        github: &github,
        queue: &refreshes,
        syncs: &syncs,
    };
    read_viewed_page(&mut board, &db.store, &read, job).unwrap();

    assert_eq!(
        db.reader.pull_request_viewed(&cpython(), 7).unwrap(),
        Some(old)
    );
    assert!(refreshes.pending_viewed.borrow().is_empty());
    db.close();
}

#[test]
fn a_newer_read_replaces_a_pending_viewed_walk_and_a_complete_one_forgets_it() {
    let db = OpenStore::new("github-thread-viewed-replace");
    let item = Item {
        repository: cpython(),
        number: 7,
    };
    let head = "1111111111111111111111111111111111111111";
    let first = viewed_conversation(head, &[("a.py", "VIEWED")], Some("c1"));
    let second = viewed_conversation(head, &[("b.py", "UNVIEWED")], Some("c2"));
    let complete = viewed_conversation(head, &[("c.py", "DISMISSED")], None);
    let (script, _asked) = Scripted::new(vec![first, second, complete]);
    let github = github(script);
    let (_to_github, incoming) = mpsc::channel();
    let fetching = Fetching::new(
        mpsc::channel().0,
        HeardRequests::new().0,
        Headless::default(),
    );
    let (refreshes, _done) = Refreshes::new(
        Intervals {
            status: AN_HOUR,
            repository: AN_HOUR,
            on_screen: AN_HOUR,
        },
        incoming,
        fetching,
        listed(vec![cpython_settings()]),
    );
    let mut board = quiet_board();
    let syncs = Syncs::default();
    let fetched = Fetched::PullRequest(item);
    let read = Reading {
        github: &github,
        queue: &refreshes,
        syncs: &syncs,
    };

    read_conversation(&mut board, &db.store, &read, &fetched).unwrap();
    assert_eq!(refreshes.pending_viewed.borrow().len(), 1);
    read_conversation(&mut board, &db.store, &read, &fetched).unwrap();
    assert_eq!(refreshes.pending_viewed.borrow().len(), 1);
    assert_eq!(
        db.reader.pull_request_viewed(&cpython(), 7).unwrap(),
        None,
        "a partial read saves no snapshot"
    );
    read_conversation(&mut board, &db.store, &read, &fetched).unwrap();

    assert!(refreshes.pending_viewed.borrow().is_empty());
    assert_eq!(
        db.reader.pull_request_viewed(&cpython(), 7).unwrap(),
        Some(ViewedSnapshot {
            head: CommitSha::parse(head).unwrap(),
            files: BTreeMap::from([("c.py".to_owned(), Viewed::ChangedSinceViewed)]),
        })
    );
    db.close();
}

#[test]
fn a_failed_conversation_save_keeps_the_pending_viewed_walk() {
    let db = OpenStore::new("github-thread-viewed-save-failed-keeps-walk");
    let item = Item {
        repository: cpython(),
        number: 7,
    };
    let head = "1111111111111111111111111111111111111111";
    let first = viewed_conversation(head, &[("a.py", "VIEWED")], Some("c1"));
    let failing = viewed_conversation(head, &[("bad.py", "VIEWED")], None);
    let (script, _asked) = Scripted::new(vec![first, failing]);
    let github = github(script);
    let (_to_github, incoming) = mpsc::channel();
    let fetching = Fetching::new(
        mpsc::channel().0,
        HeardRequests::new().0,
        Headless::default(),
    );
    let (refreshes, _done) = Refreshes::new(
        Intervals {
            status: AN_HOUR,
            repository: AN_HOUR,
            on_screen: AN_HOUR,
        },
        incoming,
        fetching,
        listed(vec![cpython_settings()]),
    );
    let mut board = quiet_board();
    let syncs = Syncs::default();
    let fetched = Fetched::PullRequest(item);
    let read = Reading {
        github: &github,
        queue: &refreshes,
        syncs: &syncs,
    };
    read_conversation(&mut board, &db.store, &read, &fetched).unwrap();
    assert_eq!(refreshes.pending_viewed.borrow().len(), 1);
    refuse_bad_viewed_file(&db.store);

    read_conversation(&mut board, &db.store, &read, &fetched).unwrap();

    assert_eq!(
        refreshes.pending_viewed.borrow().len(),
        1,
        "a store failure doesn't drop the earlier walk"
    );
    assert_eq!(db.reader.pull_request_viewed(&cpython(), 7).unwrap(), None);
    db.close();
}

#[test]
fn a_repeated_viewed_cursor_stops_without_saving() {
    let db = OpenStore::new("github-thread-viewed-cursor");
    let item = Item {
        repository: cpython(),
        number: 7,
    };
    let head = "1111111111111111111111111111111111111111";
    let first = viewed_conversation(head, &[("a.py", "VIEWED")], Some("c1"));
    let repeated = files_page(
        head,
        json!([{ "path": "b.py", "viewerViewedState": "UNVIEWED" }]),
        Some("c1"),
        RATE_LIMIT,
    );
    let (script, _asked) = Scripted::new(vec![first, repeated]);
    let github = github(script);
    let (_to_github, incoming) = mpsc::channel();
    let fetching = Fetching::new(
        mpsc::channel().0,
        HeardRequests::new().0,
        Headless::default(),
    );
    let (refreshes, _done) = Refreshes::new(
        Intervals {
            status: AN_HOUR,
            repository: AN_HOUR,
            on_screen: AN_HOUR,
        },
        incoming,
        fetching,
        listed(vec![cpython_settings()]),
    );
    let mut board = quiet_board();
    let mut syncs = Syncs::default();
    let fetched = Fetched::PullRequest(item);
    {
        let read = Reading {
            github: &github,
            queue: &refreshes,
            syncs: &syncs,
        };
        read_conversation(&mut board, &db.store, &read, &fetched).unwrap();
    }
    let due = Due::starting_at(Instant::now(), refreshes.intervals);
    let turn = refreshes.next_turn(&github, &mut syncs, due);
    let Turn::ViewedPage(job) = turn else {
        panic!("expected a Viewed page turn, got {turn:?}");
    };
    let read = Reading {
        github: &github,
        queue: &refreshes,
        syncs: &syncs,
    };
    read_viewed_page(&mut board, &db.store, &read, job).unwrap();

    assert!(refreshes.pending_viewed.borrow().is_empty());
    assert_eq!(db.reader.pull_request_viewed(&cpython(), 7).unwrap(), None);
    db.close();
}

#[test]
fn a_viewed_snapshot_the_store_cannot_save_is_reported() {
    let db = OpenStore::new("github-thread-viewed-save-fails");
    let item = Item {
        repository: cpython(),
        number: 7,
    };
    let head = "1111111111111111111111111111111111111111";
    let first = viewed_conversation(head, &[("a.py", "VIEWED")], Some("c1"));
    let second = files_page(
        head,
        json!([{ "path": "bad.py", "viewerViewedState": "VIEWED" }]),
        None,
        RATE_LIMIT,
    );
    let (script, _asked) = Scripted::new(vec![first, second]);
    let github = github(script);
    let (_to_github, incoming) = mpsc::channel();
    let fetching = Fetching::new(
        mpsc::channel().0,
        HeardRequests::new().0,
        Headless::default(),
    );
    let (refreshes, _done) = Refreshes::new(
        Intervals {
            status: AN_HOUR,
            repository: AN_HOUR,
            on_screen: AN_HOUR,
        },
        incoming,
        fetching,
        listed(vec![cpython_settings()]),
    );
    let mut board = quiet_board();
    let mut syncs = Syncs::default();
    let fetched = Fetched::PullRequest(item);
    {
        let read = Reading {
            github: &github,
            queue: &refreshes,
            syncs: &syncs,
        };
        read_conversation(&mut board, &db.store, &read, &fetched).unwrap();
    }
    refuse_bad_viewed_file(&db.store);
    let due = Due::starting_at(Instant::now(), refreshes.intervals);
    let turn = refreshes.next_turn(&github, &mut syncs, due);
    let Turn::ViewedPage(job) = turn else {
        panic!("expected a Viewed page turn, got {turn:?}");
    };
    let read = Reading {
        github: &github,
        queue: &refreshes,
        syncs: &syncs,
    };
    read_viewed_page(&mut board, &db.store, &read, job).unwrap();

    assert_eq!(db.reader.pull_request_viewed(&cpython(), 7).unwrap(), None);
    db.close();
}

#[test]
fn a_viewed_page_that_fails_for_all_of_github_reports_the_problem_and_stops() {
    let db = OpenStore::new("github-thread-viewed-offline");
    let item = Item {
        repository: cpython(),
        number: 7,
    };
    let head = "1111111111111111111111111111111111111111";
    let first = viewed_conversation(head, &[("a.py", "VIEWED")], Some("c1"));
    let (to_github, incoming) = mpsc::channel();
    let transport = RepliesThenStop {
        replies: RefCell::new(VecDeque::from([first, Err(Unreachable::Offline)])),
        stop: to_github,
    };
    let github = github(transport);
    let read = github.pull_request_content(&cpython(), 7).unwrap();
    let ViewedRead::Partial(walk) = read.viewed else {
        panic!("no first page walk: {:?}", read.viewed);
    };
    let fetching = Fetching::new(
        mpsc::channel().0,
        HeardRequests::new().0,
        Headless::default(),
    );
    let (refreshes, _done) = Refreshes::new(
        Intervals {
            status: AN_HOUR,
            repository: AN_HOUR,
            on_screen: AN_HOUR,
        },
        incoming,
        fetching,
        listed(vec![cpython_settings()]),
    );
    refreshes
        .pending_viewed
        .borrow_mut()
        .push_back(ViewedJob { item, walk });
    let mut board = quiet_board();
    let connected = Connected {
        github,
        syncs: Syncs::default(),
    };

    run_watch(&mut board, (&db.store, &db.reader), &refreshes, connected);

    assert!(matches!(board.status().account, Account::Offline));
    assert!(refreshes.pending_viewed.borrow().is_empty());
    db.close();
}

#[derive(Debug)]
struct RepliesThenStop {
    replies: RefCell<VecDeque<Result<Reply, Unreachable>>>,
    stop: mpsc::Sender<GitHubMessage>,
}

impl Transport for RepliesThenStop {
    fn post(&self, _: &Token, _: &Request<'_>) -> Result<Reply, Unreachable> {
        let reply = self
            .replies
            .borrow_mut()
            .pop_front()
            .expect("a reply for each request");
        if self.replies.borrow().is_empty() {
            self.stop
                .send(GitHubMessage::Stop)
                .map_err(|_closed| Unreachable::Offline)?;
        }
        reply
    }
}

#[test]
fn keeping_a_prs_conversation_also_keeps_its_checks() {
    let db = OpenStore::new("github-thread-checks");
    let item = Item {
        repository: cpython(),
        number: 7,
    };
    let content = crate::workbench::pr_view::testing::reviewed();
    let checks = PrChecks {
        head: content.head.clone().unwrap(),
        headline: "Fix the crash".to_owned(),
        parents: 1,
        state: Some(CiState::Pending),
        checks: vec![Check {
            name: "Tests / Ubuntu".to_owned(),
            outcome: CheckOutcome::Running,
            details_url: None,
            started_at: None,
            completed_at: None,
        }],
    };
    let mut board = quiet_board();
    let keep = |board: &mut StatusBoard, checks: ChecksRead| {
        keep_conversation(
            board,
            &db.store,
            &item,
            Content::PullRequest(Box::new((
                crate::workbench::pr_view::testing::reviewed(),
                OffsetDateTime::UNIX_EPOCH,
                MergeObservation::default(),
                checks,
                ViewedRead::Unknown,
            ))),
        )
    };

    assert!(!matches!(
        keep(&mut board, ChecksRead::Known(checks.clone())),
        Kept::Failed
    ));
    assert_eq!(
        db.reader.pull_request_checks(&cpython(), 7).unwrap(),
        Some(checks.clone())
    );
    assert!(!matches!(
        keep(&mut board, ChecksRead::NotAsked),
        Kept::Failed
    ));
    assert_eq!(
        db.reader.pull_request_checks(&cpython(), 7).unwrap(),
        Some(checks.clone())
    );
    assert!(!matches!(
        keep(&mut board, ChecksRead::Unavailable),
        Kept::Failed
    ));
    assert_eq!(db.reader.pull_request_checks(&cpython(), 7).unwrap(), None);
    db.close();
}

#[test]
fn standing_no_author_changes_no_latest_review() {
    let mut facts = crate::testing::pr_facts(7);
    facts.latest_reviews = vec![crate::facts::pull_requests::LatestReview {
        author: Login::new("someone"),
        state: crate::facts::pull_requests::ReviewState::Commented,
    }];
    stand_latest_review(
        &mut facts,
        None,
        crate::facts::pull_requests::ReviewState::Approved,
    );
    assert_eq!(facts.latest_reviews.len(), 1);
    assert_eq!(
        facts.latest_reviews[0].state,
        crate::facts::pull_requests::ReviewState::Commented,
        "no author is known, so nothing stands"
    );
}
