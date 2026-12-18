use std::sync::mpsc::Receiver;

use serde_json::{Value, json};

use super::*;
use crate::facts::issue_content::IssueContent;
use crate::facts::pull_request_content::{Resolution, ThreadId, ThreadPermissions, ThreadState};
use crate::facts::pull_requests::NodeId;
use crate::github::testing::{
    COMMENT_ID, RATE_LIMIT, Scripted, answer, fine_grained_token, github, pr_content,
    pull_request_answer, replied, reply_ok, thanks,
};
use crate::github::{Grant, Reply, Unreachable};
use crate::latest;
use crate::read_only::TokenSeen;
use crate::status::Change;
use crate::status::testing::{changes_board, quiet_board};
use crate::store::testing::OpenStore;
use crate::testing::{cpython, empty_conversation, gcmon, listed, listing};
use crate::token::TokenKind;

/// GitHub's answer to a comment it made.
fn comment_made() -> Value {
    json!({ "addComment": { "commentEdge": { "node": { "id": "IC_1" } } } })
}

/// A client whose transport answers one write with [`comment_made`], and what it was sent.
fn answering_once() -> (GitHub, Receiver<(String, Value)>) {
    let (transport, asked) = Scripted::new(vec![answer(comment_made(), RATE_LIMIT)]);
    (github(transport), asked)
}

/// A read of an item whose ID GitHub gave as `id`, or of one kept from before Tsugiki asked.
fn read_with(id: Option<&str>) -> IssueContent {
    IssueContent {
        id: id.map(|id| NodeId::new(id.to_owned())),
        ..empty_conversation()
    }
}

/// A store that has read item #7 of CPython, whose ID is `I_7`, and item #7 of gcmon, whose ID is `I_gcmon`.
fn has_read_both(name: &str) -> OpenStore {
    let db = OpenStore::new(name);
    let read = |repository: &RepositoryName, id| {
        db.store
            .save_issue_content(repository, 7, read_with(Some(id)))
    };
    read(&cpython(), "I_7").unwrap();
    read(&gcmon(), "I_gcmon").unwrap();
    db
}

/// "Thanks" to item `number` of `repository`.
fn thanks_to(repository: RepositoryName, number: u32) -> ItemWrite<'static> {
    ItemWrite {
        repository,
        number,
        write: thanks(),
        selection: COMMENT_ID,
    }
}

/// `repository`'s settings once the user chose Read-only for it.
fn chosen_read_only(repository: RepositoryName) -> RepositorySettings {
    RepositorySettings {
        read_only: true,
        ..RepositorySettings::new(repository)
    }
}

fn send_quiet<D: DeserializeOwned>(
    github: &GitHub,
    settings: &LatestReader<SettingsView>,
    db: &OpenStore,
    item_write: ItemWrite<'_>,
) -> Result<Sent<D>, SendFailure> {
    let mut board = quiet_board();
    let mut env = WriteEnv {
        github,
        settings,
        store: &db.store,
        reader: &db.reader,
        board: &mut board,
    };
    send(&mut env, item_write)
}

#[test]
fn a_write_to_a_repository_the_user_chose_read_only_for_since_the_control_showed_says_why_and_sends_nothing()
 {
    let db = has_read_both("write-chosen-read-only");
    let (github, asked) = answering_once();
    let (mut settings, view) = latest::channel(listing(vec![RepositorySettings::new(cpython())]));
    settings.set(&listing(vec![chosen_read_only(cpython())]));

    let sent = send_quiet::<Value>(&github, &view, &db, thanks_to(cpython(), 7));

    let problem = sent.unwrap_err().problem();
    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(
        problem.message,
        "Tsugiki sent nothing, as you chose Read-only in python/cpython's settings."
    );
    assert!(asked.try_recv().is_err());
    db.close();
}

#[test]
fn a_write_to_a_repository_the_store_marks_read_only_for_the_token_says_why_and_sends_nothing() {
    let db = has_read_both("write-token-read-only");
    let token = TokenSeen {
        kind: TokenKind::Classic,
        expires: None,
    };
    assert!(db.store.mark_read_only(token, &cpython()).unwrap());
    let (github, asked) = answering_once();

    let sent = send_quiet::<Value>(&github, &listed(vec![]), &db, thanks_to(cpython(), 7));

    let problem = sent.unwrap_err().problem();
    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(
        problem.message,
        "Tsugiki sent nothing, as your token can't write to python/cpython."
    );
    assert!(asked.try_recv().is_err());
    db.close();
}

