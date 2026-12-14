//! The GitHub thread's own turns: what it does with a typed search's answer (#465).

use std::sync::mpsc;
use std::time::Duration;

use super::*;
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
            (&item, observed, Some(OffsetDateTime::now_utc())),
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
    use crate::github::Unreachable;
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
            since: now,
            body: "Summary".to_owned(),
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
    let (script, _asked) =
        Scripted::new(vec![Err(Unreachable::WriteOutcomeUnknown), empty_read_back]);
    let github = github(script);
    let (reply, _answer) = mpsc::channel();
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
                },
                sent_at: now,
                wait: WriteWait {
                    reply,
                    checking: CheckingWrite(None),
                },
            },
        ),
    )
    .expect("uncertain write queues a read-back even when persisting the check fails");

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
        )
        .unwrap();
    assert_eq!(checked.unwrap_err().message, "Not sent");
    db.close();
}
