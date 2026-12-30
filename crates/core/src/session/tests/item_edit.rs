//! Editing an item's title and description (#1328): the accepted save of both at once, the checks
//! before transport, and the read-back of an unknown outcome, for an Issue and for a PR.

use super::review_thread::saved_text;
use super::*;
use crate::facts::pull_requests::NodeId;
use crate::facts::unsent::{
    PendingCommentCheck, PendingWriteTarget, UnsentKey, UnsentPlace, UnsentState,
};
use crate::github::testing::erring;
use crate::github::{Reply, Unreachable};

const TITLE: &str = "Old title";
const NEW_TITLE: &str = "New title";
const BODY: &str = "Old description";
const NEW_BODY: &str = "New description";
const ISSUE: &str = "I_7";
const PR: &str = "PR_8";

/// The change item #7's or #8's edit announced.
fn expect_item_change(changes: &Receiver<crate::status::Change>, number: u32) {
    assert_eq!(
        changes
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap(),
        crate::status::Change {
            repository: gcmon(),
            items: vec![number],
        }
    );
}

fn title_place(number: u32) -> UnsentPlace {
    UnsentPlace::ItemTitle { number }
}

fn body_place(number: u32) -> UnsentPlace {
    UnsentPlace::ItemBody { number }
}

/// Seeds Issue #7 with title `TITLE` and description `BODY` held by the store, editable.
fn seeded_issue_edit(name: &str) -> (Folders, TempPath) {
    let (folders, folder) = seeded_for_writes(name);
    let db = Store::open(&folders.database()).unwrap();
    db.save_issues(
        &gcmon(),
        vec![IssueFacts {
            title: TITLE.to_owned(),
            updated_at: hours_ago(100),
            ..issue_facts(7)
        }],
    )
    .unwrap();
    db.save_issue_content(
        &gcmon(),
        7,
        IssueContent {
            id: Some(NodeId::new(ISSUE.to_owned())),
            body: BODY.to_owned(),
            can_edit: true,
            ..empty_conversation()
        },
    )
    .unwrap();
    db.close();
    (folders, folder)
}

/// Seeds PR #8 with title `TITLE` and description `BODY` held by the store, editable.
fn seeded_pr_edit(name: &str) -> (Folders, TempPath) {
    let (folders, folder) = seeded_pr_content(
        name,
        IssueContent {
            id: Some(NodeId::new(PR.to_owned())),
            body: BODY.to_owned(),
            can_edit: true,
            ..empty_conversation()
        },
    );
    let db = Store::open(&folders.database()).unwrap();
    db.save_pull_requests(
        &gcmon(),
        vec![PullRequestFacts {
            title: TITLE.to_owned(),
            updated_at: hours_ago(100),
            ..pr_facts(8)
        }],
    )
    .unwrap();
    db.close();
    (folders, folder)
}

fn item_text(folders: &Folders, number: u32) {
    let store = Store::open(&folders.database()).unwrap();
    for (place, body) in [
        (title_place(number), NEW_TITLE.to_owned()),
        (body_place(number), NEW_BODY.to_owned()),
    ] {
        drop(
            store
                .save_unsent_text(
                    UnsentKey {
                        repository: gcmon(),
                        place,
                    },
                    Some(body),
                    UnsentRevision::new(1),
                    UnsentRevision::new(0),
                )
                .unwrap(),
        );
    }
    store.close();
}

#[expect(
    clippy::too_many_arguments,
    reason = "an item edit test sends the originals, the new pair, both revisions and the time together"
)]
fn send_item_edit(
    session: &Session,
    number: u32,
    original_title: &str,
    original_body: &str,
    title: &str,
    body: &str,
    sent_at: OffsetDateTime,
) -> Result<(), Error> {
    session.fetching().edit_item(
        (gcmon(), number),
        (
            original_title.to_owned(),
            original_body.to_owned(),
            title.to_owned(),
            body.to_owned(),
            UnsentRevision::new(1),
            UnsentRevision::new(1),
            sent_at,
        ),
        None,
    )
}

/// GitHub's answer to `updateIssue` for Issue `id` with `title` and `body`.
fn updated_issue_answer(id: &str, title: &str, body: &str) -> Result<Reply, Unreachable> {
    answer(
        json!({
            "updateIssue": { "issue": item_payload(id, title, body) }
        }),
        RATE_LIMIT,
    )
}

