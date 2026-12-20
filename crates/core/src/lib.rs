//! Tsugiki's core: everything the app knows and decides, with no UI (ADR 0007).

#![forbid(unsafe_code)]

pub mod activity;
pub mod build;
pub mod calls;
pub mod conventions;
pub(crate) mod deadline;
pub mod definitions;
pub mod diff;
pub mod disk;
pub mod error;
pub mod facts;
pub(crate) mod fetching;
pub mod filters;
pub mod folders;
pub mod github;
pub mod highlight;
pub mod keys;
pub mod latest;
pub mod launch;
pub mod links;
pub mod logfile;
pub mod login;
pub mod measurement;
pub mod mirror;
pub mod mirror_queue;
pub mod mirror_source;
pub mod misses;
pub mod patch_ids;
pub mod read_only;
pub mod releases;
pub mod repository;
pub mod repository_settings;
pub mod search;
pub mod session;
pub mod settings;
pub mod status;
pub mod store;
pub mod sync;
pub mod theme;
pub mod token;
pub mod version;
pub mod web;
pub mod work;
pub mod workbench;
#[cfg(any(test, feature = "testing"))]
pub mod write_check;

use serde::Serialize;
use specta::Type;

/// What Tsugiki says about itself: the first value that travels from the core to the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct About {
    pub name: String,
    pub version: String,
    pub build: build::Build,
    /// Where this build's source is on GitHub, for a link to it: a release's tag, such as `v0.3.1`, or
    /// `main` for a development build.
    pub source_ref: String,
}

pub fn about(version: &version::Version, build: build::Build) -> About {
    About {
        name: "Tsugiki".to_owned(),
        version: version.to_string(),
        source_ref: match build {
            build::Build::Release => concat!("v", env!("CARGO_PKG_VERSION")).to_owned(),
            build::Build::Development => "main".to_owned(),
        },
        build,
    }
}

/// What the core's tests share, and share with other crates' tests.
#[cfg(any(test, feature = "testing"))]
pub mod testing;

#[cfg(test)]
mod tests;
