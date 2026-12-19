//! Marking a file Viewed, taking the mark off, and the read-back after an unknown outcome (#583).

use super::*;
use crate::facts::pull_request_content::{Viewed, ViewedAction, ViewedSnapshot};
use crate::github::testing::files_page;

const WAIT: Duration = Duration::from_secs(5);
const HEAD: &str = "1111111111111111111111111111111111111111";
const PATH: &str = "src/lib.rs";

/// PR #8 of gcmon with file `PATH` at `initial`, and the Viewed snapshot kept.
fn seeded_viewed(name: &str, initial: Viewed) -> (Folders, TempPath) {
    let (folders, folder) = seeded_for_writes(name);
    let store = Store::open(&folders.database()).unwrap();
    store
        .save_pull_request_viewed(
            &gcmon(),
            8,
            ViewedSnapshot {
                head: CommitSha::parse(HEAD).unwrap(),
                files: std::collections::BTreeMap::from([(PATH.to_owned(), initial)]),
            },
        )
        .unwrap();
    store.close();
    (folders, folder)
}

fn viewed_of(session: &Session) -> Viewed {
    session
        .reader()
        .pull_request_viewed(&gcmon(), 8)
        .unwrap()
        .unwrap()
        .files
        .get(PATH)
        .copied()
        .unwrap()
}

fn operation(action: ViewedAction) -> &'static str {
    match action {
        ViewedAction::Mark => "MarkFileAsViewed",
        ViewedAction::Unmark => "UnmarkFileAsViewed",
    }
}

fn changed(action: ViewedAction) -> Result<Reply, Unreachable> {
    let key = match action {
        ViewedAction::Mark => "markFileAsViewed",
        ViewedAction::Unmark => "unmarkFileAsViewed",
    };
    answer(
        json!({ key: { "pullRequest": { "id": "PR_8", "headRefOid": HEAD } } }),
        RATE_LIMIT,
    )
}

fn viewed_page(wire: &str) -> Result<Reply, Unreachable> {
    files_page(
        HEAD,
        json!([{ "path": PATH, "viewerViewedState": wire }]),
        None,
        RATE_LIMIT,
    )
}

fn wire(state: Viewed) -> &'static str {
    match state {
        Viewed::Viewed => "VIEWED",
        Viewed::Unviewed => "UNVIEWED",
        Viewed::ChangedSinceViewed => "DISMISSED",
    }
}

fn send(
    session: &Session,
    action: ViewedAction,
    sent_at: OffsetDateTime,
    checking: Option<Box<dyn FnOnce() + Send>>,
) -> Result<(), Error> {
    session
        .fetching()
        .change_viewed((gcmon(), 8), (PATH.to_owned(), action, sent_at), checking)
}

#[test]
fn mark_and_unmark_save_githubs_answer_without_moving_last_seen() {
    for (action, initial) in [
        (ViewedAction::Mark, Viewed::Unviewed),
        (ViewedAction::Unmark, Viewed::Viewed),
    ] {
        let name = format!("viewed-{}", operation(action));
        let (folders, _folder) = seeded_viewed(&name, initial);
        let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
        let (session, changes, asked) = write_session(folders, vec![signed_in(), changed(action)]);

        send(&session, action, sent_at, None).unwrap();

        expect_written_change(&changes);
        assert_eq!(viewed_of(&session), action.state());
        assert_eq!(
            gcmon_write_marks(&session),
            (Some(earlier), true, Some(earlier), Some(flagged))
        );
        assert_eq!(asked_operations(&asked), ["Viewer", operation(action)]);
        session.stop(PLENTY);
    }
}

#[test]
fn an_unknown_mark_reads_the_file_back_and_counts_it_as_sent_when_marked() {
    let (folders, _folder) = seeded_viewed("viewed-readback-desired", Viewed::Unviewed);
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            viewed_page("VIEWED"),
        ],
    );

    send(&session, ViewedAction::Mark, sent_at, None).unwrap();

    assert_eq!(changes.recv_timeout(WAIT).unwrap().items, vec![8]);
    assert_eq!(viewed_of(&session), Viewed::Viewed);
    assert_eq!(
        gcmon_write_marks(&session),
        (Some(earlier), true, Some(earlier), Some(flagged))
    );
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "MarkFileAsViewed", "FetchPullRequestFiles"]
    );
    session.stop(PLENTY);
}