/// GitHub's answer to `updatePullRequest` for PR `id` with `title` and `body`.
fn updated_pull_request_answer(id: &str, title: &str, body: &str) -> Result<Reply, Unreachable> {
    answer(
        json!({
            "updatePullRequest": { "pullRequest": item_payload(id, title, body) }
        }),
        RATE_LIMIT,
    )
}

fn item_payload(id: &str, title: &str, body: &str) -> Value {
    json!({
        "id": id,
        "title": title,
        "body": body,
        "bodyHTML": format!("<p>{body}</p>"),
        "updatedAt": "2026-11-04T11:00:00Z",
        "viewerCanUpdate": true,
    })
}

/// GitHub's answer to `ReadBackItem` for item `id` with title `title` and body `body`, as an Issue.
fn read_back_issue_answer(id: &str, title: &str, body: &str) -> Result<Reply, Unreachable> {
    let mut payload = item_payload(id, title, body);
    payload["__typename"] = json!("Issue");
    answer(json!({ "node": payload }), RATE_LIMIT)
}

/// GitHub's answer to `ReadBackItem` for item `id` with title `title` and body `body`, as a PR.
fn read_back_pr_answer(id: &str, title: &str, body: &str) -> Result<Reply, Unreachable> {
    let mut payload = item_payload(id, title, body);
    payload["__typename"] = json!("PullRequest");
    answer(json!({ "node": payload }), RATE_LIMIT)
}

fn assert_item_edit_saved(session: &Session, number: u32, sent_at: OffsetDateTime) {
    for place in [title_place(number), body_place(number)] {
        let saved = saved_text(session, &place).expect("Unsent text is saved after acceptance");
        assert_eq!(saved.revision, UnsentRevision::new(2));
        assert_eq!(saved.state, UnsentState::Empty);
    }
    let activity = gcmon_activity(session);
    assert_eq!(activity.last_seen.get(&number), Some(&sent_at));
    assert!(!activity.marked_unseen.contains_key(&number));
}

#[test]
fn a_confirmed_issue_edit_saves_the_title_and_description_and_clears_both_revisions() {
    let (folders, _folder) = seeded_issue_edit("item-edit-issue-confirmed");
    let (earlier, flagged, sent_at) = mark_for_write_tests(&folders);
    item_text(&folders, 7);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            updated_issue_answer(ISSUE, NEW_TITLE, NEW_BODY),
        ],
    );

    send_item_edit(&session, 7, TITLE, BODY, NEW_TITLE, NEW_BODY, sent_at).unwrap();

    expect_item_change(&changes, 7);
    assert!(changes.try_recv().is_err(), "one change is published");
    let content = session
        .reader()
        .issue_content(&gcmon(), 7)
        .unwrap()
        .unwrap();
    assert_eq!(content.body, NEW_BODY);
    assert!(content.can_edit);
    let held = session
        .reader()
        .read_snapshot(&gcmon(), |snapshot| {
            snapshot.issues_numbered(&BTreeSet::from([7]))
        })
        .unwrap();
    assert_eq!(held[0].title, NEW_TITLE);
    assert_item_edit_saved(&session, 7, sent_at);
    let activity = gcmon_activity(&session);
    assert_eq!(activity.last_seen.get(&8), Some(&earlier));
    assert_eq!(activity.marked_unseen.get(&8), Some(&flagged));
    let operations = asked_operations(&asked);
    assert_eq!(operations, ["Viewer", "UpdateIssue"]);
    session.stop(PLENTY);
}

#[test]
fn a_confirmed_pr_edit_saves_the_title_and_description_and_clears_both_revisions() {
    let (folders, _folder) = seeded_pr_edit("item-edit-pr-confirmed");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    item_text(&folders, 8);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            updated_pull_request_answer(PR, NEW_TITLE, NEW_BODY),
        ],
    );

    send_item_edit(&session, 8, TITLE, BODY, NEW_TITLE, NEW_BODY, sent_at).unwrap();

    expect_item_change(&changes, 8);
    let content = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(content.conversation.body, NEW_BODY);
    let held = session
        .reader()
        .read_snapshot(&gcmon(), |snapshot| {
            snapshot.pull_requests_numbered(&BTreeSet::from([8]))
        })
        .unwrap();
    assert_eq!(held[0].title, NEW_TITLE);
    assert_item_edit_saved(&session, 8, sent_at);
    let operations = asked_operations(&asked);
    assert_eq!(operations, ["Viewer", "UpdatePullRequest"]);
    session.stop(PLENTY);
}

