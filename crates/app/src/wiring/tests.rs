use super::*;
use crate::specta_builder;
use crate::tests::{cpython, no_folders, temp_folders};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use tauri::test::{MockRuntime, mock_builder, mock_context, noop_assets};
use tauri::{App, Listener, WebviewWindow};
use tsugiki_core::facts::CommitSha;
use tsugiki_core::facts::issue_content::{Comment, IssueContent};
use tsugiki_core::facts::pull_request_content::{
    Anchor, DiffHunk, Opening, PullRequestContent, Resolution, Review, Side, Subject, Submission,
    ThreadComment, ThreadId, ThreadLine, ThreadPermissions,
};
use tsugiki_core::facts::pull_requests::{PullRequestFacts, ReviewState};
use tsugiki_core::github::replay::Replayer;
use tsugiki_core::github::testing::{Canned, RATE_LIMIT, SIGNED_IN, answer, page_info};
use tsugiki_core::github::{Reply, Request, Transport, Unreachable};
use tsugiki_core::login::Login;
use tsugiki_core::mirror_source::MirrorSource;
use tsugiki_core::releases::testing::{offline, release};
use tsugiki_core::repository::RepositoryName;
use tsugiki_core::repository_settings::RepositorySettings;
use tsugiki_core::settings::{Home, SettingsFiles};
use tsugiki_core::testing::pr_facts;
use tsugiki_core::token::Token;
use tsugiki_core::web::{GitHubItem, WebAddress};
use tsugiki_test_git::{
    TempPath, mirror_with_branch, pass_on, run_git, ty, wait_for_message, wait_until,
};

/// Longer than any of these tests should wait on a working app.
const PLENTY: Duration = Duration::from_secs(60);

/// GitHub reached through `transport`, with gh signed in.
fn access(transport: impl Transport + 'static) -> GitHubAccess {
    GitHubAccess {
        transport: Box::new(transport),
        token_from: SIGNED_IN,
    }
}

/// Real GitHub's answers, recorded for the core's fixtures.
fn recordings() -> GitHubAccess {
    access(Replayer::new(tsugiki_core::testing::recordings()))
}

fn no_network() -> GitHubAccess {
    access(Canned(Err(Unreachable::Offline)))
}

/// Says when a request arrives, then holds it until the test lets go. A regression then shows up as
/// a slow test that still ends.
struct StuckGitHub {
    arrived: Sender<()>,
    released: Receiver<()>,
}

impl Transport for StuckGitHub {
    fn post(&self, _: &Token, _: &Request<'_>) -> Result<Reply, Unreachable> {
        self.arrived.send(()).unwrap_or(());
        self.released.recv_timeout(PLENTY).unwrap_or(());
        Err(Unreachable::Offline)
    }
}

/// The app as `startup.rs` wires it, on Tauri's mock runtime with a webview to send commands from. It
/// listens before the session starts, so it hears every event.
struct Wired {
    core: Core,
    webview: WebviewWindow<MockRuntime>,
    statuses: Receiver<Value>,
    workbenches: Receiver<Value>,
    acted: Receiver<Value>,
    failed_reads: Receiver<Value>,
    last_syncs: Receiver<Value>,
    repository_syncs: Receiver<Value>,
    activities: Receiver<Value>,
    refresh_schedules: Receiver<Value>,
    points: Receiver<Value>,
    points_back: Receiver<Value>,
    in_flight: Receiver<Value>,
    clonings: Receiver<Value>,
    problems: Receiver<Value>,
    questions: Receiver<Value>,
    states: Receiver<Value>,
    held: Receiver<Value>,
    heads: Receiver<Value>,
    head_failures: Receiver<Value>,
    new_versions: Receiver<Value>,
    servers: Receiver<Value>,
    app: App<MockRuntime>,
}

impl Wired {
    /// The app with mirrors cloned from a folder with nothing in it, so each clone fails at once.
    fn start(folders: Result<Folders, Error>, access: GitHubAccess) -> Self {
        Self::start_cloning_from(folders, access, Remotes::under("no-remotes/".to_owned()))
    }

    fn start_cloning_from(
        folders: Result<Folders, Error>,
        github: GitHubAccess,
        remotes: Remotes,
    ) -> Self {
        Self::start_picking(folders, github, remotes, Arc::new(|_| None))
    }

    /// The app whose picker gives what `pick` gives.
    fn start_picking(
        folders: Result<Folders, Error>,
        github: GitHubAccess,
        remotes: Remotes,
        pick: PickPath,
    ) -> Self {
        let outside = Outside {
            github,
            releases: Box::new(|_| offline()),
            remotes,
            pick,
        };
        Self::start_outside(folders, outside)
    }

    fn start_outside(folders: Result<Folders, Error>, outside: Outside) -> Self {
        let builder = specta_builder();
        let app = mock_builder()
            .invoke_handler(builder.invoke_handler())
            .build(mock_context(noop_assets()))
            .unwrap();
        assert!(app.manage(Started::now()), "only this manages the start");
        builder.mount_events(&app);
        let statuses = hear(&app, "status-changed");
        let workbenches = hear(&app, "changed");
        let acted = hear(&app, "acted");
        let failed_reads = hear(&app, "read-failed");
        let last_syncs = hear(&app, "last-sync-changed");
        let repository_syncs = hear(&app, "repository-sync-changed");
        let activities = hear(&app, "sync-activity-changed");
        let refresh_schedules = hear(&app, "refresh-schedule-changed");
        let points = hear(&app, "hour-points-changed");
        let points_back = hear(&app, "points-back-changed");
        let in_flight = hear(&app, "in-flight-changed");
        let clonings = hear(&app, "cloning-changed");
        let problems = hear(&app, "mirror-problem-changed");
        let questions = hear(&app, "mirror-question-changed");
        let states = hear(&app, "mirror-states-changed");
        let held = hear(&app, "mirrors-held-changed");
        let heads = hear(&app, "heads-fetched");
        let head_failures = hear(&app, "heads-fetch-failed");
        let new_versions = hear(&app, "new-version-found");
        let servers = hear(&app, "language-servers-changed");
        // The window opens before the core connects, as `startup.rs` opens it.
        let webview = tauri::WebviewWindowBuilder::new(&app, "main", tauri::WebviewUrl::default())
            .build()
            .unwrap();
        app.state::<Started>().window_shown();
        let core = connect_core(app.handle(), folders, outside, Duration::from_secs(3600));
        Self {
            core,
            webview,
            statuses,
            workbenches,
            acted,
            failed_reads,
            last_syncs,
            repository_syncs,
            activities,
            refresh_schedules,
            points,
            points_back,
            in_flight,
            clonings,
            problems,
            questions,
            states,
            held,
            heads,
            head_failures,
            new_versions,
            servers,
            app,
        }
    }

    /// The webview's answer to `command`, through Tauri's own handling of its arguments and threads.
    #[expect(
        clippy::unwrap_in_result,
        reason = "the `Result` is the command's answer, and anything else should fail the test"
    )]
    fn ask(&self, command: &str, arguments: Value) -> Result<Value, Value> {
        tauri::test::get_ipc_response(
            &self.webview,
            tauri::webview::InvokeRequest {
                cmd: command.to_owned(),
                callback: tauri::ipc::CallbackFn(0),
                error: tauri::ipc::CallbackFn(1),
                url: self.webview.url().unwrap(),
                body: tauri::ipc::InvokeBody::Json(arguments),
                headers: tauri::http::HeaderMap::default(),
                invoke_key: tauri::test::INVOKE_KEY.to_owned(),
            },
        )
        .map(|answer| answer.deserialize().unwrap())
    }

    /// Calls `command` with `arguments`, as [`Wired::ask`] does, for what it does, and fails the test unless
    /// it succeeds.
    fn call(&self, command: &str, arguments: Value) {
        let answer = self.ask(command, arguments);
        assert!(answer.is_ok(), "{command} failed: {answer:?}");
    }

    /// Marks CPython's item `number` unseen, and answers with each change the window heard up to the
    /// mark's. The session takes its messages in order, so the mark's change comes after those of what came
    /// before it.
    fn heard_until_marked(&self, number: u32) -> Vec<Value> {
        let marked = json!({
            "repository": CPYTHON,
            "unseen": { "number": number, "archived": null },
            "asked": asking(1),
        });
        self.call("mark_unseen", marked);
        let mut heard = Vec::new();
        while heard
            .last()
            .is_none_or(|change: &Value| change["items"] != json!([number]))
        {
            heard.push(self.workbenches.recv_timeout(PLENTY).unwrap());
        }
        heard
    }

    fn stop(self) -> Self {
        self.core.stop(PLENTY);
        self
    }
}

/// The ask the window gives an action, about the Workbench view it shows (#1052).
fn asking(id: u64) -> Value {
    json!({ "id": id, "listing": { "kind": "workbench", "view": { "kind": "whole" } } })
}

/// Each payload of `event`, as the webview would get it.
fn hear(app: &App<MockRuntime>, event: &str) -> Receiver<Value> {
    let (heard, payloads) = channel();
    #[expect(
        unused_results,
        reason = "the listener lasts as long as the app, which the test drops at its end"
    )]
    app.listen(event, move |event| {
        pass_on(&heard, serde_json::from_str(event.payload()).unwrap());
    });
    payloads
}

const CPYTHON: &str = "python/cpython";

fn add_cpython() -> Value {
    json!({ "repository": { "name": CPYTHON, "source": { "kind": "download" }, "read_only": false } })
}

/// The answer `home`, with no time of opening, as a test can't know when it ran.
fn untimed(home: &Value) -> Value {
    let mut home = home.clone();
    home["opened_at"] = Value::Null;
    for other in home["others"].as_array_mut().into_iter().flatten() {
        other["opened_at"] = Value::Null;
    }
    home
}

fn the_whole_workbench() -> Value {
    json!({ "repository": CPYTHON, "view": { "kind": "whole" } })
}

#[test]
fn with_no_folders_every_command_that_needs_them_says_so_in_the_cores_form() {
    let wired = Wired::start(Err(no_folders()), no_network());

    let checking = wired.ask("check_repository", json!({ "input": "a/b" }));
    let adding = wired.ask("add_repository", add_cpython());
    let reading = wired.ask(
        "workbench",
        json!({ "repository": "a/b", "view": { "kind": "whole" } }),
    );
    let files = wired.ask(
        "pull_request_files",
        json!({ "repository": "a/b", "number": 1 }),
    );
    let layout = wired.ask("save_pane_layout", json!({ "layout": { "sidebar": 240 } }));
    let machine = wired.ask("on_this_machine", json!({}));
    drop(wired.stop());

    let checking = checking.unwrap_err();
    assert_eq!(checking["kind"], "offline");
    assert!(
        checking["message"]
            .as_str()
            .unwrap()
            .contains("isn't connected")
    );
    let adding = adding.unwrap_err();
    assert_eq!(adding["kind"], "internal");
    assert_eq!(adding["message"], no_folders().message);
    assert_eq!(reading.unwrap_err()["kind"], "internal");
    assert_eq!(files.unwrap_err()["message"], no_folders().message);
    assert_eq!(layout.unwrap_err()["message"], no_folders().message);
    assert_eq!(machine.unwrap_err()["message"], no_folders().message);
}

#[test]
fn a_development_build_opens_devtools_for_the_window_that_asks() {
    let wired = Wired::start(Err(no_folders()), no_network());

    let about = wired.ask("about", json!({}));
    let opened = wired.ask("open_devtools", json!({}));
    drop(wired.stop());

    assert_eq!(about.unwrap()["build"], "development");
    assert_eq!(opened, Ok(Value::Null));
}

#[test]
fn the_account_page_hears_the_token_comes_from_gh() {
    let wired = Wired::start(Err(no_folders()), no_network());

    let source = wired.ask("token_source", json!({}));
    drop(wired.stop());

    assert_eq!(source, Ok(json!("gh")));
}

#[test]
fn a_name_that_isnt_one_is_refused_before_the_missing_folders_matter() {
    let wired = Wired::start(Err(no_folders()), no_network());
    let nonsense =
        json!({ "name": "nonsense", "source": { "kind": "download" }, "read_only": false });

    let adding = wired.ask("add_repository", json!({ "repository": nonsense }));
    let checking = wired.ask("check_repository", json!({ "input": "nonsense" }));
    let costing = wired.ask("mirror_cost", json!({ "repository": "nonsense" }));
    let reading = wired.ask(
        "workbench",
        json!({ "repository": "nonsense", "view": { "kind": "whole" } }),
    );
    drop(wired.stop());

    assert_eq!(adding.unwrap_err()["kind"], "not_found");
    assert_eq!(checking.unwrap_err()["kind"], "not_found");
    assert_eq!(costing.unwrap_err()["kind"], "not_found");
    assert_eq!(reading.unwrap_err()["kind"], "not_found");
}

#[test]
fn startup_timeline_reports_the_native_phases_once_the_database_is_open() {
    let (folders, _root) = temp_folders("wired-startup-timeline");
    let wired = Wired::start(Ok(folders), no_network());

    let mut timeline = Value::Null;
    wait_until(PLENTY, || {
        timeline = wired.ask("startup_timeline", json!({})).unwrap();
        !timeline.is_null()
    });
    drop(wired.stop());

    assert_eq!(timeline["window"]["start_ms"], 0.0);
    assert!(timeline["window"]["duration_ms"].as_f64().unwrap() >= 0.0);
    assert!(timeline["core_database"]["duration_ms"].as_f64().unwrap() >= 0.0);
    assert!(
        timeline["running_ms"].as_f64().unwrap()
            >= timeline["core_database"]["start_ms"].as_f64().unwrap()
    );
}

#[test]
fn the_files_tabs_check_of_a_mirrors_cost_goes_to_the_session_and_back() {
    let (folders, _root) = temp_folders("wired-cost");
    let wired = Wired::start(Ok(folders), no_network());

    let answer = wired.ask("mirror_cost", json!({ "repository": CPYTHON }));
    drop(wired.stop());

    let answer = answer.unwrap_err();
    assert_eq!(answer["kind"], "offline");
    assert_eq!(answer["message"], "Tsugiki can't reach GitHub.");
}