#[test]
fn a_read_back_of_the_original_state_retries_once_and_saves_a_confirmed_retry() {
    let (folders, _folder) = seeded_viewed("viewed-readback-retry", Viewed::Unviewed);
    let sent_at = hours_ago(2);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            viewed_page("UNVIEWED"),
            changed(ViewedAction::Mark),
        ],
    );

    send(&session, ViewedAction::Mark, sent_at, None).unwrap();

    assert_eq!(changes.recv_timeout(WAIT).unwrap().items, vec![8]);
    assert_eq!(viewed_of(&session), Viewed::Viewed);
    let operations: Vec<_> = asked.try_iter().collect();
    assert_eq!(operations.len(), 4);
    assert_eq!(operations[0].0, "Viewer");
    assert_eq!(operations[1].0, "MarkFileAsViewed");
    assert_eq!(operations[2].0, "FetchPullRequestFiles");
    assert_eq!(operations[3].0, "MarkFileAsViewed");
    let input = json!({ "input": { "pullRequestId": "PR_8", "path": PATH } });
    assert_eq!(operations[1].1, input);
    assert_eq!(operations[3].1, input);
    session.stop(PLENTY);
}

#[test]
fn a_retry_with_an_unknown_outcome_reads_back_once_more_and_stops_when_the_original_remains() {
    for (action, initial) in [
        (ViewedAction::Mark, Viewed::Unviewed),
        (ViewedAction::Unmark, Viewed::Viewed),
    ] {
        let name = format!("viewed-retry-still-{}", operation(action));
        let (folders, _folder) = seeded_viewed(&name, initial);
        let sent_at = hours_ago(2);
        let (script, asked) = Scripted::new(vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            viewed_page(wire(initial)),
            Err(Unreachable::WriteOutcomeUnknown),
            viewed_page(wire(initial)),
        ]);
        let (board, seen) = watched_board();
        let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);

        let problem = send(&session, action, sent_at, None).unwrap_err();

        assert_eq!(problem.kind, ErrorKind::WriteRefused);
        let expected = match action {
            ViewedAction::Mark => "GitHub reports that this file is still not marked Viewed.",
            ViewedAction::Unmark => "GitHub reports that this file is still marked Viewed.",
        };
        assert_eq!(problem.message, expected);
        assert_eq!(
            showing(&seen).problem.map(|problem| problem.message),
            Some(expected.to_owned())
        );
        assert_eq!(viewed_of(&session), initial);
        let mutation = operation(action);
        assert_eq!(
            asked_operations(&asked),
            [
                "Viewer",
                mutation,
                "FetchPullRequestFiles",
                mutation,
                "FetchPullRequestFiles"
            ]
        );
        session.stop(PLENTY);
    }
}

#[test]
fn a_retried_unknown_mutation_reads_back_the_desired_state_and_succeeds() {
    let (folders, _folder) = seeded_viewed("viewed-retry-desired", Viewed::Unviewed);
    let sent_at = hours_ago(2);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            viewed_page("UNVIEWED"),
            Err(Unreachable::WriteOutcomeUnknown),
            viewed_page("VIEWED"),
        ],
    );

    send(&session, ViewedAction::Mark, sent_at, None).unwrap();

    assert_eq!(changes.recv_timeout(WAIT).unwrap().items, vec![8]);
    assert_eq!(viewed_of(&session), Viewed::Viewed);
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "MarkFileAsViewed",
            "FetchPullRequestFiles",
            "MarkFileAsViewed",
            "FetchPullRequestFiles"
        ]
    );
    session.stop(PLENTY);
}

#[test]
fn a_refused_mark_leaves_the_file_as_it_was_and_names_the_reason_on_the_status_bar() {
    let (folders, _folder) = seeded_viewed("viewed-refused", Viewed::Unviewed);
    let (script, asked) = Scripted::new(vec![
        signed_in(),
        reply_ok(
            r#"{"data":{"markFileAsViewed":null},"errors":[{"type":"FORBIDDEN","message":"Resource not accessible by personal access token"}]}"#,
        ),
    ]);
    let (board, seen) = watched_board();
    let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);

    let problem = send(&session, ViewedAction::Mark, hours_ago(1), None).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(
        problem.message,
        "GitHub said: Resource not accessible by personal access token"
    );
    assert_eq!(viewed_of(&session), Viewed::Unviewed);
    assert_eq!(
        showing(&seen).problem.map(|problem| problem.message),
        Some(problem.message)
    );
    let operations: Vec<_> = asked.try_iter().map(|(operation, _)| operation).collect();
    assert_eq!(operations, ["Viewer", "MarkFileAsViewed"]);
    session.stop(PLENTY);
}