#[test]
fn an_item_edit_refuses_before_transport_when_the_cached_item_is_missing_or_changed() {
    // Nothing read yet.
    let (folders, _folder) = temp_folders("item-edit-no-content");
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);
    let problem =
        send_item_edit(&session, 7, TITLE, BODY, NEW_TITLE, NEW_BODY, hours_ago(2)).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "Tsugiki hasn't read this item from GitHub yet. Open it again, and try once it has."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    session.stop(PLENTY);

    // The title it holds is another one.
    let (folders, _folder) = seeded_issue_edit("item-edit-changed-title");
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);
    let problem = send_item_edit(
        &session,
        7,
        "Another title",
        BODY,
        NEW_TITLE,
        NEW_BODY,
        hours_ago(2),
    )
    .unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "This item has changed on GitHub since you opened it. Reopen it to see the change."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    session.stop(PLENTY);

    // The description it holds is another one.
    let (folders, _folder) = seeded_issue_edit("item-edit-changed-body");
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);
    let problem = send_item_edit(
        &session,
        7,
        TITLE,
        "Another description",
        NEW_TITLE,
        NEW_BODY,
        hours_ago(2),
    )
    .unwrap_err();
    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "This item has changed on GitHub since you opened it. Reopen it to see the change."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    session.stop(PLENTY);
}

#[test]
fn an_unknown_issue_edit_reads_the_item_back_and_counts_it_as_sent() {
    let (folders, _folder) = seeded_issue_edit("item-edit-readback-match");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    item_text(&folders, 7);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_issue_answer(ISSUE, NEW_TITLE, NEW_BODY),
        ],
    );

    send_item_edit(&session, 7, TITLE, BODY, NEW_TITLE, NEW_BODY, sent_at).unwrap();

    expect_item_change(&changes, 7);
    let content = session
        .reader()
        .issue_content(&gcmon(), 7)
        .unwrap()
        .unwrap();
    assert_eq!(content.body, NEW_BODY);
    assert_item_edit_saved(&session, 7, sent_at);
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "UpdateIssue", "ReadBackItem"]
    );
    session.stop(PLENTY);
}

#[test]
fn an_unknown_pr_edit_reads_the_item_back_and_counts_it_as_sent() {
    let (folders, _folder) = seeded_pr_edit("item-edit-pr-readback-match");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    item_text(&folders, 8);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_pr_answer(PR, NEW_TITLE, NEW_BODY),
        ],
    );

    send_item_edit(&session, 8, TITLE, BODY, NEW_TITLE, NEW_BODY, sent_at).unwrap();

    expect_item_change(&changes, 8);
    let content = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(content.conversation.body, NEW_BODY);
    assert_item_edit_saved(&session, 8, sent_at);
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "UpdatePullRequest", "ReadBackItem"]
    );
    session.stop(PLENTY);
}

#[test]
fn an_item_edit_read_back_that_finds_another_text_or_no_item_keeps_both_unsent_texts_not_sent() {
    for (name, verdict, message) in [
        (
            "other-text",
            read_back_issue_answer(ISSUE, "Something else", NEW_BODY),
            "GitHub has a different title or description for this item. Your edit was not saved.",
        ),
        (
            "gone",
            answer(json!({ "node": Value::Null }), RATE_LIMIT),
            "This item is no longer on GitHub. Your edit was not saved.",
        ),
    ] {
        let (folders, _folder) = seeded_issue_edit(&format!("item-edit-readback-{name}"));
        let (_, _, sent_at) = mark_for_write_tests(&folders);
        item_text(&folders, 7);
        let (session, _changes, asked) = write_session(
            folders,
            vec![signed_in(), Err(Unreachable::WriteOutcomeUnknown), verdict],
        );

        let problem =
            send_item_edit(&session, 7, TITLE, BODY, NEW_TITLE, NEW_BODY, sent_at).unwrap_err();

        assert_eq!(problem.kind, ErrorKind::WriteRefused, "{name}");
        assert_eq!(problem.message, message, "{name}");
        for (place, body) in [(title_place(7), NEW_TITLE), (body_place(7), NEW_BODY)] {
            let saved = saved_text(&session, &place).unwrap();
            assert_eq!(
                (saved.revision, saved.state),
                (
                    UnsentRevision::new(1),
                    UnsentState::Draft {
                        body: body.to_owned(),
                        not_sent: true,
                    },
                ),
                "{name}: the edit stays available, marked not sent"
            );
        }
        let operations = asked_operations(&asked);
        assert_eq!(
            operations
                .iter()
                .filter(|operation| operation.as_str() == "UpdateIssue")
                .count(),
            1,
            "{name}: the edit is sent once"
        );
        assert!(
            operations
                .iter()
                .any(|operation| operation == "ReadBackItem")
        );
        session.stop(PLENTY);
    }
}