#[test]
fn a_write_to_a_writable_repository_names_the_item_by_the_id_its_last_read_gave_there() {
    let db = has_read_both("write-writable");
    let (github, asked) = answering_once();
    let settings = listed(vec![chosen_read_only(cpython())]);

    let answered: Value = send_quiet(&github, &settings, &db, thanks_to(gcmon(), 7))
        .unwrap()
        .answer;

    assert_eq!(answered["addComment"], comment_made()["addComment"]);
    let input = json!({ "input": { "subjectId": "I_gcmon", "body": "Thanks" } });
    assert_eq!(asked.recv().unwrap(), ("AddComment".to_owned(), input));
    db.close();
}

#[test]
fn the_recording_path_reads_the_fixture_pr_and_posts_to_its_node() {
    let folder = crate::testing::temp_path("record-fixture-comment");
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("store.db");
    let pull_request = pr_content(&json!({}));
    let (transport, asked) = Scripted::new(vec![
        pull_request_answer(pull_request, RATE_LIMIT),
        answer(
            json!({ "addComment": { "commentEdge": { "node": {
                "fullDatabaseId": "85",
                "createdAt": "2026-11-01T09:00:00Z",
                "bodyHTML": "<p>Hello</p>",
                "isMinimized": false,
            } } } }),
            RATE_LIMIT,
        ),
    ]);
    record_fixture_comment(&github(transport), &path).unwrap();
    let (read, variables) = asked.recv().unwrap();
    assert_eq!(read, "FetchPullRequestContent");
    assert_eq!(variables["number"], 1173);
    let (write, variables) = asked.recv().unwrap();
    assert_eq!(write, "AddComment");
    assert_eq!(variables["input"]["subjectId"], "PR_1");
}

#[test]
fn a_write_to_an_item_the_store_has_no_id_for_says_to_open_it_again_and_sends_nothing() {
    let db = has_read_both("write-unread");
    db.store
        .save_issue_content(&cpython(), 8, read_with(None))
        .unwrap();

    for number in [8, 9] {
        let (github, asked) = answering_once();
        let sent = send_quiet::<Value>(&github, &listed(vec![]), &db, thanks_to(cpython(), number));

        let problem = sent.unwrap_err().problem();
        assert_eq!(problem.kind, ErrorKind::Conflict);
        assert_eq!(
            problem.message,
            format!(
                "Tsugiki sent nothing, as it hasn't read #{number} of python/cpython from GitHub yet. \
                 Open it again, and send once it has."
            )
        );
        assert!(asked.try_recv().is_err());
    }
    db.close();
}

#[test]
fn the_fixture_recorder_reports_an_unconfirmed_or_refused_write() {
    let folder = crate::testing::temp_path("record-unconfirmed-comment");
    std::fs::create_dir_all(&folder).unwrap();
    let (transport, _) = Scripted::new(vec![
        pull_request_answer(pr_content(&json!({})), RATE_LIMIT),
        Err(crate::github::Unreachable::WriteOutcomeUnknown),
    ]);
    let result = record_fixture_comment(&github(transport), &folder.join("store.db"));
    assert_eq!(result.unwrap_err().kind, ErrorKind::WriteOutcomeUnknown);

    let (refused, _) = Scripted::new(vec![
        pull_request_answer(pr_content(&json!({})), RATE_LIMIT),
        replied(403, "Forbidden"),
    ]);
    let result = record_fixture_comment(&github(refused), &folder.join("refused.db"));
    assert_eq!(result.unwrap_err().kind, ErrorKind::WriteRefused);
}

/// A PR content answer with one thread on `test-fixture.txt` in `resolution`.
fn fixture_pr(resolution: Resolution) -> Value {
    let resolved = resolution == Resolution::Resolved;
    let thread = json!({
        "id": "PRRT_fixture",
        "path": "test-fixture.txt",
        "line": 1,
        "originalLine": 1,
        "diffSide": "RIGHT",
        "subjectType": "LINE",
        "isResolved": resolved,
        "viewerCanResolve": !resolved,
        "viewerCanUnresolve": resolved,
        "isOutdated": false,
        "comments": {
            "totalCount": 1,
            "nodes": [{
                "pullRequestReview": { "id": "R1" },
                "author": { "login": "octocat" },
                "createdAt": "2026-11-01T09:00:00Z",
                "bodyHTML": "<p>Hello</p>",
                "bodyText": "Hello",
                "isMinimized": false,
                "minimizedReason": null,
                "diffHunk": "@@ -0,0 +1 @@\n+Hello",
            }],
        },
    });
    pr_content(&json!({
        "reviews": {
            "totalCount": 1,
            "nodes": [{
                "id": "R1",
                "author": { "login": "octocat" },
                "state": "COMMENTED",
                "submittedAt": "2026-11-01T09:00:00Z",
                "bodyHTML": "<p>Notes</p>",
                "isMinimized": false,
                "minimizedReason": null,
                "commit": { "oid": "0123abcdef" },
            }],
        },
        "reviewThreads": { "nodes": [thread] },
    }))
}

