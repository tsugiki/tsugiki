use super::*;

#[test]
fn a_full_recording_says_each_number_with_the_version() {
    let measurement = Measurement {
        seconds: 42.34,
        frames: Some(Frames {
            count: 2530,
            p95_ms: 12.06,
            worst_ms: 31.0,
            limit_ms: 25.0,
            over_limit: 2,
        }),
        startup_ms: Some(812.4),
        keys: Some(Slowest {
            count: 14,
            worst_ms: 9.04,
        }),
        view_queries: Some(Slowest {
            count: 1,
            worst_ms: 31.25,
        }),
        refreshes: Some(Refreshes {
            count: 1,
            dropped_frames: 0,
        }),
        issues: Some(ItemOpenings {
            from_database: Slowest {
                count: 5,
                worst_ms: 12.04,
            },
            from_github: Some(Slowest {
                count: 2,
                worst_ms: 640.0,
            }),
        }),
        pull_requests: Some(ItemOpenings {
            from_database: Slowest {
                count: 3,
                worst_ms: 18.04,
            },
            from_github: None,
        }),
        jumps: Some(Jumps {
            rows: Slowest {
                count: 3,
                worst_ms: 61.04,
            },
            plain: 1,
        }),
        long_frames: Vec::new(),
    };

    let version = Version::new(Some("3a6dc89f0e1d2c3b4a5968778695a4b3c2d1e0f9"));
    assert_eq!(
        measurement.summary(&version),
        format!(
            "Performance of Tsugiki {} (3a6dc89) over 42.3 s: frame p95 12.1 ms, worst frame 31.0 ms, 2 of 2530 \
                 frames over 25 ms; start-up 812 ms; worst key to frame 9.0 ms of 14 keys; worst view query \
                 31.2 ms of 1 query; 0 frames dropped in 1 refresh; slowest Issue from the database 12.0 ms of \
                 5 Issues, from GitHub 640.0 ms of 2; slowest PR from the database 18.0 ms of 3 PRs, none from \
                 GitHub; slowest jump in a diff 61.0 ms of 3 jumps, 1 plain",
            env!("CARGO_PKG_VERSION")
        )
    );
}

#[test]
fn a_recording_that_saw_nothing_says_so() {
    let measurement = Measurement {
        seconds: 0.5,
        frames: None,
        startup_ms: None,
        keys: None,
        view_queries: None,
        refreshes: None,
        issues: None,
        pull_requests: None,
        jumps: None,
        long_frames: Vec::new(),
    };

    let summary = measurement.summary(&Version::new(None));
    assert!(
            summary.ends_with(
                "over 0.5 s: no frames; start-up not seen; no keys; no view queries; no refresh; no Issues \
                 opened; no PRs opened; no jumps in a diff"
            ),
            "{summary}"
        );
}

#[test]
fn a_recording_keeps_issue_and_pr_openings_apart() {
    let measurement = Measurement {
        seconds: 10.0,
        frames: None,
        startup_ms: None,
        keys: None,
        view_queries: None,
        refreshes: None,
        issues: None,
        pull_requests: Some(ItemOpenings {
            from_database: Slowest {
                count: 2,
                worst_ms: 8.0,
            },
            from_github: Some(Slowest {
                count: 1,
                worst_ms: 90.0,
            }),
        }),
        jumps: None,
        long_frames: Vec::new(),
    };

    assert!(
        measurement.summary(&Version::new(None)).contains(
            "no Issues opened; slowest PR from the database 8.0 ms of 2 PRs, from GitHub 90.0 ms of 1;"
        ),
        "{}",
        measurement.summary(&Version::new(None))
    );
}

#[test]
fn the_window_sends_it_as_json() {
    let sent = r#"{"seconds": 1.5, "frames": null, "startup_ms": 700, "keys": null,
            "view_queries": {"count": 2, "worst_ms": 20.5}, "refreshes": {"count": 2, "dropped_frames": 1},
            "issues": {"from_database": {"count": 1, "worst_ms": 8}, "from_github": null},
            "pull_requests": {"from_database": {"count": 2, "worst_ms": 8},
                "from_github": {"count": 1, "worst_ms": 90}},
            "long_frames": [{"at_s": 1.25, "ms": 40.1, "cause": {"kind": "issue_text", "number": 1234}},
                {"at_s": 2.0, "ms": 28.0, "cause": {"kind": "pull_request_text", "number": 12}}]}"#;

    let measurement: Measurement = serde_json::from_str(sent).unwrap();

    let summary = measurement.summary(&Version::new(None));
    assert!(
            summary.ends_with(
                "1 frame dropped in 2 refreshes; slowest Issue from the database 8.0 ms of 1 Issue, none \
                 from GitHub; slowest PR from the database 8.0 ms of 2 PRs, from GitHub 90.0 ms of 1; no \
                 jumps in a diff"
            ),
            "{summary}"
        );
    assert_eq!(
        measurement.long_frame_lines(),
        [
            "Long frame at 1.2 s: 40.1 ms, after Issue #1234's text arrived from GitHub",
            "Long frame at 2.0 s: 28.0 ms, after PR #12's text arrived from GitHub",
        ]
    );
}

#[test]
fn each_long_frame_gets_a_line() {
    let frame = |at_s, cause| LongFrame {
        at_s,
        ms: 30.0,
        cause,
    };
    let measurement = Measurement {
        seconds: 10.0,
        frames: None,
        startup_ms: None,
        keys: None,
        view_queries: None,
        refreshes: None,
        issues: None,
        pull_requests: None,
        jumps: None,
        long_frames: vec![
            frame(1.0, Some(Cause::Key)),
            frame(2.0, Some(Cause::Click)),
            frame(3.0, Some(Cause::ViewQuery)),
            frame(4.0, None),
            frame(5.0, Some(Cause::IssueText { number: 1234 })),
            frame(6.0, Some(Cause::PullRequestText { number: 12 })),
        ],
    };

    assert_eq!(
        measurement.long_frame_lines(),
        [
            "Long frame at 1.0 s: 30.0 ms, after a key",
            "Long frame at 2.0 s: 30.0 ms, after a click",
            "Long frame at 3.0 s: 30.0 ms, after a view's answer",
            "Long frame at 4.0 s: 30.0 ms, with no known cause",
            "Long frame at 5.0 s: 30.0 ms, after Issue #1234's text arrived from GitHub",
            "Long frame at 6.0 s: 30.0 ms, after PR #12's text arrived from GitHub",
        ]
    );
}

#[test]
fn the_log_lists_the_first_hundred_long_frames_and_counts_the_rest() {
    let frames = |count| {
        (0..count)
            .map(|at| LongFrame {
                at_s: f64::from(at),
                ms: 30.0,
                cause: None,
            })
            .collect()
    };
    let mut measurement = Measurement {
        seconds: 600.0,
        frames: None,
        startup_ms: None,
        keys: None,
        view_queries: None,
        refreshes: None,
        issues: None,
        pull_requests: None,
        jumps: None,
        long_frames: frames(101),
    };

    let lines = measurement.long_frame_lines();
    assert_eq!(lines.len(), 101);
    assert_eq!(
        lines[99],
        "Long frame at 99.0 s: 30.0 ms, with no known cause"
    );
    assert_eq!(lines[100], "1 more long frame, not listed");

    measurement.long_frames = frames(103);
    assert_eq!(
        measurement.long_frame_lines()[100],
        "3 more long frames, not listed"
    );
}