#[test]
fn an_item_edit_answer_that_confirms_nothing_reads_the_item_back() {
    let (folders, _folder) = seeded_issue_edit("item-edit-unconfirmed");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    item_text(&folders, 7);
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            updated_issue_answer("I_other", NEW_TITLE, NEW_BODY),
            read_back_issue_answer(ISSUE, NEW_TITLE, NEW_BODY),
        ],
    );

    send_item_edit(&session, 7, TITLE, BODY, NEW_TITLE, NEW_BODY, sent_at).unwrap();

    expect_item_change(&changes, 7);
    let content = session
        .reader()
        .issue_content(&gcmon(), 7)
        .unwrap()
        .unwrap();
    assert_eq!(content.body, NEW_BODY);
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "UpdateIssue", "ReadBackItem"],
        "one mutation, then the read-back"
    );
    session.stop(PLENTY);
}

#[test]
fn accepted_item_edit_keeps_newer_local_revisions_and_only_clears_the_submitted_ones() {
    let (folders, _folder) = seeded_issue_edit("item-edit-newer");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    item_text(&folders, 7);
    let (session, _changes, _asked) = write_session(
        folders,
        vec![
            signed_in(),
            updated_issue_answer(ISSUE, NEW_TITLE, NEW_BODY),
        ],
    );
    let writer = session.unsent_writer();

    send_item_edit(&session, 7, TITLE, BODY, NEW_TITLE, NEW_BODY, sent_at).unwrap();

    // Newer local edits saved while the older save checks stay intact.
    for (place, body) in [
        (title_place(7), "Newer title"),
        (body_place(7), "Newer description"),
    ] {
        drop(
            writer
                .save_unsent_text(
                    UnsentKey {
                        repository: gcmon(),
                        place: place.clone(),
                    },
                    Some(body.to_owned()),
                    UnsentRevision::new(3),
                    UnsentRevision::new(2),
                )
                .unwrap(),
        );
        let saved = saved_text(&session, &place).unwrap();
        assert_eq!(
            (saved.revision, saved.state),
            (
                UnsentRevision::new(3),
                UnsentState::Draft {
                    body: body.to_owned(),
                    not_sent: false,
                },
            )
        );
    }
    session.stop(PLENTY);
}

#[test]
fn a_stored_item_edit_check_reads_back_and_never_sends_the_mutation_again() {
    let (folders, _folder) = seeded_pr_edit("item-edit-restart");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    item_text(&folders, 8);
    let store = Store::open(&folders.database()).unwrap();
    store
        .save_pending_comment_check(&PendingCommentCheck {
            key: UnsentKey {
                repository: gcmon(),
                place: body_place(8),
            },
            revision: UnsentRevision::new(1),
            subject: NodeId::new(PR.to_owned()),
            account: Some(Login::new("octocat")),
            since: sent_at,
            sent_at,
            body: NEW_BODY.to_owned(),
            close: None,
            target: PendingWriteTarget::ItemEdit {
                title: NEW_TITLE.to_owned(),
                body: NEW_BODY.to_owned(),
                title_revision: UnsentRevision::new(1),
                body_revision: UnsentRevision::new(1),
            },
        })
        .unwrap();
    store.close();
    let (session, changes, asked) = write_session(
        folders,
        vec![signed_in(), read_back_pr_answer(PR, NEW_TITLE, NEW_BODY)],
    );

    expect_item_change(&changes, 8);

    let content = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(content.conversation.body, NEW_BODY);
    assert_item_edit_saved(&session, 8, sent_at);
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "ReadBackItem"],
        "the recovery reads the item back and sends no mutation"
    );
    session.stop(PLENTY);
}

