use std::fs::{self, OpenOptions, TryLockError};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use serde_json::json;

use super::*;
use crate::github::testing::{RATE_LIMIT, Scripted, github, pr_content, pull_request_answer};
use crate::testing::{TempPath, temp_path};

/// A scratch path in its own temp folder, and that folder. The folder drops last, after every
/// store over it has closed.
fn scratch_path(name: &str) -> (PathBuf, TempPath) {
    let folder = temp_path(&format!("scratch-{name}"));
    fs::create_dir_all(&folder).unwrap();
    (folder.join("tsugiki.db"), folder)
}

/// `path` with `suffix` appended to its file name, as the store's own `-wal` and `.lock`
/// siblings are named.
fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut named = path.as_os_str().to_owned();
    named.push(suffix);
    PathBuf::from(named)
}

/// Whether the `.lock` file beside `path` is held right now.
fn locked(path: &Path) -> bool {
    let file = OpenOptions::new()
        .write(true)
        .open(sibling(path, ".lock"))
        .unwrap();
    matches!(file.try_lock(), Err(TryLockError::WouldBlock))
}

/// Asserts the database at `path` was closed synchronously: its lock is free at once, with
/// no patience window for a detached thread to retire in, and its `-wal` file is gone.
fn assert_freed(path: &Path, what: &str) {
    assert!(!locked(path), "{what} left its database locked");
    assert!(
        !sibling(path, "-wal").exists(),
        "{what} left its -wal behind"
    );
    assert!(
        !sibling(path, "-shm").exists(),
        "{what} left its -shm behind"
    );
}

#[test]
fn dropping_a_scratch_without_closing_it_frees_its_database() {
    let (path, _folder) = scratch_path("dropped");
    let scratch = Scratch::open(&path).unwrap();
    assert!(locked(&path), "the open scratch never took its lock");
    drop(scratch);
    assert_freed(&path, "a dropped scratch");
}

#[test]
fn closing_a_scratch_then_dropping_it_frees_its_database() {
    let (path, _folder) = scratch_path("closed");
    let scratch = Scratch::open(&path).unwrap();
    scratch.close();
    assert_freed(&path, "a closed scratch");
}

#[test]
fn a_panicking_write_still_frees_the_scratch_database() {
    // record()'s closure owns the scratch while the write runs, so a panic in the write
    // unwinds through record() itself; Drop is the only thing that can close the store on
    // that path (#1389). A refactor that kept the scratch past the unwind would fail here.
    let (path, _folder) = scratch_path("panicked");
    let (transport, _asked) = Scripted::new(vec![pull_request_answer(
        pr_content(&json!({})),
        RATE_LIMIT,
    )]);
    let caught = catch_unwind(AssertUnwindSafe(|| {
        #[expect(
            clippy::let_underscore_must_use,
            reason = "the write panics, so there is no result to check"
        )]
        let _ = record(
            &github(transport),
            &path,
            Recording {
                item: fixture_item().unwrap(),
                pick: Box::new(|_read| Ok(())),
                write: Box::new(|_scratch, _item, ()| panic!("the write blew up mid-flight")),
            },
        );
    }));
    assert!(caught.is_err(), "the write's panic reached the test");
    assert_freed(&path, "a panicking write");
}

#[test]
fn a_failed_reader_open_closes_the_store_beside_it() {
    // Hand the seam a reader pointed where no database is, beside a store opened at the
    // real path: the reader's failure must close the store on the spot (#1389).
    let (path, _folder) = scratch_path("readerfailed");
    let store = Store::open(&path).unwrap();
    let (to_open, reader) = crate::store::reader();
    let opened = Scratch::open_with(
        Path::new("definitely-not-a-database"),
        store,
        to_open,
        reader,
    );
    assert!(
        opened.is_err(),
        "the reader opened a path that is no database"
    );
    assert_freed(&path, "the store beside a failed reader open");
}
