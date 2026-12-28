use std::sync::mpsc::Receiver;

use serde_json::{Value, json};

use super::*;
use crate::facts::CommitSha;
use crate::facts::issue_content::IssueContent;
use crate::facts::pull_request_content::{
    Resolution, Side, ThreadId, ThreadPermissions, ThreadState, Viewed, ViewedAction,
    ViewedSnapshot,
};
use crate::facts::pull_requests::NodeId;
use crate::github::testing::{
    COMMENT_ID, RATE_LIMIT, Scripted, WrittenThread, answer, fine_grained_token, github,
    pr_content, pull_request_answer, replied, reply_ok, thanks, viewed_conversation,
    written_comment, written_thread,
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

const VIEWED_HEAD: &str = "0123abcdef0123abcdef0123abcdef0123abcdef";

fn viewed_answer(action: ViewedAction) -> Result<Reply, Unreachable> {
    let key = match action {
        ViewedAction::Mark => "markFileAsViewed",
        ViewedAction::Unmark => "unmarkFileAsViewed",
    };
    answer(
        json!({ key: { "pullRequest": { "id": "PR_1", "headRefOid": VIEWED_HEAD } } }),
        RATE_LIMIT,
    )
}

fn fixture_pr_viewed(state: &str) -> Value {
    pr_content(&json!({
        "headRefOid": VIEWED_HEAD,
        "files": {
            "pageInfo": { "hasNextPage": false, "endCursor": null },
            "nodes": [{ "path": "test-fixture.txt", "viewerViewedState": state }],
        },
    }))
}

#[test]
fn the_viewed_recorder_reports_a_fixture_without_a_complete_snapshot() {
    for (name, reply) in [
        (
            "unknown",
            pull_request_answer(pr_content(&json!({})), RATE_LIMIT),
        ),
        (
            "partial",
            viewed_conversation(
                "0123abcdef0123abcdef0123abcdef0123abcdef",
                &[("test-fixture.txt", "VIEWED")],
                Some("c1"),
            ),
        ),
    ] {
        let folder = crate::testing::temp_path(&format!("record-fixture-viewed-{name}"));
        std::fs::create_dir_all(&folder).unwrap();
        let (transport, _) = Scripted::new(vec![reply]);
        let problem =
            record_fixture_file_viewed(&github(transport), &folder.join("store.db")).unwrap_err();
        assert_eq!(problem.kind, ErrorKind::Conflict);
        assert_eq!(
            problem.message,
            "The fixture PR has no complete Viewed snapshot."
        );
    }
}

#[test]
fn the_viewed_recorder_reports_a_fixture_with_no_file() {
    let folder = crate::testing::temp_path("record-fixture-viewed-empty");
    std::fs::create_dir_all(&folder).unwrap();
    let (transport, _) = Scripted::new(vec![viewed_conversation(
        "0123abcdef0123abcdef0123abcdef0123abcdef",
        &[],
        None,
    )]);
    let problem =
        record_fixture_file_viewed(&github(transport), &folder.join("store.db")).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "The fixture PR has no file whose Viewed mark can be restored."
    );
}

#[test]
fn the_viewed_recorder_skips_a_file_changed_since_viewed() {
    let folder = crate::testing::temp_path("record-fixture-viewed-dismissed");
    std::fs::create_dir_all(&folder).unwrap();
    let (transport, asked) = Scripted::new(vec![
        viewed_conversation(
            VIEWED_HEAD,
            &[("changed.py", "DISMISSED"), ("b.py", "UNVIEWED")],
            None,
        ),
        viewed_answer(ViewedAction::Mark),
        viewed_answer(ViewedAction::Unmark),
    ]);
    record_fixture_file_viewed(&github(transport), &folder.join("store.db")).unwrap();
    let (read, _) = asked.recv().unwrap();
    assert_eq!(read, "FetchPullRequestContent");
    let (written, variables) = asked.recv().unwrap();
    assert_eq!(written, "MarkFileAsViewed");
    assert_eq!(variables["input"]["path"], "b.py");
}

#[test]
fn the_viewed_recorder_reports_a_fixture_with_only_changed_since_viewed_files() {
    let folder = crate::testing::temp_path("record-fixture-viewed-only-dismissed");
    std::fs::create_dir_all(&folder).unwrap();
    let (transport, _) = Scripted::new(vec![viewed_conversation(
        VIEWED_HEAD,
        &[("changed.py", "DISMISSED")],
        None,
    )]);
    let problem =
        record_fixture_file_viewed(&github(transport), &folder.join("store.db")).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "The fixture PR has no file whose Viewed mark can be restored."
    );
}

#[test]
fn saving_a_viewed_mark_the_store_no_longer_holds_says_what_happened() {
    let db = has_read_both("viewed-save-missing");
    let item = Item {
        repository: cpython(),
        number: 7,
    };
    let head = CommitSha::parse(VIEWED_HEAD).unwrap();
    let problem = save_viewed(&db.store, &item, ("src/lib.rs", &head, Viewed::Viewed)).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "GitHub accepted the change, but Tsugiki couldn't save it. Tsugiki no longer holds this \
         file's Viewed state at this head. Open the PR again to read it."
    );
    db.close();
}