fn thread_answer(resolution: Resolution) -> Result<Reply, Unreachable> {
    let resolved = resolution == Resolution::Resolved;
    let key = if resolved {
        "resolveReviewThread"
    } else {
        "unresolveReviewThread"
    };
    answer(
        json!({ key: { "thread": {
            "id": "PRRT_fixture",
            "isResolved": resolved,
            "viewerCanResolve": !resolved,
            "viewerCanUnresolve": resolved,
        } } }),
        RATE_LIMIT,
    )
}

#[test]
fn the_recording_path_resolves_and_unresolves_a_fixture_thread() {
    for (initial, first, second) in [
        (
            Resolution::Open,
            "ResolveReviewThread",
            "UnresolveReviewThread",
        ),
        (
            Resolution::Resolved,
            "UnresolveReviewThread",
            "ResolveReviewThread",
        ),
    ] {
        let folder = crate::testing::temp_path(&format!("record-fixture-thread-{first}"));
        std::fs::create_dir_all(&folder).unwrap();
        let starts_resolved = initial == Resolution::Resolved;
        let after_first = if starts_resolved {
            Resolution::Open
        } else {
            Resolution::Resolved
        };
        let (transport, asked) = Scripted::new(vec![
            pull_request_answer(fixture_pr(initial), RATE_LIMIT),
            thread_answer(after_first),
            thread_answer(initial),
        ]);
        record_fixture_thread_resolution(&github(transport), &folder.join("store.db")).unwrap();
        let (read, variables) = asked.recv().unwrap();
        assert_eq!(read, "FetchPullRequestContent");
        assert_eq!(variables["number"], 1173);
        for expected in [first, second] {
            assert_eq!(
                asked.recv().unwrap(),
                (
                    expected.to_owned(),
                    json!({ "input": { "threadId": "PRRT_fixture" } })
                )
            );
        }
    }
}

#[test]
fn the_thread_recorder_reports_a_fixture_with_no_changeable_thread() {
    let folder = crate::testing::temp_path("record-fixture-no-thread");
    std::fs::create_dir_all(&folder).unwrap();
    let (transport, _) = Scripted::new(vec![pull_request_answer(
        pr_content(&json!({})),
        RATE_LIMIT,
    )]);
    let problem =
        record_fixture_thread_resolution(&github(transport), &folder.join("store.db")).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert!(problem.message.contains("no review thread"));
}

#[test]
fn saving_a_review_thread_the_store_no_longer_holds_says_what_happened() {
    let db = has_read_both("thread-save-missing");
    let state = ThreadState {
        id: ThreadId::new("PRRT_missing"),
        resolution: Resolution::Resolved,
        permissions: ThreadPermissions {
            can_resolve: false,
            can_unresolve: true,
        },
    };
    let item = Item {
        repository: cpython(),
        number: 7,
    };
    let problem = save_thread(&db.store, &item, &state, OffsetDateTime::now_utc()).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "GitHub accepted the change, but Tsugiki couldn't save it. Tsugiki no longer holds this \
         review thread. Reopen the PR to read it again."
    );
    db.close();
}

fn permission_refusal(kind: &str, expires: Option<OffsetDateTime>) -> Result<Reply, Unreachable> {
    let body = json!({
        "data": { "addComment": null },
        "errors": [{
            "type": kind,
            "path": ["addComment"],
            "message": format!("Refused with {kind}"),
        }],
    })
    .to_string();
    reply_ok(&body).map(|reply| Reply {
        grant: Grant {
            scopes: None,
            expires,
        },
        ..reply
    })
}