#[test]
fn a_fetch_of_an_item_the_database_lacks_goes_to_the_session_and_back() {
    let (folders, _root) = temp_folders("wired-fetch-item");
    let wired = Wired::start(Ok(folders), no_network());

    let answer = wired.ask("fetch_item", json!({ "repository": CPYTHON, "number": 12 }));
    let nonsense = wired.ask(
        "fetch_item",
        json!({ "repository": "nonsense", "number": 12 }),
    );
    drop(wired.stop());

    assert_eq!(
        answer.unwrap(),
        json!({ "kind": "unfetched", "why": "offline" })
    );
    assert_eq!(nonsense.unwrap_err()["kind"], "not_found");
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_conversation_write_goes_to_the_session_and_back_with_its_error() {
    let (folders, _root) = temp_folders("wired-post-comment");
    let wired = Wired::start(Ok(folders), no_network());

    let answer = wired.ask(
        "post_comment",
        json!({ "input": {"repository": CPYTHON, "number": 12, "body": "Thanks", "revision": 1}, "checking": "__CHANNEL__:7" }),
    );
    let empty = wired.ask(
        "post_comment",
        json!({ "input": {"repository": CPYTHON, "number": 12, "body": "  ", "revision": 1}, "checking": "__CHANNEL__:8" }),
    );
    let oversized = wired.ask(
        "post_comment",
        json!({
            "input": {
                "repository": CPYTHON,
                "number": 12,
                "body": "a".repeat(262_145),
                "revision": 1
            },
            "checking": "__CHANNEL__:11"
        }),
    );
    let bad_comment_rev = wired.ask(
        "post_comment",
        json!({ "input": {"repository": CPYTHON, "number": 12, "body": "Thanks", "revision": 0}, "checking": "__CHANNEL__:10" }),
    );
    let saved = wired.ask(
        "save_unsent_text",
        json!({
            "key": { "repository": CPYTHON, "kind": "conversation", "number": 12 },
            "body": "Draft via command",
            "revision": 1,
            "basedOn": 0
        }),
    );
    let bad_rev = wired.ask(
        "save_unsent_text",
        json!({
            "key": { "repository": CPYTHON, "kind": "conversation", "number": 12 },
            "body": "Draft",
            "revision": 0,
            "basedOn": 0
        }),
    );
    let close = wired.ask(
        "close_on_github",
        json!({ "input": {
            "repository": CPYTHON, "number": 12, "action": { "kind": "not_planned" }
        }, "checking": "__CHANNEL__:9" }),
    );
    let close_with_time = wired.ask(
        "close_on_github",
        json!({ "input": {
            "repository": CPYTHON, "number": 12, "action": { "kind": "not_planned" },
            "submitted_at": "2026-11-04T10:00:00Z"
        }, "checking": "__CHANNEL__:10" }),
    );
    drop(wired.stop());

    assert_eq!(answer.unwrap_err()["kind"], "conflict");
    assert_eq!(empty.unwrap_err()["kind"], "query_refused");
    let oversized = oversized.unwrap_err();
    assert_eq!(oversized["kind"], "query_refused");
    assert_eq!(
        oversized["message"],
        "Comment is 262145 bytes, over GitHub's 262,144-byte limit."
    );
    assert_eq!(bad_comment_rev.unwrap_err()["kind"], "query_refused");
    assert!(saved.is_ok());
    assert_eq!(bad_rev.unwrap_err()["kind"], "query_refused");
    assert_eq!(close.unwrap_err()["kind"], "conflict");
    assert_eq!(close_with_time.unwrap_err()["kind"], "conflict");
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn a_review_write_goes_to_the_session_and_back_with_its_error() {
    let (folders, _root) = temp_folders("wired-review-writes");
    let wired = Wired::start(Ok(folders), no_network());
    let head = "0123456789abcdef0123456789abcdef01234567";
    let range = json!({
        "kind": "line",
        "path": "Lib/spam.py",
        "side": "RIGHT",
        "line": 3,
        "start": { "side": "LEFT", "line": 2 },
        "head": head
    });
    let file = json!({ "kind": "file", "path": "Lib/spam.py" });

    let thread = wired.ask(
        "post_review_thread",
        json!({ "input": {"repository": CPYTHON, "number": 12, "target": range, "body": "Thanks", "revision": 1}, "checking": "__CHANNEL__:7" }),
    );
    let file_thread = wired.ask(
        "post_review_thread",
        json!({ "input": {"repository": CPYTHON, "number": 12, "target": file, "body": "Thanks", "revision": 1}, "checking": "__CHANNEL__:8" }),
    );
    let empty = wired.ask(
        "post_review_thread",
        json!({ "input": {"repository": CPYTHON, "number": 12, "target": range, "body": "  ", "revision": 1}, "checking": "__CHANNEL__:9" }),
    );
    let oversized = wired.ask(
        "post_review_thread",
        json!({
            "input": {
                "repository": CPYTHON,
                "number": 12,
                "target": range,
                "body": "a".repeat(262_145),
                "revision": 1
            },
            "checking": "__CHANNEL__:10"
        }),
    );
    let reversed = wired.ask(
        "post_review_thread",
        json!({
            "input": {
                "repository": CPYTHON,
                "number": 12,
                "target": {
                    "kind": "line",
                    "path": "Lib/spam.py",
                    "side": "RIGHT",
                    "line": 1,
                    "start": { "side": "RIGHT", "line": 2 },
                    "head": head
                },
                "body": "Thanks",
                "revision": 1
            },
            "checking": "__CHANNEL__:11"
        }),
    );
    let bad_thread_rev = wired.ask(
        "post_review_thread",
        json!({ "input": {"repository": CPYTHON, "number": 12, "target": range, "body": "Thanks", "revision": 0}, "checking": "__CHANNEL__:12" }),
    );
    let reply = wired.ask(
        "reply_to_review_thread",
        json!({ "input": {"repository": CPYTHON, "number": 12, "thread": "PRRT_1", "body": "Thanks", "revision": 1}, "checking": "__CHANNEL__:13" }),
    );
    let empty_reply = wired.ask(
        "reply_to_review_thread",
        json!({ "input": {"repository": CPYTHON, "number": 12, "thread": "PRRT_1", "body": "  ", "revision": 1}, "checking": "__CHANNEL__:14" }),
    );
    let bad_reply_rev = wired.ask(
        "reply_to_review_thread",
        json!({ "input": {"repository": CPYTHON, "number": 12, "thread": "PRRT_1", "body": "Thanks", "revision": 0}, "checking": "__CHANNEL__:15" }),
    );
    drop(wired.stop());

    assert_eq!(thread.unwrap_err()["kind"], "conflict");
    assert_eq!(file_thread.unwrap_err()["kind"], "conflict");
    assert_eq!(empty.unwrap_err()["kind"], "query_refused");
    let oversized = oversized.unwrap_err();
    assert_eq!(oversized["kind"], "query_refused");
    assert_eq!(
        oversized["message"],
        "Comment is 262145 bytes, over GitHub's 262,144-byte limit."
    );
    assert_eq!(reversed.unwrap_err()["kind"], "query_refused");
    assert_eq!(bad_thread_rev.unwrap_err()["kind"], "query_refused");
    assert_eq!(reply.unwrap_err()["kind"], "conflict");
    assert_eq!(empty_reply.unwrap_err()["kind"], "query_refused");
    assert_eq!(bad_reply_rev.unwrap_err()["kind"], "query_refused");
}

#[test]
fn a_submit_goes_to_the_session_and_back_with_its_error() {
    let (folders, _root) = temp_folders("wired-submit");
    let wired = Wired::start(Ok(folders), no_network());

    let approve = wired.ask(
        "submit_review",
        json!({ "input": {"repository": CPYTHON, "number": 12, "target": {"kind": "pending", "review": "PRR_1"}, "event": {"kind": "approve"}, "body": "Ship it", "revision": 1}, "checking": "__CHANNEL__:7" }),
    );
    let bare = wired.ask(
        "submit_review",
        json!({ "input": {"repository": CPYTHON, "number": 12, "target": {"kind": "pending", "review": "PRR_1"}, "event": {"kind": "approve"}}, "checking": "__CHANNEL__:8" }),
    );
    let oversized = wired.ask(
        "submit_review",
        json!({
            "input": {"repository": CPYTHON, "number": 12, "target": {"kind": "pending", "review": "PRR_1"}, "event": {"kind": "comment"}, "body": "a".repeat(262_145), "revision": 1},
            "checking": "__CHANNEL__:9"
        }),
    );
    let bad_rev = wired.ask(
        "submit_review",
        json!({ "input": {"repository": CPYTHON, "number": 12, "target": {"kind": "pending", "review": "PRR_1"}, "event": {"kind": "request_changes"}, "body": "No", "revision": 0}, "checking": "__CHANNEL__:10" }),
    );
    let direct = wired.ask(
        "submit_review",
        json!({ "input": {"repository": CPYTHON, "number": 12, "target": {"kind": "new"}, "event": {"kind": "approve"}}, "checking": "__CHANNEL__:11" }),
    );
    let direct_blank = wired.ask(
        "submit_review",
        json!({ "input": {"repository": CPYTHON, "number": 12, "target": {"kind": "new"}, "event": {"kind": "comment"}}, "checking": "__CHANNEL__:12" }),
    );
    let direct_blank_changes = wired.ask(
        "submit_review",
        json!({ "input": {"repository": CPYTHON, "number": 12, "target": {"kind": "new"}, "event": {"kind": "request_changes"}, "body": "  ", "revision": 1}, "checking": "__CHANNEL__:13" }),
    );
    drop(wired.stop());

    assert_eq!(approve.unwrap_err()["kind"], "conflict");
    assert_eq!(bare.unwrap_err()["kind"], "conflict");
    assert_eq!(direct.unwrap_err()["kind"], "conflict");
    let direct_blank = direct_blank.unwrap_err();
    assert_eq!(direct_blank["kind"], "query_refused");
    assert_eq!(direct_blank["message"], "A Comment needs a summary.");
    let direct_blank_changes = direct_blank_changes.unwrap_err();
    assert_eq!(direct_blank_changes["kind"], "query_refused");
    assert_eq!(
        direct_blank_changes["message"],
        "Request changes needs a summary."
    );
    let oversized = oversized.unwrap_err();
    assert_eq!(oversized["kind"], "query_refused");
    assert_eq!(
        oversized["message"],
        "Summary is 262145 bytes, over GitHub's 262,144-byte limit."
    );
    assert_eq!(bad_rev.unwrap_err()["kind"], "query_refused");
}

#[test]
fn a_discard_goes_to_the_session_and_back_with_its_error() {
    let (folders, _root) = temp_folders("wired-discard");
    let wired = Wired::start(Ok(folders), no_network());

    let discard = wired.ask(
        "discard_review",
        json!({ "input": {"repository": CPYTHON, "number": 12, "review": "PRR_1"}, "checking": "__CHANNEL__:11" }),
    );
    drop(wired.stop());

    assert_eq!(discard.unwrap_err()["kind"], "conflict");
}

#[test]
fn an_edit_draft_goes_to_the_session_and_back_with_its_error() {
    let (folders, _root) = temp_folders("wired-edit-draft");
    let wired = Wired::start(Ok(folders), no_network());

    let edit = wired.ask(
        "update_review_comment",
        json!({
            "input": {
                "repository": CPYTHON,
                "number": 12,
                "draft": "PRRC_1",
                "original_body": "Old draft",
                "body": "New draft",
                "revision": 1
            },
            "checking": "__CHANNEL__:20"
        }),
    );
    let empty = wired.ask(
        "update_review_comment",
        json!({
            "input": {
                "repository": CPYTHON,
                "number": 12,
                "draft": "PRRC_1",
                "original_body": "Old draft",
                "body": "  ",
                "revision": 1
            },
            "checking": "__CHANNEL__:21"
        }),
    );
    let bad_revision = wired.ask(
        "update_review_comment",
        json!({
            "input": {
                "repository": CPYTHON,
                "number": 12,
                "draft": "PRRC_1",
                "original_body": "Old draft",
                "body": "New draft",
                "revision": 0
            },
            "checking": "__CHANNEL__:22"
        }),
    );
    drop(wired.stop());

    assert_eq!(edit.unwrap_err()["kind"], "conflict");
    assert_eq!(empty.unwrap_err()["kind"], "query_refused");
    assert_eq!(bad_revision.unwrap_err()["kind"], "query_refused");
}

#[test]
fn a_posted_edit_goes_to_the_session_and_back_with_its_error() {
    let (folders, _root) = temp_folders("wired-edit-posted");
    let wired = Wired::start(Ok(folders), no_network());

    let edit = wired.ask(
        "update_posted_comment",
        json!({
            "input": {
                "repository": CPYTHON,
                "number": 12,
                "comment": "IC_1",
                "original_body": "Old text",
                "body": "New text",
                "revision": 1
            },
            "checking": "__CHANNEL__:20"
        }),
    );
    let empty = wired.ask(
        "update_posted_comment",
        json!({
            "input": {
                "repository": CPYTHON,
                "number": 12,
                "comment": "IC_1",
                "original_body": "Old text",
                "body": "  ",
                "revision": 1
            },
            "checking": "__CHANNEL__:21"
        }),
    );
    let bad_revision = wired.ask(
        "update_posted_comment",
        json!({
            "input": {
                "repository": CPYTHON,
                "number": 12,
                "comment": "IC_1",
                "original_body": "Old text",
                "body": "New text",
                "revision": 0
            },
            "checking": "__CHANNEL__:22"
        }),
    );
    drop(wired.stop());

    assert_eq!(edit.unwrap_err()["kind"], "conflict");
    assert_eq!(empty.unwrap_err()["kind"], "query_refused");
    assert_eq!(bad_revision.unwrap_err()["kind"], "query_refused");
}

#[test]
fn a_submitted_edit_goes_to_the_session_and_back_with_its_error() {
    let (folders, _root) = temp_folders("wired-edit-submitted");
    let wired = Wired::start(Ok(folders), no_network());

    let edit = wired.ask(
        "update_submitted_comment",
        json!({
            "input": {
                "repository": CPYTHON,
                "number": 12,
                "comment": "PRRC_1",
                "original_body": "Old text",
                "body": "New text",
                "revision": 1
            },
            "checking": "__CHANNEL__:20"
        }),
    );
    let empty = wired.ask(
        "update_submitted_comment",
        json!({
            "input": {
                "repository": CPYTHON,
                "number": 12,
                "comment": "PRRC_1",
                "original_body": "Old text",
                "body": "  ",
                "revision": 1
            },
            "checking": "__CHANNEL__:21"
        }),
    );
    let bad_revision = wired.ask(
        "update_submitted_comment",
        json!({
            "input": {
                "repository": CPYTHON,
                "number": 12,
                "comment": "PRRC_1",
                "original_body": "Old text",
                "body": "New text",
                "revision": 0
            },
            "checking": "__CHANNEL__:22"
        }),
    );
    drop(wired.stop());

    assert_eq!(edit.unwrap_err()["kind"], "conflict");
    assert_eq!(empty.unwrap_err()["kind"], "query_refused");
    assert_eq!(bad_revision.unwrap_err()["kind"], "query_refused");
}

#[test]
fn an_item_edit_goes_to_the_session_and_back_with_its_error() {
    let (folders, _root) = temp_folders("wired-edit-item");
    let wired = Wired::start(Ok(folders), no_network());

    let input = |title: &str, body: String, title_revision: u32| {
        json!({
            "input": {
                "repository": CPYTHON,
                "number": 12,
                "original_title": "Old title",
                "original_body": "Old description",
                "title": title,
                "body": body,
                "title_revision": title_revision,
                "body_revision": 1
            },
            "checking": "__CHANNEL__:20"
        })
    };
    let edit = wired.ask(
        "update_item",
        json!({
            "input": {
                "repository": CPYTHON,
                "number": 12,
                "original_title": "Old title",
                "original_body": "Old description",
                "title": "New title",
                "body": "New description",
                "title_revision": 1,
                "body_revision": 1
            },
            "checking": "__CHANNEL__:20"
        }),
    );
    let empty_title = wired.ask("update_item", input(" ", "New description".to_owned(), 1));
    let over_limit = wired.ask("update_item", input("New title", "x".repeat(262_145), 1));
    let bad_title_revision = wired.ask(
        "update_item",
        input("New title", "New description".to_owned(), 0),
    );
    let mut bad_body = input("New title", "New description".to_owned(), 1);
    bad_body["input"]["body_revision"] = json!(0);
    let bad_body_revision = wired.ask("update_item", bad_body);
    drop(wired.stop());

    assert_eq!(edit.unwrap_err()["kind"], "conflict");
    assert_eq!(empty_title.unwrap_err()["kind"], "query_refused");
    let over_limit = over_limit.unwrap_err();
    assert_eq!(over_limit["kind"], "query_refused");
    assert_eq!(
        over_limit["message"],
        "Description is 262145 bytes, over GitHub's 262,144-byte limit."
    );
    assert_eq!(bad_title_revision.unwrap_err()["kind"], "query_refused");
    assert_eq!(bad_body_revision.unwrap_err()["kind"], "query_refused");
}

#[test]
fn delete_checks_the_draft_and_undo_preserves_existing_unsent_text() {
    let (folders, _root) = temp_folders("wired-delete-draft");
    let wired = Wired::start(Ok(folders), no_network());
    let deletion = wired.ask("delete_review_comment", json!({
        "input": {"repository": CPYTHON, "number": 12, "draft":"PRRC_1","original_body":"Original"},
        "checking":"__CHANNEL__:20"
    }));
    assert_eq!(deletion.unwrap_err()["kind"], "conflict");
    let key = json!({"repository": CPYTHON, "kind":"reply", "thread":"PRRT_1", "number":12});
    let save = json!({"key":key, "body":"Original"});
    let first = wired.ask("restore_draft_text", save.clone()).unwrap();
    assert_eq!(first, 1);
    let collision = wired.ask("restore_draft_text", save.clone()).unwrap_err();
    assert_eq!(collision["kind"], "conflict");
    drop(
        wired
            .ask(
                "save_unsent_text",
                json!({"key":key,"body":null,"revision":2,"basedOn":1}),
            )
            .unwrap(),
    );
    assert_eq!(wired.ask("restore_draft_text", save).unwrap(), 3);
    drop(wired.stop());
}

#[test]
fn a_thread_resolution_goes_to_the_session_and_back_with_its_error() {
    let (folders, _root) = temp_folders("wired-thread-resolution");
    let wired = Wired::start(Ok(folders), no_network());

    let resolve = wired.ask(
        "set_thread_resolution",
        json!({
            "input": {
                "repository": CPYTHON,
                "number": 12,
                "thread": "PRRT_1",
                "action": "resolve"
            },
            "checking": "__CHANNEL__:13"
        }),
    );
    let unresolve = wired.ask(
        "set_thread_resolution",
        json!({
            "input": {
                "repository": CPYTHON,
                "number": 12,
                "thread": "PRRT_1",
                "action": "unresolve"
            },
            "checking": "__CHANNEL__:14"
        }),
    );
    drop(wired.stop());

    assert_eq!(resolve.unwrap_err()["kind"], "conflict");
    assert_eq!(unresolve.unwrap_err()["kind"], "conflict");
}

#[test]
fn a_file_viewed_change_goes_to_the_session_and_back_with_its_error() {
    let (folders, _root) = temp_folders("wired-file-viewed");
    let wired = Wired::start(Ok(folders), no_network());

    let mark = wired.ask(
        "set_file_viewed",
        json!({
            "input": {
                "repository": CPYTHON,
                "number": 12,
                "path": "src/lib.rs",
                "action": "mark"
            },
            "checking": "__CHANNEL__:15"
        }),
    );
    let unmark = wired.ask(
        "set_file_viewed",
        json!({
            "input": {
                "repository": CPYTHON,
                "number": 12,
                "path": "src/lib.rs",
                "action": "unmark"
            },
            "checking": "__CHANNEL__:16"
        }),
    );
    drop(wired.stop());

    assert_eq!(mark.unwrap_err()["kind"], "conflict");
    assert_eq!(unmark.unwrap_err()["kind"], "conflict");
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn unsent_text_restores_per_conversation_and_repository_across_restart() {
    let (folders, _root) = temp_folders("wired-unsent-restart");
    let cpython = RepositoryName::parse(CPYTHON).unwrap();
    let gcmon = RepositoryName::parse("some-maintainer/gcmon").unwrap();
    let store = tsugiki_core::store::Store::open(&folders.database()).unwrap();
    store.remember_login(&Login::new("octocat")).unwrap();
    let issue_seven = tsugiki_core::testing::issue_facts(7);
    store
        .save_issues(&cpython, vec![issue_seven.clone()])
        .unwrap();
    store.save_issues(&gcmon, vec![issue_seven]).unwrap();
    store
        .save_pull_requests(&cpython, vec![pr_facts(8)])
        .unwrap();
    store.close();

    let wired = Wired::start(Ok(folders.clone()), no_network());
    let save = |wired: &Wired, repository: &str, number: u32, body: Option<&str>, revision: i64| {
        drop(
            wired
                .ask(
                    "save_unsent_text",
                    json!({
                        "key": { "repository": repository, "kind": "conversation", "number": number },
                        "body": body,
                        "revision": revision,
                        "basedOn": revision - 1
                    }),
                )
                .unwrap(),
        );
    };
    save(&wired, CPYTHON, 7, Some("cpython issue 7"), 1);
    save(&wired, CPYTHON, 8, Some("cpython pr 8"), 1);
    save(&wired, "some-maintainer/gcmon", 7, Some("gcmon issue 7"), 1);
    drop(wired.stop());

    // Restart on the same database: each place restores its own text through the view model.
    let restarted = Wired::start(Ok(folders), no_network());
    let cpython_issue = restarted
        .ask("issue", json!({ "repository": CPYTHON, "number": 7 }))
        .unwrap();
    let cpython_pr = restarted
        .ask(
            "pull_request",
            json!({ "repository": CPYTHON, "number": 8 }),
        )
        .unwrap();
    let gcmon_issue = restarted
        .ask(
            "issue",
            json!({ "repository": "some-maintainer/gcmon", "number": 7 }),
        )
        .unwrap();
    assert_eq!(
        cpython_issue["unsent"],
        json!({ "revision": 1, "state": { "kind": "draft", "body": "cpython issue 7", "not_sent": false } })
    );
    assert_eq!(
        cpython_pr["unsent"],
        json!({ "revision": 1, "state": { "kind": "draft", "body": "cpython pr 8", "not_sent": false } })
    );
    assert_eq!(
        gcmon_issue["unsent"],
        json!({ "revision": 1, "state": { "kind": "draft", "body": "gcmon issue 7", "not_sent": false } })
    );

    // Clearing the box and receiving a delayed older save leaves it empty.
    save(&restarted, CPYTHON, 7, None, 2);
    save(&restarted, CPYTHON, 7, Some("stale"), 1);
    let cleared = restarted
        .ask("issue", json!({ "repository": CPYTHON, "number": 7 }))
        .unwrap();
    drop(restarted.stop());
    assert_eq!(
        cleared["unsent"],
        json!({ "revision": 2, "state": { "kind": "empty" } })
    );
    assert_eq!(cleared["pending_close"], json!(null));
}

#[test]
fn moving_unsent_text_refuses_a_place_that_was_never_stranded() {
    let (folders, _root) = temp_folders("wired-move-unsent");
    let wired = Wired::start(Ok(folders), no_network());
    let target = |line: u32| {
        json!({
            "kind": "line", "path": "Lib/ast.py", "side": "RIGHT",
            "line": line, "start": null, "head": "0123abc"
        })
    };
    let key = |repository: &str, line: u32| json!({ "repository": repository, "kind": "new_thread", "number": 42, "target": target(line) });
    drop(
        wired
            .ask(
                "save_unsent_text",
                json!({ "key": key(CPYTHON, 45), "body": "Keep me", "revision": 1, "basedOn": 0 }),
            )
            .unwrap(),
    );

    // The text was never stranded, so the move refuses and keeps its place.
    let refused = wired
        .ask(
            "move_unsent_text",
            json!({ "source": key(CPYTHON, 45), "destination": key(CPYTHON, 50), "revision": 1 }),
        )
        .unwrap_err();
    // A move across repositories is refused before the Store is asked.
    let elsewhere = wired
        .ask(
            "move_unsent_text",
            json!({
                "source": key("some-maintainer/gcmon", 45),
                "destination": key(CPYTHON, 50),
                "revision": 1
            }),
        )
        .unwrap_err();
    drop(wired.stop());

    assert_eq!(refused["kind"], "conflict");
    assert_eq!(
        refused["message"],
        "This comment is no longer waiting to be placed."
    );
    assert_eq!(elsewhere["kind"], "query_refused");
}

#[test]
fn the_add_dialogs_check_goes_to_the_session_and_back() {
    let (folders, _root) = temp_folders("wired-check");
    let wired = Wired::start(Ok(folders), no_network());

    let answer = wired.ask("check_repository", json!({ "input": CPYTHON }));
    drop(wired.stop());

    let answer = answer.unwrap_err();
    assert_eq!(answer["kind"], "offline");
    assert_eq!(answer["message"], "Tsugiki can't reach GitHub.");
}

#[test]
fn a_newer_version_reaches_the_window_as_an_event_and_through_its_command() {
    let (folders, _root) = temp_folders("wired-new-version");
    let outside = Outside {
        github: no_network(),
        releases: Box::new(|_| release("v999.0.0")),
        remotes: Remotes::under("no-remotes/".to_owned()),
        pick: Arc::new(|_| None),
    };
    let wired = Wired::start_outside(Ok(folders), outside);

    let heard = wired.new_versions.recv_timeout(PLENTY).unwrap();
    let asked = wired.ask("new_version", json!({}));
    drop(wired.stop());

    let expected = json!({
        "version": "999.0.0",
        "page": "https://github.com/tsugiki/tsugiki/releases/tag/v999.0.0",
    });
    assert_eq!(heard, expected);
    assert_eq!(asked.unwrap(), expected);
}

#[test]
fn with_the_check_off_tsugiki_sends_releases_nothing() {
    assert_releases_hear_nothing("wired-no-check", "[releases]\ncheck = false\n");
}

#[test]
fn settings_tsugiki_cant_read_send_releases_nothing_as_they_may_turn_the_check_off() {
    assert_releases_hear_nothing("wired-unread-check", "[releases]\ncheck = \"no\"\n");
}

/// Starts the app with `settings` as its `settings.toml`, and checks that it neither asks Releases nor
/// says that a version is out.
fn assert_releases_hear_nothing(name: &str, settings: &str) {
    let (folders, _root) = temp_folders(name);
    std::fs::write(folders.settings_file(), settings).unwrap();
    let (asking, asks) = channel();
    let outside = Outside {
        github: no_network(),
        releases: Box::new(move |_| {
            asking.send(()).unwrap_or(());
            release("v999.0.0")
        }),
        remotes: Remotes::under("no-remotes/".to_owned()),
        pick: Arc::new(|_| None),
    };
    let wired = Wired::start_outside(Ok(folders), outside);

    // Without a check, nothing keeps the stand-in for Releases.
    let asked = asks.recv_timeout(PLENTY);
    let answer = wired.ask("new_version", json!({}));
    drop(wired.stop());

    assert_eq!(asked, Err(std::sync::mpsc::RecvTimeoutError::Disconnected));
    assert_eq!(answer.unwrap(), Value::Null);
}

#[test]
fn themes_answers_with_the_theme_in_force_and_the_theme_of_each_side_the_settings_chose() {
    let (folders, _root) = temp_folders("wired-themes");
    let settings = "[appearance]\ntheme = \"light\"\ndark_theme = \"Gruvbox Dark Hard\"\n";
    std::fs::write(folders.settings_file(), settings).unwrap();
    let wired = Wired::start(Ok(folders), no_network());

    let answer = wired.ask("themes", json!({}));
    drop(wired.stop());

    let answer = answer.unwrap();
    assert_eq!(answer["theme"], json!({ "kind": "side", "side": "light" }));
    assert_eq!(answer["light"]["chosen"], "VS Code Light Modern");
    assert_eq!(answer["dark"]["chosen"], "Gruvbox Dark Hard");
    assert_eq!(answer["dark"]["all"][1]["name"], "Gruvbox Dark Hard");
    assert_eq!(answer["dark"]["all"][1]["tokens"][0]["value"], "#1d2021");
}

/// Settings › General shows its `[appearance]` on the window before Apply saves it, worked out by the
/// rules the file's goes by, and the file stays as it was (#757).
#[test]
fn preview_themes_answers_with_the_themes_an_appearance_would_show_and_saves_nothing() {
    let (folders, _root) = temp_folders("wired-preview-themes");
    let file = folders.settings_file();
    let wired = Wired::start(Ok(folders), no_network());

    let appearance = json!({
        "theme": "Gruvbox Dark Hard",
        "light_theme": "Gruvbox Light Hard",
        "dark_theme": "Solarized Dark",
    });
    let answer = wired.ask("preview_themes", json!({ "appearance": appearance }));
    drop(wired.stop());

    let answer = answer.unwrap();
    assert_eq!(
        answer["theme"],
        json!({ "kind": "named", "name": "Gruvbox Dark Hard", "side": "dark" })
    );
    assert_eq!(answer["light"]["chosen"], "Gruvbox Light Hard");
    assert_eq!(answer["dark"]["chosen"], "VS Code Dark Modern");
    assert!(!file.exists());
}

/// The name stays in the file, as a theme file may be mended, and the window follows the system until then
/// (#755).
#[test]
fn a_theme_no_theme_has_follows_the_system_and_names_the_file_and_the_line() {
    let (folders, _root) = temp_folders("wired-theme-missing");
    let file = folders.settings_file();
    std::fs::write(&file, "[appearance]\n\ntheme = \"Dusk\"\n").unwrap();
    let wired = Wired::start(Ok(folders), no_network());

    let answer = wired.ask("themes", json!({}));
    drop(wired.stop());

    let answer = answer.unwrap();
    assert_eq!(answer["theme"], json!({ "kind": "system" }));
    let problem = format!(
        "{}, line 3: No theme is named \"Dusk\", so Tsugiki follows the system.",
        file.display()
    );
    assert_eq!(answer["problems"], json!([problem]));
}

/// The page turns the window after each `themes` answer it takes. Kept on a side, the window says nothing of
/// the system, and back to following it, the side it is on, which Tauri's mock window gives as light.
#[test]
fn turn_window_turns_the_window_that_asks_and_says_the_side_it_turned_back_to() {
    let wired = Wired::start(Err(no_folders()), no_network());

    let kept = wired.ask("turn_window", json!({ "side": "dark" }));
    let back = wired.ask("turn_window", json!({ "side": null }));
    drop(wired.stop());

    assert_eq!(kept, Ok(Value::Null));
    assert_eq!(back, Ok(json!("light")));
}

/// The themes come from the folder beside the settings file in use, read again on each ask, so an edited
/// file shows without a restart (#519).
#[test]
fn themes_reads_the_themes_folder_beside_settings_path_on_each_ask() {
    let (folders, root) = temp_folders("wired-theme-files");
    let dotfiles = root.join("dotfiles");
    std::fs::create_dir_all(dotfiles.join("themes")).unwrap();
    std::fs::write(dotfiles.join("tsugiki.toml"), "").unwrap();
    let path = dotfiles.join("tsugiki.toml");
    let path = path.to_str().unwrap().replace('\\', "/");
    std::fs::write(
        folders.machine_file(),
        format!("settings_path = \"{path}\"\n"),
    )
    .unwrap();
    let night = |bg: &str| format!("name = \"Night\"\nkind = \"dark\"\n[colors]\nbg = \"{bg}\"\n");
    let file = dotfiles.join("themes").join("night.toml");
    std::fs::write(&file, night("#000010")).unwrap();
    let wired = Wired::start(Ok(folders), no_network());

    let first = wired.ask("themes", json!({})).unwrap();
    std::fs::write(&file, night("#000020")).unwrap();
    let saved = wired.ask(
        "save_theme",
        json!({ "pick": { "kind": "named", "name": "Night" } }),
    );
    let second = wired.ask("themes", json!({})).unwrap();
    drop(wired.stop());
    let settings = std::fs::read_to_string(dotfiles.join("tsugiki.toml")).unwrap();

    assert_eq!(first["dark"]["all"][2]["name"], "Night");
    assert_eq!(first["dark"]["all"][2]["tokens"][0]["value"], "#000010");
    assert_eq!(first["theme"], json!({ "kind": "system" }));
    assert_eq!(saved.unwrap(), Value::Null);
    assert_eq!(second["dark"]["all"][2]["tokens"][0]["value"], "#000020");
    assert_eq!(
        second["theme"],
        json!({ "kind": "named", "name": "Night", "side": "dark" })
    );
    assert_eq!(settings, "[appearance]\ntheme = \"Night\"\n");
}

/// The picker saves `theme` alone (#756): a Theme's name, which must be a Theme's, or Follow system.
#[test]
fn a_theme_the_picker_saves_is_in_force_after_a_restart() {
    let (folders, _root) = temp_folders("wired-pick-theme");
    let wired = Wired::start(Ok(folders.clone()), no_network());
    let saved = wired.ask(
        "save_theme",
        json!({ "pick": { "kind": "named", "name": "Gruvbox Dark Hard" } }),
    );
    let unknown = wired.ask(
        "save_theme",
        json!({ "pick": { "kind": "named", "name": "Dusk" } }),
    );
    // A page that loads again, as after a crash of the webview, finds the theme picked.
    let reloaded = wired.ask("themes", json!({})).unwrap();
    drop(wired.stop());

    let restarted = Wired::start(Ok(folders.clone()), no_network());
    let themes = restarted.ask("themes", json!({})).unwrap();
    let file = std::fs::read_to_string(folders.settings_file()).unwrap();
    let following = restarted.ask("save_theme", json!({ "pick": { "kind": "system" } }));
    let after = restarted.ask("themes", json!({})).unwrap();
    drop(restarted.stop());

    assert_eq!(saved.unwrap(), Value::Null);
    let unknown = unknown.unwrap_err();
    assert_eq!(unknown["kind"], "not_found");
    assert_eq!(unknown["message"], r#"No theme is named "Dusk"."#);
    let dark = json!({ "kind": "named", "name": "Gruvbox Dark Hard", "side": "dark" });
    assert_eq!(reloaded["theme"], dark);
    assert_eq!(themes["theme"], dark);
    assert_eq!(themes["dark"]["chosen"], "VS Code Dark Modern");
    assert_eq!(file, "[appearance]\ntheme = \"Gruvbox Dark Hard\"\n");
    assert_eq!(following.unwrap(), Value::Null);
    assert_eq!(after["theme"], json!({ "kind": "system" }));
}

/// The Settings dialog reads a hand edit as it opens (ADR 0014), and what its Apply keeps lasts through a
/// restart (#520).
#[test]
fn settings_reads_a_hand_edit_as_it_opens_and_apply_lasts_through_a_restart() {
    let (folders, _root) = temp_folders("wired-settings-apply");
    let wired = Wired::start(Ok(folders.clone()), no_network());
    std::fs::write(folders.settings_file(), "[releases]\ncheck = false\n").unwrap();

    let started = wired.ask("settings", json!({})).unwrap();
    let reread = wired.ask("reread_settings", json!({})).unwrap();
    let changes = json!({ "status_bar": { "visible": false } });
    let applied = wired.ask("apply_settings", json!({ "changes": changes }));
    drop(wired.stop());

    let restarted = Wired::start(Ok(folders.clone()), no_network());
    let after = restarted.ask("settings", json!({})).unwrap();
    drop(restarted.stop());
    let file = std::fs::read_to_string(folders.settings_file()).unwrap();

    assert_eq!(started["settings"]["releases"]["check"], true);
    assert_eq!(reread["settings"]["releases"]["check"], false);
    assert_eq!(reread["problems"], json!([]));
    assert_eq!(applied.unwrap()["settings"]["status_bar"]["visible"], false);
    assert_eq!(after["settings"]["status_bar"]["visible"], false);
    assert_eq!(after["settings"]["releases"]["check"], false);
    assert_eq!(
        file,
        "[releases]\ncheck = false\n\n[status_bar]\nvisible = false\n"
    );
}

/// Add repository's Read-only box makes the Repository Read-only by choice, and its page's switch, through
/// Apply, lets it write again (#915).
#[test]
fn a_repository_added_read_only_is_so_by_choice_until_its_page_s_switch_is_applied() {
    let (folders, _root) = temp_folders("wired-read-only");
    let wired = Wired::start(Ok(folders.clone()), no_network());
    let cpython = json!({ "repository": CPYTHON });
    let read_only = json!({ "name": CPYTHON, "source": { "kind": "download" }, "read_only": true });

    drop(
        wired
            .ask("add_repository", json!({ "repository": read_only }))
            .unwrap(),
    );
    let added = std::fs::read_to_string(folders.settings_file()).unwrap();
    let chosen = wired.ask("repository_state", cpython.clone()).unwrap();
    let switch = json!({ "read_only": [{ "repository": CPYTHON, "read_only": false }] });
    let applied = wired.ask("apply_settings", json!({ "changes": switch }));
    let writes = wired.ask("repository_state", cpython).unwrap();
    drop(wired.stop());
    let file = std::fs::read_to_string(folders.settings_file()).unwrap();

    assert!(added.contains("read_only = true"), "{added}");
    assert_eq!(chosen["read_only"], json!(["chosen"]));
    let repository = &applied.unwrap()["settings"]["repositories"][0];
    assert_eq!(repository.get("read_only"), None, "{repository}");
    assert_eq!(writes["read_only"], json!([]));
    assert!(!file.contains("read_only"), "{file}");
}

/// An Apply that switches Read-only on a Repository the window never opened tells the window, whose page of
/// that Repository in Settings asks for its state again while the dialog stays open (#1057).
#[test]
fn an_apply_tells_the_window_of_a_repository_it_never_opened() {
    let (folders, _root) = temp_folders("wired-apply-unopened");
    let wired = Wired::start(Ok(folders.clone()), no_network());
    drop(wired.ask("add_repository", add_cpython()).unwrap());
    let file = std::fs::read_to_string(folders.settings_file()).unwrap();
    let peps = "python/peps";
    let added = format!("{file}\n[[repositories]]\nname = \"{peps}\"\n");
    std::fs::write(folders.settings_file(), added).unwrap();

    drop(wired.ask("reread_settings", json!({})).unwrap());
    drop(wired.heard_until_marked(1));
    let writes = wired.ask("repository_state", json!({ "repository": peps }));
    let switch = json!({ "read_only": [{ "repository": peps, "read_only": true }] });
    wired.call("apply_settings", json!({ "changes": switch }));
    let heard = wired.heard_until_marked(2);
    let chosen = wired.ask("repository_state", json!({ "repository": peps }));
    drop(wired.stop());

    assert_eq!(writes.unwrap()["read_only"], json!([]));
    assert_eq!(
        heard,
        [
            json!({ "repository": peps, "items": [] }),
            json!({ "repository": CPYTHON, "items": [2] }),
        ]
    );
    assert_eq!(chosen.unwrap()["read_only"], json!(["chosen"]));
}

/// Settings › Repositories hears what each Repository has on this machine (#533).
#[test]
fn settings_hears_where_each_mirror_gets_its_objects_and_how_much_of_the_disk_it_takes() {
    let (folders, _root) = temp_folders("wired-on-this-machine");
    let wired = Wired::start(Ok(folders), no_network());
    drop(wired.ask("add_repository", add_cpython()).unwrap());

    let found = wired.ask("on_this_machine", json!({}));
    drop(wired.stop());

    let cpython = json!({
        "repository": CPYTHON,
        "source": { "kind": "download" },
        "mirror": { "kind": "missing" },
    });
    assert_eq!(found, Ok(json!([cpython])));
}

/// Conventions edited by hand regroup a Repository's PRs with no change to the store (ADR 0011), so the
/// Settings dialog's reread tells the window, whose views read their items again (#822). It does so though
/// another command's reload of the files took the edit in first, and a reread with nothing new says nothing.
#[test]
fn conventions_edited_by_hand_reach_the_window_as_a_change_once_the_settings_are_read_again() {
    let (folders, _root) = temp_folders("wired-conventions");
    let wired = Wired::start(Ok(folders.clone()), no_network());
    drop(wired.ask("add_repository", add_cpython()).unwrap());
    let file = std::fs::read_to_string(folders.settings_file()).unwrap();

    drop(wired.ask("reread_settings", json!({})).unwrap());
    let edited = file.replace("conventions = \"cpython\"", "conventions = \"github\"");
    std::fs::write(folders.settings_file(), &edited).unwrap();
    let layout = json!({ "layout": { "sidebar": 240 } });
    drop(wired.ask("save_pane_layout", layout).unwrap());
    let reread = wired.ask("reread_settings", json!({})).unwrap();
    let heard = wired.heard_until_marked(8);
    drop(wired.stop());

    assert_ne!(edited, file, "{file}");
    assert_eq!(
        reread["settings"]["repositories"][0]["conventions"],
        "github"
    );
    // The first change is the add's, which lists CPython anew.
    assert_eq!(
        heard,
        [
            json!({ "repository": CPYTHON, "items": [] }),
            json!({ "repository": CPYTHON, "items": [] }),
            json!({ "repository": CPYTHON, "items": [8] }),
        ]
    );
}

#[test]
fn the_add_dialogs_check_of_a_repository_tsugiki_has_answers_without_github() {
    let (folders, _root) = temp_folders("wired-held");
    let wired = Wired::start(Ok(folders), no_network());

    let added = wired.ask("add_repository", add_cpython());
    let answer = wired.ask("check_repository", json!({ "input": "Python/CPython" }));
    drop(wired.stop());

    assert_eq!(added.unwrap()["screen"], "repository");
    assert_eq!(answer.unwrap(), json!({ "kind": "held", "name": CPYTHON }));
}

#[test]
fn the_request_in_flight_reaches_the_window_until_it_ends() {
    let (folders, _root) = temp_folders("wired-in-flight");
    let (arrived, request_arrived) = channel();
    let (release, released) = channel();
    let wired = Wired::start(Ok(folders), access(StuckGitHub { arrived, released }));
    request_arrived.recv_timeout(PLENTY).unwrap();

    // The read of the token goes first, and ends before the request.
    let token_read = wired.in_flight.recv_timeout(PLENTY).unwrap();
    let token_read_ended = wired.in_flight.recv_timeout(PLENTY).unwrap();
    let heard = wired.in_flight.recv_timeout(PLENTY).unwrap();
    let asked = wired.ask("in_flight", json!({})).unwrap();
    drop(release);
    let ended = wired.in_flight.recv_timeout(PLENTY).unwrap();
    let after = wired.ask("in_flight", json!({})).unwrap();
    drop(wired.stop());

    assert_eq!(token_read["asked"], json!({ "kind": "token" }));
    assert_eq!(token_read_ended, Value::Null);
    assert_eq!(heard["asked"], json!({ "kind": "status" }));
    assert!(heard["since"].is_string(), "{heard}");
    assert_eq!(asked, heard);
    assert_eq!(ended, Value::Null);
    assert_eq!(after, Value::Null);
}

#[test]
fn an_add_and_a_read_dont_wait_for_github() {
    let (folders, _root) = temp_folders("wired-stuck");
    let (arrived, request_arrived) = channel();
    let (release, released) = channel();
    let wired = Wired::start(Ok(folders), access(StuckGitHub { arrived, released }));
    request_arrived.recv_timeout(PLENTY).unwrap();

    let started = Instant::now();
    let added = wired.ask("add_repository", add_cpython());
    let read = wired.ask("workbench", the_whole_workbench());
    let waited = started.elapsed();
    drop(release);
    drop(wired.stop());

    assert_eq!(added.unwrap()["screen"], "repository");
    assert_eq!(read.unwrap()["items"], json!([]));
    assert!(waited < PLENTY / 2, "{waited:?}");
}

#[test]
fn the_panes_layout_stays_on_this_machine_across_a_restart() {
    let (folders, _root) = temp_folders("wired-panes");
    let wired = Wired::start(Ok(folders.clone()), no_network());
    let before = wired.ask("pane_layout", json!({})).unwrap();
    let layout = json!({
        "sidebar": 240,
        "list": null,
        "peek": 24,
        "split_peek": 320,
        "rail": 360,
        "sidebar_hidden": true,
        "sidebar_icons": true,
        "list_hidden": true,
        "detail_only_hid": "both",
        "order": "last_update",
    });
    let saved = wired.ask("save_pane_layout", json!({ "layout": layout }));
    drop(wired.stop());

    let restarted = Wired::start(Ok(folders.clone()), no_network());
    let reopened = restarted.ask("pane_layout", json!({})).unwrap();
    drop(restarted.stop());
    let synced = folders.settings_file().exists();

    assert_eq!(
        before,
        json!({
            "sidebar": null,
            "list": null,
            "peek": null,
            "split_peek": null,
            "rail": null,
            "sidebar_hidden": false,
            "sidebar_icons": false,
            "list_hidden": false,
            "detail_only_hid": null,
            "order": "attention",
        })
    );
    assert_eq!(
        (saved.unwrap(), reopened, synced),
        (layout.clone(), layout, false)
    );
}

#[test]
fn the_palettes_recent_commands_stay_on_this_machine_across_a_restart() {
    let (folders, _root) = temp_folders("wired-commands");
    let wired = Wired::start(Ok(folders.clone()), no_network());
    let before = wired.ask("recent_commands", json!({})).unwrap();
    drop(wired.ask("remember_command", json!({ "command": "Open Settings" })));
    let saved = wired.ask("remember_command", json!({ "command": "Reset Layout" }));
    drop(wired.stop());

    let restarted = Wired::start(Ok(folders.clone()), no_network());
    let reopened = restarted.ask("recent_commands", json!({})).unwrap();
    drop(restarted.stop());
    let synced = folders.settings_file().exists();

    assert_eq!(before, json!([]));
    let recent = json!(["Reset Layout", "Open Settings"]);
    assert_eq!(
        (saved.unwrap(), reopened, synced),
        (recent.clone(), recent, false)
    );
}

#[test]
fn a_repository_added_reaches_both_files_and_opens_after_a_restart() {
    let (folders, _root) = temp_folders("wired-restart");
    let wired = Wired::start(Ok(folders.clone()), no_network());
    let before = wired.ask("home", json!({})).unwrap();
    let added = wired.ask("add_repository", add_cpython()).unwrap();
    let after = wired.ask("home", json!({})).unwrap();
    drop(wired.stop());

    let settings = std::fs::read_to_string(folders.settings_file()).unwrap();
    let machine = std::fs::read_to_string(folders.machine_file()).unwrap();
    let restarted = Wired::start(Ok(folders), no_network());
    let reopened = restarted.ask("home", json!({})).unwrap();
    drop(restarted.stop());

    assert_eq!(before["screen"], "onboarding");
    assert!(added["opened_at"].is_string(), "{added}");
    assert_eq!(untimed(&added), json!(cpython()));
    assert_eq!(after, added);
    assert_eq!(reopened, added);
    assert!(
        settings.contains(r#"name = "python/cpython""#),
        "{settings}"
    );
    assert!(
        settings.contains(r#"conventions = "cpython""#),
        "{settings}"
    );
    assert!(
        machine.contains(r#"{ name = "python/cpython", opened_at = "#),
        "{machine}"
    );
}

#[test]
fn a_switch_opens_the_repository_syncs_it_and_a_restart_reopens_it() {
    let (folders, _root) = temp_folders("wired-switch");
    let wired = Wired::start(Ok(folders.clone()), no_network());
    wired.call("add_repository", add_cpython());
    let peps =
        json!({ "name": "python/peps", "source": { "kind": "download" }, "read_only": false });
    wired.call("add_repository", json!({ "repository": peps }));

    let opened = wired.ask("open_repository", json!({ "name": "Python/CPython" }));
    let home = wired.ask("home", json!({})).unwrap();
    let synced: Vec<Value> = (0..3)
        .map(|_| wired.last_syncs.recv_timeout(PLENTY).unwrap()["repository"].clone())
        .collect();
    let gone = wired.ask("open_repository", json!({ "name": "python/gone" }));
    let nonsense = wired.ask("open_repository", json!({ "name": "nonsense" }));
    drop(wired.stop());
    let restarted = Wired::start(Ok(folders), no_network());
    let reopened = restarted.ask("home", json!({})).unwrap();
    drop(restarted.stop());

    // The Repository picker lists the one left behind below the open one, opened when it was added.
    let opened = opened.unwrap();
    let mut switched = json!(cpython());
    switched["others"] = json!([{ "name": "python/peps", "opened_at": null }]);
    assert_eq!(untimed(&opened), switched);
    assert!(opened["others"][0]["opened_at"].is_string(), "{opened}");
    assert_eq!(home, opened);
    // The session tells the status bar when each Repository opened last synced, the switched-to one last.
    assert_eq!(synced, [CPYTHON, "python/peps", CPYTHON]);
    assert_eq!(
        gone.unwrap_err()["message"],
        "Tsugiki doesn't have python/gone."
    );
    assert_eq!(nonsense.unwrap_err()["kind"], "not_found");
    assert_eq!(reopened, opened);
}

/// The status of a session whose GitHub can't be reached and that knows nobody, with no problem.
fn offline_status() -> Value {
    json!({ "account": { "state": "offline" }, "problem": null })
}

#[test]
fn a_window_that_loads_after_an_announcement_gets_the_same_status() {
    let (folders, _root) = temp_folders("wired-status");
    let wired = Wired::start(Ok(folders), no_network());

    let announced = wired.statuses.recv_timeout(PLENTY).unwrap();
    let asked = wired.ask("status", json!({})).unwrap();
    drop(wired.stop());

    assert_eq!(announced, offline_status());
    assert_eq!(asked, announced);
}

#[test]
fn a_repository_s_state_says_offline_once_github_cant_be_reached() {
    let (folders, _root) = temp_folders("wired-repository-state");
    let wired = Wired::start(Ok(folders), no_network());
    let cpython = json!({ "repository": CPYTHON });

    assert_eq!(
        wired.statuses.recv_timeout(PLENTY).unwrap(),
        offline_status()
    );
    let state = wired.ask("repository_state", cpython);
    drop(wired.stop());

    assert_eq!(
        state,
        Ok(json!({ "read_only": [], "connection": "offline" }))
    );
}

#[test]
fn a_repository_no_sync_has_reached_has_no_last_sync_or_counts_and_a_bad_name_is_refused() {
    let (folders, _root) = temp_folders("wired-repository-sync");
    let wired = Wired::start(Ok(folders), no_network());

    let synced = wired.ask("repository_sync", json!({ "repository": CPYTHON }));
    let refused = wired.ask("repository_sync", json!({ "repository": "cpython" }));
    drop(wired.stop());

    assert_eq!(synced, Ok(json!({ "last_sync": null, "open": null })));
    assert!(refused.is_err(), "{refused:?}");
}

/// What the smoke test's first check does through the window: Offline from the start, a refresh, then
/// "Connecting…" until GitHub fails again.
#[test]
fn a_refresh_while_offline_tells_the_window_connecting_then_offline() {
    let (folders, _root) = temp_folders("wired-refresh-offline");
    let wired = Wired::start(Ok(folders), no_network());
    let offline = offline_status();
    assert_eq!(wired.statuses.recv_timeout(PLENTY).unwrap(), offline);

    let clicked = wired.ask("refresh", json!({}));
    let connecting = wired.statuses.recv_timeout(PLENTY).unwrap();
    let after = wired.statuses.recv_timeout(PLENTY).unwrap();
    drop(wired.stop());

    assert_eq!(clicked, Ok(Value::Null));
    assert_eq!(
        (connecting, after),
        (
            json!({ "account": { "state": "reconnecting" }, "problem": null }),
            offline
        )
    );
}

/// A system browser that won't start.
fn no_browser(_: &WebAddress) -> Result<(), Error> {
    Err(Error::new(
        tsugiki_core::error::ErrorKind::Internal,
        "no browser",
    ))
}

#[test]
fn opening_an_issue_moves_nothing_and_mark_unseen_and_mark_seen_tell_the_window() {
    let (folders, _root) = temp_folders("wired-open-issue");
    let wired = Wired::start(Ok(folders), no_network());
    let issue_7 = json!({ "repository": CPYTHON, "number": 7 });
    let mark = json!({ "numbers": [7, 8], "up_to": "2026-11-01T09:00:00Z", "findings": [] });

    drop(wired.ask("open_issue", issue_7.clone()).unwrap());
    for moved in ["hide_item", "show_item", "close_item"] {
        drop(wired.ask(moved, issue_7.clone()).unwrap());
    }
    for moved in ["window_hidden", "window_shown", "window_loaded"] {
        drop(wired.ask(moved, json!({})).unwrap());
    }
    drop(
        wired
            .ask(
                "mark_unseen",
                json!({
                    "repository": CPYTHON,
                    "unseen": { "number": 8, "archived": null },
                    "asked": asking(1),
                }),
            )
            .unwrap(),
    );
    // The session takes its messages in order, so opening would have told the window first.
    let flagged = wired.workbenches.recv_timeout(PLENTY).unwrap();
    let after_flag = wired.acted.recv_timeout(PLENTY).unwrap();
    drop(
        wired
            .ask(
                "mark_seen",
                json!({ "repository": CPYTHON, "mark": mark, "asked": asking(2) }),
            )
            .unwrap(),
    );
    let seen = wired.workbenches.recv_timeout(PLENTY).unwrap();
    let after_seen = wired.acted.recv_timeout(PLENTY).unwrap();
    let held = wired.ask("issue", issue_7).unwrap();
    drop(wired.stop());

    assert_eq!(flagged, json!({ "repository": CPYTHON, "items": [8] }));
    assert_eq!(seen, json!({ "repository": CPYTHON, "items": [7, 8] }));
    assert_eq!(held, Value::Null, "nothing has saved an Issue #7");
    // The core answers each action it kept with the list it showed (#1052).
    for (after, id) in [(after_flag, 1), (after_seen, 2)] {
        assert_eq!(
            (&after["id"], &after["repository"]),
            (&json!(id), &json!(CPYTHON))
        );
        assert_eq!(after["page"]["kind"], "workbench");
    }
}

#[test]
fn archive_keep_archived_unarchive_and_mark_unseen_tell_the_window() {
    let (folders, _root) = temp_folders("wired-archive");
    let wired = Wired::start(Ok(folders), no_network());
    let item = json!({ "kind": "issue", "number": 7 });
    let mark = json!({ "numbers": [7, 8], "up_to": "2026-11-01T09:00:00Z", "findings": [] });

    let archive = json!({
        "repository": CPYTHON,
        "hiding": { "key": item, "mark": mark },
        "asked": asking(1),
    });
    drop(wired.ask("archive", archive.clone()).unwrap());
    let archived = wired.workbenches.recv_timeout(PLENTY).unwrap();
    drop(wired.ask("keep_archived", archive.clone()).unwrap());
    let kept = wired.workbenches.recv_timeout(PLENTY).unwrap();
    let unseen = json!({
        "repository": CPYTHON,
        "unseen": { "number": 8, "archived": item },
        "asked": asking(2),
    });
    drop(wired.ask("mark_unseen", unseen).unwrap());
    let flagged = wired.workbenches.recv_timeout(PLENTY).unwrap();
    drop(wired.ask("archive", archive).unwrap());
    drop(wired.workbenches.recv_timeout(PLENTY).unwrap());
    let unarchive = json!({ "repository": CPYTHON, "item": item, "asked": asking(3) });
    drop(wired.ask("unarchive", unarchive).unwrap());
    let unarchived = wired.workbenches.recv_timeout(PLENTY).unwrap();
    let unknown = json!({ "kind": "dependency_updates" });
    let refused = wired.ask(
        "unarchive",
        json!({ "repository": CPYTHON, "item": unknown, "asked": asking(4) }),
    );
    drop(wired.stop());

    assert_eq!(archived, json!({ "repository": CPYTHON, "items": [7, 8] }));
    assert_eq!(kept, archived);
    assert_eq!(flagged, json!({ "repository": CPYTHON, "items": [8, 7] }));
    assert_eq!(unarchived, json!({ "repository": CPYTHON, "items": [7] }));
    assert!(refused.is_err(), "a kind this version doesn't know");
}

#[test]
fn mute_and_unmute_tell_the_window() {
    let (folders, _root) = temp_folders("wired-mute");
    let wired = Wired::start(Ok(folders), no_network());
    let item = json!({ "kind": "pull_request", "number": 9 });
    let mark = json!({ "numbers": [9], "up_to": "2026-11-01T09:00:00Z", "findings": [] });

    let mute = json!({
        "repository": CPYTHON,
        "hiding": { "key": item, "mark": mark },
        "asked": asking(1),
    });
    drop(wired.ask("mute", mute).unwrap());
    let muted = wired.workbenches.recv_timeout(PLENTY).unwrap();
    drop(
        wired
            .ask("unmute", json!({ "repository": CPYTHON, "item": item }))
            .unwrap(),
    );
    let unmuted = wired.workbenches.recv_timeout(PLENTY).unwrap();
    drop(wired.stop());

    assert_eq!(muted, json!({ "repository": CPYTHON, "items": [9] }));
    assert_eq!(unmuted, muted);
}

#[test]
fn pin_and_unpin_tell_the_window() {
    let (folders, _root) = temp_folders("wired-pin");
    let wired = Wired::start(Ok(folders), no_network());
    let asked = json!({ "repository": CPYTHON, "number": 7, "asked": asking(1) });

    drop(wired.ask("pin", asked.clone()).unwrap());
    let pinned = wired.workbenches.recv_timeout(PLENTY).unwrap();
    drop(wired.ask("unpin", asked).unwrap());
    let unpinned = wired.workbenches.recv_timeout(PLENTY).unwrap();
    let refused = wired.ask(
        "pin",
        json!({ "repository": "no-slash", "number": 7, "asked": asking(2) }),
    );
    drop(wired.stop());

    assert_eq!(pinned, json!({ "repository": CPYTHON, "items": [7] }));
    assert_eq!(unpinned, pinned);
    assert!(refused.is_err(), "a Repository name that isn't one");
}

#[test]
fn mute_author_and_unmute_author_tell_the_window() {
    let (folders, _root) = temp_folders("wired-mute-author");
    let wired = Wired::start(Ok(folders), no_network());
    let asked = json!({ "repository": CPYTHON, "author": "some-author", "asked": asking(1) });

    drop(wired.ask("mute_author", asked.clone()).unwrap());
    let muted = wired.workbenches.recv_timeout(PLENTY).unwrap();
    drop(wired.ask("unmute_author", asked).unwrap());
    let unmuted = wired.workbenches.recv_timeout(PLENTY).unwrap();
    let refused = wired.ask(
        "mute_author",
        json!({ "repository": "no-slash", "author": "a", "asked": asking(2) }),
    );
    drop(wired.stop());

    // The store holds none of their items yet.
    assert_eq!(muted, json!({ "repository": CPYTHON, "items": [] }));
    assert_eq!(unmuted, muted);
    assert!(refused.is_err(), "a Repository name that isn't one");
}

#[test]
fn switch_show_muted_answers_once_saved_and_the_inbox_read_next_says_it_stands() {
    let (folders, _root) = temp_folders("wired-show-muted");
    let wired = Wired::start(Ok(folders), no_network());

    let switched = wired.ask(
        "switch_show_muted",
        json!({ "repository": CPYTHON, "show": "on" }),
    );
    let inbox = wired.ask(
        "inbox",
        json!({ "repository": CPYTHON, "page": { "kind": "latest" }, "search": "" }),
    );
    let refused = wired.ask(
        "switch_show_muted",
        json!({ "repository": CPYTHON, "show": "maybe" }),
    );
    let unnamed = wired.ask(
        "switch_show_muted",
        json!({ "repository": "no-slash", "show": "on" }),
    );
    drop(wired.stop());

    assert_eq!(switched, Ok(Value::Null));
    assert_eq!(inbox.unwrap()["show_muted"], "on");
    assert!(refused.is_err(), "a switch that is neither on nor off");
    assert!(unnamed.is_err(), "a Repository name that isn't one");
}

#[test]
fn undo_reverts_the_last_archive_and_tells_the_window() {
    let (folders, _root) = temp_folders("wired-undo");
    let wired = Wired::start(Ok(folders), no_network());
    let hiding = json!({
        "key": { "kind": "issue", "number": 7 },
        "mark": { "numbers": [7], "up_to": null, "findings": [] },
    });

    assert_eq!(
        wired.ask(
            "archive",
            json!({ "repository": CPYTHON, "hiding": hiding, "asked": asking(1) }),
        ),
        Ok(Value::Null)
    );
    drop(wired.workbenches.recv_timeout(PLENTY).unwrap());
    let available = wired.ask("undo_available", json!({}));
    let wrong_id = wired.ask("undo", json!({ "repository": CPYTHON, "expectedId": 999 }));
    let undone = wired.ask("undo", json!({ "repository": CPYTHON, "expectedId": 1 }));
    let changed = wired.workbenches.recv_timeout(PLENTY).unwrap();
    let cleared = wired.ask("undo_available", json!({}));
    let again = wired.ask("undo", json!({ "repository": CPYTHON, "expectedId": null }));
    let unnamed = wired.ask(
        "undo",
        json!({ "repository": "no-slash", "expectedId": null }),
    );
    drop(wired.stop());

    assert_eq!(
        available,
        Ok(
            json!({ "id": 1, "action_id": 1, "repository": CPYTHON, "action": "archive", "key": { "kind": "issue", "number": 7 } })
        )
    );
    assert_eq!(wrong_id, Ok(json!({ "kind": "nothing" })));
    assert_eq!(
        undone,
        Ok(
            json!({ "kind": "undone", "action": "archive", "key": { "kind": "issue", "number": 7 } })
        )
    );
    assert_eq!(changed, json!({ "repository": CPYTHON, "items": [7] }));
    assert_eq!(cleared, Ok(Value::Null));
    assert_eq!(again, Ok(json!({ "kind": "nothing" })));
    assert!(unnamed.is_err(), "a Repository name that isn't one");
}

#[test]
fn a_mark_seen_with_a_moment_or_a_commit_that_isnt_one_is_refused() {
    let (folders, _root) = temp_folders("wired-bad-mark");
    let wired = Wired::start(Ok(folders), no_network());
    let mark = json!({ "numbers": [7], "up_to": "yesterday", "findings": [] });
    let finding = json!({
        "number": 7,
        "reviewed": "1111111111111111111111111111111111111111",
        "head": "not a commit",
        "found_at": "2026-11-01T09:00:00Z",
    });
    let unparsed = json!({ "numbers": [7], "up_to": null, "findings": [finding] });

    let refused = wired.ask(
        "mark_seen",
        json!({ "repository": CPYTHON, "mark": mark, "asked": asking(1) }),
    );
    let bad_commit = wired.ask(
        "mark_seen",
        json!({ "repository": CPYTHON, "mark": unparsed, "asked": asking(2) }),
    );
    let bad_name = wired.ask(
        "mark_unseen",
        json!({
            "repository": "not a name",
            "unseen": { "number": 7, "archived": null },
            "asked": asking(3),
        }),
    );
    let wired = wired.stop();

    assert!(refused.is_err());
    assert!(bad_commit.is_err());
    assert_eq!(bad_name.unwrap_err()["kind"], "not_found");
    assert!(wired.workbenches.try_recv().is_err());
}

#[test]
fn a_pr_read_github_cant_answer_tells_the_window_it_waits_on_github() {
    let (folders, _root) = temp_folders("wired-pr-offline");
    let wired = Wired::start(Ok(folders), no_network());

    drop(
        wired
            .ask(
                "open_pull_request",
                json!({ "repository": CPYTHON, "number": 7 }),
            )
            .unwrap(),
    );
    let failed = wired.failed_reads.recv_timeout(PLENTY).unwrap();
    drop(wired.stop());

    assert_eq!(
        failed,
        json!({ "repository": CPYTHON, "number": 7, "why": "waits_on_github" })
    );
}

/// The Issue a Workbench lists with PR `number` in its tree.
fn issue_over(workbench: &Value, number: u64) -> &Value {
    listed(workbench)
        .into_iter()
        .find(|item| {
            let entries = item["pull_requests"].as_array().unwrap();
            entries.iter().any(|entry| entry["number"] == number)
        })
        .unwrap()
}

/// Waits for a `changed` event that names item `number`.
fn wait_for_change_to(changes: &Receiver<Value>, number: &Value) {
    heard_until(changes, |change| {
        change["items"]
            .as_array()
            .unwrap()
            .contains(number)
            .then_some(())
    });
}

/// What `found` finds in the first of what `events` hears that it finds anything in.
fn heard_until<T, U>(events: &Receiver<T>, mut found: impl FnMut(T) -> Option<U>) -> U {
    loop {
        if let Some(found) = found(events.recv_timeout(PLENTY).unwrap()) {
            return found;
        }
    }
}

/// What `events` hears up to the first null, which ends a run of announcements.
fn heard_until_null(events: &Receiver<Value>) -> Vec<Value> {
    std::iter::repeat_with(|| events.recv_timeout(PLENTY).unwrap())
        .take_while(|heard| !heard.is_null())
        .collect()
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn started_with_no_network_on_a_synced_database_tsugiki_shows_what_it_holds_and_marks_seen() {
    let (folders, _root) = temp_folders("wired-offline-start");
    let wired = Wired::start(Ok(folders.clone()), recordings());
    wired.call("add_repository", add_cpython());
    let synced = workbench_after_sync(&wired);
    let number = issue_over(&synced, 154_019)["number"].clone();
    let issue = json!({ "repository": CPYTHON, "number": number });
    let pr = json!({ "repository": CPYTHON, "number": 154_019 });
    // Reading a PR's Conversation keeps it, as a read ahead does.
    drop(wired.ask("open_pull_request", pr.clone()).unwrap());
    while wired.ask("pull_request", pr.clone()).unwrap()["content"].is_null() {
        wait_for_message(&wired.workbenches, PLENTY);
    }
    drop(wired.stop());

    let offline = Wired::start(Ok(folders), no_network());
    let workbench = offline.ask("workbench", the_whole_workbench()).unwrap();
    let held = offline.ask("issue", issue.clone()).unwrap();
    drop(offline.ask("open_issue", issue.clone()).unwrap());
    let failed = offline.failed_reads.recv_timeout(PLENTY).unwrap();
    let conversation = offline.ask("pull_request", pr).unwrap();
    drop(
        offline
            .ask(
                "mark_unseen",
                json!({
                    "repository": CPYTHON,
                    "unseen": { "number": number, "archived": null },
                    "asked": asking(1),
                }),
            )
            .unwrap(),
    );
    wait_for_change_to(&offline.workbenches, &number);
    let flagged = offline.ask("issue", issue.clone()).unwrap();
    let mark = json!({
        "repository": CPYTHON,
        "mark": flagged["seen"]["mark"],
        "asked": asking(2),
    });
    drop(offline.ask("mark_seen", mark).unwrap());
    wait_for_change_to(&offline.workbenches, &number);
    let seen = offline.ask("issue", issue).unwrap();
    let typed = json!({ "repository": CPYTHON, "typed": "#154019" });
    let found = offline.ask("quick_open", typed).unwrap();
    drop(offline.stop());

    assert_eq!(
        (&found["named"]["kind"], &found["named"]["number"]),
        (&json!("pull_request"), &json!(154_019)),
        "quick open finds the PR the database holds: {found}"
    );
    assert_is_the_recorded_work(&workbench);
    let tree = held["pull_requests"].as_array().unwrap();
    assert!(
        tree.iter().any(|entry| entry["number"] == 154_019),
        "{held}"
    );
    assert_eq!(
        failed,
        json!({ "repository": CPYTHON, "number": number, "why": "waits_on_github" })
    );
    assert!(
        conversation["content"]["body_html"].is_string(),
        "{conversation}"
    );
    assert_eq!(flagged["seen"]["state"], "marked_unseen");
    assert_eq!(
        seen["seen"]["state"], "seen",
        "Mark Seen recorded Last seen"
    );
}

#[test]
fn opening_a_pr_shows_its_row_at_once_and_its_conversation_once_github_answers() {
    let (folders, _root) = temp_folders("wired-open-pr");
    let wired = Wired::start(Ok(folders), recordings());
    wired.call("add_repository", add_cpython());
    let workbench = workbench_after_sync(&wired);
    let number = workbench["items"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|item| item["pull_requests"][0]["number"].as_u64())
        .unwrap();
    let pr = json!({ "repository": CPYTHON, "number": number });

    let before = wired.ask("pull_request", pr.clone()).unwrap();
    drop(wired.ask("open_pull_request", pr.clone()).unwrap());
    let mut after = Value::Null;
    while after["content"].is_null() {
        wait_for_message(&wired.workbenches, PLENTY);
        after = wired.ask("pull_request", pr.clone()).unwrap();
    }
    drop(wired.stop());

    assert_eq!(before["number"], number);
    assert_eq!(before["content"], Value::Null);
    let description = after["content"]["body_html"].as_str().unwrap();
    assert!(description.contains("gh-152315"), "{description}");
    let first = &after["content"]["reviews"][0];
    assert_eq!(
        (&first["state"], first["threads"].as_array().map(Vec::len)),
        (&json!("COMMENTED"), Some(5)),
        "the recorded PR's oldest Review, with the threads it started"
    );
}

#[test]
fn a_name_that_isnt_a_repository_opens_nothing() {
    let (folders, _root) = temp_folders("wired-open-bad-name");
    let wired = Wired::start(Ok(folders), no_network());
    let bad = json!({ "repository": "not a name", "number": 7 });

    let open = wired.ask("open_issue", bad.clone()).unwrap_err();
    let read = wired.ask("issue", bad.clone()).unwrap_err();
    let typed = json!({ "repository": "not a name", "typed": "7" });
    let found = wired.ask("quick_open", typed).unwrap_err();
    let item_commands = [
        "open_pull_request",
        "pull_request",
        "hide_item",
        "show_item",
        "close_item",
    ];
    let item_errors: Vec<Value> = (item_commands.into_iter())
        .map(|command| wired.ask(command, bad.clone()).unwrap_err()["kind"].clone())
        .collect();
    let page = crate::open_github_page("not a name", GitHubItem::Issue { number: 7 }, no_browser);
    drop(wired.stop());

    assert_eq!(open["kind"], "not_found");
    assert_eq!(read["kind"], "not_found");
    assert_eq!(found["kind"], "not_found");
    assert_eq!(item_errors, ["not_found"; 5]);
    assert!(page.is_err());
}

#[test]
fn opening_an_item_on_github_shows_its_page_and_leaves_last_seen_alone() {
    let (folders, _root) = temp_folders("wired-open-on-github");
    let wired = Wired::start(Ok(folders), no_network());
    let shown = std::cell::RefCell::new(Vec::new());
    for item in [
        GitHubItem::Issue { number: 7 },
        GitHubItem::PullRequest { number: 8 },
    ] {
        crate::open_github_page(CPYTHON, item, |address| {
            shown.borrow_mut().push(address.as_str().to_owned());
            Ok(())
        })
        .unwrap();
    }
    let opened = crate::open_github_page(CPYTHON, GitHubItem::Issue { number: 9 }, no_browser);
    let wired = wired.stop();

    assert_eq!(
        shown.into_inner(),
        [
            "https://github.com/python/cpython/issues/7",
            "https://github.com/python/cpython/pull/8",
        ]
    );
    assert!(opened.is_err(), "a browser that doesn't open is a problem");
    assert!(wired.workbenches.try_recv().is_err());
}

/// Each item the answer lists, in the order the window shows them.
fn listed(workbench: &Value) -> Vec<&Value> {
    workbench["items"].as_array().unwrap().iter().collect()
}

/// The recordings hold 21 PRs of real CPython work, and 3 of them are the recording user's own. They name
/// 21 Issues: #154019 fixes two by itself, and #156423 and #156419 fix one between them. The Filters'
/// search reaches 2 more that no PR names.
fn assert_is_the_recorded_work(workbench: &Value) {
    let items = listed(workbench);
    assert_eq!(items.len(), 23);
    assert!(
        items.iter().all(|item| item["kind"] == "issue"),
        "{items:?}"
    );
    let entries: Vec<&Value> = items
        .iter()
        .flat_map(|item| item["pull_requests"].as_array().unwrap())
        .collect();
    let rows: Vec<&Value> = entries
        .iter()
        .flat_map(|entry| {
            let beneath = entry["backports"].as_array().into_iter().flatten();
            std::iter::once(*entry).chain(beneath)
        })
        .collect();
    let under_154019 = rows.iter().filter(|row| row["number"] == 154_019);
    assert_eq!(under_154019.count(), 2);
    assert_the_recorded_tree_has_its_backports(&entries);
    let with_reason = |reason: &str| {
        rows.iter()
            .filter(|row| row["reasons"].as_array().unwrap().contains(&json!(reason)))
            .count()
    };
    assert_eq!(with_reason("own_pr"), 3);
    assert!(with_reason("review_request") > 0);
}

/// One Issue's tree comes back from real GitHub: a merged Origin PR with the bot's Backports and one a
/// person opened beneath it.
fn assert_the_recorded_tree_has_its_backports(entries: &[&Value]) {
    let origin = entries
        .iter()
        .find(|entry| entry["number"] == 151_968)
        .unwrap();
    assert_eq!(origin["kind"], "pr");
    assert_eq!(origin["state"], "MERGED");
    let kind_of = |number: u32| {
        let backports = origin["backports"].as_array().unwrap();
        let found = backports.iter().find(|row| row["number"] == number);
        found.unwrap()["backport"].clone()
    };
    assert_eq!(kind_of(152_837), "bot");
    assert_eq!(kind_of(152_840), "manual");
}

/// Waits for the session to save what each starter Filter found, the PRs, their Issues, one Issue's tree
/// and the Origin PR that tree was missing, and returns the Workbench after.
fn workbench_after_sync(wired: &Wired) -> Value {
    for _ in ["Filter", "Filter", "PRs", "Issues", "tree", "Origin PR"] {
        let changed = wired.workbenches.recv_timeout(PLENTY).unwrap();
        assert_eq!(changed["repository"], CPYTHON);
    }
    wired.ask("workbench", the_whole_workbench()).unwrap()
}

/// Every page of the Inbox, from the last two days to the oldest the cache holds, each as the window gets it.
fn inbox_pages(wired: &Wired) -> Vec<Value> {
    let mut page = json!({ "kind": "latest" });
    let mut pages = Vec::new();
    loop {
        let read = wired
            .ask(
                "inbox",
                json!({ "repository": CPYTHON, "page": page, "search": "" }),
            )
            .unwrap();
        let older = read["older"].clone();
        pages.push(read);
        if older.is_null() {
            return pages;
        }
        page = json!({ "kind": "older", "after": older });
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn the_inbox_reads_the_synced_open_items_a_page_at_a_time_latest_first() {
    let (folders, _root) = temp_folders("wired-inbox");
    let wired = Wired::start(Ok(folders), recordings());
    wired.call("add_repository", add_cpython());
    let workbench = workbench_after_sync(&wired);
    let pages = inbox_pages(&wired);
    let bad = json!({
        "repository": "not a name",
        "page": { "kind": "latest" },
        "search": "",
    });
    let refused = wired.ask("inbox", bad).unwrap_err();
    drop(wired.stop());

    let items: Vec<&Value> = (pages.iter())
        .flat_map(|page| page["items"].as_array().unwrap())
        .collect();
    let places: Vec<(&str, u64)> = (items.iter())
        .map(|item| {
            (
                item["updated_at"].as_str().unwrap(),
                item["number"].as_u64().unwrap(),
            )
        })
        .collect();
    let mut ordered = places.clone();
    ordered.sort_by(|one, other| other.cmp(one));
    assert_eq!(places, ordered, "the latest update first, across the pages");
    let issues = items.iter().filter(|item| item["kind"] == "issue");
    assert!(
        issues.clone().all(|issue| issue["state"] == "OPEN"),
        "{items:?}"
    );
    let rows: Vec<&Value> = (items.iter())
        .flat_map(|item| match item["pull_requests"].as_array() {
            Some(entries) => entries.iter().collect(),
            None => vec![*item],
        })
        .collect();
    assert!(
        rows.iter().any(|row| row["state"] == "MERGED"),
        "an Issue lists its merged PRs too: {rows:?}"
    );
    for item in items.iter().filter(|item| item["kind"] != "issue") {
        let backports = item["backports"].as_array().map_or(&[][..], Vec::as_slice);
        let open = std::iter::once(*item)
            .chain(backports)
            .any(|row| row["state"] == "OPEN");
        assert!(
            open,
            "a Standalone PR with no open PR in its tree: {item:?}"
        );
    }
    let open_under_open_issues: Vec<&Value> = (listed(&workbench).into_iter())
        .filter(|item| item["state"] == "OPEN")
        .flat_map(|item| item["pull_requests"].as_array().unwrap())
        .filter(|entry| entry["state"] == "OPEN")
        .collect();
    assert_ne!(open_under_open_issues.len(), 0);
    for entry in open_under_open_issues {
        let held = rows.iter().any(|row| row["number"] == entry["number"]);
        assert!(
            held,
            "the Inbox holds open PR {} of an open Issue",
            entry["number"]
        );
    }
    assert_eq!(refused["kind"], "not_found");
}

#[test]
fn the_app_syncs_the_repository_it_reopens() {
    let (folders, _root) = temp_folders("wired-reopen");
    let wired = Wired::start(Ok(folders.clone()), no_network());
    wired.call("add_repository", add_cpython());
    drop(wired.stop());

    let reopened = Wired::start(Ok(folders), recordings());
    let workbench = workbench_after_sync(&reopened);
    drop(reopened.stop());

    assert_is_the_recorded_work(&workbench);
}

#[test]
fn a_filter_edited_in_the_file_shows_in_the_sidebar_and_the_workbench_after_a_restart() {
    const EDITED: &str = "is:open author:@me label:type-bug";
    let (folders, _root) = temp_folders("wired-filter-edit");
    let wired = Wired::start(Ok(folders.clone()), no_network());
    wired.call("add_repository", add_cpython());
    drop(wired.stop());
    let settings = std::fs::read_to_string(folders.settings_file()).unwrap();
    let edited = settings
        .replace(r#"name = "Mine""#, r#"name = "My bugs""#)
        .replace(
            r#"query = "is:open author:@me""#,
            &format!(r#"query = "{EDITED}""#),
        );
    std::fs::write(folders.settings_file(), edited).unwrap();

    let reopened = Wired::start(Ok(folders), recordings());
    let whole = workbench_after_sync(&reopened);
    let selected = reopened
        .ask(
            "workbench",
            json!({ "repository": CPYTHON, "view": { "kind": "filter", "query": EDITED } }),
        )
        .unwrap();
    drop(reopened.stop());

    let line = &whole["filters"][0];
    assert_eq!(line["name"], "My bugs");
    assert_eq!(line["query"], EDITED);
    assert_eq!(selected["filters"], whole["filters"]);
    // The search found 7 items. #157178 shares a row with the Issue it fixes, which the search found too,
    // and #156423 and #156419 share one with the Issue they fix.
    assert_eq!(listed(&selected).len(), 5);
}

#[test]
fn a_filter_goes_on_the_workbench_from_its_view_and_the_sidebar_says_so() {
    const INVOLVED: &str = "is:open involves:@me -author:@me";
    let (folders, _root) = temp_folders("wired-on-workbench");
    let wired = Wired::start(Ok(folders.clone()), no_network());
    let added = wired.ask("add_repository", add_cpython()).unwrap();
    let switch =
        |query: &str| json!({ "change": { "repository": CPYTHON, "query": query, "on": true } });

    let switched = wired.ask("put_filter_on_workbench", switch(INVOLVED));
    let refused = wired
        .ask("put_filter_on_workbench", switch("label:none"))
        .unwrap_err();
    let workbench = wired.ask("workbench", the_whole_workbench()).unwrap();
    drop(wired.stop());
    let settings = std::fs::read_to_string(folders.settings_file()).unwrap();

    assert_eq!(added["repository"]["filters"][1]["on_workbench"], false);
    assert_eq!(switched, Ok(Value::Null));
    assert_eq!(refused["kind"], "not_found");
    assert_eq!(workbench["filters"][1]["query"], INVOLVED);
    assert_eq!(workbench["filters"][1]["on_workbench"], true);
    assert!(!settings.contains("on_workbench = false"), "{settings}");
}

/// Answers a refresh in which Issue `number` got a new title, and says what it was asked.
struct Refreshing {
    number: u64,
    asked: Sender<String>,
}

impl Transport for Refreshing {
    fn post(&self, _: &Token, request: &Request<'_>) -> Result<Reply, Unreachable> {
        pass_on(&self.asked, request.operation.to_owned());
        let page = |nodes: Value| json!({ "pageInfo": page_info(None), "nodes": nodes });
        let data = match request.operation {
            "Viewer" => json!({ "viewer": { "login": "octocat" } }),
            "RefreshRepository" => json!({
                "repository": {
                    "openIssues": { "totalCount": 9000 },
                    "openPrs": { "totalCount": 0 },
                    "issues": page(json!([{
                        "number": self.number,
                        "title": "A new title",
                        "updatedAt": "2999-01-01T00:00:00Z",
                        "state": "OPEN",
                        "stateReason": null,
                        "assignees": { "nodes": [] },
                        "labels": { "nodes": [] },
                        "timelineItems": { "nodes": [] },
                        "author": null,
                    }])),
                    "pullRequests": page(json!([])),
                },
            }),
            "FetchCrossReferences" => json!({ "repository": { "issue": null } }),
            _ => json!({ "repository": {} }),
        };
        answer(data, RATE_LIMIT)
    }
}

fn wait_for(asked: &Receiver<String>, operation: &str) {
    heard_until(asked, |asked| (asked == operation).then_some(()));
}

/// The first thing the first item of a Workbench says about itself.
fn first_issue(workbench: &Value) -> &Value {
    &workbench["items"][0]
}

#[test]
fn a_later_start_refreshes_shows_the_change_and_a_click_asks_again() {
    let (folders, _root) = temp_folders("wired-refresh");
    let wired = Wired::start(Ok(folders.clone()), recordings());
    wired.call("add_repository", add_cpython());
    let workbench = workbench_after_sync(&wired);
    let never = wired.last_syncs.recv_timeout(PLENTY).unwrap();
    let first = wired.last_syncs.recv_timeout(PLENTY).unwrap();
    let recorded: Vec<Value> = (0..2)
        .map(|_| wired.repository_syncs.recv_timeout(PLENTY).unwrap())
        .collect();
    drop(wired.stop());
    let number = first_issue(&workbench)["number"].as_u64().unwrap();

    let (asked, questions) = channel();
    let reopened = Wired::start(Ok(folders), access(Refreshing { number, asked }));
    let shown = reopened.last_syncs.recv_timeout(PLENTY).unwrap();
    let changed = reopened.workbenches.recv_timeout(PLENTY).unwrap();
    let after = reopened.ask("workbench", the_whole_workbench()).unwrap();
    let refreshed = reopened.last_syncs.recv_timeout(PLENTY).unwrap();
    let asked_for_it = reopened.ask("last_sync", json!({})).unwrap();
    wait_for(&questions, "RefreshRepository");
    let clicked = reopened.ask("refresh", json!({}));
    wait_for(&questions, "RefreshRepository");
    drop(reopened.stop());

    assert_eq!(never, json!({ "repository": CPYTHON, "at": null }));
    assert_eq!(first["repository"], CPYTHON);
    // Its page in Settings hears of the count the sync saved, then of its end.
    let named = json!({ "repository": CPYTHON });
    assert_eq!(recorded, [named.clone(), named]);
    assert_eq!(shown, first, "a later start says when the last sync was");
    assert_eq!(changed, json!({ "repository": CPYTHON, "items": [number] }));
    assert_eq!(first_issue(&after)["title"], "A new title");
    assert!(refreshed["at"].is_string(), "{refreshed}");
    assert_eq!(asked_for_it, refreshed);
    assert_eq!(clicked.unwrap(), Value::Null);
}

#[test]
fn an_add_syncs_what_waits_on_the_user_and_the_status_bar_hears_each_part() {
    let (folders, _root) = temp_folders("wired-activity");
    let wired = Wired::start(Ok(folders), recordings());
    wired.call("add_repository", add_cpython());
    let workbench = workbench_after_sync(&wired);

    // The activity ends with a null.
    let heard = heard_until_null(&wired.activities);
    let mut parts: Vec<&str> = (heard.iter())
        .map(|heard| heard["open"]["part"].as_str().unwrap())
        .collect();
    parts.dedup();
    let asked = wired.ask("sync_activity", json!({})).unwrap();
    drop(wired.stop());

    assert_is_the_recorded_work(&workbench);
    assert_eq!(parts, ["refresh", "your_work", "trees", "window"]);
    assert_eq!(asked, Value::Null);
}

#[test]
fn a_window_that_loads_before_the_core_knows_hears_no_last_sync() {
    let wired = Wired::start(Err(no_folders()), no_network());

    let asked = wired.ask("last_sync", json!({}));
    let clicked = wired.ask("refresh", json!({}));
    drop(wired.stop());

    assert_eq!(asked.unwrap(), Value::Null);
    assert_eq!(clicked.unwrap(), Value::Null);
}

/// Answers who is signed in, which cost 1 of the 10 points spent this hour. The recordings' hours have reset.
struct SignedIn;

impl Transport for SignedIn {
    fn post(&self, _: &Token, _: &Request<'_>) -> Result<Reply, Unreachable> {
        let rate = r#""rateLimit":{"cost":1,"limit":5000,"used":10,"remaining":4990,"resetAt":"2999-01-01T00:00:00Z"}"#;
        answer(json!({ "viewer": { "login": "octocat" } }), rate)
    }
}

#[test]
fn the_hour_points_reach_the_window_once_github_has_answered() {
    let (folders, _root) = temp_folders("wired-points");
    let unanswered = Wired::start(Ok(folders.clone()), no_network());
    let before = unanswered.ask("hour_points", json!({})).unwrap();
    drop(unanswered.stop());

    let wired = Wired::start(Ok(folders), access(SignedIn));
    let heard = wired.points.recv_timeout(PLENTY).unwrap();
    let asked = wired.ask("hour_points", json!({})).unwrap();
    drop(wired.stop());

    assert_eq!(before, Value::Null);
    // The answer to who is signed in, whose point is the first Tsugiki counts.
    assert_eq!(
        (heard["spent"].as_u64(), heard["used"].as_u64()),
        (Some(1), Some(10))
    );
    assert!(heard["since"].is_string(), "{heard}");
    assert_eq!(asked, heard);
}

/// Answers who is signed in, with 10 points left this hour, below the rate limit's floor.
struct SignedInBelowTheFloor;

impl Transport for SignedInBelowTheFloor {
    fn post(&self, _: &Token, _: &Request<'_>) -> Result<Reply, Unreachable> {
        let rate = r#""rateLimit":{"cost":1,"limit":5000,"used":4990,"remaining":10,"resetAt":"2999-01-01T00:00:00Z"}"#;
        answer(json!({ "viewer": { "login": "octocat" } }), rate)
    }
}

#[test]
fn the_time_githubs_points_come_back_reaches_the_window_below_the_floor() {
    let (folders, _root) = temp_folders("wired-points-back");
    let unanswered = Wired::start(Ok(folders.clone()), no_network());
    let before = unanswered.ask("points_back", json!({})).unwrap();
    drop(unanswered.stop());

    let wired = Wired::start(Ok(folders), access(SignedInBelowTheFloor));
    let heard = wired.points_back.recv_timeout(PLENTY).unwrap();
    let asked = wired.ask("points_back", json!({})).unwrap();
    drop(wired.stop());

    assert_eq!(before, Value::Null);
    assert!(heard["at"].is_string(), "{heard}");
    assert_eq!(asked, heard);
}

#[test]
fn with_no_repository_the_app_has_nothing_to_sync() {
    let (folders, _root) = temp_folders("wired-nothing");
    let wired = Wired::start(Ok(folders), recordings());

    drop(wired.statuses.recv_timeout(PLENTY).unwrap());
    let wired = wired.stop();

    assert!(wired.workbenches.try_recv().is_err());
}

#[test]
fn a_change_the_window_cant_hear_leaves_only_a_trace() {
    log_if_unsent(Err(tauri::Error::WindowNotFound));
}

/// Bare repositories with one commit each under `root/remotes`, laid out as GitHub's are, for mirrors to
/// clone.
fn remotes(root: &Path, names: &[&str]) -> Remotes {
    let remotes = root.join("remotes");
    for name in names {
        tsugiki_test_git::remote(&remotes, name);
    }
    Remotes::under(tsugiki_test_git::url(&remotes))
}

/// The Repositories each clone announced, in turn, as the webview heard them.
fn clones(wired: &Wired, count: usize) -> Vec<Vec<Value>> {
    (0..count)
        .map(|_| heard_until_null(&wired.clonings))
        .collect()
}

/// Waits until the clone under way has ended, as the webview hears it.
fn clone_ended(wired: &Wired) {
    while !wired.clonings.recv_timeout(PLENTY).unwrap().is_null() {}
}

#[test]
fn adding_a_repository_shows_its_clone_until_it_ends() {
    let (folders, root) = temp_folders("wiring-clone");
    let remotes = remotes(&root, &[CPYTHON]);
    let wired = Wired::start_cloning_from(Ok(folders.clone()), recordings(), remotes);

    wired.call("add_repository", add_cpython());
    let clone = clones(&wired, 1).remove(0);
    let asked = wired.ask("cloning", json!({})).unwrap();
    drop(wired.stop());
    let mirror = folders.mirror(&tsugiki_core::repository::RepositoryName::parse(CPYTHON).unwrap());
    let cloned = mirror.join("HEAD").is_file();

    assert_eq!(
        clone.first(),
        Some(&json!({ "repository": CPYTHON, "progress": { "stage": "starting" } }))
    );
    assert!(clone.contains(
        &json!({ "repository": CPYTHON, "progress": { "stage": "receiving", "percent": 100 } })
    ));
    assert_eq!(asked, Value::Null);
    assert!(cloned);
}

#[test]
fn the_window_hears_each_mirrors_state_as_it_changes_and_can_ask_for_it() {
    let (folders, root) = temp_folders("wiring-mirror-states");
    let remotes = remotes(&root, &[CPYTHON]);
    let wired = Wired::start_cloning_from(Ok(folders), recordings(), remotes);

    wired.call("add_repository", add_cpython());
    let ready = json!([{ "repository": CPYTHON, "state": { "state": "ready" } }]);
    let mut heard = Vec::new();
    while heard.last() != Some(&ready) {
        heard.push(wired.states.recv_timeout(PLENTY).unwrap());
    }
    let asked = wired.ask("mirror_states", json!({})).unwrap();
    drop(wired.stop());

    let starting = json!([{
        "repository": CPYTHON,
        "state": { "state": "cloning", "progress": { "stage": "starting" } },
    }]);
    assert!(heard.contains(&starting), "{heard:?}");
    assert_eq!(asked, ready);
}

#[test]
fn a_disk_short_of_room_for_a_clone_says_so_and_check_again_looks_once_more() {
    let (folders, _root) = temp_folders("wiring-disk-short");
    let (measuring, measures) = channel();
    let remotes = Remotes::under("no-remotes/".to_owned()).on_disk(
        Box::new(|_| Ok(5 << 30)),
        Box::new(move |_| {
            measuring.send(()).unwrap_or_default();
            Ok(1 << 30)
        }),
    );
    let wired = Wired::start_cloning_from(Ok(folders), recordings(), remotes);

    wired.call("add_repository", add_cpython());
    let short = wired.problems.recv_timeout(PLENTY).unwrap();
    let asked = wired.ask("mirror_problem", json!({})).unwrap();
    wired.call("check_mirrors_again", json!({}));
    let second = measures
        .recv_timeout(PLENTY)
        .and(measures.recv_timeout(PLENTY));
    // The check before Check again's measure would have said so by now.
    let heard = wired.problems.try_recv();
    drop(wired.stop());

    assert_eq!(short["kind"], "disk_short");
    assert_eq!(short["repository"], CPYTHON);
    assert_eq!(short["needed_mb"], 6 * 1024);
    assert_eq!(short["free_mb"], 1024);
    assert_eq!(asked, short);
    assert!(second.is_ok(), "Check again measures the disk once more");
    assert!(
        heard.is_err(),
        "a disk still short is nothing new: {heard:?}"
    );
}

#[test]
fn a_repository_from_before_asks_where_its_mirror_gets_objects_and_borrows_on_the_answer() {
    let (folders, root) = temp_folders("wiring-borrow");
    let cpython = tsugiki_core::repository::RepositoryName::parse(CPYTHON).unwrap();
    added_before_launch(&folders, &[CPYTHON]);
    // As 0.1 left it: the Repository, and no answer.
    std::fs::write(
        folders.machine_file(),
        "last_repository = \"python/cpython\"\n",
    )
    .unwrap();
    let remotes = remotes(&root, &[CPYTHON]);
    let lender = root.join("user-cpython");
    let url = remotes.url(&cpython);
    run_git(&root, &["clone", "-q", &url, &lender.to_string_lossy()]);
    let picked = lender.clone();
    let wired = Wired::start_picking(
        Ok(folders.clone()),
        recordings(),
        remotes,
        Arc::new(move |what| (what == crate::Pick::Folder).then(|| picked.clone())),
    );

    let question = wired.questions.recv_timeout(PLENTY).unwrap();
    let asked = wired.ask("mirror_question", json!({})).unwrap();
    let picked = wired.ask("pick_folder", json!({})).unwrap();
    let folder = |path: &Path| json!({ "repository": CPYTHON, "folder": path });
    let refused = wired
        .ask("check_clone", folder(&root.join("gone")))
        .unwrap();
    let lends = wired.ask("check_clone", folder(&lender)).unwrap();
    let borrow = json!({ "kind": "borrow", "folder": lender });
    let chose = wired.ask(
        "choose_mirror_source",
        json!({ "repository": CPYTHON, "source": borrow }),
    );
    let answered = wired.questions.recv_timeout(PLENTY).unwrap();
    let cloned = clones(&wired, 1);
    drop(wired.stop());
    let machine = std::fs::read_to_string(folders.machine_file()).unwrap();
    let alternates = folders
        .mirror(&cpython)
        .join("objects/info/alternates")
        .exists();

    assert_eq!(question, json!(CPYTHON));
    assert_eq!(asked, json!(CPYTHON));
    assert_eq!(picked, json!(lender));
    assert_eq!(refused, json!({ "kind": "not_a_folder" }));
    assert_eq!(lends, Value::Null);
    assert_eq!(chose, Ok(Value::Null));
    assert_eq!(answered, Value::Null);
    assert_eq!(cloned.len(), 1);
    assert!(machine.contains("[mirrors]"), "{machine}");
    assert!(!alternates);
}

#[test]
fn an_answer_machine_toml_cant_keep_still_starts_the_clone() {
    let (folders, root) = temp_folders("wiring-answer-unsaved");
    added_before_launch(&folders, &[CPYTHON]);
    std::fs::write(
        folders.machine_file(),
        "last_repository = \"python/cpython\"\n",
    )
    .unwrap();
    let wired = Wired::start_cloning_from(
        Ok(folders.clone()),
        recordings(),
        remotes(&root, &[CPYTHON]),
    );

    wait_for_message(&wired.questions, PLENTY);
    // Broken after the launch read it, as a user's edit in another window would leave it.
    std::fs::write(folders.machine_file(), "last_repository = \n").unwrap();
    let chose = wired.ask(
        "choose_mirror_source",
        json!({ "repository": CPYTHON, "source": { "kind": "download" } }),
    );
    let answered = wired.questions.recv_timeout(PLENTY).unwrap();
    let cloned = clones(&wired, 1);
    drop(wired.stop());

    assert!(chose.is_err(), "{chose:?}");
    assert_eq!(answered, Value::Null);
    assert_eq!(cloned.len(), 1);
}

#[test]
fn a_picker_the_user_cancels_gives_nothing() {
    let wired = Wired::start(Err(no_folders()), no_network());

    let picked = wired.ask("pick_folder", json!({}));
    drop(wired.stop());

    assert_eq!(picked, Ok(Value::Null));
}

/// Adds each of `names` to the settings in `folders` before a launch, to download its mirror, so the last one
/// opens.
fn added_before_launch(folders: &Folders, names: &[&str]) {
    let mut files = SettingsFiles::load(folders.clone());
    for name in names {
        let name = RepositoryName::parse(name).unwrap();
        let home = files
            .add_repository(
                &RepositorySettings::new(name.clone()),
                &MirrorSource::Download,
                time::OffsetDateTime::now_utc(),
            )
            .unwrap();
        assert!(
            matches!(&home, Home::Repository { repository, .. } if repository.name == name),
            "{home:?}"
        );
    }
}

/// The Repository each clone was of, in turn.
fn clone_order(wired: &Wired, count: usize) -> Vec<Value> {
    clones(wired, count)
        .into_iter()
        .map(|clone| clone[0]["repository"].clone())
        .collect()
}

#[test]
fn repositories_added_before_get_their_mirrors_at_launch_the_open_one_first() {
    let (folders, root) = temp_folders("wiring-clones-at-launch");
    added_before_launch(&folders, &["octo-org/first", CPYTHON]);
    let remotes = remotes(&root, &["octo-org/first", CPYTHON]);
    let wired = Wired::start_cloning_from(Ok(folders), recordings(), remotes);

    let order = clone_order(&wired, 2);
    drop(wired.stop());

    assert_eq!(order, [json!(CPYTHON), json!("octo-org/first")]);
}

#[test]
fn a_switch_puts_the_repositorys_clone_next_after_the_one_under_way() {
    let (folders, root) = temp_folders("wiring-switch-clones");
    let names = ["octo-org/first", "octo-org/second", CPYTHON];
    added_before_launch(&folders, &names);
    // The open Repository's clone waits on its size until the switch is in, so the others can't start first.
    let (release, gate) = channel::<()>();
    let cpython = RepositoryName::parse(CPYTHON).unwrap();
    let remotes = remotes(&root, &names).on_disk(
        Box::new(move |name| {
            if name.is_same(&cpython) {
                gate.recv().unwrap_or_default();
            }
            Ok(0)
        }),
        Box::new(|_| Ok(u64::MAX)),
    );
    let wired = Wired::start_cloning_from(Ok(folders), recordings(), remotes);

    let opened = wired.ask("open_repository", json!({ "name": "octo-org/second" }));
    drop(release);
    let order = clone_order(&wired, 3);
    drop(wired.stop());

    assert!(opened.is_ok(), "{opened:?}");
    assert_eq!(
        order,
        [
            json!(CPYTHON),
            json!("octo-org/second"),
            json!("octo-org/first")
        ]
    );
}

/// Searches the diff of PR 1 in python/cpython between `head` and `base` for `query`.
fn find_in_pr_1(wired: &Wired, (head, base): (&str, &str), query: &str) -> Result<Value, Value> {
    let search =
        json!({ "repository": CPYTHON, "number": 1, "head": head, "base": base, "query": query });
    wired.ask("pull_request_find", json!({ "search": search }))
}

/// Puts a commit of PR `number`'s own on the remote for `name` among the [`remotes`] under `root`, and
/// gives the commit.
fn pull_request_on(root: &Path, name: &str, number: u32) -> String {
    tsugiki_test_git::pull_request(&root.join("remotes"), name, number)
}

#[test]
fn a_sync_fetches_the_heads_of_the_users_prs_into_the_mirror() {
    let (folders, root) = temp_folders("wiring-heads");
    let remotes = remotes(&root, &[CPYTHON]);
    // The user's own PR in the recordings.
    let commit = pull_request_on(&root, CPYTHON, 157_178);
    let wired = Wired::start_cloning_from(Ok(folders.clone()), recordings(), remotes);

    wired.call("add_repository", add_cpython());
    clone_ended(&wired);
    let mirror = folders.mirror(&tsugiki_core::repository::RepositoryName::parse(CPYTHON).unwrap());
    let fetched = mirror.join("refs/tsugiki/pull/157178/head");
    wait_until(PLENTY, || fetched.exists());
    drop(wired.stop());
    let head = std::fs::read_to_string(&fetched).unwrap_or_default();

    assert_eq!(head.trim(), commit);
}

/// PR #1 of cpython, someone else's, at `commit`, which no sync step reads. The PR list read it after the
/// recorded Conversation, so its facts keep `commit` when that Conversation saves.
fn someone_elses_pr_1(folders: &Folders, commit: &str) {
    let pr = PullRequestFacts {
        title: "gh-1: Fix it".to_owned(),
        author: Some(Login::new("some-author")),
        head: CommitSha::parse(commit),
        updated_at: tsugiki_core::testing::moment("2026-11-01T00:00:00Z"),
        ..pr_facts(1)
    };
    let name = tsugiki_core::repository::RepositoryName::parse(CPYTHON).unwrap();
    let store = tsugiki_core::store::Store::open(&folders.database()).unwrap();
    store.save_pull_requests(&name, vec![pr]).unwrap();
    store.close();
}

#[test]
fn the_files_tab_of_a_pr_in_a_repository_the_settings_dont_list_says_it_has_no_mirror() {
    let (folders, _root) = temp_folders("wiring-files-unlisted");
    someone_elses_pr_1(&folders, "89abcde89abcde89abcde89abcde89abcde89abc");
    let wired = Wired::start(Ok(folders), no_network());

    let files = wired.ask(
        "pull_request_files",
        json!({ "repository": CPYTHON, "number": 1 }),
    );
    drop(wired.stop());

    let problem = files.unwrap_err();
    assert_eq!(problem["kind"], json!("not_found"), "{problem}");
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn opening_a_pr_fetches_its_head_first_and_its_files_tab_then_reads_its_diff_in_chunks() {
    let (folders, root) = temp_folders("wiring-files");
    let remotes = remotes(&root, &[CPYTHON]);
    let commit = pull_request_on(&root, CPYTHON, 1);
    someone_elses_pr_1(&folders, &commit);
    let wired = Wired::start_cloning_from(Ok(folders.clone()), recordings(), remotes);
    wired.call("add_repository", add_cpython());
    clone_ended(&wired);
    let files = || {
        wired.ask(
            "pull_request_files",
            json!({ "repository": CPYTHON, "number": 1 }),
        )
    };
    let chunk_of = |head: &str, base: &str| json!({ "repository": CPYTHON, "number": 1, "head": head, "base": base, "start": 0, "end": 512 });
    let chunk = |head: &str, base: &str| {
        wired.ask(
            "pull_request_rows",
            json!({ "chunk": chunk_of(head, base) }),
        )
    };

    drop(
        wired
            .ask(
                "open_pull_request",
                json!({ "repository": CPYTHON, "number": 1 }),
            )
            .unwrap(),
    );
    let heard = wired.heads.recv_timeout(PLENTY).unwrap();
    let ready = files().unwrap();
    let base = ready["base"].as_str().unwrap_or_default().to_owned();
    let rows = chunk(&commit, &base).unwrap();
    let spans = wired.ask(
        "pull_request_spans",
        json!({ "chunk": chunk_of(&commit, &base), "collapsed": [] }),
    );
    let lines_of = |start: u32, end: u32| {
        wired.ask(
                "pull_request_lines",
                json!({ "lines": { "repository": CPYTHON, "number": 1, "head": commit, "base": base, "file": 0, "start": start, "end": end } }),
            )
    };
    let lines = lines_of(1, 21);
    let found = find_in_pr_1(&wired, (&commit, &base), "pr");
    let from_0 = lines_of(0, 21).unwrap_err();
    let backwards = lines_of(21, 1).unwrap_err();
    let no_commit = chunk("main", &base).unwrap_err();
    let no_base = chunk(&commit, "main").unwrap_err();
    drop(wired.stop());

    assert_eq!(heard, json!({ "repository": CPYTHON, "items": [1] }));
    let news = json!({
        "path": "NEWS",
        "old_path": null,
        "change": { "kind": "lines", "added": 1, "removed": 0 },
        "row": 0,
        "columns": 4,
        "generated": false,
        "gaps": [],
        "rest": null,
        "pairs": [{ "row": 2, "removed": 0, "added": 1 }]
    });
    let tree = json!({
        "rows": [{ "kind": "file", "file": 0, "name": "NEWS", "depth": 0, "threads": 0, "drafts": 0 }],
        "folded": false
    });
    assert_eq!(
        ready,
        json!({ "state": "ready", "head": commit, "base": base, "files": [news], "tree": tree, "rows": 3, "news": [], "threads": { "kind": "shown", "threads": [] }, "viewed": null, "unsent": [], "unsent_replies": [], "unsent_edits": [], "unsent_submitted_edits": [], "pending_review": false })
    );
    assert!(CommitSha::parse(&base).is_some_and(|base| base.as_str() != commit));
    assert_eq!(
        rows,
        json!([
            {
                "kind": "file",
                "path": "NEWS",
                "old_path": null,
                "change": { "kind": "lines", "added": 1, "removed": 0 }
            },
            { "kind": "hunk", "text": "@@ -0,0 +1 @@" },
            { "kind": "added", "new": 1, "text": "PR 1" }
        ])
    );
    assert_eq!(no_commit["message"], "\"main\" isn't a commit.");
    assert_eq!(no_base["message"], "\"main\" isn't a commit.");
    // NEWS is in no language Tsugiki highlights.
    assert_eq!(spans.unwrap(), json!([[], [], []]));
    // The file has one line, read from the mirror.
    // A search finds the line too, whatever the case.
    let found_line = json!({ "matches": [{ "row": 2, "start": 0, "end": 2 }], "more": false });
    assert_eq!(
        (lines.unwrap(), found.unwrap()),
        (json!([{ "text": "PR 1", "spans": [] }]), found_line)
    );
    assert_eq!(from_0["message"], "Lines 0 to 21 aren't lines of a file.");
    assert_eq!(
        backwards["message"],
        "Lines 21 to 1 aren't lines of a file."
    );
}

#[test]
fn a_failed_fetch_of_a_prs_head_reaches_the_window_with_why() {
    let (folders, root) = temp_folders("wiring-failed-head");
    let remotes = remotes(&root, &[CPYTHON]);
    let commit = pull_request_on(&root, CPYTHON, 1);
    someone_elses_pr_1(&folders, &commit);
    let wired = Wired::start_cloning_from(Ok(folders.clone()), recordings(), remotes);
    wired.call("add_repository", add_cpython());
    clone_ended(&wired);
    // GitHub's copy goes after the clone, so the fetch of the head fails.
    let bare = root.join("remotes").join(format!("{CPYTHON}.git"));
    std::fs::remove_dir_all(bare).unwrap();

    let fetching = wired.ask(
        "pull_request_files",
        json!({ "repository": CPYTHON, "number": 1 }),
    );
    // The sync's heads may fail in a fetch of their own before PR #1's.
    let names_1 = |heard: &Value| {
        heard["items"]
            .as_array()
            .is_some_and(|items| items.contains(&json!(1)))
    };
    let heard = std::iter::from_fn(|| wired.head_failures.recv_timeout(PLENTY).ok()).find(names_1);
    drop(wired.stop());

    assert_eq!(fetching.unwrap(), json!({ "state": "fetching" }));
    let heard = heard.unwrap();
    assert_eq!(heard["repository"], CPYTHON);
    assert_eq!(heard["why"]["kind"], "git");
    let words = heard["why"]["words"].as_str();
    assert!(words.is_some_and(|words| !words.is_empty()));
}

/// A mirror of cpython in `folders` whose `Lib/spam.py` has 30 lines on main, and PR #1's commit, which
/// changes line 15, on the branch `pr`. Gives the PR's commit.
fn mirror_with_pr_1(folders: &Folders, root: &Path) -> String {
    let lines = |line_15: &str| {
        (1..=30)
            .map(|line| match line {
                15 => format!("{line_15}\n"),
                _ => format!("x{line} = {line}\n"),
            })
            .collect::<String>()
    };
    let (base, head) = (lines("x15 = 15"), lines("x15 = 'fifteen'"));
    cpython_mirror(
        folders,
        root,
        &[("Lib/spam.py", &base)],
        &[("Lib/spam.py", &head)],
    )
}

/// The `accept_diff` arguments for the Files tab's ready answer `files`, with its changed file paths and
/// the window-wide `sequence` (#785).
fn accepted(repository: &str, files: &Value, sequence: u32) -> Value {
    let paths: Vec<&str> = (files["files"].as_array().into_iter().flatten())
        .filter_map(|file| file["path"].as_str())
        .collect();
    json!({
        "diff": {
            "repository": repository,
            "sequence": sequence,
            "base": files["base"],
            "head": files["head"],
            "files": paths,
        }
    })
}

/// The app with no network and the ty that `just cargo-test` and `just rust-coverage` fetch set up in
/// `machine.toml`, on folders in a new folder named for `name`, where `mirror` makes cpython's mirror with
/// someone else's PR #1. Gives the folder, the app once it holds the PR, and the PR's base and head.
fn offline_with_ty(
    name: &str,
    mirror: fn(&Folders, &Path) -> String,
) -> (TempPath, Wired, String, String) {
    let (folders, root) = temp_folders(name);
    let head = mirror(&folders, &root);
    someone_elses_pr_1(&folders, &head);
    let machine = format!("[language_servers.ty]\npath = '{}'\n", ty().display());
    std::fs::write(folders.machine_file(), machine).unwrap();
    let wired = Wired::start(Ok(folders), no_network());
    wait_for_message(&wired.held, PLENTY);
    let pr = json!({ "repository": CPYTHON, "number": 1 });
    let files = wired.ask("pull_request_files", pr).unwrap();
    wired.call("accept_diff", accepted(CPYTHON, &files, 1));
    let base = files["base"].as_str().unwrap_or_default().to_owned();
    (root, wired, base, head)
}

/// [`mirror_with_branch`] for the mirror of cpython in `folders`, from a working copy in `root`.
fn cpython_mirror(
    folders: &Folders,
    root: &Path,
    base: &[(&str, &str)],
    head: &[(&str, &str)],
) -> String {
    let mirror = folders.mirror(&RepositoryName::parse(CPYTHON).unwrap());
    mirror_with_branch(&root.join("work"), &mirror, base, head)
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn offline_a_lookup_asks_ty_in_the_lookup_checkout_at_a_commit_the_mirror_holds() {
    let (_root, wired, base, head) =
        offline_with_ty("wiring-offline-definitions", mirror_with_pr_1);

    let look = |ticket: u32, side: &str, path: &str| {
        let lookup = json!({ "repository": CPYTHON, "base": base, "head": head, "path": path, "side": side, "line": 15, "column": 0, "ticket": ticket });
        // The window hears what the lookup waits for on a channel of its own, and how a server's index goes
        // on another.
        wired.ask(
            "definitions",
            json!({ "lookup": lookup, "waiting": "__CHANNEL__:7", "index": "__CHANNEL__:9" }),
        )
    };
    let at_head = look(1, "head", "Lib/spam.py");
    let at_base = look(2, "base", "Lib/spam.py");
    let other = look(3, "head", "Lib/spam.txt");
    // `machine.toml` names no rust-analyzer and no clangd.
    let rust = look(6, "head", "src/lib.rs");
    let c = look(7, "head", "Lib/spam.c");
    // The peek shows the hit's code from the mirror, at the hit's commit.
    let code = |commit: &str| {
        let file = json!({ "kind": "repository", "path": "Lib/spam.py", "commit": commit });
        let code = json!({ "repository": CPYTHON, "file": file, "start": 14, "end": 17 });
        wired.ask("definition_code", json!({ "code": code }))
    };
    let code_at_head = code(&head);
    let code_at_base = code(&base);
    // A file outside the Repository can be read only once a server named it in a hit.
    let outside = json!({ "kind": "outside", "path": "C:/elsewhere/secret.txt" });
    let unnamed = json!({ "repository": CPYTHON, "file": outside, "start": 1, "end": 2 });
    let unnamed = wired.ask("definition_code", json!({ "code": unnamed }));
    // A cancel the core takes before its lookup still cancels it.
    let cancel = wired.ask("cancel_definitions", json!({ "ticket": 4 }));
    let cancelled = look(4, "head", "Lib/spam.py");
    // Highlights ask the already-running ty and honour an early cancel (#839).
    let highlight = |ticket: u32, side: &str| {
        let lookup = json!({ "repository": CPYTHON, "base": base, "head": head, "path": "Lib/spam.py", "side": side, "line": 15, "column": 0, "ticket": ticket });
        wired.ask("document_highlights", json!({ "lookup": lookup }))
    };
    let highlighted = highlight(8, "head");
    let cancel_hl = wired.ask("cancel_highlights", json!({ "ticket": 9 }));
    let cancelled_hl = highlight(9, "head");
    // Go to definition lands on the row that shows the hit's line, at its side, or on the line at the head
    // that a gap hides.
    let row = |side: &str, line: u32| {
        let line = json!({ "repository": CPYTHON, "number": 1, "head": head, "base": base, "path": "Lib/spam.py", "side": side, "line": line });
        wired.ask("pull_request_row", json!({ "line": line }))
    };
    let (removed, added, hidden) = (row("base", 15), row("head", 15), row("base", 2));
    let refused = wired.ask(
        "definitions",
        json!({ "lookup": { "repository": CPYTHON, "base": "main", "head": head, "path": "Lib/spam.py", "side": "head", "line": 1, "column": 0, "ticket": 5 }, "waiting": "__CHANNEL__:8", "index": "__CHANNEL__:10" }),
    );
    drop(wired.stop());

    let hit = |side: &str, commit: &str, text: &str| {
        let place =
            json!({ "kind": "repository", "path": "Lib/spam.py", "side": side, "commit": commit });
        json!({ "state": "found", "hits": [{ "place": place, "line": 15, "column": 0, "text": text }] })
    };
    assert_eq!(at_head, Ok(hit("head", &head, "x15 = 'fifteen'")));
    assert_eq!(at_base, Ok(hit("base", &base, "x15 = 15")));
    let no_server = json!({ "state": "no_server" });
    let rust_analyzer = json!({ "state": "not_set_up", "server": "rust-analyzer" });
    let clangd = json!({ "state": "not_set_up", "server": "clangd" });
    assert_eq!(
        (other, rust, c),
        (Ok(no_server), Ok(rust_analyzer), Ok(clangd))
    );
    let lines = |line_15: &str| json!({ "count": 30, "lines": ["x14 = 14", line_15, "x16 = 16"] });
    assert_eq!(code_at_head, Ok(lines("x15 = 'fifteen'")));
    assert_eq!(code_at_base, Ok(lines("x15 = 15")));
    let unnamed = unnamed.unwrap_err()["message"].clone();
    assert_eq!(unnamed, "No language server named C:/elsewhere/secret.txt.");
    assert_eq!(cancel, Ok(Value::Null));
    assert_eq!(cancelled, Ok(json!({ "state": "cancelled" })));
    assert_eq!(
        (highlighted, cancel_hl, cancelled_hl),
        (
            Ok(json!([{ "line": 15, "start": 0, "end": 3 }])),
            Ok(Value::Null),
            Ok(json!([])),
        )
    );
    // The file's header, the `@@` line and lines 12 to 14 come before the removed line 15.
    let at_row = |row: u32| Ok(json!({ "kind": "row", "row": row }));
    let hidden_line = json!({ "kind": "hidden", "file": 0, "head_line": 2 });
    assert_eq!(
        (removed, added, hidden),
        (at_row(5), at_row(6), Ok(hidden_line))
    );
    assert_eq!(refused.unwrap_err()["message"], "\"main\" isn't a commit.");
}

#[test]
fn offline_a_text_search_reads_the_code_of_the_diff_on_show_and_tells_the_window_as_it_goes() {
    let (folders, root) = temp_folders("wiring-offline-search");
    let head = mirror_with_pr_1(&folders, &root);
    someone_elses_pr_1(&folders, &head);
    let wired = Wired::start(Ok(folders), no_network());
    let changes = hear(&wired.app, "text-search-changed");

    wait_for_message(&wired.held, PLENTY);
    let before = wired.ask("text_search_state", json!({}));
    // The query names the ends of the diff the Files tab shows.
    let pr = json!({ "repository": CPYTHON, "number": 1 });
    let files = wired.ask("pull_request_files", pr).unwrap();
    wired.call("accept_diff", accepted(CPYTHON, &files, 1));
    let search = |repository: &str, base: &Value, text: &str, syntax: &str| {
        let query = json!({ "text": text, "case": "ignored", "words": "within", "syntax": syntax });
        let asked = json!({ "repository": repository, "base": base, "head": files["head"], "query": query });
        wired.ask("text_search", json!({ "asked": asked }))
    };
    let base = &files["base"];
    let bad = search(CPYTHON, base, "(", "regex");
    let not_a_repository = search("cpython", base, "x", "literal");
    let not_a_commit = search(CPYTHON, &json!("main"), "x", "literal");
    let asked = search(CPYTHON, base, "FIFTEEN", "literal").unwrap();
    let found = heard_until(&changes, |_| {
        let state = wired.ask("text_search_state", json!({})).unwrap();
        (state["state"] == "results" && state["end"] != "running").then_some(state)
    });
    // A query that has ended has nothing to cancel, and its results stay.
    let cancelled = wired.ask("text_search_cancel", json!({ "id": asked["id"] }));
    wait_for_message(&changes, PLENTY);
    let after = wired.ask("text_search_state", json!({})).unwrap();
    drop(wired.stop());

    assert_eq!(before, Ok(json!({ "state": "idle" })));
    assert_eq!((cancelled, &after), (Ok(Value::Null), &found));
    assert_eq!(bad.unwrap()["kind"], "bad_query");
    assert_eq!(not_a_repository.unwrap_err()["kind"], "not_found");
    assert_eq!(not_a_commit.unwrap_err()["kind"], "not_found");
    assert_eq!(asked["kind"], "running");
    let line = json!({ "line": 15, "text": "x15 = 'fifteen'", "cut": "neither", "ranges": [{ "start": 7, "end": 14 }] });
    let file = json!({ "path": "Lib/spam.py", "generated": false, "lines": [line] });
    assert_eq!(
        found,
        json!({ "state": "results", "id": asked["id"], "files": [file], "matches": 1, "end": "done" })
    );
}

/// The first row the window hears for `server` that `wanted` accepts.
fn server_row(wired: &Wired, server: &str, wanted: impl Fn(&Value) -> bool) -> Value {
    heard_until(&wired.servers, |rows| {
        let rows = rows.as_array().unwrap();
        let row = rows.iter().find(|row| row["server"] == server);
        row.filter(|row| wanted(row)).cloned()
    })
}

/// What Open log opens for ty in cpython, without a program to show it; and the answers to Open log for
/// clangd, which wrote none, and for a name that isn't a Repository's.
fn open_logs(
    wired: &Wired,
) -> (
    Result<PathBuf, Error>,
    Result<Value, Value>,
    Result<Value, Value>,
) {
    let opened = crate::server_log_of(CPYTHON, ServerName::Ty, &wired.webview.state::<Calls>());
    let no_log = json!({ "repository": CPYTHON, "server": "clangd" });
    let not_a_name = json!({ "repository": "not a name", "server": "ty" });
    (
        opened,
        wired.ask("open_server_log", no_log),
        wired.ask("open_server_log", not_a_name),
    )
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
/// Settings › Advanced sets ty's path, which Apply keeps in `machine.toml` and checks, and the lookup that
/// asked for it before finds the definition after. Open log opens the log ty wrote for the Repository (#683).
#[test]
fn a_server_set_up_in_settings_shows_its_version_answers_lookups_and_opens_its_log() {
    let (folders, root) = temp_folders("wiring-server-settings");
    let head = mirror_with_pr_1(&folders, &root);
    someone_elses_pr_1(&folders, &head);
    let ty = ty();
    let program = ty.clone();
    let pick = Arc::new(move |what| (what == crate::Pick::Program).then(|| program.clone()));
    let remotes = Remotes::under("no-remotes/".to_owned());
    let wired = Wired::start_picking(Ok(folders.clone()), no_network(), remotes, pick);

    wait_for_message(&wired.held, PLENTY);
    let pr = json!({ "repository": CPYTHON, "number": 1 });
    let files = wired.ask("pull_request_files", pr).unwrap();
    wired.call("accept_diff", accepted(CPYTHON, &files, 1));
    let base = files["base"].as_str().unwrap_or_default().to_owned();
    let look = |ticket: u32| {
        let lookup = json!({ "repository": CPYTHON, "base": base, "head": head, "path": "Lib/spam.py", "side": "head", "line": 15, "column": 0, "ticket": ticket });
        wired.ask(
            "definitions",
            json!({ "lookup": lookup, "waiting": "__CHANNEL__:7", "index": "__CHANNEL__:9" }),
        )
    };
    let rows = wired.ask("language_servers", json!({})).unwrap();
    let before = look(1);
    let picked = wired.ask("pick_program", json!({})).unwrap();
    let servers =
        json!({ "ty": picked, "rust-analyzer": null, "clangd": null, "idle_minutes": 30 });
    let applied = wired.ask(
        "apply_settings",
        json!({ "changes": { "language_servers": servers } }),
    );
    let checked = server_row(&wired, "ty", |row| row["version"] != Value::Null);
    let after = look(2);
    let running = server_row(&wired, "ty", |row| row["status"]["state"] == "running");
    let (opened, no_log, not_a_name) = open_logs(&wired);
    let reread = wired.ask("reread_settings", json!({})).unwrap();
    drop(wired.stop());
    let machine = std::fs::read_to_string(folders.machine_file()).unwrap();
    let cpython = RepositoryName::parse(CPYTHON).unwrap();
    let ty_log = folders.repository(&cpython).join("servers/ty/ty.log");
    let wrote = std::fs::metadata(&ty_log).map(|log| log.is_file());

    let clangd = json!({ "server": "clangd", "status": { "state": "not_set_up" }, "version": null, "tested": ["23.1.0"] });
    assert_eq!(
        (rows.as_array().map(Vec::len), &rows[1]),
        (Some(3), &clangd)
    );
    assert_eq!(before, Ok(json!({ "state": "not_set_up", "server": "ty" })));
    let ty = json!(ty);
    let kept = [
        &picked,
        &applied.unwrap()["language_servers"]["ty"],
        &reread["language_servers"]["ty"],
    ];
    assert_eq!(kept, [&ty, &ty, &ty]);
    let ready = json!({ "server": "ty", "status": { "state": "ready" }, "version": { "version": "0.0.103", "tested": true }, "tested": ["0.0.103"] });
    assert_eq!(checked, ready);
    assert_eq!(
        (&after.unwrap()["state"], &running["status"]["state"]),
        (&json!("found"), &json!("running"))
    );
    assert_eq!((opened, wrote.ok()), (Ok(ty_log), Some(true)));
    let no_log = no_log.unwrap_err()["message"].clone();
    assert_eq!(no_log, "clangd has written no log for python/cpython yet.");
    assert!(
        not_a_name.is_err() && machine.contains("[language_servers.ty]"),
        "{machine}"
    );
}

/// A mirror of cpython in `folders` whose PR #1, on the branch `pr`, calls `ham` in `spam.py`, which
/// `eggs.py` defines and the PR doesn't change. Gives the PR's commit.
fn mirror_with_a_call_into_an_unchanged_file(folders: &Folders, root: &Path) -> String {
    let eggs = "x = 1\n\n\ndef ham():\n    return 2\n";
    let base = [("eggs.py", eggs), ("spam.py", "from eggs import ham\n")];
    let head = [("spam.py", "from eggs import ham\n\nham()\n")];
    cpython_mirror(folders, root, &base, &head)
}

#[test]
fn offline_go_to_definition_into_an_unchanged_file_reads_it_from_the_mirror_at_the_base() {
    let mirror = mirror_with_a_call_into_an_unchanged_file;
    let (_root, wired, base, head) = offline_with_ty("wiring-offline-file-view", mirror);

    // F12 on `ham` in `ham()`, which the PR adds.
    let lookup = json!({ "repository": CPYTHON, "base": base, "head": head, "path": "spam.py", "side": "head", "line": 3, "column": 0, "ticket": 1 });
    let found = wired.ask(
        "definitions",
        json!({ "lookup": lookup, "waiting": "__CHANNEL__:7", "index": "__CHANNEL__:9" }),
    );
    // The diff has no row for the hit's line, so the window opens the file view, which reads the file a
    // chunk at a time from the mirror at the hit's commit.
    let line = json!({ "repository": CPYTHON, "number": 1, "head": head, "base": base, "path": "eggs.py", "side": "base", "line": 4 });
    let row = wired.ask("pull_request_row", json!({ "line": line }));
    let file = json!({ "kind": "repository", "path": "eggs.py", "commit": base });
    let code = json!({ "repository": CPYTHON, "file": file, "start": 1, "end": 201 });
    let spans = wired.ask("definition_spans", json!({ "code": code }));
    let code = wired.ask("definition_code", json!({ "code": code }));
    drop(wired.stop());

    let place = json!({ "kind": "repository", "path": "eggs.py", "side": "base", "commit": base });
    let hit = json!({ "place": place, "line": 4, "column": 4, "text": "def ham():" });
    assert_eq!(found, Ok(json!({ "state": "found", "hits": [hit] })));
    assert_eq!(row, Ok(Value::Null));
    let lines = ["x = 1", "", "", "def ham():", "    return 2"];
    assert_eq!(code, Ok(json!({ "count": 5, "lines": lines })));
    // The file view paints the lines as the diff paints its rows.
    let span = |start: u32, end: u32, highlight: &str| json!({ "start": start, "end": end, "highlight": highlight });
    let spans = spans.unwrap();
    assert_eq!(spans.as_array().map(Vec::len), Some(200));
    assert_eq!(
        spans[0],
        json!([span(2, 3, "keyword"), span(4, 5, "constant")])
    );
    let def_ham = json!([span(0, 3, "keyword"), span(4, 7, "function")]);
    assert_eq!(
        (&spans[3], &spans[4][0]),
        (&def_ham, &span(4, 10, "keyword"))
    );
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
/// What PR #1 says as GitHub had it at `head`: a Review with a thread on line 15, which the diff shows, one
/// on line 25, which it doesn't, and an Outdated one.
fn conversation_of_pr_1(head: &str) -> PullRequestContent {
    let thread = |id: &str, line: Option<u32>| ThreadLine {
        id: ThreadId::new(id),
        path: "Lib/spam.py".to_owned(),
        subject: Subject::Line {
            side: Side::Right,
            line,
            original: Some(line.unwrap_or(7)),
            start: None,
        },
        opening: Opening::Words {
            words: "Why?".to_owned(),
        },
        opening_comment: None,
        replies: 0,
        resolution: Resolution::Open,
        anchor: if line.is_some() {
            Anchor::Current
        } else {
            Anchor::Outdated
        },
        action: None,
        permissions: ThreadPermissions::default(),
        comments: vec![ThreadComment {
            id: None,
            comment: Comment {
                author: Some(Login::new("some-reviewer")),
                created_at: time::OffsetDateTime::UNIX_EPOCH,
                body_html: "<p>Why?</p>".to_owned(),
                hidden: None,
            },
            submission: Submission::Submitted,
            body: String::new(),
            draft: None,
            posted: None,
            words: "Why?".to_owned(),
        }],
        hunk: DiffHunk::parse("@@ -6,2 +6,2 @@\n x6 = 6\n-x7 = 7\n+x7 = 'seven'"),
        line_check: None,
    };
    PullRequestContent {
        conversation: IssueContent {
            id: None,
            body: String::new(),
            can_edit: false,
            body_html: String::new(),
            comments: vec![],
            earlier_comments: 0,
            events: vec![],
            earlier_events: 0,
            opened_at: Some(time::OffsetDateTime::UNIX_EPOCH),
        },
        reviews: vec![Review {
            id: None,
            author: Some(Login::new("some-reviewer")),
            state: ReviewState::Commented,
            commit: CommitSha::parse(head),
            submitted_at: time::OffsetDateTime::UNIX_EPOCH,
            body_html: String::new(),
            hidden: None,
            threads: vec![
                thread("in-diff", Some(15)),
                thread("outside", Some(25)),
                thread("outdated", None),
            ],
        }],
        earlier_reviews: 0,
        head: CommitSha::parse(head),
        pending: vec![],
        pending_review_id: None,
    }
}

#[test]
fn offline_a_pr_whose_head_the_mirror_holds_shows_its_diff_highlighting_and_threads() {
    let (folders, root) = temp_folders("wiring-offline-files");
    let commit = mirror_with_pr_1(&folders, &root);
    someone_elses_pr_1(&folders, &commit);
    let store = tsugiki_core::store::Store::open(&folders.database()).unwrap();
    let name = RepositoryName::parse(CPYTHON).unwrap();
    let content = conversation_of_pr_1(&commit);
    let updated_at = time::OffsetDateTime::UNIX_EPOCH;
    store
        .save_pull_request_content(&name, 1, (content, updated_at))
        .unwrap();
    store.close();
    let wired = Wired::start(Ok(folders), no_network());

    let held = wired.held.recv_timeout(PLENTY).unwrap();
    let asked_held = wired.ask("mirrors_held", json!({})).unwrap();
    let pr = json!({ "repository": CPYTHON, "number": 1 });
    let files = wired.ask("pull_request_files", pr).unwrap();
    let base = files["base"].as_str().unwrap_or_default().to_owned();
    let chunk = json!({ "repository": CPYTHON, "number": 1, "head": commit, "base": base, "start": 0, "end": 512 });
    let rows = wired.ask("pull_request_rows", json!({ "chunk": chunk }));
    let spans = wired.ask(
        "pull_request_spans",
        json!({ "chunk": chunk, "collapsed": [] }),
    );
    let gap = json!({ "repository": CPYTHON, "number": 1, "head": commit, "base": base, "file": 0, "start": 1, "end": 3 });
    let lines = wired.ask("pull_request_lines", json!({ "lines": gap }));
    drop(wired.stop());

    assert_eq!((held, asked_held), (json!(true), json!(true)));
    assert_eq!(files["state"], "ready");
    assert_eq!(files["head"], json!(commit));
    let rows = rows.unwrap();
    let added = json!({ "kind": "added", "new": 15, "text": "x15 = 'fifteen'" });
    assert!(rows.as_array().unwrap().contains(&added), "{rows}");
    let spans = spans.unwrap();
    let spans = spans.as_array().unwrap();
    assert_eq!(spans.len(), rows.as_array().unwrap().len());
    assert!(spans.iter().any(|row| row != &json!([])), "{spans:?}");
    let threads = &files["threads"]["threads"];
    let placed: Vec<(&Value, &Value)> = (threads.as_array().unwrap().iter())
        .map(|thread| (&thread["id"], &thread["at"]["kind"]))
        .collect();
    assert_eq!(
        placed,
        [
            (&json!("outdated"), &json!("outdated")),
            (&json!("in-diff"), &json!("row")),
            (&json!("outside"), &json!("outside")),
        ]
    );
    let lines = lines.unwrap();
    assert_eq!(lines[0]["text"], "x1 = 1");
    assert_eq!(lines[1]["text"], "x2 = 2");
    assert_ne!(lines[0]["spans"], json!([]));
}

/// The settings owner is held up in the middle of adding a Repository when the window closes (#939).
#[test]
fn stopping_waits_for_the_settings_change_under_way() {
    let (folders, _root) = temp_folders("wired-settings-stop");
    let wired = Wired::start(Ok(folders.clone()), no_network());
    let settings = wired.webview.state::<SettingsOwner>().inner().clone();
    let (arrived, arrival) = channel();
    let (release, released) = channel::<()>();
    let (finished, finishing) = channel();
    let mut held = false;
    // In place of the session's, which takes each change without waiting.
    settings.tell_session(Box::new(move |_| {
        if !held {
            held = true;
            arrived.send(()).unwrap();
            released.recv_timeout(PLENTY).unwrap();
            finished.send(()).unwrap();
        }
    }));
    let adding = std::thread::spawn(move || {
        settings.add_repository(
            RepositorySettings::new(RepositoryName::parse(CPYTHON).unwrap()),
            MirrorSource::Download,
        )
    });
    arrival.recv_timeout(PLENTY).unwrap();
    // Late enough that a stop that didn't wait would have returned before it.
    let releasing = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        release.send(()).unwrap();
    });

    let wired = wired.stop();

    let finished_first = finishing.try_recv();
    let after_stop = wired.ask("save_pane_layout", json!({ "layout": { "sidebar": 240 } }));
    releasing.join().unwrap();
    assert!(adding.join().unwrap().is_ok());
    assert_eq!(finished_first, Ok(()));
    let after_stop = after_stop.unwrap_err();
    assert!(
        after_stop["message"]
            .as_str()
            .unwrap()
            .contains("stopped saving"),
        "{after_stop}"
    );
    let file = std::fs::read_to_string(folders.settings_file()).unwrap();
    assert!(file.contains(CPYTHON), "{file}");
}

/// A save under way when the window closes reaches the session before it stops (#939): a pane layout whose
/// reload takes in Conventions edited by hand, held up while another program reads `machine.toml`.
/// Windows alone lets a program hold a file so.
#[cfg(windows)]
#[test]
fn stopping_hands_the_session_a_settings_change_that_ends_during_the_stop() {
    use tsugiki_core::settings::PaneLayout;
    use tsugiki_test_git::{SHARE_READ, SHARE_WRITE, held_open};

    let (folders, _root) = temp_folders("wired-stop-hands-over");
    let wired = Wired::start(Ok(folders.clone()), no_network());
    drop(wired.ask("add_repository", add_cpython()).unwrap());
    let file = std::fs::read_to_string(folders.settings_file()).unwrap();
    let edited = file.replace("conventions = \"cpython\"", "conventions = \"github\"");
    std::fs::write(folders.settings_file(), &edited).unwrap();
    let machine = folders.machine_file();
    let held = held_open(&machine, SHARE_READ | SHARE_WRITE);
    let settings = wired.webview.state::<SettingsOwner>().inner().clone();
    let saving = std::thread::spawn(move || {
        settings.save_panes(PaneLayout {
            sidebar: Some(240),
            ..PaneLayout::default()
        })
    });
    let new = machine.with_file_name(format!(".machine.toml.{}.tmp", std::process::id()));
    wait_until(PLENTY, || new.exists());
    let letting_go = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        drop(held);
    });

    let wired = wired.stop();

    let heard: Vec<Value> = wired.workbenches.try_iter().collect();
    letting_go.join().unwrap();
    assert!(saving.join().unwrap().is_ok());
    assert_ne!(edited, file, "{file}");
    // The add's change, then the pane layout's, whose reload took in the Conventions.
    let changed = json!({ "repository": CPYTHON, "items": [] });
    assert_eq!(heard, [changed.clone(), changed]);
}

#[test]
fn a_search_the_window_types_answers_why_it_failed_and_a_blank_one_sends_nothing() {
    let (folders, _root) = temp_folders("wired-inbox-search");
    let wired = Wired::start(Ok(folders), no_network());
    let search = |text: &str| json!({ "repository": CPYTHON, "search": text });

    let sent = wired.ask("search_inbox", search("review:approved"));
    let blank = wired.ask("search_inbox", search("  "));
    let unknown = wired.ask(
        "search_inbox",
        json!({ "repository": "cpython", "search": "fix" }),
    );
    drop(wired.stop());

    assert_eq!(sent.unwrap_err()["kind"], "offline");
    assert_eq!(blank, Ok(Value::Null));
    assert!(unknown.is_err(), "{unknown:?}");
}

#[test]
fn a_placeholder_the_window_scrolled_to_is_filled_and_an_empty_batch_asks_nothing() {
    let (folders, _root) = temp_folders("wired-placeholder-fill");
    let wired = Wired::start(Ok(folders), no_network());
    let asked = |numbers: Value| json!({ "repository": CPYTHON, "numbers": numbers });

    let filled = wired.ask("fill_inbox_placeholders", asked(json!([7, 8])));
    let empty = wired.ask("fill_inbox_placeholders", asked(json!([])));
    let unknown = wired.ask(
        "fill_inbox_placeholders",
        json!({ "repository": "cpython", "numbers": [7] }),
    );
    drop(wired.stop());

    // With no token the GitHub thread asks nothing, and the window learns it handled none.
    assert_eq!(filled, Ok(json!([])));
    assert_eq!(empty, Ok(json!([])));
    assert!(unknown.is_err(), "{unknown:?}");
}

#[test]
fn action_history_lists_local_triage_actions_and_marks_undone_entries() {
    let (folders, _root) = temp_folders("wired-action-history");
    let wired = Wired::start(Ok(folders), no_network());

    let asked = json!({ "id": 1, "listing": { "kind": "workbench", "view": { "kind": "whole" } } });
    let hiding = json!({
        "key": { "kind": "issue", "number": 7 },
        "mark": { "numbers": [7], "up_to": null, "findings": [] }
    });
    assert_eq!(
        wired.ask(
            "archive",
            json!({ "repository": CPYTHON, "hiding": hiding, "asked": asked }),
        ),
        Ok(Value::Null)
    );
    heard_until(&wired.acted, |answered| (answered["id"] == 1).then_some(()));

    let before_undo = wired
        .ask(
            "action_history",
            json!({ "repository": CPYTHON, "page": { "kind": "latest" } }),
        )
        .unwrap();
    assert_eq!(before_undo["entries"].as_array().map(Vec::len), Some(1));
    assert_eq!(before_undo["entries"][0]["action"], "archive");
    assert_eq!(before_undo["entries"][0]["undone"], false);

    let undone = wired
        .ask("undo", json!({ "repository": CPYTHON, "expectedId": null }))
        .unwrap();
    assert_eq!(undone["kind"], "undone");

    let after_undo = wired
        .ask(
            "action_history",
            json!({ "repository": CPYTHON, "page": { "kind": "latest" } }),
        )
        .unwrap();
    assert_eq!(after_undo["entries"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        after_undo["entries"][0]["id"],
        before_undo["entries"][0]["id"]
    );
    assert_eq!(after_undo["entries"][0]["undone"], true);

    let invalid = wired.ask(
        "action_history",
        json!({ "repository": "not-a-repo", "page": { "kind": "latest" } }),
    );
    drop(wired.stop());
    assert!(invalid.is_err(), "{invalid:?}");
}

#[test]
fn refresh_schedule_command_and_event_follow_the_open_repository() {
    let (folders, _root) = temp_folders("wired-refresh-schedule");
    let wired = Wired::start(Ok(folders), recordings());
    // Before opening a Repository, no automatic refresh is scheduled.
    assert_eq!(wired.ask("refresh_schedule", json!({})), Ok(Value::Null));

    // Adding and finishing a first sync publishes the next scheduled refresh window.
    wired.call("add_repository", add_cpython());
    let scheduled = heard_until(&wired.refresh_schedules, |value| {
        (value["repository"] == CPYTHON && value["state"]["kind"] == "scheduled")
            .then(|| value.clone())
    });
    assert_eq!(
        wired.ask("refresh_schedule", json!({})),
        Ok(scheduled.clone())
    );
    let started_ms = scheduled["state"]["started_ms"].as_u64().unwrap();
    let due_ms = scheduled["state"]["due_ms"].as_u64().unwrap();
    assert_eq!(due_ms - started_ms, 180_000);
    drop(wired.stop());
}

#[test]
fn sync_activity_command_snapshots_active_sync_state() {
    let (folders, _root) = temp_folders("wired-sync-activity-snapshot");
    let wired = Wired::start(Ok(folders), no_network());

    // Offline keeps the added Repository's sync queued so `sync_activity` snapshots a live `Some`.
    wired.call("add_repository", add_cpython());
    let active = heard_until(&wired.activities, |value| {
        (value["open"]["repository"] == CPYTHON).then(|| value.clone())
    });
    assert_eq!(wired.ask("sync_activity", json!({})), Ok(active));
    drop(wired.stop());
}