/// Seeds Issue #7's description only, with no Issue facts row to hold its title.
fn seeded_issue_without_title(name: &str) -> (Folders, TempPath) {
    seeded_issue_content(
        name,
        IssueContent {
            id: Some(NodeId::new(ISSUE.to_owned())),
            body: BODY.to_owned(),
            can_edit: true,
            ..empty_conversation()
        },
    )
}

#[test]
fn an_item_edit_refuses_before_transport_when_no_facts_row_holds_its_title() {
    let (folders, _folder) = seeded_issue_without_title("item-edit-no-title");
    let (session, _changes, asked) = write_session(folders, vec![signed_in()]);

    let problem =
        send_item_edit(&session, 7, TITLE, BODY, NEW_TITLE, NEW_BODY, hours_ago(2)).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::Conflict);
    assert_eq!(
        problem.message,
        "Tsugiki no longer holds this item. Reopen it to read it again."
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    session.stop(PLENTY);
}

#[test]
fn an_item_edit_with_an_unchanged_description_sends_no_body() {
    let (folders, _folder) = seeded_issue_edit("item-edit-title-only");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    item_text(&folders, 7);
    let (session, _changes, asked) = write_session(
        folders,
        vec![signed_in(), updated_issue_answer(ISSUE, NEW_TITLE, BODY)],
    );

    send_item_edit(&session, 7, TITLE, BODY, NEW_TITLE, BODY, sent_at).unwrap();

    let (operation, _variables) = asked.recv().unwrap();
    assert_eq!(operation, "Viewer");
    let (operation, variables) = asked.recv().unwrap();
    assert_eq!(operation, "UpdateIssue");
    assert_eq!(variables["input"]["title"], NEW_TITLE);
    assert!(variables["input"].get("body").is_none());
    session.stop(PLENTY);
}

#[test]
fn an_item_edit_the_store_cannot_save_reports_unknown_and_keeps_its_checking_text() {
    let (folders, _folder) = seeded_issue_edit("item-edit-save-failed");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    item_text(&folders, 7);
    let store = Store::open(&folders.database()).unwrap();
    crate::store::testing::refuse_item_updates(&store);
    store.close();
    let (session, changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            updated_issue_answer(ISSUE, NEW_TITLE, NEW_BODY),
        ],
    );

    let problem =
        send_item_edit(&session, 7, TITLE, BODY, NEW_TITLE, NEW_BODY, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
    assert!(
        problem.message.starts_with("GitHub accepted the edit"),
        "{}",
        problem.message
    );
    // The body place is the edit's check key, so it reads Checking; the title place has no check row
    // of its own, so it stays Draft until the check settles and clears both.
    let title_saved = saved_text(&session, &title_place(7)).unwrap();
    assert_eq!(
        (title_saved.revision, title_saved.state),
        (
            UnsentRevision::new(1),
            UnsentState::Draft {
                body: NEW_TITLE.to_owned(),
                not_sent: false,
            },
        )
    );
    let body_saved = saved_text(&session, &body_place(7)).unwrap();
    assert_eq!(
        (body_saved.revision, body_saved.state),
        (
            UnsentRevision::new(1),
            UnsentState::Checking {
                body: NEW_BODY.to_owned()
            },
        )
    );
    assert!(changes.try_recv().is_err());
    assert_eq!(asked_operations(&asked), ["Viewer", "UpdateIssue"]);
    session.stop(PLENTY);
}

#[test]
fn an_item_edit_read_back_that_answers_for_another_item_keeps_the_check() {
    let (folders, _folder) = seeded_issue_edit("item-edit-readback-final");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    item_text(&folders, 7);
    let (session, _changes, asked) = write_session(
        folders,
        vec![
            signed_in(),
            Err(Unreachable::WriteOutcomeUnknown),
            read_back_issue_answer("I_other", NEW_TITLE, NEW_BODY),
        ],
    );

    let problem =
        send_item_edit(&session, 7, TITLE, BODY, NEW_TITLE, NEW_BODY, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(problem.message, "GitHub returned another item.");
    assert_eq!(
        saved_text(&session, &body_place(7)).unwrap().state,
        UnsentState::Checking {
            body: NEW_BODY.to_owned()
        }
    );
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "UpdateIssue", "ReadBackItem"]
    );
    session.stop(PLENTY);
}

