//! The timing summary a slow Repository refresh writes to the log (#1281).

use std::collections::BTreeMap;
use std::time::Duration;

use crate::repository::RepositoryName;

/// A refresh that finishes with less active time than this writes no summary.
pub(super) const SLOW_REFRESH: Duration = Duration::from_secs(30);

/// The phases a refresh's summary names, listed in the order the summary shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum RefreshPhase {
    /// The list check and polling, grouped together.
    Poll,
    FetchChanged,
    /// Mergeability and CI probes.
    Probes,
    /// Filter searches.
    Filters,
    Fetch,
    Origins,
    Issues,
    Trees,
    NamedIssues,
    /// Missing linked Issues.
    LackingIssues,
    /// PR Conversation read-ahead.
    ReadAhead,
}

impl RefreshPhase {
    pub(super) const ALL: [Self; 11] = [
        Self::Poll,
        Self::FetchChanged,
        Self::Probes,
        Self::Filters,
        Self::Fetch,
        Self::Origins,
        Self::Issues,
        Self::Trees,
        Self::NamedIssues,
        Self::LackingIssues,
        Self::ReadAhead,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Poll => "poll",
            Self::FetchChanged => "changed",
            Self::Probes => "probes",
            Self::Filters => "filters",
            Self::Fetch => "fetch",
            Self::Origins => "origins",
            Self::Issues => "issues",
            Self::Trees => "trees",
            Self::NamedIssues => "named_issues",
            Self::LackingIssues => "lacking_issues",
            Self::ReadAhead => "read_ahead",
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
struct PhaseTiming {
    elapsed: Duration,
    requests: u64,
}

/// The active time and GitHub requests each phase of a refresh used, and how many Filters it selected for an
/// upgrade rebuild.
#[derive(Debug, Default)]
pub(super) struct RefreshTiming {
    rebuild_filters: u32,
    phases: BTreeMap<RefreshPhase, PhaseTiming>,
}

impl RefreshTiming {
    /// Records how many Filters the refresh selected for an upgrade rebuild.
    pub(super) fn set_rebuild_filters(&mut self, count: u32) {
        self.rebuild_filters = count;
    }

    /// Adds one step's work in `phase` to the summary's totals.
    pub(super) fn record(&mut self, phase: RefreshPhase, elapsed: Duration, requests: u64) {
        let timing = self.phases.entry(phase).or_default();
        timing.elapsed = timing.elapsed.saturating_add(elapsed);
        timing.requests = timing.requests.saturating_add(requests);
    }

    /// The INFO line for a refresh that took `active`, or nothing when it ran under [`SLOW_REFRESH`].
    pub(super) fn slow_summary(
        &self,
        repository: &RepositoryName,
        active: Duration,
    ) -> Option<String> {
        if active < SLOW_REFRESH {
            return None;
        }
        let mut line = format!(
            "refresh {repository} active={:.1}s rebuild_filters={}",
            active.as_secs_f64(),
            self.rebuild_filters,
        );
        for phase in RefreshPhase::ALL {
            if let Some(timing) = self.phases.get(&phase) {
                use std::fmt::Write as _;
                #[expect(
                    clippy::let_underscore_must_use,
                    reason = "writing to a String cannot fail"
                )]
                let _ = write!(
                    line,
                    " {}={:.1}s/{}req",
                    phase.name(),
                    timing.elapsed.as_secs_f64(),
                    timing.requests,
                );
            }
        }
        Some(line)
    }
}

#[cfg(test)]
mod tests;
