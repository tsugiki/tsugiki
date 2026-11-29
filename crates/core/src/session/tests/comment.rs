//! Conversation writes, through the session, GitHub transport and Store.

use super::*;
use crate::facts::pull_requests::NodeId;
use crate::github::{Selection, Write};
use crate::read_only::WritableRepository;

const WAIT: Duration = Duration::from_secs(5);
const POSTED: &str = "2026-11-01T09:00:00Z";

fn accepted(id: &str) -> Result<Reply, Unreachable> {
    reply_ok(
        &json!({
            "data": {"addComment": {"commentEdge": {"node": {
                "fullDatabaseId": id,
                "author": { "login": "viewer" },
                "createdAt": POSTED,
                "bodyHTML": "<p>Thanks for the patch.</p>",
                "isMinimized": false
            }}}}
        })
        .to_string(),
    )
}

fn seeded(name: &str) -> (Folders, TempPath) {
    let (folders, folder) = temp_folders(name);
    let db = Store::open(&folders.database()).unwrap();
    db.save_issue_content(
        &gcmon(),
        7,
        IssueContent {
            id: Some(NodeId::new("I_7".to_owned())),
            ..empty_conversation()
        },
    )
    .unwrap();
    db.save_pull_request_content(
        &gcmon(),
        8,
        (
            PullRequestContent {
                conversation: IssueContent {
                    id: Some(NodeId::new("PR_8".to_owned())),
                    ..empty_conversation()
                },
                reviews: Vec::new(),
                earlier_reviews: 0,
                head: None,
                pending: Vec::new(),
            },
            hours_ago(2),
        ),
    )
    .unwrap();
    db.close();
    (folders, folder)
}

fn access(transport: impl Transport + 'static) -> GitHubAccess {
    GitHubAccess {
        transport: Box::new(transport),
        token_from: SIGNED_IN,
    }
}

#[test]
fn acknowledges_a_comment_below_the_rate_floor_after_the_store_and_the_change_for_that_item() {
    let (folders, _folder) = seeded("comment-ack");
    let below_floor = rate_limit::signed_in_below_the_floor(hours_ago(-1));
    let (script, asked) = Scripted::new(vec![below_floor, accepted("21")]);
    let (board, changed) = changes_board();
    let session = Session::start(board, Ok(folders), reaching(access(script)), HOURLY);

    session
        .fetching()
        .post_comment(gcmon(), 7, "Thanks".to_owned())
        .unwrap();

    assert_eq!(
        changed.recv_timeout(WAIT).unwrap(),
        Change {
            repository: gcmon(),
            items: vec![7]
        }
    );
    let content = session
        .reader()
        .issue_content(&gcmon(), 7)
        .unwrap()
        .unwrap();
    assert_eq!(content.comments.len(), 1);
    assert_eq!(
        content.comments[0].comment.body_html,
        "<p>Thanks for the patch.</p>"
    );
    drop(asked.recv_timeout(WAIT).unwrap());
    let (operation, variables) = asked.recv_timeout(WAIT).unwrap();
    assert_eq!(operation, "AddComment");
    assert_eq!(
        variables,
        json!({ "input": { "subjectId": "I_7", "body": "Thanks" } })
    );
    session.stop(PLENTY);
}

#[test]
fn comments_on_a_pr_are_saved_and_two_writes_are_spaced_apart() {
    let (folders, _folder) = seeded("comment-pr");
    let (script, _) = Scripted::new(vec![signed_in(), accepted("21"), accepted("22")]);
    let session = Session::start(quiet_board(), Ok(folders), reaching(access(script)), HOURLY);

    let started = Instant::now();
    session
        .fetching()
        .post_comment(gcmon(), 8, "First".to_owned())
        .unwrap();
    session
        .fetching()
        .post_comment(gcmon(), 8, "Second".to_owned())
        .unwrap();

    assert!(started.elapsed() >= Duration::from_secs(1));
    let content = session
        .reader()
        .pull_request_content(&gcmon(), 8)
        .unwrap()
        .unwrap();
    assert_eq!(content.conversation.comments.len(), 2);
    session.stop(PLENTY);
}