#[test]
fn a_not_found_item_edit_reads_the_item_again_and_keeps_both_unsent_texts() {
    let (folders, _folder) = seeded_issue_edit("item-edit-not-found");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    item_text(&folders, 7);
    let gone = || {
        erring(
            json!({ "updateIssue": { "issue": Value::Null } }),
            ("NOT_FOUND", "Could not find issue"),
            json!(["updateIssue", "issue"]),
        )
    };
    let (session, changes, asked) =
        write_session(folders, vec![signed_in(), gone(), issue_content_reply()]);
    let places = [title_place(7), body_place(7)];

    let problem =
        send_item_edit(&session, 7, TITLE, BODY, NEW_TITLE, NEW_BODY, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NotFound);
    assert_eq!(
        problem.message,
        "This item is no longer on GitHub. Your edit was not saved."
    );
    expect_item_change(&changes, 7);
    for (place, body) in [
        (places[0].clone(), NEW_TITLE),
        (places[1].clone(), NEW_BODY),
    ] {
        let saved = saved_text(&session, &place).unwrap();
        assert_eq!(
            (saved.revision, saved.state),
            (
                UnsentRevision::new(1),
                UnsentState::Draft {
                    body: body.to_owned(),
                    not_sent: false,
                },
            ),
            "the edit stays editable"
        );
    }
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "UpdateIssue", "FetchIssueContent"],
        "the item is read again"
    );
    session.stop(PLENTY);
}

#[test]
fn an_item_edit_in_a_read_only_repository_is_refused_before_transport() {
    let (folders, _folder) = seeded_issue_edit("item-edit-read-only");
    item_text(&folders, 7);
    let (session, asked) = chosen_read_only_session(folders);

    let problem =
        send_item_edit(&session, 7, TITLE, BODY, NEW_TITLE, NEW_BODY, hours_ago(1)).unwrap_err();

    assert_chosen_read_only_refused(&problem, &asked);
    session.stop(PLENTY);
}

#[test]
fn a_refused_item_edit_keeps_both_unsent_texts_editable() {
    let (folders, _folder) = seeded_issue_edit("item-edit-refused");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    item_text(&folders, 7);
    let (session, _changes, asked) =
        write_session(folders, vec![signed_in(), replied(403, "Forbidden")]);

    let problem =
        send_item_edit(&session, 7, TITLE, BODY, NEW_TITLE, NEW_BODY, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteRefused);
    for (place, body) in [(title_place(7), NEW_TITLE), (body_place(7), NEW_BODY)] {
        let saved = saved_text(&session, &place).unwrap();
        assert_eq!(
            (saved.revision, saved.state),
            (
                UnsentRevision::new(1),
                UnsentState::Draft {
                    body: body.to_owned(),
                    not_sent: false,
                },
            ),
            "the edit stays editable"
        );
    }
    assert_eq!(asked_operations(&asked), ["Viewer", "UpdateIssue"]);
    session.stop(PLENTY);
}

#[test]
fn a_second_item_edit_while_its_check_is_stalled_is_unknown() {
    let (folders, _folder) = seeded_issue_edit("item-edit-stalled-duplicate");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    item_text(&folders, 7);
    let stalled = stalled_write(folders, move |fetching, checking| {
        fetching.edit_item(
            (gcmon(), 7),
            (
                TITLE.to_owned(),
                BODY.to_owned(),
                NEW_TITLE.to_owned(),
                NEW_BODY.to_owned(),
                UnsentRevision::new(1),
                UnsentRevision::new(1),
                sent_at,
            ),
            Some(Box::new(move || checking.send(()).unwrap())),
        )
    });

    assert_stalled_duplicate_unknown(stalled, |session| {
        send_item_edit(session, 7, TITLE, BODY, NEW_TITLE, NEW_BODY, sent_at)
    });
}