#[test]
fn an_unreadable_read_back_leaves_the_file_at_its_last_confirmed_state() {
    let (folders, _folder) = seeded_viewed("viewed-readback-unreadable", Viewed::Unviewed);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            files_page(
                HEAD,
                json!([{ "path": "another.py", "viewerViewedState": "VIEWED" }]),
                None,
                RATE_LIMIT,
            ),
        ],
    );

    let problem = send(&session, ViewedAction::Mark, hours_ago(1), None).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NotFound);
    assert_eq!(viewed_of(&session), Viewed::Unviewed);
    assert!(changes.try_recv().is_err());
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "MarkFileAsViewed", "FetchPullRequestFiles"]
    );
    session.stop(PLENTY);
}

#[test]
fn viewed_writes_report_offline_and_no_token_without_reading_back() {
    let (folders, _folder) = seeded_viewed("viewed-offline", Viewed::Unviewed);
    let (session, asked) = offline_after_viewer(folders);
    let offline = send(&session, ViewedAction::Mark, hours_ago(1), None).unwrap_err();
    assert_eq!(offline.kind, ErrorKind::Offline);
    assert_eq!(asked_operations(&asked), ["Viewer", "MarkFileAsViewed"]);
    assert_eq!(viewed_of(&session), Viewed::Unviewed);
    session.stop(PLENTY);

    let (folders, _folder) = seeded_viewed("viewed-no-token", Viewed::Unviewed);
    let (session, changes, asked) = no_token_session(folders);
    let problem = send(&session, ViewedAction::Mark, hours_ago(1), None).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::NoToken);
    assert_eq!(
        problem.message,
        "Tsugiki needs a GitHub token to change a file's Viewed mark."
    );
    assert!(asked.try_recv().is_err());
    assert!(changes.try_recv().is_err());
    session.stop(PLENTY);
}

#[test]
fn viewed_writes_respect_read_only_and_missing_viewed_snapshot_gates() {
    let (folders, _folder) = seeded_viewed("viewed-read-only", Viewed::Unviewed);
    let (session, asked) = chosen_read_only_session(folders.clone());
    let problem = send(&session, ViewedAction::Mark, hours_ago(1), None).unwrap_err();
    assert_chosen_read_only_refused(&problem, &asked);
    session.stop(PLENTY);

    let (folders, _folder) = seeded_for_writes("viewed-no-snapshot");
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);
    let missing = send(&session, ViewedAction::Mark, hours_ago(1), None).unwrap_err();
    assert_eq!(missing.kind, ErrorKind::Conflict);
    assert_eq!(
        missing.message,
        "Tsugiki hasn't read this file's Viewed state from GitHub yet. Open the PR again, and try once it has."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    session.stop(PLENTY);
}

#[test]
fn a_viewed_answer_that_does_not_confirm_the_change_is_read_back() {
    let replies = [
        answer(
            json!({ "markFileAsViewed": { "pullRequest": { "id": "PR_999", "headRefOid": HEAD } } }),
            RATE_LIMIT,
        ),
        answer(
            json!({ "markFileAsViewed": { "pullRequest": {
                "id": "PR_8",
                "headRefOid": "2222222222222222222222222222222222222222",
            } } }),
            RATE_LIMIT,
        ),
        answer(
            json!({ "markFileAsViewed": { "pullRequest": null } }),
            RATE_LIMIT,
        ),
    ];
    for (at, reply) in replies.into_iter().enumerate() {
        let (folders, _folder) =
            seeded_viewed(&format!("viewed-unconfirmed-{at}"), Viewed::Unviewed);
        let (session, changes, asked) =
            write_session(folders, vec![signed_in(), reply, viewed_page("VIEWED")]);

        send(&session, ViewedAction::Mark, hours_ago(2), None).unwrap();

        expect_written_change(&changes);
        assert_eq!(viewed_of(&session), Viewed::Viewed);
        assert_eq!(
            asked_operations(&asked),
            ["Viewer", "MarkFileAsViewed", "FetchPullRequestFiles"]
        );
        session.stop(PLENTY);
    }
}

