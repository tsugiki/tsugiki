use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use super::*;
use crate::testing::{TempPath, temp_path};

/// A scratch path in its own temp folder, and that folder. The folder drops last, after every
/// store over it has closed.
fn scratch_path(name: &str) -> (PathBuf, TempPath) {
    let folder = temp_path(&format!("scratch-{name}"));
    fs::create_dir_all(&folder).unwrap();
    (folder.join("tsugiki.db"), folder)
}

/// Whether the database at `path` can be opened again, which needs its `.lock` file free and
/// its `-wal` gone — the proof the previous open was closed, not merely dropped.
fn reopenable(path: &Path) -> bool {
    let store = Store::open(path).unwrap();
    store.close();
    true
}

#[test]
fn dropping_a_scratch_without_closing_it_frees_its_database() {
    let (path, _folder) = scratch_path("dropped");
    drop(Scratch::open(&path).unwrap());
    assert!(
        reopenable(&path),
        "a dropped scratch left its database locked"
    );
}

#[test]
fn closing_a_scratch_twice_closes_it_once() {
    let (path, _folder) = scratch_path("closed");
    let scratch = Scratch::open(&path).unwrap();
    scratch.close();
    assert!(
        reopenable(&path),
        "a closed scratch left its database locked"
    );
}

#[test]
fn a_panicking_write_still_frees_the_scratch_database() {
    // record()'s closure owns the scratch while the write runs; a panic there unwinds
    // through it, so Drop is the only thing that can close the store on that path (#1389).
    let (path, _folder) = scratch_path("panicked");
    let caught = catch_unwind(AssertUnwindSafe(|| {
        let mut scratch = Scratch::open(&path).unwrap();
        let _env = scratch.env(&crate::github::testing::github(
            crate::github::testing::Scripted::new(vec![]).0,
        ));
        panic!("the write blew up mid-flight");
    }));
    assert!(caught.is_err(), "the write's panic reached the test");
    assert!(
        reopenable(&path),
        "a panicking write left the scratch database locked"
    );
}

#[test]
fn a_failed_reader_open_closes_the_store_beside_it() {
    // The reader opens the file read-only; point it at a path that cannot be a database
    // while the store beside it opened fine, and the store must not be left holding the lock.
    let (path, _folder) = scratch_path("readerfailed");
    let store = Store::open(&path).unwrap();
    let (to_open, _reader) = crate::store::reader();
    let opened = to_open.open(Path::new("definitely-not-a-database"));
    assert!(
        opened.is_err(),
        "the reader opened a path that is no database"
    );
    drop(store);
    assert!(
        reopenable(&path),
        "the store beside a failed reader open stayed locked"
    );
}