#[test]
fn an_item_edit_read_back_the_store_cannot_save_keeps_the_checking_text() {
    let (folders, _folder) = seeded_issue_edit("item-edit-readback-save-failed");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    item_text(&folders, 7);
    let store = Store::open(&folders.database()).unwrap();
    crate::store::testing::refuse_item_updates(&store);
    store.close();
    let (board, seen) = watched_board();
    let (script, asked) = Scripted::new(vec![
        signed_in(),
        Err(Unreachable::WriteOutcomeUnknown),
        read_back_issue_answer(ISSUE, NEW_TITLE, NEW_BODY),
    ]);
    let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);

    let problem =
        send_item_edit(&session, 7, TITLE, BODY, NEW_TITLE, NEW_BODY, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
    assert!(
        problem.message.starts_with("GitHub accepted the edit"),
        "{}",
        problem.message
    );
    let shown = showing(&seen);
    assert_eq!(
        shown
            .problem
            .as_ref()
            .map(|problem| problem.message.as_str()),
        Some(problem.message.as_str())
    );
    assert_eq!(
        saved_text(&session, &body_place(7)).unwrap().state,
        UnsentState::Checking {
            body: NEW_BODY.to_owned()
        }
    );
    assert_eq!(
        asked_operations(&asked),
        ["Viewer", "UpdateIssue", "ReadBackItem"]
    );
    session.stop(PLENTY);
}

/// Saves a stored `ItemEdit` check for Issue #7 at revision 1, as a quit after sending left it.
fn stored_item_edit_check(folders: &Folders, sent_at: OffsetDateTime) {
    let store = Store::open(&folders.database()).unwrap();
    store
        .save_pending_comment_check(&PendingCommentCheck {
            key: UnsentKey {
                repository: gcmon(),
                place: body_place(7),
            },
            revision: UnsentRevision::new(1),
            subject: NodeId::new(ISSUE.to_owned()),
            account: Some(Login::new("octocat")),
            since: sent_at,
            sent_at,
            body: NEW_BODY.to_owned(),
            close: None,
            target: PendingWriteTarget::ItemEdit {
                title: NEW_TITLE.to_owned(),
                body: NEW_BODY.to_owned(),
                title_revision: UnsentRevision::new(1),
                body_revision: UnsentRevision::new(1),
            },
        })
        .unwrap();
    store.close();
}

/// Drops Issue #7's held content and refuses its edit text updates, as a store that lost the item
/// and then failed to settle would (#1328).
fn lose_item_and_refuse_edit_text(folders: &Folders) {
    let store = Store::open(&folders.database()).unwrap();
    crate::store::testing::drop_item_content(&store, &gcmon(), 7);
    crate::store::testing::refuse_item_edit_text(&store);
    store.close();
}

/// Waits until `seen` last showed a Problem with `message`, or five seconds pass, and gives it.
fn waited_problem(seen: &Receiver<crate::status::Status>, message: &str) -> Option<String> {
    let began = std::time::Instant::now();
    let mut shown = None;
    while began.elapsed() < std::time::Duration::from_secs(5) {
        shown = seen.try_iter().last();
        if shown
            .as_ref()
            .and_then(|status| status.problem.as_ref())
            .is_some_and(|problem| problem.message == message)
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    shown
        .and_then(|status| status.problem)
        .map(|problem| problem.message)
}

#[test]
fn a_stored_item_edit_check_for_an_item_tsugiki_no_longer_holds_settles_both_places_not_sent() {
    let (folders, _folder) = seeded_issue_edit("item-edit-restart-gone");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    item_text(&folders, 7);
    stored_item_edit_check(&folders, sent_at);
    lose_item_and_refuse_edit_text(&folders);
    let (board, seen) = watched_board();
    let (script, asked) = Scripted::new(vec![signed_in()]);
    let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);

    assert_eq!(
        waited_problem(&seen, "Tsugiki can't write to its database"),
        Some("Tsugiki can't write to its database".to_owned()),
        "the failed settlement is reported"
    );
    // The settlement rolled back, so the title stays a plain Draft and the description still
    // Checking under its check, both at the submitted revision.
    let title_saved = saved_text(&session, &title_place(7)).unwrap();
    assert_eq!(
        (title_saved.revision, title_saved.state),
        (
            UnsentRevision::new(1),
            UnsentState::Draft {
                body: NEW_TITLE.to_owned(),
                not_sent: false,
            },
        )
    );
    let body_saved = saved_text(&session, &body_place(7)).unwrap();
    assert_eq!(
        (body_saved.revision, body_saved.state),
        (
            UnsentRevision::new(1),
            UnsentState::Checking {
                body: NEW_BODY.to_owned()
            },
        )
    );
    assert_eq!(
        asked_operations(&asked),
        ["Viewer"],
        "the recovery settles from the store alone and sends no read-back"
    );
    session.stop(PLENTY);
}

