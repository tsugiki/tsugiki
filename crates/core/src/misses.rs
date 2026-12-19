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
    /// Browser navigation, from its start to the HTML response.
    pub webview_navigation: Option<StartupPhase>,
    /// From the end of the window and webview setup to the initial `home` request.
    pub window_shown_to_home_request: Option<StartupPhase>,
    /// The initial `home` request, from request to response.
    pub home_request: Option<StartupPhase>,
    /// From the initial `home` reply to starting Workbench listener registration.
    pub home_reply_to_listeners: Option<StartupPhase>,
    /// Registering the three Workbench listeners.
    pub workbench_listener_registration: Option<StartupPhase>,
    /// From registering the Workbench listeners to the first Workbench request.
    pub workbench_listeners_to_first_request: Option<StartupPhase>,
    /// The first Workbench request's start offset, when it differs from the shown query's.
    #[specta(type = Option<specta_typescript::Number>)]
    pub first_request_ms: Option<f64>,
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
    /// From the click on a PR to the window showing what the database held of it.
    PullRequestFromDatabase { number: u32, ms: f64 },
    /// From the click on a PR to its text arriving from GitHub.
    PullRequestFromGithub { number: u32, ms: f64 },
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
    PullRequestFromDatabase,
    PullRequestFromGithub,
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
                format!("Slow opening of Issue #{number} from the database: {ms:.1} ms")
            }
            Self::IssueFromGithub { number, ms } => {
                format!("Slow opening of Issue #{number} from GitHub: {ms:.0} ms")
            }
            Self::PullRequestFromDatabase { number, ms } => {
                format!("Slow opening of PR #{number} from the database: {ms:.1} ms")
            }
            Self::PullRequestFromGithub { number, ms } => {
                format!("Slow opening of PR #{number} from GitHub: {ms:.0} ms")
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
                    MissKind::IssueFromDatabase => "slow Issue openings from the database",
                    MissKind::IssueFromGithub => "slow Issue openings from GitHub",
                    MissKind::PullRequestFromDatabase => "slow PR openings from the database",
                    MissKind::PullRequestFromGithub => "slow PR openings from GitHub",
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
    /// The phases by start time, each with its start offset and duration.
    fn line(&self) -> String {
        let mut parts: Vec<(f64, String)> = Vec::new();
        for (name, phase) in [
            ("webview navigation", self.webview_navigation),
            ("window and webview setup", Some(self.window)),
            ("core and database readiness", Some(self.core_database)),
            (
                "window shown to home request",
                self.window_shown_to_home_request,
            ),
            ("home request", self.home_request),
            (
                "home reply to Workbench listeners",
                self.home_reply_to_listeners,
            ),
            (
                "Workbench listener registration",
                self.workbench_listener_registration,
            ),
            (
                "Workbench listeners to first request",
                self.workbench_listeners_to_first_request,
            ),
        ] {
            if let Some(phase) = phase {
                parts.push((
                    phase.start_ms,
                    format!(
                        "{name} started at {:.1} ms and took {:.1} ms",
                        phase.start_ms, phase.duration_ms
                    ),
                ));
            }
        }
        if let Some(ms) = self.first_request_ms {
            parts.push((ms, format!("first Workbench request at {ms:.1} ms")));
        }
        parts.push((
            self.first_query.start_ms,
            format!(
                "first Workbench query started at {:.1} ms and took {:.1} ms",
                self.first_query.start_ms, self.first_query.duration_ms
            ),
        ));
        parts.push((
            self.render.start_ms,
            format!(
                "rows to a usable Workbench started at {:.1} ms and took {:.1} ms",
                self.render.start_ms, self.render.duration_ms
            ),
        ));
        parts.sort_by(|a, b| a.0.total_cmp(&b.0));
        parts
            .into_iter()
            .map(|(_, part)| part)
            .collect::<Vec<_>>()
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