#[test]
fn the_recording_path_marks_and_unmarks_a_fixture_viewed_file() {
    for (initial, first, second, first_action, second_action) in [
        (
            "UNVIEWED",
            "MarkFileAsViewed",
            "UnmarkFileAsViewed",
            ViewedAction::Mark,
            ViewedAction::Unmark,
        ),
        (
            "VIEWED",
            "UnmarkFileAsViewed",
            "MarkFileAsViewed",
            ViewedAction::Unmark,
            ViewedAction::Mark,
        ),
    ] {
        let folder = crate::testing::temp_path(&format!("record-fixture-viewed-{first}"));
        std::fs::create_dir_all(&folder).unwrap();
        let (transport, asked) = Scripted::new(vec![
            pull_request_answer(fixture_pr_viewed(initial), RATE_LIMIT),
            viewed_answer(first_action),
            viewed_answer(second_action),
        ]);
        record_fixture_file_viewed(&github(transport), &folder.join("store.db")).unwrap();
        let (read, variables) = asked.recv().unwrap();
        assert_eq!(read, "FetchPullRequestContent");
        assert_eq!(variables["number"], 1173);
        for expected in [first, second] {
            let (write, variables) = asked.recv().unwrap();
            assert_eq!(write, expected);
            assert_eq!(
                variables,
                json!({ "input": {
                    "pullRequestId": "PR_1",
                    "path": "test-fixture.txt",
                } })
            );
        }
    }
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
fn the_recording_path_posts_a_fixture_review_thread() {
    let folder = crate::testing::temp_path("record-fixture-review-thread");
    std::fs::create_dir_all(&folder).unwrap();
    let target = NewThreadTarget::Line {
        path: "test-fixture.txt".to_owned(),
        side: Side::Right,
        line: 1,
        start: None,
        head: CommitSha::parse(VIEWED_HEAD).unwrap(),
    };
    let subject = json!({
        "path": "test-fixture.txt",
        "line": 1,
        "originalLine": 1,
        "diffSide": "RIGHT",
        "subjectType": "LINE",
    });
    let thread = written_thread(WrittenThread {
        id: "PRRT_new",
        review: "R1",
        review_state: "PENDING",
        head: VIEWED_HEAD,
        subject,
    });
    let (transport, asked) = Scripted::new(vec![
        pull_request_answer(fixture_pr(Resolution::Open), RATE_LIMIT),
        answer(
            json!({ "addPullRequestReviewThread": { "thread": thread } }),
            RATE_LIMIT,
        ),
    ]);
    record_fixture_review_thread(
        &github(transport),
        &folder.join("store.db"),
        (target, "A note"),
    )
    .unwrap();
    let (read, variables) = asked.recv().unwrap();
    assert_eq!(read, "FetchPullRequestContent");
    assert_eq!(variables["number"], 1173);
    let (write, variables) = asked.recv().unwrap();
    assert_eq!(write, "AddPullRequestReviewThread");
    assert_eq!(variables["input"]["path"], "test-fixture.txt");
}

#[test]
fn the_recording_path_posts_a_fixture_review_reply() {
    let folder = crate::testing::temp_path("record-fixture-review-reply");
    std::fs::create_dir_all(&folder).unwrap();
    let mut comment = written_comment("92", "R1", "COMMENTED", "A note");
    comment["pullRequest"] = json!({ "headRefOid": VIEWED_HEAD });
    let (transport, asked) = Scripted::new(vec![
        pull_request_answer(fixture_pr(Resolution::Open), RATE_LIMIT),
        answer(
            json!({ "addPullRequestReview": { "pullRequestReview": {
                "id": "PRR_started",
                "state": "PENDING",
            } } }),
            RATE_LIMIT,
        ),
        answer(
            json!({ "addPullRequestReviewThreadReply": { "comment": comment } }),
            RATE_LIMIT,
        ),
    ]);
    record_fixture_review_reply(&github(transport), &folder.join("store.db"), "A note").unwrap();
    let (read, variables) = asked.recv().unwrap();
    assert_eq!(read, "FetchPullRequestContent");
    assert_eq!(variables["number"], 1173);
    let (write, variables) = asked.recv().unwrap();
    assert_eq!(write, "AddPullRequestReview");
    assert_eq!(variables["input"]["pullRequestId"], "PR_1");
    let (write, variables) = asked.recv().unwrap();
    assert_eq!(write, "AddPullRequestReviewThreadReply");
    assert_eq!(variables["input"]["pullRequestReviewId"], "PRR_started");
    assert_eq!(
        variables["input"]["pullRequestReviewThreadId"],
        "PRRT_fixture"
    );
}

#[test]
fn the_recording_path_replies_in_the_fixture_prs_pending_review() {
    let folder = crate::testing::temp_path("record-fixture-review-reply-pending");
    std::fs::create_dir_all(&folder).unwrap();
    let mut comment = written_comment("93", "PRR_pending", "PENDING", "A note");
    comment["pullRequest"] = json!({ "headRefOid": VIEWED_HEAD });
    let mut pending = fixture_pr(Resolution::Open);
    pending["reviews"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "id": "PRR_pending",
            "fullDatabaseId": null,
            "author": { "login": "octocat" },
            "state": "PENDING",
            "submittedAt": null,
            "bodyHTML": "",
            "isMinimized": false,
            "minimizedReason": null,
            "commit": null,
        }));
    let (transport, asked) = Scripted::new(vec![
        pull_request_answer(pending, RATE_LIMIT),
        answer(
            json!({ "addPullRequestReviewThreadReply": { "comment": comment } }),
            RATE_LIMIT,
        ),
    ]);
    record_fixture_review_reply(&github(transport), &folder.join("store.db"), "A note").unwrap();
    let (read, variables) = asked.recv().unwrap();
    assert_eq!(read, "FetchPullRequestContent");
    assert_eq!(variables["number"], 1173);
    let (write, variables) = asked.recv().unwrap();
    assert_eq!(write, "AddPullRequestReviewThreadReply");
    assert_eq!(variables["input"]["pullRequestReviewId"], "PRR_pending");
    assert_eq!(
        variables["input"]["pullRequestReviewThreadId"],
        "PRRT_fixture"
    );
}

#[test]
fn the_reply_recorder_reports_a_fixture_with_no_review_thread() {
    let folder = crate::testing::temp_path("record-fixture-reply-no-thread");
    std::fs::create_dir_all(&folder).unwrap();
    let (transport, _) = Scripted::new(vec![pull_request_answer(
        pr_content(&json!({})),
        RATE_LIMIT,
    )]);
    let problem =
        record_fixture_review_reply(&github(transport), &folder.join("store.db"), "A note")
            .unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "The fixture PR has no review thread to reply in."
    );
}

