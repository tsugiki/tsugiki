//! The budgets of ADR 0017 that the window misses in daily use, which it logs through 0.x whether or not the
//! performance HUD shows. The log then says where Tsugiki is slow without anyone starting a recording.

use serde::{Deserialize, Serialize};
use specta::Type;

/// One phase of a launch's start-up: when it began and how long it took, in milliseconds from Tsugiki's code
/// starting to run.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Type)]
pub struct StartupPhase {
    #[specta(type = specta_typescript::Number)]
    pub start_ms: f64,
    #[specta(type = specta_typescript::Number)]
    pub duration_ms: f64,
}

/// Each part of a launch that reached a usable Workbench, on Tsugiki's monotonic timeline. Phases can
/// overlap, as the database opens while a Workbench query waits for it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Type)]
pub struct StartupBreakdown {
    /// Window and webview setup, through the call that shows the window.
    pub window: StartupPhase,
    /// Core and database readiness, including settings load and any SQLite migration.
    pub core_database: StartupPhase,
    /// The wait for the first Workbench query, from request to response in the webview.
    pub first_query: StartupPhase,
    /// From receiving the query's rows to the usable Workbench marker.
    pub render: StartupPhase,
}

/// The native side's part of a launch's start-up timeline, with the time running when the window asked.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Type)]
pub struct StartupTimeline {
    /// Milliseconds since Tsugiki's code started running.
    #[specta(type = specta_typescript::Number)]
    pub running_ms: f64,
    /// Window and webview setup, through the call that shows the window.
    pub window: StartupPhase,
    /// Core and database readiness, including settings load and any SQLite migration.
    pub core_database: StartupPhase,
}

/// One budget the window missed, or the start-up time, which it logs each launch. Each time is in
/// milliseconds.
#[derive(Debug, Clone, PartialEq, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Miss {
    /// From Tsugiki's code starting to run to a usable Workbench, slow or not.
    Startup {
        ms: f64,
        #[serde(default)]
        breakdown: Option<StartupBreakdown>,
    },
    /// The window's wait for a view query.
    ViewQuery { ms: f64 },
    /// From the click on an Issue to the window showing what the database held of it.
    IssueFromDatabase { number: u32, ms: f64 },
    /// From the click on an Issue to its text arriving from GitHub.
    IssueFromGithub { number: u32, ms: f64 },
    /// From a scroll in a PR's diff to the rows it hadn't held on screen (#180).
    Jump { ms: f64 },
    /// From a key or click to the next paint.
    Input { input: Input, ms: f64 },
    /// A frame the browser reports as long, with the scripts that ran in it, longest first.
    LongFrame { ms: f64, scripts: Vec<Script> },
    /// The window logged `limit` misses of one kind within a minute, and logs no more of them until it ends.
    Capped { of: MissKind, limit: u32 },
}

/// A key or a click. The key itself isn't named, so the log holds nothing the user typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Input {
    Key,
    Click,
}

/// A kind of miss that can repeat. A launch has one start-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum MissKind {
    ViewQuery,
    IssueFromDatabase,
    IssueFromGithub,
    Jump,
    Input,
    LongFrame,
}

/// A script that ran in a long frame, as the browser names it.
#[derive(Debug, Clone, PartialEq, Deserialize, Type)]
pub struct Script {
    /// The script's caller, such as `HTMLButtonElement.onclick` or `FrameRequestCallback`.
    pub invoker: String,
    /// Nothing, when the browser doesn't know it.
    pub function: Option<String>,
    /// The script's file, without the window's origin, or nothing when the browser doesn't know it.
    pub source: Option<String>,
    pub ms: f64,
}

impl Miss {
    /// The line the window's miss writes to `tsugiki.log`.
    pub fn line(&self) -> String {
        match self {
            Self::Startup { ms, breakdown } => {
                let total = format!("Start-up to a usable Workbench took {ms:.0} ms");
                match breakdown {
                    Some(breakdown) => format!("{total}: {}", breakdown.line()),
                    None => total,
                }
            }
            Self::ViewQuery { ms } => format!("Slow view query: {ms:.1} ms"),
            Self::IssueFromDatabase { number, ms } => {
                format!("Slow opening of #{number} from the database: {ms:.1} ms")
            }
            Self::IssueFromGithub { number, ms } => {
                format!("Slow opening of #{number} from GitHub: {ms:.0} ms")
            }
            Self::Jump { ms } => format!("Slow jump in a diff: {ms:.1} ms to its rows"),
            Self::Input { input, ms } => {
                let input = match input {
                    Input::Key => "key",
                    Input::Click => "click",
                };
                format!("Slow {input}: {ms:.1} ms to the next paint")
            }
            Self::LongFrame { ms, scripts } => {
                let scripts = if scripts.is_empty() {
                    "no script known".to_owned()
                } else {
                    scripts
                        .iter()
                        .map(Script::words)
                        .collect::<Vec<_>>()
                        .join("; ")
                };
                format!("Long frame: {ms:.1} ms, {scripts}")
            }
            Self::Capped { of, limit } => {
                let misses = match of {
                    MissKind::ViewQuery => "slow view queries",
                    MissKind::IssueFromDatabase => "slow openings from the database",
                    MissKind::IssueFromGithub => "slow openings from GitHub",
                    MissKind::Jump => "slow jumps in a diff",
                    MissKind::Input => "slow keys and clicks",
                    MissKind::LongFrame => "long frames",
                };
                format!("{limit} {misses} in a minute, so no more are logged until it ends")
            }
        }
    }
}

impl StartupBreakdown {
    /// The phases one after another, each with its start offset and duration.
    fn line(&self) -> String {
        [
            ("window and webview setup", self.window),
            ("core and database readiness", self.core_database),
            ("first Workbench query", self.first_query),
            ("rows to a usable Workbench", self.render),
        ]
        .map(|(name, phase)| {
            format!(
                "{name} started at {:.1} ms and took {:.1} ms",
                phase.start_ms, phase.duration_ms
            )
        })
        .join("; ")
    }
}

impl Script {
    fn words(&self) -> String {
        let function = self
            .function
            .as_ref()
            .map_or_else(String::new, |function| format!(" in {function}"));
        let source = self
            .source
            .as_ref()
            .map_or_else(String::new, |source| format!(" at {source}"));
        format!("{:.1} ms from {}{function}{source}", self.ms, self.invoker)
    }
}

#[cfg(test)]
mod tests;