fn assert_fine_grained_refusal_marks_only_affected_repository(name: &str, kind: &str) {
    let expires = OffsetDateTime::from_unix_timestamp(2_100_000_000).ok();
    let db = has_read_both(name);
    let (mut board, changes) = changes_board();
    let (transport, asked) = Scripted::new(vec![
        permission_refusal(kind, expires),
        answer(comment_made(), RATE_LIMIT),
    ]);
    let client = GitHub::new(Box::new(transport), fine_grained_token());
    let settings = listed(vec![]);
    let mut env = WriteEnv {
        github: &client,
        settings: &settings,
        store: &db.store,
        reader: &db.reader,
        board: &mut board,
    };

    // First write to cpython receives the GraphQL permission refusal and marks cpython Read-only.
    let refused = send::<Value>(&mut env, thanks_to(cpython(), 7))
        .unwrap_err()
        .problem();
    assert_eq!(refused.kind, ErrorKind::WriteRefused);
    assert_eq!(refused.message, format!("GitHub said: Refused with {kind}"));
    assert_eq!(db.read_only_marks(), (true, false));
    assert_eq!(
        changes.try_iter().collect::<Vec<_>>(),
        [Change {
            repository: cpython(),
            items: vec![],
        }]
    );
    assert_eq!(asked.try_iter().count(), 1);

    // Next write to cpython is blocked before transport.
    let blocked = send::<Value>(&mut env, thanks_to(cpython(), 7))
        .unwrap_err()
        .problem();
    assert_eq!(blocked.kind, ErrorKind::WriteRefused);
    assert_eq!(
        blocked.message,
        "Tsugiki sent nothing, as your token can't write to python/cpython."
    );
    assert_eq!(asked.try_iter().count(), 0);

    // A second Repository remains writable and reaches transport.
    let second: Value = send(&mut env, thanks_to(gcmon(), 7)).unwrap().answer;
    assert_eq!(second["addComment"], comment_made()["addComment"]);
    assert_eq!(db.read_only_marks(), (true, false));
    assert_eq!(asked.try_iter().count(), 1);
    db.close();
}

#[test]
fn fine_grained_permission_refusals_mark_only_the_affected_repository_and_block_before_transport() {
    for (name, kind) in [
        ("write-fine-grained-forbidden", "FORBIDDEN"),
        (
            "write-fine-grained-insufficient-scopes",
            "INSUFFICIENT_SCOPES",
        ),
    ] {
        assert_fine_grained_refusal_marks_only_affected_repository(name, kind);
    }
}

#[test]
fn non_permission_write_failures_and_non_fine_grained_tokens_create_no_read_only_mark() {
    let db = has_read_both("write-no-spurious-mark");
    let (mut board, changes) = changes_board();
    let (transport, _) = Scripted::new(vec![
        reply_ok(r#"{"errors":[{"type":"UNPROCESSABLE","message":"Validation failed"}]}"#),
        replied(502, "Bad Gateway"),
        reply_ok(r#"{"errors":[{"type":"RATE_LIMITED","message":"Rate limit"}]}"#),
    ]);
    let client = GitHub::new(Box::new(transport), fine_grained_token());
    let settings = listed(vec![]);
    let mut env = WriteEnv {
        github: &client,
        settings: &settings,
        store: &db.store,
        reader: &db.reader,
        board: &mut board,
    };

    assert_eq!(
        send::<Value>(&mut env, thanks_to(cpython(), 7))
            .unwrap_err()
            .problem()
            .kind,
        ErrorKind::QueryRefused
    );
    assert_eq!(
        send::<Value>(&mut env, thanks_to(cpython(), 7))
            .unwrap_err()
            .problem()
            .kind,
        ErrorKind::WriteOutcomeUnknown
    );
    assert!(matches!(
        send::<Value>(&mut env, thanks_to(cpython(), 7))
            .unwrap_err()
            .problem()
            .kind,
        ErrorKind::RateLimited { .. }
    ));
    assert_eq!(db.read_only_marks(), (false, false));
    assert_eq!(changes.try_iter().count(), 0);

    // OAuth tokens stay governed by their scopes.
    let (scoped_transport, _) = Scripted::new(vec![permission_refusal("FORBIDDEN", None)]);
    let scoped_client = github(scoped_transport);
    let mut scoped_env = WriteEnv {
        github: &scoped_client,
        settings: &settings,
        store: &db.store,
        reader: &db.reader,
        board: &mut board,
    };
    assert_eq!(
        send::<Value>(&mut scoped_env, thanks_to(cpython(), 7))
            .unwrap_err()
            .problem()
            .kind,
        ErrorKind::WriteRefused
    );
    assert_eq!(db.read_only_marks(), (false, false));
    assert_eq!(changes.try_iter().count(), 0);
    db.close();
}
