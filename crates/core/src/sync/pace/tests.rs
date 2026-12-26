use std::time::{Duration, Instant};

use super::*;
use crate::status::{EstimateScope, PhaseEstimate, SyncPart};

#[expect(
    clippy::unnecessary_wraps,
    reason = "`record_step` takes the `Option<UnitProgress>` a step may or may not carry, so the helper hands one back"
)]
fn recent_issues(completed: u32, total: u32) -> Option<UnitProgress> {
    Some(UnitProgress {
        scope: EstimateScope::RecentIssues,
        completed,
        total,
    })
}

#[test]
fn queued_sync_has_no_timer_until_work_starts_and_running_keeps_its_start() {
    let mut pace = SyncPace::default();
    let t0 = Instant::now();

    assert_eq!(pace.active_elapsed(), None);
    assert_eq!(pace.elapsed_at(t0), Duration::ZERO);
    assert_eq!(pace.estimate(), None);

    pace.pause(t0);
    assert_eq!(pace.active_elapsed(), None);

    pace.start_or_resume(t0);
    assert_eq!(
        pace.active_elapsed(),
        Some(ActiveElapsed {
            prior: Duration::ZERO,
            since: t0,
        })
    );
    assert_eq!(
        pace.elapsed_at(t0 + Duration::from_secs(8)),
        Duration::from_secs(8)
    );

    // Calling start_or_resume while already running keeps the original start instant.
    pace.start_or_resume(t0 + Duration::from_secs(5));
    assert_eq!(
        pace.active_elapsed(),
        Some(ActiveElapsed {
            prior: Duration::ZERO,
            since: t0,
        })
    );
}

