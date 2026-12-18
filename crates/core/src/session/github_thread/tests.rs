//! The GitHub thread's own turns: what it does with a typed search's answer (#465).

use std::sync::mpsc;
use std::time::Duration;

use super::*;
use crate::facts::checks::{Check, CheckOutcome, PrChecks};
use crate::facts::pull_requests::CiState;
use crate::github::pull_request_content::ChecksRead;
use crate::github::testing::{RATE_LIMIT, Scripted, filter_page, github};
use crate::mirror::HeardRequests;
use crate::status::testing::quiet_board;
use crate::store::testing::OpenStore;
use crate::testing::{cpython, cpython_settings, listed};

/// An hour between each of the thread's questions, so only the search it is handed runs.
const AN_HOUR: Duration = Duration::from_secs(3600);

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
                checking: Default::default(),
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
            checking: Default::default(),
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
        .check(
            ThreadParts {
                board: &mut board,
                store: &stopped,
                github: &github,
            },
            &WriteContext {
                refreshes: &refreshes,
                syncs: &mut syncs,
                status_due: Instant::now(),
            },
            &db.reader,
        )
        .unwrap();
    let super::CheckOutcome::Done { result, .. } = checked else {
        panic!("the comment check should finish");
    };
    assert_eq!(result.unwrap_err().message, "Not sent");
    db.close();
}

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
        (&item, CloseAction::Completed, now, true),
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
            true,
        ),
    )
    .err()
    .unwrap();
    assert_eq!(err.kind, ErrorKind::Conflict);
    db.close();
}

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
            ))),
        )
    };

    assert!(keep(&mut board, ChecksRead::Known(checks.clone())).is_some());
    assert_eq!(
        db.reader.pull_request_checks(&cpython(), 7).unwrap(),
        Some(checks.clone())
    );
    assert!(keep(&mut board, ChecksRead::NotAsked).is_some());
    assert_eq!(
        db.reader.pull_request_checks(&cpython(), 7).unwrap(),
        Some(checks.clone())
    );
    assert!(keep(&mut board, ChecksRead::Unavailable).is_some());
    assert_eq!(db.reader.pull_request_checks(&cpython(), 7).unwrap(), None);
    db.close();
}
