use super::*;

fn line(json: &str) -> String {
    serde_json::from_str::<Miss>(json).unwrap().line()
}

#[test]
fn each_miss_says_what_was_slow_and_how_long_it_took() {
    let lines = [
        (
            r#"{"kind": "startup", "ms": 812.4}"#,
            "Start-up to a usable Workbench took 812 ms",
        ),
        (
            r#"{"kind": "view_query", "ms": 73.25}"#,
            "Slow view query: 73.2 ms",
        ),
        (
            r#"{"kind": "issue_from_database", "number": 1234, "ms": 240.06}"#,
            "Slow opening of Issue #1234 from the database: 240.1 ms",
        ),
        (
            r#"{"kind": "issue_from_github", "number": 1234, "ms": 2400.4}"#,
            "Slow opening of Issue #1234 from GitHub: 2400 ms",
        ),
        (
            r#"{"kind": "pull_request_from_database", "number": 12, "ms": 240.06}"#,
            "Slow opening of PR #12 from the database: 240.1 ms",
        ),
        (
            r#"{"kind": "pull_request_from_github", "number": 12, "ms": 2400.4}"#,
            "Slow opening of PR #12 from GitHub: 2400 ms",
        ),
        (
            r#"{"kind": "jump", "ms": 140.25}"#,
            "Slow jump in a diff: 140.2 ms to its rows",
        ),
        (
            r#"{"kind": "input", "input": "key", "ms": 41}"#,
            "Slow key: 41.0 ms to the next paint",
        ),
        (
            r#"{"kind": "input", "input": "click", "ms": 33}"#,
            "Slow click: 33.0 ms to the next paint",
        ),
    ];
    for (json, expected) in lines {
        assert_eq!(line(json), expected);
    }
}

#[test]
fn a_startup_names_each_phase_with_its_start_and_duration() {
    let json = r#"{"kind": "startup", "ms": 812.4, "breakdown": {
        "window": {"start_ms": 0, "duration_ms": 120.4},
        "core_database": {"start_ms": 120.4, "duration_ms": 159.6},
        "first_query": {"start_ms": 248, "duration_ms": 172.5},
        "render": {"start_ms": 420.5, "duration_ms": 391.9}}}"#;
    assert_eq!(
        line(json),
        "Start-up to a usable Workbench took 812 ms: window and webview setup started at 0.0 ms and \
         took 120.4 ms; core and database readiness started at 120.4 ms and took 159.6 ms; first \
         Workbench query started at 248.0 ms and took 172.5 ms; rows to a usable Workbench started at \
         420.5 ms and took 391.9 ms"
    );
}

#[test]
fn a_startup_names_the_webview_phases_and_first_request_when_it_has_them() {
    let json = r#"{"kind": "startup", "ms": 812.4, "breakdown": {
        "window": {"start_ms": 0, "duration_ms": 100},
        "core_database": {"start_ms": 100, "duration_ms": 150},
        "first_query": {"start_ms": 320.5, "duration_ms": 40},
        "render": {"start_ms": 360.5, "duration_ms": 120},
        "webview_navigation": {"start_ms": 105.5, "duration_ms": 130},
        "window_shown_to_home_request": {"start_ms": 100, "duration_ms": 62.4},
        "home_request": {"start_ms": 162.4, "duration_ms": 16},
        "home_reply_to_listeners": {"start_ms": 178.4, "duration_ms": 24.8},
        "workbench_listener_registration": {"start_ms": 203.2, "duration_ms": 10.5},
        "workbench_listeners_to_first_request": {"start_ms": 213.7, "duration_ms": 8.5},
        "first_request_ms": 230.2}}"#;
    assert_eq!(
        line(json),
        "Start-up to a usable Workbench took 812 ms: window and webview setup started at 0.0 ms and took \
         100.0 ms; core and database readiness started at 100.0 ms and took 150.0 ms; window shown to \
         home request started at 100.0 ms and took 62.4 ms; webview navigation started at 105.5 ms and \
         took 130.0 ms; home request started at 162.4 ms and took 16.0 ms; home reply to Workbench \
         listeners started at 178.4 ms and took 24.8 ms; Workbench listener registration started at \
         203.2 ms and took 10.5 ms; Workbench listeners to first request started at 213.7 ms and took \
         8.5 ms; first Workbench request at 230.2 ms; first Workbench query started at 320.5 ms and took \
         40.0 ms; rows to a usable Workbench started at 360.5 ms and took 120.0 ms"
    );
}

#[test]
fn a_long_frame_names_its_scripts() {
    let json = r#"{"kind": "long_frame", "ms": 82, "scripts": [
            {"invoker": "HTMLDivElement.onkeydown", "function": "onKey", "source": "/_app/start.js", "ms": 60},
            {"invoker": "FrameRequestCallback", "function": null, "source": null, "ms": 12.5}]}"#;
    assert_eq!(
        line(json),
        "Long frame: 82.0 ms, 60.0 ms from HTMLDivElement.onkeydown in onKey at /_app/start.js; \
             12.5 ms from FrameRequestCallback"
    );
}

#[test]
fn a_long_frame_with_no_script_says_so() {
    assert_eq!(
        line(r#"{"kind": "long_frame", "ms": 55, "scripts": []}"#),
        "Long frame: 55.0 ms, no script known"
    );
}

#[test]
fn a_cap_says_which_misses_stop_being_logged() {
    let lines = [
        ("view_query", "slow view queries"),
        (
            "issue_from_database",
            "slow Issue openings from the database",
        ),
        ("issue_from_github", "slow Issue openings from GitHub"),
        (
            "pull_request_from_database",
            "slow PR openings from the database",
        ),
        ("pull_request_from_github", "slow PR openings from GitHub"),
        ("jump", "slow jumps in a diff"),
        ("input", "slow keys and clicks"),
        ("long_frame", "long frames"),
    ];
    for (of, misses) in lines {
        assert_eq!(
            line(&format!(
                r#"{{"kind": "capped", "of": "{of}", "limit": 10}}"#
            )),
            format!("10 {misses} in a minute, so no more are logged until it ends")
        );
    }
}