#[test]
fn the_review_fixture_recorders_report_a_refused_write() {
    let folder = crate::testing::temp_path("record-refused-review");
    std::fs::create_dir_all(&folder).unwrap();
    let target = NewThreadTarget::Line {
        path: "test-fixture.txt".to_owned(),
        side: Side::Right,
        line: 1,
        start: None,
        head: CommitSha::parse(VIEWED_HEAD).unwrap(),
    };
    let (refused, _) = Scripted::new(vec![
        pull_request_answer(fixture_pr(Resolution::Open), RATE_LIMIT),
        replied(403, "Forbidden"),
    ]);
    let result = record_fixture_review_thread(
        &github(refused),
        &folder.join("thread.db"),
        (target.clone(), "A note"),
    );
    assert_eq!(result.unwrap_err().kind, ErrorKind::WriteRefused);

    let (refused, _) = Scripted::new(vec![
        pull_request_answer(fixture_pr(Resolution::Open), RATE_LIMIT),
        answer(
            json!({ "addPullRequestReview": { "pullRequestReview": {
                "id": "PRR_started",
                "state": "PENDING",
            } } }),
            RATE_LIMIT,
        ),
        replied(403, "Forbidden"),
    ]);
    let result = record_fixture_review_reply(&github(refused), &folder.join("reply.db"), "A note");
    assert_eq!(result.unwrap_err().kind, ErrorKind::WriteRefused);

    let (refused, _) = Scripted::new(vec![
        pull_request_answer(fixture_pr(Resolution::Open), RATE_LIMIT),
        replied(403, "Forbidden"),
    ]);
    let result =
        record_fixture_review_reply(&github(refused), &folder.join("reply-start.db"), "A note");
    assert_eq!(result.unwrap_err().kind, ErrorKind::WriteRefused);

    let (refused, _) = Scripted::new(vec![
        pull_request_answer(fixture_pr(Resolution::Open), RATE_LIMIT),
        replied(403, "Forbidden"),
    ]);
    let result = record_fixture_comment_now(
        &github(refused),
        &folder.join("comment-now.db"),
        (target.clone(), "A note"),
    );
    assert_eq!(result.unwrap_err().kind, ErrorKind::WriteRefused);
}

/// GitHub's answer to a fixture Comment now: a submitted COMMENTED Review whose one comment
/// sits at `test-fixture.txt` line 1.
fn comment_now_fixture_answer() -> Result<Reply, Unreachable> {
    let comment = crate::github::testing::stamp_line_comment(
        written_comment("91", "PRR_now", "COMMENTED", "A note"),
        "A note",
        "test-fixture.txt",
        1,
    );
    let mut pr = crate::github::testing::pr_node(
        1173,
        &json!({
            "headRefOid": VIEWED_HEAD,
            "repository": {
                "nameWithOwner": "tsugiki/tsugiki",
                "defaultBranchRef": { "name": "main" },
            },
        }),
    );
    pr["__typename"] = json!("PullRequest");
    answer(
        json!({ "addPullRequestReview": { "pullRequestReview": {
            "id": "PRR_now",
            "fullDatabaseId": "78",
            "state": "COMMENTED",
            "submittedAt": "2026-11-04T10:00:00Z",
            "comments": { "nodes": [comment] },
            "pullRequest": pr,
        } } }),
        RATE_LIMIT,
    )
}

#[test]
fn the_recording_path_posts_a_fixture_comment_now() {
    let folder = crate::testing::temp_path("record-fixture-comment-now");
    std::fs::create_dir_all(&folder).unwrap();
    let target = NewThreadTarget::Line {
        path: "test-fixture.txt".to_owned(),
        side: Side::Right,
        line: 1,
        start: None,
        head: CommitSha::parse(VIEWED_HEAD).unwrap(),
    };
    let (transport, asked) = Scripted::new(vec![
        pull_request_answer(fixture_pr(Resolution::Open), RATE_LIMIT),
        comment_now_fixture_answer(),
    ]);
    record_fixture_comment_now(
        &github(transport),
        &folder.join("store.db"),
        (target, "A note"),
    )
    .unwrap();
    let (read, variables) = asked.recv().unwrap();
    assert_eq!(read, "FetchPullRequestContent");
    assert_eq!(variables["number"], 1173);
    let (write, variables) = asked.recv().unwrap();
    assert_eq!(write, "AddPullRequestReview");
    assert_eq!(
        variables,
        json!({ "input": {
            "pullRequestId": "PR_1",
            "commitOID": "0123abc",
            "event": "COMMENT",
            "threads": [{
                "path": "test-fixture.txt",
                "body": "A note",
                "line": 1,
                "side": "RIGHT",
            }],
        } })
    );
}

#[test]
fn the_comment_now_recorder_reports_a_fixture_with_no_head() {
    let folder = crate::testing::temp_path("record-fixture-comment-now-no-head");
    std::fs::create_dir_all(&folder).unwrap();
    let target = NewThreadTarget::Line {
        path: "test-fixture.txt".to_owned(),
        side: Side::Right,
        line: 1,
        start: None,
        head: CommitSha::parse(VIEWED_HEAD).unwrap(),
    };
    let (transport, _) = Scripted::new(vec![pull_request_answer(
        pr_content(&json!({ "headRefOid": "not-a-sha" })),
        RATE_LIMIT,
    )]);
    let problem = record_fixture_comment_now(
        &github(transport),
        &folder.join("store.db"),
        (target, "A note"),
    )
    .unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(problem.message, "The fixture PR has no head to comment on.");
}

