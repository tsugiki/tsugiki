use super::*;
use crate::testing::cpython;

#[test]
fn a_slow_summary_lists_every_phase_that_ran_with_a_short_name() {
    let mut timing = RefreshTiming::default();
    timing.set_rebuild_filters(2);
    for phase in RefreshPhase::ALL {
        timing.record(phase, Duration::from_secs(1), 2);
    }

    let summary = timing
        .slow_summary(&cpython(), Duration::from_secs(30))
        .unwrap();

    assert!(
        summary.starts_with("refresh python/cpython active=30.0s rebuild_filters=2 "),
        "{summary}"
    );
    for name in [
        "poll=1.0s/2req",
        "changed=1.0s/2req",
        "probes=1.0s/2req",
        "filters=1.0s/2req",
        "fetch=1.0s/2req",
        "origins=1.0s/2req",
        "issues=1.0s/2req",
        "trees=1.0s/2req",
        "named_issues=1.0s/2req",
        "lacking_issues=1.0s/2req",
        "read_ahead=1.0s/2req",
    ] {
        assert!(summary.contains(name), "{name} missing from {summary}");
    }
    assert!(
        timing
            .slow_summary(&cpython(), Duration::from_millis(29_999))
            .is_none()
    );
}