fn record(
    pace: &mut SyncPace,
    (now, start_active, before_completed): (Instant, Duration, u32),
    (step_part, after_part): (SyncPart, SyncPart),
    unit: Option<UnitProgress>,
) {
    pace.record_step(StepRecord {
        now,
        start_active,
        before_completed,
        step_part,
        after_part,
        unit,
    });
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn estimate_waits_for_three_completed_units_and_keeps_going_across_interleaved_steps() {
    let mut pace = SyncPace::default();
    let t0 = Instant::now();
    pace.start_or_resume(t0);

    // A step that completes 0 units starts no samples.
    record(
        &mut pace,
        (t0 + Duration::from_secs(2), Duration::ZERO, 0),
        (SyncPart::Window, SyncPart::Window),
        recent_issues(0, 500),
    );
    assert_eq!(pace.estimate(), None);

    // Sample 1: 50 issues in 10 s.
    record(
        &mut pace,
        (t0 + Duration::from_secs(10), Duration::ZERO, 0),
        (SyncPart::Window, SyncPart::Window),
        recent_issues(50, 500),
    );
    assert_eq!(pace.estimate(), None);

    // Interleaved PR batch: completed stays 50, does not count as a second sample.
    record(
        &mut pace,
        (t0 + Duration::from_secs(15), Duration::from_secs(10), 50),
        (SyncPart::Window, SyncPart::Window),
        recent_issues(50, 500),
    );
    assert_eq!(pace.estimate(), None);

    // Sample 2: 100 issues by 20 s.
    record(
        &mut pace,
        (t0 + Duration::from_secs(20), Duration::from_secs(15), 50),
        (SyncPart::Window, SyncPart::Window),
        recent_issues(100, 500),
    );
    assert_eq!(pace.estimate(), None);

    // Sample 3: 150 issues by 30 s -> 5 issues/s, 350 left -> 70 s.
    record(
        &mut pace,
        (t0 + Duration::from_secs(30), Duration::from_secs(20), 100),
        (SyncPart::Window, SyncPart::Window),
        recent_issues(150, 500),
    );
    assert_eq!(
        pace.estimate(),
        Some(PhaseEstimate {
            scope: EstimateScope::RecentIssues,
            remaining_ms: 70_000,
        })
    );

    // Interleaved PR batch after 3 samples preserves the estimate without flickering.
    record(
        &mut pace,
        (t0 + Duration::from_secs(35), Duration::from_secs(30), 150),
        (SyncPart::Window, SyncPart::Window),
        recent_issues(150, 500),
    );
    assert_eq!(
        pace.estimate(),
        Some(PhaseEstimate {
            scope: EstimateScope::RecentIssues,
            remaining_ms: 70_000,
        })
    );

    // Once the recent Issue list finishes (`None`), the estimate clears while PR loading continues.
    record(
        &mut pace,
        (t0 + Duration::from_secs(40), Duration::from_secs(35), 150),
        (SyncPart::Window, SyncPart::Window),
        None,
    );
    assert_eq!(pace.estimate(), None);
}

#[test]
fn pause_suppresses_estimate_and_resuming_excludes_paused_wait_from_pace() {
    let mut pace = SyncPace::default();
    let t0 = Instant::now();
    pace.start_or_resume(t0);

    for (index, completed) in [(1, 50), (2, 100), (3, 150)] {
        let start = Duration::from_secs((index - 1) * 10);
        let end = t0 + Duration::from_secs(index * 10);
        record(
            &mut pace,
            (end, start, completed - 50),
            (SyncPart::Window, SyncPart::Window),
            recent_issues(completed, 500),
        );
    }
    assert_eq!(
        pace.estimate(),
        Some(PhaseEstimate {
            scope: EstimateScope::RecentIssues,
            remaining_ms: 70_000,
        })
    );

    // Pause for 5 minutes (Offline or rate-limit).
    let paused_at = t0 + Duration::from_secs(30);
    pace.pause(paused_at);
    assert_eq!(pace.active_elapsed(), None);
    assert_eq!(
        pace.elapsed_at(paused_at + Duration::from_secs(120)),
        Duration::from_secs(30)
    );
    assert_eq!(pace.estimate(), None);

    // Resume at t0 + 330 s; active elapsed continues from 30 s.
    let resumed_at = paused_at + Duration::from_secs(300);
    pace.start_or_resume(resumed_at);
    assert_eq!(
        pace.active_elapsed(),
        Some(ActiveElapsed {
            prior: Duration::from_secs(30),
            since: resumed_at,
        })
    );

    // Sample 4 takes 10 s of active time: total active is 40 s for 200 issues -> 300 left -> 60 s.
    record(
        &mut pace,
        (
            resumed_at + Duration::from_secs(10),
            Duration::from_secs(30),
            150,
        ),
        (SyncPart::Window, SyncPart::Window),
        recent_issues(200, 500),
    );
    assert_eq!(
        pace.estimate(),
        Some(PhaseEstimate {
            scope: EstimateScope::RecentIssues,
            remaining_ms: 60_000,
        })
    );
}

#[test]
fn phase_change_discards_old_samples_and_restarts_from_the_new_baseline() {
    let mut pace = SyncPace::default();
    let t0 = Instant::now();
    pace.start_or_resume(t0);

    for (index, completed) in [(1, 50), (2, 100), (3, 150)] {
        let start = Duration::from_secs((index - 1) * 10);
        let end = t0 + Duration::from_secs(index * 10);
        record(
            &mut pace,
            (end, start, completed - 50),
            (SyncPart::Window, SyncPart::Window),
            recent_issues(completed, 500),
        );
    }
    assert!(pace.estimate().is_some());

    // Opening an Issue moves the phase to Trees and discards Window's samples.
    pace.sync_part(SyncPart::Trees);
    assert_eq!(pace.estimate(), None);

    // A step that transitions out of Trees into Window also resets samples.
    record(
        &mut pace,
        (t0 + Duration::from_secs(40), Duration::from_secs(30), 150),
        (SyncPart::Trees, SyncPart::Window),
        recent_issues(150, 500),
    );
    assert_eq!(pace.estimate(), None);

    // Re-entering Window needs 3 fresh samples measured from completed=150 and active=40 s.
    for (index, completed) in [(1, 200), (2, 250)] {
        let start = Duration::from_secs(40 + (index - 1) * 20);
        let end = t0 + Duration::from_secs(40 + index * 20);
        record(
            &mut pace,
            (end, start, completed - 50),
            (SyncPart::Window, SyncPart::Window),
            recent_issues(completed, 500),
        );
        assert_eq!(pace.estimate(), None);
    }

    // 3rd sample in the new phase: 150 issues in 60 s -> 2.5 issues/s, 200 left -> 80 s.
    record(
        &mut pace,
        (t0 + Duration::from_secs(100), Duration::from_secs(80), 250),
        (SyncPart::Window, SyncPart::Window),
        recent_issues(300, 500),
    );
    assert_eq!(
        pace.estimate(),
        Some(PhaseEstimate {
            scope: EstimateScope::RecentIssues,
            remaining_ms: 80_000,
        })
    );
}

#[test]
fn zero_duration_or_exhausted_total_produces_no_estimate() {
    let mut pace = SyncPace::default();
    let t0 = Instant::now();
    pace.start_or_resume(t0);

    // Zero active elapsed time cannot compute a pace.
    for completed in [50, 100, 150] {
        record(
            &mut pace,
            (t0, Duration::ZERO, completed - 50),
            (SyncPart::Window, SyncPart::Window),
            recent_issues(completed, 500),
        );
    }
    assert_eq!(pace.estimate(), None);

    // Non-zero time, but completed reaches total -> no remaining time.
    record(
        &mut pace,
        (t0 + Duration::from_secs(10), Duration::ZERO, 150),
        (SyncPart::Window, SyncPart::Window),
        recent_issues(500, 500),
    );
    assert_eq!(pace.estimate(), None);
}