#[test]
fn a_stored_item_edit_check_whose_subject_read_fails_stays_locked_for_the_next_try() {
    let (folders, _folder) = seeded_issue_edit("item-edit-restart-read-fails");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    item_text(&folders, 7);
    stored_item_edit_check(&folders, sent_at);
    // Recovery reads the subject through a snapshot before any GitHub read; a
    // store that cannot answer it ends the check with the failure, and the
    // queue keeps the Sending record locked for the next try. The table goes
    // after the item text is seeded, as a store losing its Issue view would.
    let store = Store::open(&folders.database()).unwrap();
    crate::store::testing::refuse_node_lookup(&store);
    store.close();
    let kept = folders.clone();
    let (board, _seen) = watched_board();
    let (script, asked) = Scripted::new(vec![signed_in()]);
    let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);

    // The failed subject read ends the check with that failure, silently: an Internal
    // failure never speaks on the board, so the locked body and the unsettled title
    // are the only sign.
    std::thread::sleep(std::time::Duration::from_millis(300));
    let title_saved = saved_text(&session, &title_place(7)).unwrap();
    assert_eq!(
        (title_saved.revision, title_saved.state),
        (
            UnsentRevision::new(1),
            UnsentState::Draft {
                body: NEW_TITLE.to_owned(),
                not_sent: false,
            },
        ),
        "the failed subject read settles neither place"
    );
    let body_saved = saved_text(&session, &body_place(7)).unwrap();
    assert_eq!(
        (body_saved.revision, body_saved.state),
        (
            UnsentRevision::new(1),
            UnsentState::Checking {
                body: NEW_BODY.to_owned()
            },
        ),
        "the failed subject read leaves the check locked"
    );
    assert_eq!(asked_operations(&asked), ["Viewer"]);
    session.stop(PLENTY);
    let stored = Store::open(&kept.database()).unwrap();
    assert_eq!(
        stored.pending_comment_checks().unwrap().len(),
        1,
        "the Sending record stays for the next try"
    );
    stored.close();
}

#[test]
fn a_stored_item_edit_check_for_an_item_tsugiki_no_longer_holds_with_a_clean_settlement_settles_quietly()
 {
    let (folders, _folder) = seeded_issue_edit("item-edit-restart-gone-clean");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    item_text(&folders, 7);
    stored_item_edit_check(&folders, sent_at);
    let store = Store::open(&folders.database()).unwrap();
    crate::store::testing::drop_item_content(&store, &gcmon(), 7);
    store.close();
    let (board, seen) = watched_board();
    let (script, asked) = Scripted::new(vec![signed_in()]);
    let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);

    // The settlement lands, so nothing is reported and both places settle as not sent.
    std::thread::sleep(std::time::Duration::from_millis(300));
    let shown = seen.try_iter().last();
    assert!(
        shown
            .as_ref()
            .and_then(|status| status.problem.as_ref())
            .is_none(),
        "a clean settlement reports no problem"
    );
    let title_saved = saved_text(&session, &title_place(7)).unwrap();
    assert_eq!(
        (title_saved.revision, title_saved.state),
        (
            UnsentRevision::new(1),
            UnsentState::Draft {
                body: NEW_TITLE.to_owned(),
                not_sent: true,
            },
        )
    );
    let body_saved = saved_text(&session, &body_place(7)).unwrap();
    assert_eq!(
        (body_saved.revision, body_saved.state),
        (
            UnsentRevision::new(1),
            UnsentState::Draft {
                body: NEW_BODY.to_owned(),
                not_sent: true,
            },
        )
    );
    assert_eq!(
        asked_operations(&asked),
        ["Viewer"],
        "the recovery settles from the store alone and sends no read-back"
    );
    session.stop(PLENTY);
}

#[test]
fn an_item_edit_without_a_token_reports_why_nothing_was_sent() {
    let (folders, _folder) = seeded_issue_edit("item-edit-no-token");
    let (_, _, sent_at) = mark_for_write_tests(&folders);
    item_text(&folders, 7);
    let (session, _changes, asked) = no_token_session(folders);

    let problem =
        send_item_edit(&session, 7, TITLE, BODY, NEW_TITLE, NEW_BODY, sent_at).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NoToken);
    assert_eq!(
        problem.message,
        "Tsugiki needs a GitHub token to edit an item's title or description."
    );
    assert!(asked.try_recv().is_err());
    session.stop(PLENTY);
}