#[test]
fn an_offline_read_back_waits_for_the_connection_and_suppresses_changes_to_the_file() {
    let (folders, _folder) = seeded_viewed("viewed-offline-read-back", Viewed::Unviewed);
    let sent_at = hours_ago(2);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            Err(Unreachable::Offline),
            signed_in(),
            viewed_page("VIEWED"),
        ],
    );
    let fetching = session.fetching();
    let (checking, told) = mpsc::channel();
    let sender = std::thread::spawn(move || {
        fetching.change_viewed(
            (gcmon(), 8),
            (PATH.to_owned(), ViewedAction::Mark, sent_at),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });

    told.recv_timeout(WAIT).unwrap();
    let suppressed = send(&session, ViewedAction::Mark, sent_at, None).unwrap_err();
    assert_eq!(suppressed.kind, ErrorKind::WriteOutcomeUnknown);
    assert_eq!(viewed_of(&session), Viewed::Unviewed);
    session.fetching().refresh();
    assert!(sender.join().unwrap().is_ok());

    assert_eq!(viewed_of(&session), Viewed::Viewed);
    assert_eq!(changes.recv_timeout(WAIT).unwrap().items, vec![8]);
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "MarkFileAsViewed",
            "FetchPullRequestFiles",
            "Viewer",
            "FetchPullRequestFiles"
        ]
    );
    session.stop(PLENTY);
}

#[test]
fn a_read_back_at_a_newer_head_leaves_the_file_at_its_last_confirmed_state() {
    let (folders, _folder) = seeded_viewed("viewed-readback-new-head", Viewed::Unviewed);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            files_page(
                "2222222222222222222222222222222222222222",
                json!([{ "path": PATH, "viewerViewedState": "VIEWED" }]),
                None,
                RATE_LIMIT,
            ),
        ],
    );

    let problem = send(&session, ViewedAction::Mark, hours_ago(1), None).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "GitHub's PR head changed before Tsugiki saved the Viewed mark. Refresh the PR and check \
         the file again."
    );
    assert_eq!(viewed_of(&session), Viewed::Unviewed);
    assert!(changes.try_recv().is_err());
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "MarkFileAsViewed", "FetchPullRequestFiles"]
    );
    session.stop(PLENTY);
}

#[test]
fn a_viewed_mark_the_store_cannot_save_reports_the_problem() {
    let (folders, _folder) = seeded_viewed("viewed-save-fails", Viewed::Unviewed);
    let db = Store::open(&folders.database()).unwrap();
    crate::store::testing::refuse_viewed_updates(&db);
    db.close();
    let (session, changes, asked) =
        write_session(folders, vec![signed_in(), changed(ViewedAction::Mark)]);

    let problem = send(&session, ViewedAction::Mark, hours_ago(1), None).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Internal);
    assert_eq!(
        problem.message,
        "GitHub accepted the change, but Tsugiki couldn't save it. Tsugiki can't write to its \
         database"
    );
    assert_eq!(viewed_of(&session), Viewed::Unviewed);
    assert!(changes.try_recv().is_err());
    assert_eq!(asked_operations(&asked), ["Viewer", "MarkFileAsViewed"]);
    session.stop(PLENTY);
}

#[test]
fn a_retry_made_read_only_while_the_read_back_waits_sends_nothing() {
    let (folders, _folder) = seeded_viewed("viewed-retry-read-only", Viewed::Unviewed);
    let (session, changes, asked) = read_only_on_operation_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            viewed_page("UNVIEWED"),
        ],
        "FetchPullRequestFiles",
    );

    let problem = send(&session, ViewedAction::Mark, hours_ago(1), None).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(
        problem.message,
        "Tsugiki sent nothing, as you chose Read-only in some-maintainer/gcmon's settings."
    );
    assert!(changes.try_recv().is_err());
    assert_eq!(viewed_of(&session), Viewed::Unviewed);
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "MarkFileAsViewed", "FetchPullRequestFiles"]
    );
    session.stop(PLENTY);
}

#[test]
fn a_refused_retry_leaves_the_file_as_it_was_and_names_the_reason_on_the_status_bar() {
    let (folders, _folder) = seeded_viewed("viewed-retry-refused", Viewed::Unviewed);
    let (script, asked) = Scripted::new(vec![
        signed_in(),
        Err(Unreachable::WriteOutcomeUnknown),
        viewed_page("UNVIEWED"),
        reply_ok(
            r#"{"data":{"markFileAsViewed":null},"errors":[{"type":"FORBIDDEN","message":"Resource not accessible by personal access token"}]}"#,
        ),
    ]);
    let (board, seen) = watched_board();
    let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);

    let problem = send(&session, ViewedAction::Mark, hours_ago(1), None).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    assert_eq!(
        problem.message,
        "GitHub said: Resource not accessible by personal access token"
    );
    assert_eq!(
        showing(&seen).problem.map(|problem| problem.message),
        Some(problem.message)
    );
    assert_eq!(viewed_of(&session), Viewed::Unviewed);
    assert_eq!(
        asked_operations(&asked),
        [
            "Viewer",
            "MarkFileAsViewed",
            "FetchPullRequestFiles",
            "MarkFileAsViewed"
        ]
    );
    session.stop(PLENTY);
}