#[test]
fn the_comment_now_recorder_refuses_a_whole_file_target() {
    let folder = crate::testing::temp_path("record-fixture-comment-now-file");
    std::fs::create_dir_all(&folder).unwrap();
    let target = NewThreadTarget::File {
        path: "test-fixture.txt".to_owned(),
    };
    let (transport, asked) = Scripted::new(vec![pull_request_answer(
        fixture_pr(Resolution::Open),
        RATE_LIMIT,
    )]);
    let problem = record_fixture_comment_now(
        &github(transport),
        &folder.join("store.db"),
        (target, "A note"),
    )
    .unwrap_err();
    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(
        problem.message,
        "A whole-file comment needs a Pending review."
    );
    // The read asked, but no mutation followed the refusal.
    let (read, _) = asked.recv().unwrap();
    assert_eq!(read, "FetchPullRequestContent");
    assert!(asked.try_recv().is_err());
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

fn viewed_permission_refusal(
    kind: &str,
    expires: Option<OffsetDateTime>,
) -> Result<Reply, Unreachable> {
    let body = json!({
        "data": { "markFileAsViewed": null },
        "errors": [{
            "type": kind,
            "path": ["markFileAsViewed"],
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

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_fine_grained_permission_refusal_of_a_viewed_mark_marks_read_only_and_names_the_reason() {
    let db = has_read_both("write-viewed-refused");
    db.store
        .save_issue_content(&cpython(), 7, read_with(Some("PR_7")))
        .unwrap();
    let snapshot_head = CommitSha::parse(VIEWED_HEAD).unwrap();
    db.store
        .save_pull_request_viewed(
            &cpython(),
            7,
            ViewedSnapshot {
                head: snapshot_head.clone(),
                files: std::collections::BTreeMap::from([(
                    "src/lib.rs".to_owned(),
                    Viewed::Unviewed,
                )]),
            },
        )
        .unwrap();
    let expires = OffsetDateTime::from_unix_timestamp(2_100_000_000).ok();
    let (mut board, changes) = changes_board();
    let (transport, asked) = Scripted::new(vec![viewed_permission_refusal("FORBIDDEN", expires)]);
    let client = GitHub::new(Box::new(transport), fine_grained_token());
    let settings = listed(vec![]);
    let mut env = WriteEnv {
        github: &client,
        settings: &settings,
        store: &db.store,
        reader: &db.reader,
        board: &mut board,
    };
    let item = Item {
        repository: cpython(),
        number: 7,
    };

    let problem = change_viewed(
        &mut env,
        &item,
        ("src/lib.rs", &snapshot_head, ViewedAction::Mark),
    )
    .unwrap_err()
    .problem();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(problem.message, "GitHub said: Refused with FORBIDDEN");
    assert_eq!(db.read_only_marks(), (true, false));
    assert_eq!(
        changes.try_iter().collect::<Vec<_>>(),
        [Change {
            repository: cpython(),
            items: vec![],
        }]
    );
    assert_eq!(
        board
            .status()
            .problem
            .as_ref()
            .map(|problem| problem.message.as_str()),
        Some("GitHub said: Refused with FORBIDDEN")
    );
    assert_eq!(
        asked.recv().unwrap(),
        (
            "MarkFileAsViewed".to_owned(),
            json!({ "input": { "pullRequestId": "PR_7", "path": "src/lib.rs" } })
        )
    );
    db.close();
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

/// The fixture PR as a read answers it with the user's Pending review open (#402).
fn fixture_pr_pending() -> Value {
    pr_content(&json!({
        "reviews": {
            "totalCount": 2,
            "nodes": [
                {
                    "id": "R_submitted",
                    "author": { "login": "octocat" },
                    "state": "COMMENTED",
                    "submittedAt": "2026-11-01T09:00:00Z",
                    "bodyHTML": "<p>Notes</p>",
                    "isMinimized": false,
                    "minimizedReason": null,
                    "commit": { "oid": "0123abcdef" },
                },
                {
                    "id": "R_pending",
                    "author": { "login": "octocat" },
                    "state": "PENDING",
                    "submittedAt": null,
                    "bodyHTML": "",
                    "isMinimized": false,
                    "minimizedReason": null,
                    "commit": null,
                },
            ],
        },
        "reviewThreads": { "nodes": [{
            "id": "PRRT_fixture",
            "path": "test-fixture.txt",
            "line": 1,
            "originalLine": 1,
            "diffSide": "RIGHT",
            "subjectType": "LINE",
            "isResolved": false,
            "viewerCanResolve": true,
            "viewerCanUnresolve": false,
            "isOutdated": false,
            "comments": {
                "totalCount": 1,
                "nodes": [{
                    "id": "PRRC_fixture",
                    "body": "Original draft",
                    "fullDatabaseId": "91",
                    "state": "PENDING",
                    "pullRequestReview": { "id": "R_pending", "state": "PENDING" },
                    "author": { "login": "octocat" },
                    "createdAt": "2026-11-01T09:00:00Z",
                    "bodyHTML": "<p>Hello</p>",
                    "bodyText": "Hello",
                    "isMinimized": false,
                    "minimizedReason": null,
                    "diffHunk": "@@ -0,0 +1 @@\n+Hello",
                }],
            },
        }] },
    }))
}

fn submitted_answer(state: &str) -> Result<Reply, Unreachable> {
    answer(
        json!({ "submitPullRequestReview": { "pullRequestReview": {
            "id": "R_pending",
            "fullDatabaseId": "77",
            "submittedAt": "2026-11-04T10:00:00Z",
            "state": state,
            "pullRequest": {
                "__typename": "PullRequest",
                "number": 1173,
                "title": "gh-1: Fix it",
                "state": "OPEN",
                "isDraft": false,
                "updatedAt": "2026-11-04T10:00:00Z",
                "baseRefName": "main",
                "body": "",
                "repository": {
                    "nameWithOwner": "tsugiki/tsugiki",
                    "defaultBranchRef": { "name": "main" },
                },
                "closingIssuesReferences": { "nodes": [] },
                "author": { "login": "some-author" },
                "assignees": { "nodes": [] },
                "labels": { "nodes": [] },
                "reviewRequests": { "nodes": [] },
                "latestReviews": { "nodes": [
                    { "author": { "login": "octocat" }, "state": state },
                ] },
                "reviewDecision": "APPROVED",
                "lastCommit": { "nodes": [] },
                "mergeCommit": null,
                "baseRefOid": "0123456789abcdef0123456789abcdef01234567",
                "headRefOid": VIEWED_HEAD,
                "commits": { "totalCount": 0, "nodes": [] },
                "timelineItems": { "nodes": [] },
            },
        } } }),
        RATE_LIMIT,
    )
}

/// GitHub's answer to a direct Submit (#1308): a new Review, already submitted.
fn direct_submitted_answer(state: &str) -> Result<Reply, Unreachable> {
    answer(
        json!({ "addPullRequestReview": { "pullRequestReview": {
            "id": "R_direct",
            "fullDatabaseId": "78",
            "submittedAt": "2026-11-04T10:00:00Z",
            "state": state,
            "pullRequest": {
                "__typename": "PullRequest",
                "number": 278,
                "title": "Bump typos from 1.52.2 to 1.53.0",
                "state": "OPEN",
                "isDraft": false,
                "updatedAt": "2026-11-04T10:00:00Z",
                "baseRefName": "main",
                "body": "",
                "repository": {
                    "nameWithOwner": "sergey-miryanov/gcmon",
                    "defaultBranchRef": { "name": "main" },
                },
                "closingIssuesReferences": { "nodes": [] },
                "author": { "login": "dependabot" },
                "assignees": { "nodes": [] },
                "labels": { "nodes": [] },
                "reviewRequests": { "nodes": [] },
                "latestReviews": { "nodes": [
                    { "author": { "login": "octocat" }, "state": state },
                ] },
                "reviewDecision": "APPROVED",
                "lastCommit": { "nodes": [] },
                "mergeCommit": null,
                "baseRefOid": "0123456789abcdef0123456789abcdef01234567",
                "headRefOid": VIEWED_HEAD,
                "commits": { "totalCount": 0, "nodes": [] },
                "timelineItems": { "nodes": [] },
            },
        } } }),
        RATE_LIMIT,
    )
}

#[test]
fn the_recording_path_directly_submits_a_new_review() {
    let folder = crate::testing::temp_path("record-fixture-direct-submit");
    std::fs::create_dir_all(&folder).unwrap();
    let (transport, asked) = Scripted::new(vec![
        pull_request_answer(pr_content(&json!({})), RATE_LIMIT),
        direct_submitted_answer("APPROVED"),
    ]);
    record_fixture_direct_submit(
        &github(transport),
        &folder.join("store.db"),
        (crate::facts::pull_requests::SubmitEvent::Approve, None),
    )
    .unwrap();
    let (read, variables) = asked.recv().unwrap();
    assert_eq!(read, "FetchPullRequestContent");
    assert_eq!(variables["number"], 278);
    let (write, variables) = asked.recv().unwrap();
    assert_eq!(write, "AddPullRequestReview");
    assert_eq!(
        variables,
        json!({ "input": {
            "pullRequestId": "PR_1",
            "event": "APPROVE",
        } })
    );
}

#[test]
fn the_direct_submit_recorder_refuses_a_pending_review_and_a_refused_write() {
    let folder = crate::testing::temp_path("record-fixture-direct-submit-refused");
    std::fs::create_dir_all(&folder).unwrap();

    let (with_pending, _) =
        Scripted::new(vec![pull_request_answer(fixture_pr_pending(), RATE_LIMIT)]);
    let problem = record_fixture_direct_submit(
        &github(with_pending),
        &folder.join("pending.db"),
        (crate::facts::pull_requests::SubmitEvent::Approve, None),
    )
    .unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);

    let (refused, _) = Scripted::new(vec![
        pull_request_answer(pr_content(&json!({})), RATE_LIMIT),
        replied(403, "Forbidden"),
    ]);
    let result = record_fixture_direct_submit(
        &github(refused),
        &folder.join("refused.db"),
        (crate::facts::pull_requests::SubmitEvent::Approve, None),
    );
    assert_eq!(result.unwrap_err().kind, ErrorKind::WriteRefused);
}

#[test]
fn the_recording_path_submits_a_fixture_pending_review() {
    let folder = crate::testing::temp_path("record-fixture-submit");
    std::fs::create_dir_all(&folder).unwrap();
    let (transport, asked) = Scripted::new(vec![
        pull_request_answer(fixture_pr_pending(), RATE_LIMIT),
        submitted_answer("APPROVED"),
    ]);
    record_fixture_submit(
        &github(transport),
        &folder.join("store.db"),
        (crate::facts::pull_requests::SubmitEvent::Approve, None),
    )
    .unwrap();
    let (read, variables) = asked.recv().unwrap();
    assert_eq!(read, "FetchPullRequestContent");
    assert_eq!(variables["number"], 1173);
    let (write, variables) = asked.recv().unwrap();
    assert_eq!(write, "SubmitPullRequestReview");
    assert_eq!(
        variables,
        json!({ "input": {
            "pullRequestId": "PR_1",
            "pullRequestReviewId": "R_pending",
            "event": "APPROVE",
        } })
    );
}

#[test]
fn the_recording_path_discards_a_fixture_pending_review() {
    let folder = crate::testing::temp_path("record-fixture-discard");
    std::fs::create_dir_all(&folder).unwrap();
    let (transport, asked) = Scripted::new(vec![
        pull_request_answer(fixture_pr_pending(), RATE_LIMIT),
        answer(
            json!({ "deletePullRequestReview": { "pullRequestReview": { "id": "R_pending" } } }),
            RATE_LIMIT,
        ),
    ]);

    record_fixture_discard(&github(transport), &folder.join("store.db")).unwrap();

    let (read, variables) = asked.recv().unwrap();
    assert_eq!(read, "FetchPullRequestContent");
    assert_eq!(variables["number"], 1173);
    let (write, variables) = asked.recv().unwrap();
    assert_eq!(write, "DeletePullRequestReview");
    assert_eq!(
        variables,
        json!({ "input": { "pullRequestReviewId": "R_pending" } })
    );
}

#[test]
fn the_submit_and_discard_recorders_report_a_refused_write_and_a_missing_pending_review() {
    let folder = crate::testing::temp_path("record-fixture-submit-refused");
    std::fs::create_dir_all(&folder).unwrap();
    let (refused, _) = Scripted::new(vec![
        pull_request_answer(fixture_pr_pending(), RATE_LIMIT),
        replied(403, "Forbidden"),
    ]);
    let result = record_fixture_submit(
        &github(refused),
        &folder.join("refused.db"),
        (
            crate::facts::pull_requests::SubmitEvent::Comment,
            Some("A note"),
        ),
    );
    assert_eq!(result.unwrap_err().kind, ErrorKind::WriteRefused);

    let (no_pending, _) = Scripted::new(vec![pull_request_answer(
        pr_content(&json!({})),
        RATE_LIMIT,
    )]);
    let problem = record_fixture_submit(
        &github(no_pending),
        &folder.join("no-pending.db"),
        (crate::facts::pull_requests::SubmitEvent::Approve, None),
    )
    .unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);

    let (refused, _) = Scripted::new(vec![
        pull_request_answer(fixture_pr_pending(), RATE_LIMIT),
        replied(403, "Forbidden"),
    ]);
    let result = record_fixture_discard(&github(refused), &folder.join("discard-refused.db"));
    assert_eq!(result.unwrap_err().kind, ErrorKind::WriteRefused);

    let (no_pending, _) = Scripted::new(vec![pull_request_answer(
        pr_content(&json!({})),
        RATE_LIMIT,
    )]);
    let problem =
        record_fixture_discard(&github(no_pending), &folder.join("discard-no-pending.db"))
            .unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
}

#[test]
fn the_recording_path_edits_a_fixture_pending_draft() {
    let folder = crate::testing::temp_path("record-fixture-edit");
    std::fs::create_dir_all(&folder).unwrap();
    let (transport, asked) = Scripted::new(vec![
        pull_request_answer(fixture_pr_pending(), RATE_LIMIT),
        updated_review_comment_answer(
            "PRRC_fixture",
            "R_pending",
            "PENDING",
            "Fixture edited draft.",
        ),
    ]);

    record_fixture_edit_draft(&github(transport), &folder.join("store.db")).unwrap();

    let (read, variables) = asked.recv().unwrap();
    assert_eq!(read, "FetchPullRequestContent");
    assert_eq!(variables["number"], 1173);
    let (write, variables) = asked.recv().unwrap();
    assert_eq!(write, "UpdatePullRequestReviewComment");
    assert_eq!(
        variables,
        json!({ "input": {
            "pullRequestReviewCommentId": "PRRC_fixture",
            "body": "Fixture edited draft.",
        } })
    );
}

#[test]
fn the_edit_draft_recorder_reports_a_missing_draft_and_a_refused_write() {
    let folder = crate::testing::temp_path("record-fixture-edit-problems");
    std::fs::create_dir_all(&folder).unwrap();
    let mut no_draft = fixture_pr_pending();
    let _ = no_draft["reviewThreads"]["nodes"][0]["comments"]["nodes"][0]
        .as_object_mut()
        .unwrap()
        .remove("id");
    let (missing, _) = Scripted::new(vec![pull_request_answer(no_draft, RATE_LIMIT)]);
    let problem =
        record_fixture_edit_draft(&github(missing), &folder.join("no-draft.db")).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::NotFound);

    let (refused, _) = Scripted::new(vec![
        pull_request_answer(fixture_pr_pending(), RATE_LIMIT),
        replied(403, "Forbidden"),
    ]);
    let result = record_fixture_edit_draft(&github(refused), &folder.join("refused.db"));
    assert_eq!(result.unwrap_err().kind, ErrorKind::WriteRefused);
}

/// GitHub's answer to `Viewer` for `octocat`, the stand-in the fixture seeds name.
fn viewer_answer() -> Result<Reply, Unreachable> {
    answer(json!({ "viewer": { "login": "octocat" } }), RATE_LIMIT)
}

/// A Conversation comment as the fixture read answers it, by `author` (#1327).
fn fixture_conversation_comment(id: &str, author: &str) -> Value {
    json!({
        "id": id,
        "fullDatabaseId": "11",
        "body": "Conversation write fixture.",
        "author": { "login": author },
        "createdAt": "2026-11-01T09:00:00Z",
        "bodyHTML": "<p>Conversation write fixture.</p>",
        "isMinimized": false,
        "minimizedReason": null,
    })
}

/// The fixture PR as a read answers it with `comments` in its Conversation (#1327).
fn fixture_pr_posted(comments: Vec<Value>) -> Value {
    let total = u32::try_from(comments.len()).unwrap_or(u32::MAX);
    pr_content(&json!({
        "comments": { "totalCount": total, "nodes": comments },
    }))
}

/// A Review as the fixture read answers it: `id`, by `author`, in `state` (#1327).
fn fixture_review(id: &str, author: &str, state: &str) -> Value {
    let pending = state == "PENDING";
    json!({
        "id": id,
        "author": { "login": author },
        "state": state,
        "submittedAt": if pending { Value::Null } else { json!("2026-11-01T09:00:00Z") },
        "bodyHTML": if pending { "" } else { "<p>Notes</p>" },
        "isMinimized": false,
        "minimizedReason": null,
        "commit": if pending { Value::Null } else { json!({ "oid": "0123abcdef" }) },
    })
}

/// A review thread comment as the fixture read answers it: comment `state` is the comment's own
/// ("PENDING" or "SUBMITTED") and `review_state` the Review's ("PENDING" or "COMMENTED") (#1327).
#[expect(
    clippy::too_many_arguments,
    reason = "one comment as GitHub answers it, its IDs, both states and its author together"
)]
fn fixture_thread_comment(
    id: &str,
    review: &str,
    state: &str,
    review_state: &str,
    author: &str,
) -> Value {
    json!({
        "id": id,
        "body": "Submitted note",
        "fullDatabaseId": "91",
        "state": state,
        "pullRequestReview": { "id": review, "state": review_state },
        "author": { "login": author },
        "createdAt": "2026-11-01T09:00:00Z",
        "bodyHTML": "<p>Submitted note</p>",
        "bodyText": "Submitted note",
        "isMinimized": false,
        "minimizedReason": null,
        "diffHunk": "@@ -0,0 +1 @@\n+Hello",
    })
}

/// A review thread as the fixture read answers it, with `comments` (#1327).
fn fixture_thread(comments: Vec<Value>) -> Value {
    let total = u32::try_from(comments.len()).unwrap_or(u32::MAX);
    json!({
        "id": "PRRT_fixture",
        "path": "test-fixture.txt",
        "line": 1,
        "originalLine": 1,
        "diffSide": "RIGHT",
        "subjectType": "LINE",
        "isResolved": false,
        "viewerCanResolve": true,
        "viewerCanUnresolve": false,
        "isOutdated": false,
        "comments": { "totalCount": total, "nodes": comments },
    })
}

/// The fixture PR as a read answers it with the viewer's own submitted review comment (#1327).
fn fixture_pr_submitted() -> Value {
    pr_content(&json!({
        "reviews": {
            "totalCount": 1,
            "nodes": [fixture_review("R_submitted", "octocat", "COMMENTED")],
        },
        "reviewThreads": { "nodes": [fixture_thread(vec![
            fixture_thread_comment(
                "PRRC_fixture",
                "R_submitted",
                "SUBMITTED",
                "COMMENTED",
                "octocat",
            ),
        ])] },
    }))
}

/// GitHub's answer to `updateIssueComment` for the fixture comment with `body`.
fn updated_issue_answer(body: &str) -> Result<Reply, Unreachable> {
    answer(
        json!({ "updateIssueComment": { "issueComment": {
            "id": "IC_fixture",
            "fullDatabaseId": "11",
            "body": body,
            "author": { "login": "octocat" },
            "createdAt": "2026-11-01T09:00:00Z",
            "bodyHTML": format!("<p>{body}</p>"),
            "isMinimized": false,
            "minimizedReason": null,
        } } }),
        RATE_LIMIT,
    )
}

/// GitHub's answer to `updatePullRequestReviewComment` for comment `id` in Review `review`, which is
/// in state `review_state`, edited to `body` (#417, #1327).
fn updated_review_comment_answer(
    id: &str,
    review: &str,
    review_state: &str,
    body: &str,
) -> Result<Reply, Unreachable> {
    let mut comment = written_comment("91", review, review_state, body);
    comment["id"] = json!(id);
    comment["body"] = json!(body);
    answer(
        json!({ "updatePullRequestReviewComment": { "pullRequestReviewComment": comment } }),
        RATE_LIMIT,
    )
}

#[test]
fn the_recording_path_edits_the_viewers_own_fixture_posted_comment() {
    let folder = crate::testing::temp_path("record-fixture-edit-posted");
    std::fs::create_dir_all(&folder).unwrap();
    let read = fixture_pr_posted(vec![
        fixture_conversation_comment("IC_other", "some-reviewer"),
        fixture_conversation_comment("IC_fixture", "octocat"),
    ]);
    let (transport, asked) = Scripted::new(vec![
        pull_request_answer(read, RATE_LIMIT),
        viewer_answer(),
        updated_issue_answer("Fixture edited comment."),
    ]);

    record_fixture_edit_posted(&github(transport), &folder.join("store.db")).unwrap();

    let (read, variables) = asked.recv().unwrap();
    assert_eq!(read, "FetchPullRequestContent");
    assert_eq!(variables["number"], 1173);
    let (read, _) = asked.recv().unwrap();
    assert_eq!(read, "Viewer");
    let (write, variables) = asked.recv().unwrap();
    assert_eq!(write, "UpdateIssueComment");
    assert_eq!(
        variables,
        json!({ "input": {
            "id": "IC_fixture",
            "body": "Fixture edited comment.",
        } })
    );
}

#[test]
fn the_edit_posted_recorder_reports_comments_by_others_only_and_a_refused_write() {
    let folder = crate::testing::temp_path("record-fixture-edit-posted-problems");
    std::fs::create_dir_all(&folder).unwrap();
    let (missing, asked) = Scripted::new(vec![
        pull_request_answer(
            fixture_pr_posted(vec![fixture_conversation_comment(
                "IC_other",
                "some-reviewer",
            )]),
            RATE_LIMIT,
        ),
        viewer_answer(),
    ]);
    let problem =
        record_fixture_edit_posted(&github(missing), &folder.join("no-comment.db")).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::NotFound);
    assert_eq!(asked.recv().unwrap().0, "FetchPullRequestContent");
    assert_eq!(asked.recv().unwrap().0, "Viewer");
    assert!(asked.try_recv().is_err());

    let only_viewer =
        fixture_pr_posted(vec![fixture_conversation_comment("IC_fixture", "octocat")]);
    let (refused, _) = Scripted::new(vec![
        pull_request_answer(only_viewer, RATE_LIMIT),
        viewer_answer(),
        replied(403, "Forbidden"),
    ]);
    let result = record_fixture_edit_posted(&github(refused), &folder.join("refused.db"));
    assert_eq!(result.unwrap_err().kind, ErrorKind::WriteRefused);
}

#[test]
fn the_recording_path_edits_the_viewers_own_fixture_submitted_comment() {
    let folder = crate::testing::temp_path("record-fixture-edit-submitted");
    std::fs::create_dir_all(&folder).unwrap();
    // The viewer's Pending draft comes first, then another author's submitted comment: both are
    // skipped for the viewer's submitted one (#1327).
    let read = pr_content(&json!({
        "reviews": {
            "totalCount": 3,
            "nodes": [
                fixture_review("R_pending", "octocat", "PENDING"),
                fixture_review("R_other", "some-reviewer", "COMMENTED"),
                fixture_review("R_submitted", "octocat", "COMMENTED"),
            ],
        },
        "reviewThreads": { "nodes": [
            fixture_thread(vec![
                fixture_thread_comment("PRRC_draft", "R_pending", "PENDING", "PENDING", "octocat"),
            ]),
            fixture_thread(vec![
                fixture_thread_comment(
                    "PRRC_other",
                    "R_other",
                    "SUBMITTED",
                    "COMMENTED",
                    "some-reviewer",
                ),
            ]),
            fixture_thread(vec![
                fixture_thread_comment(
                    "PRRC_fixture",
                    "R_submitted",
                    "SUBMITTED",
                    "COMMENTED",
                    "octocat",
                ),
            ]),
        ] },
    }));
    let (transport, asked) = Scripted::new(vec![
        pull_request_answer(read, RATE_LIMIT),
        viewer_answer(),
        updated_review_comment_answer(
            "PRRC_fixture",
            "R_submitted",
            "COMMENTED",
            "Fixture edited submitted comment.",
        ),
    ]);

    record_fixture_edit_submitted(&github(transport), &folder.join("store.db")).unwrap();

    let (read, variables) = asked.recv().unwrap();
    assert_eq!(read, "FetchPullRequestContent");
    assert_eq!(variables["number"], 1173);
    let (read, _) = asked.recv().unwrap();
    assert_eq!(read, "Viewer");
    let (write, variables) = asked.recv().unwrap();
    assert_eq!(write, "UpdatePullRequestReviewComment");
    assert_eq!(
        variables,
        json!({ "input": {
            "pullRequestReviewCommentId": "PRRC_fixture",
            "body": "Fixture edited submitted comment.",
        } })
    );
}

#[test]
fn the_edit_submitted_recorder_reports_a_missing_comment_and_a_refused_write() {
    let folder = crate::testing::temp_path("record-fixture-edit-submitted-problems");
    std::fs::create_dir_all(&folder).unwrap();
    // Only another author's submitted comment and the viewer's Pending draft: nothing to edit, and
    // no mutation goes out (#1327).
    let others = pr_content(&json!({
        "reviews": {
            "totalCount": 2,
            "nodes": [
                fixture_review("R_pending", "octocat", "PENDING"),
                fixture_review("R_other", "some-reviewer", "COMMENTED"),
            ],
        },
        "reviewThreads": { "nodes": [
            fixture_thread(vec![
                fixture_thread_comment("PRRC_draft", "R_pending", "PENDING", "PENDING", "octocat"),
            ]),
            fixture_thread(vec![
                fixture_thread_comment(
                    "PRRC_other",
                    "R_other",
                    "SUBMITTED",
                    "COMMENTED",
                    "some-reviewer",
                ),
            ]),
        ] },
    }));
    let (missing, asked) = Scripted::new(vec![
        pull_request_answer(others, RATE_LIMIT),
        viewer_answer(),
    ]);
    let problem =
        record_fixture_edit_submitted(&github(missing), &folder.join("no-comment.db")).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::NotFound);
    assert_eq!(asked.recv().unwrap().0, "FetchPullRequestContent");
    assert_eq!(asked.recv().unwrap().0, "Viewer");
    assert!(asked.try_recv().is_err());

    let (refused, _) = Scripted::new(vec![
        pull_request_answer(fixture_pr_submitted(), RATE_LIMIT),
        viewer_answer(),
        replied(403, "Forbidden"),
    ]);
    let result = record_fixture_edit_submitted(&github(refused), &folder.join("refused.db"));
    assert_eq!(result.unwrap_err().kind, ErrorKind::WriteRefused);
}