#[test]
fn a_comment_without_a_token_reports_why_nothing_was_sent() {
    let (folders, _folder) = seeded("comment-no-token");
    let (script, asked) = Scripted::new(Vec::new());
    let access = GitHubAccess {
        token_from: NO_GH,
        ..access(script)
    };
    let session = Session::start(quiet_board(), Ok(folders), reaching(access), HOURLY);

    let problem = session
        .fetching()
        .post_comment(gcmon(), 7, "Thanks".to_owned())
        .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NoToken);
    assert!(asked.try_recv().is_err());
    session.stop(PLENTY);
}

#[test]
fn refused_or_uncertain_writes_leave_the_cached_conversation_as_it_was() {
    let (folders, _folder) = seeded("comment-refused");
    let replies = vec![
        signed_in(),
        Err(Unreachable::Offline),
        Err(Unreachable::WriteOutcomeUnknown),
        reply_ok(r#"{"data":{"addComment":{"commentEdge":{"node":null}}}}"#),
        reply_ok(r#"{"errors":[{"type":"FORBIDDEN","message":"Read-only"}]}"#),
        replied(403, "Forbidden"),
        replied(502, "Bad Gateway"),
        reply_ok(r#"{"errors":[{"type":"RATE_LIMITED","message":"rate limit"}]}"#),
    ];
    let (script, asked) = Scripted::new(replies);
    let session = Session::start(quiet_board(), Ok(folders), reaching(access(script)), HOURLY);
    let post = || {
        session
            .fetching()
            .post_comment(gcmon(), 7, "Thanks".to_owned())
            .unwrap_err()
    };

    assert_eq!(post().kind, ErrorKind::Offline);
    assert_eq!(post().kind, ErrorKind::WriteOutcomeUnknown);
    assert_eq!(post().message, "GitHub returned no comment.");
    assert_eq!(post().message, "GitHub said: Read-only");
    assert_eq!(post().kind, ErrorKind::WriteRefused);
    assert_eq!(post().kind, ErrorKind::WriteOutcomeUnknown);
    let limited = post();
    assert!(matches!(
        limited.kind,
        ErrorKind::RateLimited { resets_at: Some(_) }
    ));
    assert_eq!(post(), limited);
    assert_eq!(asked.try_iter().count(), 8);
    let content = session
        .reader()
        .issue_content(&gcmon(), 7)
        .unwrap()
        .unwrap();
    assert!(content.comments.is_empty());
    session.stop(PLENTY);
}

#[test]
fn a_comment_accepted_by_github_without_a_store_commit_cannot_be_retried() {
    let (folders, _folder) = seeded("comment-store-failed");
    let store = Store::open(&folders.database()).unwrap();
    crate::store::testing::refuse_new_comments(&store);
    store.close();
    let (script, _) = Scripted::new(vec![signed_in(), accepted("21")]);
    let session = Session::start(quiet_board(), Ok(folders), reaching(access(script)), HOURLY);

    let problem = session
        .fetching()
        .post_comment(gcmon(), 7, "Thanks".to_owned())
        .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
    assert!(problem.message.starts_with("GitHub accepted the comment."));
    session.stop(PLENTY);
}

struct ReplayedComment(Replayer);

impl Transport for ReplayedComment {
    fn post(&self, _token: &Token, _request: &Request<'_>) -> Result<Reply, Unreachable> {
        signed_in()
    }

    fn write(
        &self,
        token: &Token,
        target: &WritableRepository,
        sent: (&Write, Selection<'_>),
    ) -> Result<Reply, Unreachable> {
        self.0.write(token, target, sent)
    }
}

#[test]
fn replays_the_comment_selected_by_the_live_recording() {
    let (folders, _folder) = seeded("comment-replay");
    let transport = ReplayedComment(Replayer::new(recordings()));
    let session = Session::start(
        quiet_board(),
        Ok(folders),
        reaching(access(transport)),
        HOURLY,
    );

    session
        .fetching()
        .post_comment(gcmon(), 7, "Thanks".to_owned())
        .unwrap();

    let content = session
        .reader()
        .issue_content(&gcmon(), 7)
        .unwrap()
        .unwrap();
    assert_eq!(content.comments.len(), 1);
    assert!(
        content.comments[0]
            .comment
            .body_html
            .starts_with("Lorem ipsum")
    );
    session.stop(PLENTY);
}
