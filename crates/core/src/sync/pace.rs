//! Active elapsed timing and per-phase pace estimation for a sync (#1215).

use std::time::{Duration, Instant};

use crate::status::{ActiveElapsed, EstimateScope, PhaseEstimate, SyncPart};

/// Minimum completed work units in a phase before publishing a remaining-time estimate.
pub(super) const MIN_ESTIMATE_SAMPLES: u32 = 3;

/// Stable progress of a phase's work unit whose total is known from GitHub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct UnitProgress {
    pub(super) scope: EstimateScope,
    pub(super) completed: u32,
    pub(super) total: u32,
}

/// Inputs recorded when a single sync step finishes (#1215).
pub(super) struct StepRecord {
    pub(super) now: Instant,
    pub(super) start_active: Duration,
    pub(super) before_completed: u32,
    pub(super) step_part: SyncPart,
    pub(super) after_part: SyncPart,
    pub(super) unit: Option<UnitProgress>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum ClockState {
    /// Queued and has not started active work yet.
    #[default]
    Queued,
    /// Running, with prior active duration and the start of the current segment.
    Running(ActiveElapsed),
    /// Paused after accumulating active duration.
    Paused(Duration),
}

/// Samples collected within one phase and scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ScopeSamples {
    scope: EstimateScope,
    origin_active: Duration,
    origin_completed: u32,
    last_active: Duration,
    last_completed: u32,
    total: u32,
    count: u32,
}

/// Tracks active elapsed duration (excluding pauses) and per-phase remaining-time estimates for one sync.
#[derive(Debug, Default)]
pub(super) struct SyncPace {
    clock: ClockState,
    part: Option<SyncPart>,
    samples: Option<ScopeSamples>,
}

impl SyncPace {
    /// Starts the timer on first work or resumes it from the accumulated active time after a pause.
    pub(super) fn start_or_resume(&mut self, now: Instant) {
        match self.clock {
            ClockState::Queued => {
                self.clock = ClockState::Running(ActiveElapsed {
                    prior: Duration::ZERO,
                    since: now,
                });
            }
            ClockState::Paused(elapsed) => {
                self.clock = ClockState::Running(ActiveElapsed {
                    prior: elapsed,
                    since: now,
                });
            }
            ClockState::Running(_) => {}
        }
    }

    /// Freezes active elapsed time at `now` while the sync is paused (Offline, rate-limit, or retry hold).
    pub(super) fn pause(&mut self, now: Instant) {
        if let ClockState::Running(active) = self.clock {
            self.clock = ClockState::Paused(active.elapsed_at(now));
        }
    }

    /// The running monotonic timer while active, or nothing while queued or paused.
    pub(super) fn active_elapsed(&self) -> Option<ActiveElapsed> {
        match self.clock {
            ClockState::Running(active) => Some(active),
            ClockState::Queued | ClockState::Paused(_) => None,
        }
    }

    /// Total active duration accumulated by `now`, excluding paused intervals.
    pub(super) fn elapsed_at(&self, now: Instant) -> Duration {
        match self.clock {
            ClockState::Queued => Duration::ZERO,
            ClockState::Running(active) => active.elapsed_at(now),
            ClockState::Paused(elapsed) => elapsed,
        }
    }

    /// Discards the old phase's samples whenever the sync moves to a different phase.
    pub(super) fn sync_part(&mut self, part: SyncPart) {
        if self.part != Some(part) {
            self.part = Some(part);
            self.samples = None;
        }
    }

    /// Records the outcome of one completed sync step and updates the current phase's pace samples.
    pub(super) fn record_step(&mut self, record: StepRecord) {
        self.sync_part(record.step_part);
        if record.after_part != record.step_part {
            self.sync_part(record.after_part);
            return;
        }
        let Some(unit) = record.unit else {
            self.samples = None;
            return;
        };
        let active_now = self.elapsed_at(record.now);
        match &mut self.samples {
            Some(samples) => {
                samples.total = unit.total;
                if unit.completed > samples.last_completed {
                    samples.last_completed = unit.completed;
                    samples.last_active = active_now;
                    samples.count = samples.count.saturating_add(1);
                }
            }
            None if unit.completed > record.before_completed => {
                self.samples = Some(ScopeSamples {
                    scope: unit.scope,
                    origin_active: record.start_active,
                    origin_completed: record.before_completed,
                    last_active: active_now,
                    last_completed: unit.completed,
                    total: unit.total,
                    count: 1,
                });
            }
            None => {}
        }
    }

    /// Rough remaining time for the current phase's stable scope once enough samples exist and the sync is
    /// running. Suppressed while queued or paused.
    pub(super) fn estimate(&self) -> Option<PhaseEstimate> {
        if !matches!(self.clock, ClockState::Running(_)) {
            return None;
        }
        let samples = self.samples?;
        if samples.count < MIN_ESTIMATE_SAMPLES {
            return None;
        }
        let work_done = samples
            .last_completed
            .saturating_sub(samples.origin_completed);
        let remaining = samples.total.saturating_sub(samples.last_completed);
        let elapsed_ms = samples
            .last_active
            .saturating_sub(samples.origin_active)
            .as_millis();
        if work_done == 0 || remaining == 0 || elapsed_ms == 0 {
            return None;
        }
        let remaining_ms = elapsed_ms.saturating_mul(u128::from(remaining)) / u128::from(work_done);
        Some(PhaseEstimate {
            scope: samples.scope,
            remaining_ms: u64::try_from(remaining_ms).unwrap_or(u64::MAX),
        })
    }
}

#[cfg(test)]
mod tests;