const FIXTURE_NODE: &str = "PR_kwDOVfKsgM8AAAABSrOHKQ";

/// GitHub's answer to `updatePullRequest` for the fixture PR with `title` and `body`.
fn fixture_updated(title: &str, body: &str) -> Result<Reply, Unreachable> {
    answer(
        json!({ "updatePullRequest": { "pullRequest": {
            "id": FIXTURE_NODE,
            "title": title,
            "body": body,
            "bodyHTML": format!("<p>{body}</p>"),
            "updatedAt": "2026-11-04T11:00:00Z",
            "viewerCanUpdate": true,
        } } }),
        RATE_LIMIT,
    )
}

#[test]
fn the_recording_path_edits_a_fixture_prs_title_and_description_and_restores_them() {
    let folder = crate::testing::temp_path("record-fixture-edit-item");
    std::fs::create_dir_all(&folder).unwrap();
    let (edit_transport, edited) = Scripted::new(vec![
        pull_request_answer(
            pr_content(&json!({
                "id": FIXTURE_NODE,
                "body": "Fixture original description.",
            })),
            RATE_LIMIT,
        ),
        fixture_updated(
            "Permanent GitHub write fixture for tests (edited)",
            "Fixture edited description.",
        ),
    ]);
    let (restore_transport, restored) = Scripted::new(vec![fixture_updated(
        "Permanent GitHub write fixture for tests",
        "Fixture original description.",
    )]);

    record_fixture_edit_item(
        &github(edit_transport),
        &github(restore_transport),
        &folder.join("store.db"),
    )
    .unwrap();

    let (read, variables) = edited.recv().unwrap();
    assert_eq!(read, "FetchPullRequestContent");
    assert_eq!(variables["number"], 1173);
    let (write, variables) = edited.recv().unwrap();
    assert_eq!(write, "UpdatePullRequest");
    assert_eq!(
        variables,
        json!({ "input": {
            "pullRequestId": FIXTURE_NODE,
            "title": "Permanent GitHub write fixture for tests (edited)",
            "body": "Fixture edited description.",
        } })
    );
    let (write, variables) = restored.recv().unwrap();
    assert_eq!(write, "UpdatePullRequest");
    assert_eq!(
        variables,
        json!({ "input": {
            "pullRequestId": FIXTURE_NODE,
            "title": "Permanent GitHub write fixture for tests",
            "body": "Fixture original description.",
        } })
    );
}

#[test]
fn the_edit_item_recorder_reports_a_refused_write() {
    let folder = crate::testing::temp_path("record-fixture-edit-item-problems");
    std::fs::create_dir_all(&folder).unwrap();
    let read = || {
        pull_request_answer(
            pr_content(&json!({
                "id": FIXTURE_NODE,
                "body": "Fixture original description.",
            })),
            RATE_LIMIT,
        )
    };
    let (edit_transport, _) = Scripted::new(vec![read(), replied(403, "Forbidden")]);
    let (restore_transport, _) = Scripted::new(vec![]);

    let problem = record_fixture_edit_item(
        &github(edit_transport),
        &github(restore_transport),
        &folder.join("refused.db"),
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);

    let (edit_transport, _) = Scripted::new(vec![
        read(),
        fixture_updated(
            "Permanent GitHub write fixture for tests (edited)",
            "Fixture edited description.",
        ),
    ]);
    let (restore_transport, _) = Scripted::new(vec![replied(403, "Forbidden")]);

    let problem = record_fixture_edit_item(
        &github(edit_transport),
        &github(restore_transport),
        &folder.join("restore-refused.db"),
    )
    .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
}
