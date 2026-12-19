use std::path::Path;

use super::super::testing::Chain as Repo;
use super::*;
use crate::testing::sha_of;

const BASE: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\n";
const OLD: &str = "one\ntwo\nthree\nfour\nFIVE\nsix\nseven\neight\nnine\nten\n";

#[expect(
    clippy::too_many_arguments,
    reason = "a test target names its path, side, line, range start and head"
)]
fn line(
    path: &str,
    side: Side,
    line: u32,
    start: Option<(Side, u32)>,
    head: &CommitSha,
) -> NewThreadTarget {
    NewThreadTarget::Line {
        path: path.to_owned(),
        side,
        line,
        start: start.map(|(side, line)| NewThreadStart { side, line }),
        head: head.clone(),
    }
}

fn parsed(path: &str, hunk: &str) -> Diff {
    let numstat = format!("1\t0\t{path}\0");
    let patch = format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n{hunk}\n");
    Diff::parse(&numstat, &patch).unwrap()
}

fn empty(base: &CommitSha) -> MirrorDiff {
    MirrorDiff {
        base: base.clone(),
        diff: Diff::parse("", "").unwrap(),
        news: Vec::new(),
    }
}

fn fabricated(base: &CommitSha, path: &str, hunk: &str) -> MirrorDiff {
    MirrorDiff {
        base: base.clone(),
        diff: parsed(path, hunk),
        news: Vec::new(),
    }
}

fn unchanged_head(name: &str) -> Repo {
    Repo::build(
        name,
        &[("a.txt", BASE), ("other.txt", "before\n")],
        &[("a.txt", OLD), ("other.txt", "before\n")],
        &[("a.txt", OLD), ("other.txt", "after\n")],
    )
}

#[test]
fn file_targets_and_targets_at_the_newer_head_map_as_themselves() {
    let head = sha_of('a');
    let newer = sha_of('b');
    let file = NewThreadTarget::File {
        path: "a.txt".to_owned(),
    };
    assert_eq!(
        remap_new_thread(Path::new("nowhere"), "main", &file, &newer),
        Remap::Mapped(file.clone())
    );

    let target = line("a.txt", Side::Right, 5, None, &head);
    assert_eq!(
        remap_new_thread(Path::new("nowhere"), "main", &target, &head),
        Remap::Mapped(target)
    );
}

#[test]
fn a_missing_head_branch_or_unreadable_diff_is_unavailable() {
    let repo = Repo::build(
        "unavailable",
        &[("a.txt", OLD), ("dir/keep.txt", "kept\n")],
        &[("a.txt", BASE), ("dir/keep.txt", "kept\n")],
        &[("a.txt", OLD), ("dir/keep.txt", "kept\n")],
    );
    let target = line("a.txt", Side::Right, 5, None, &repo.old);

    assert_eq!(
        remap_new_thread(&repo.mirror, "other", &target, &repo.new),
        Remap::Unavailable
    );
    let absent = line("a.txt", Side::Right, 5, None, &sha_of('f'));
    assert_eq!(
        remap_new_thread(&repo.mirror, "main", &absent, &repo.new),
        Remap::Unavailable
    );

    let unfamiliar = Repo::unfamiliar(
        "unfamiliar",
        &[("a.txt", BASE)],
        &[("a.txt", OLD)],
        &[("a.txt", OLD)],
    );
    let target = line("a.txt", Side::Right, 5, None, &unfamiliar.old);
    assert_eq!(
        remap_new_thread(&unfamiliar.mirror, "main", &target, &unfamiliar.new),
        Remap::Unavailable
    );
}

#[test]
fn paths_and_lines_outside_the_old_diff_are_changed() {
    let head = sha_of('a');
    let newer = sha_of('b');
    let empty = empty(&sha_of('0'));
    let no_file = map_target(
        Path::new("nowhere"),
        (&empty, &empty),
        (&head, &newer),
        ("missing.txt", Side::Right, 1, None),
    );
    assert_eq!(no_file.unwrap(), Remap::Changed);

    let old = fabricated(&sha_of('0'), "a.txt", "@@ -1,1 +1,1 @@\n one");
    let no_line = map_target(
        Path::new("nowhere"),
        (&old, &empty),
        (&head, &newer),
        ("a.txt", Side::Right, 9, None),
    );
    assert_eq!(no_line.unwrap(), Remap::Changed);

    let after = map_target(
        Path::new("nowhere"),
        (&old, &empty),
        (&head, &newer),
        (
            "a.txt",
            Side::Right,
            1,
            Some(NewThreadStart {
                side: Side::Right,
                line: 2,
            }),
        ),
    );
    assert_eq!(after.unwrap(), Remap::Changed);

    let missing_start = map_target(
        Path::new("nowhere"),
        (&old, &empty),
        (&head, &newer),
        (
            "a.txt",
            Side::Right,
            1,
            Some(NewThreadStart {
                side: Side::Right,
                line: 9,
            }),
        ),
    );
    assert_eq!(missing_start.unwrap(), Remap::Changed);
}

#[test]
fn a_range_crossing_a_hunk_is_changed() {
    let old = fabricated(
        &sha_of('0'),
        "a.txt",
        "@@ -1,1 +1,1 @@\n one\n@@ -20,1 +20,1 @@\n twenty",
    );
    let empty = empty(&sha_of('0'));
    let changed = map_target(
        Path::new("nowhere"),
        (&old, &empty),
        (&sha_of('a'), &sha_of('b')),
        (
            "a.txt",
            Side::Right,
            20,
            Some(NewThreadStart {
                side: Side::Right,
                line: 1,
            }),
        ),
    );
    assert_eq!(changed.unwrap(), Remap::Changed);
}

#[test]
fn select_covers_added_removed_and_note_rows() {
    let diff = parsed(
        "a.txt",
        "@@ -1,4 +1,4 @@\n one\n+added\n-removed\n\\ No newline at end of file\n two",
    );
    let file = &diff.files()[0];
    let rows = diff.rows_of(file);
    let first = row_of(&diff, rows.clone(), Side::Left, 1).unwrap();
    let last = row_of(&diff, rows, Side::Left, 3).unwrap();

    let selections = select(
        &diff,
        (
            Some((
                first,
                NewThreadStart {
                    side: Side::Left,
                    line: 1,
                },
            )),
            last,
        ),
        (Side::Left, 3),
    )
    .unwrap();

    assert_eq!(selections.len(), 4);
}

#[test]
fn a_renamed_file_maps_its_new_path() {
    let repo = Repo::build(
        "renamed",
        &[("a.txt", BASE)],
        &[("a.txt", OLD)],
        &[("b.txt", OLD)],
    );
    let target = line("a.txt", Side::Right, 7, None, &repo.old);

    let mapped = remap_new_thread(&repo.mirror, "main", &target, &repo.new);

    assert_eq!(
        mapped,
        Remap::Mapped(line("b.txt", Side::Right, 7, None, &repo.new))
    );
}

#[test]
fn a_deleted_file_is_changed() {
    let repo = Repo::build(
        "deleted",
        &[("a.txt", BASE)],
        &[("a.txt", OLD)],
        &[("other.txt", "kept\n")],
    );
    let target = line("a.txt", Side::Right, 3, None, &repo.old);

    assert_eq!(
        remap_new_thread(&repo.mirror, "main", &target, &repo.new),
        Remap::Changed
    );
}

#[test]
fn a_mapped_file_missing_from_the_new_diff_is_changed() {
    let repo = unchanged_head("missing-file");
    let old = repo.old_diff();
    let new = empty(&old.base);

    let changed = map_target(
        &repo.mirror,
        (&old, &new),
        (&repo.old, &repo.new),
        ("a.txt", Side::Right, 7, None),
    );

    assert_eq!(changed.unwrap(), Remap::Changed);
}

#[test]
fn a_mapped_line_missing_from_the_new_diff_is_changed() {
    let repo = unchanged_head("missing-line");
    let old = repo.old_diff();
    let new = fabricated(&old.base, "a.txt", "@@ -1,1 +1,1 @@\n one");

    let changed = map_target(
        &repo.mirror,
        (&old, &new),
        (&repo.old, &repo.new),
        ("a.txt", Side::Right, 7, None),
    );

    assert_eq!(changed.unwrap(), Remap::Changed);
}

#[test]
fn a_context_row_that_maps_to_two_rows_is_changed() {
    let repo = unchanged_head("two-rows");
    let old = repo.old_diff();
    let new = fabricated(
        &old.base,
        "a.txt",
        "@@ -6,1 +6,1 @@\n-old six\n+new six\n@@ -7,1 +7,1 @@\n-old seven\n+new seven",
    );
    let start = NewThreadStart {
        side: Side::Right,
        line: 6,
    };

    let changed = map_target(
        &repo.mirror,
        (&old, &new),
        (&repo.old, &repo.new),
        ("a.txt", Side::Right, 8, Some(start)),
    );

    assert_eq!(changed.unwrap(), Remap::Changed);
}

#[test]
fn a_mapping_that_runs_backwards_is_changed() {
    let repo = unchanged_head("backwards");
    let old = repo.old_diff();
    let new = fabricated(
        &old.base,
        "a.txt",
        "@@ -7,1 +7,1 @@\n-old seven\n+new seven\n@@ -6,1 +6,1 @@\n-old six\n+new six",
    );
    let start = NewThreadStart {
        side: Side::Right,
        line: 6,
    };

    let changed = map_target(
        &repo.mirror,
        (&old, &new),
        (&repo.old, &repo.new),
        ("a.txt", Side::Right, 7, Some(start)),
    );

    assert_eq!(changed.unwrap(), Remap::Changed);
}

#[test]
fn binary_files_and_closed_hunk_maps_refuse_lines() {
    let binary = FileMap::from_patch(
        Some("logo.png".to_owned()),
        "Binary files a/logo.png and b/logo.png differ",
    )
    .unwrap();
    assert_eq!(binary.map_line(1), None);

    let map = FileMap {
        new_path: Some("a.txt".to_owned()),
        hunks: vec![
            Hunk {
                old_start: 2,
                old_count: 0,
                new_count: 1,
            },
            Hunk {
                old_start: 5,
                old_count: 1,
                new_count: 2,
            },
        ],
        binary: false,
    };
    assert_eq!(map.map_line(1), Some(1));
    assert_eq!(map.map_line(3), Some(4));
    assert_eq!(map.map_line(5), None);
    assert_eq!(map.map_line(8), Some(10));
}

#[test]
fn reading_the_same_commit_needs_no_git() {
    let head = sha_of('a');
    let changes = TreeChanges::read(Path::new("nowhere"), &head, &head).unwrap();
    let map = FileMap::read(Path::new("nowhere"), (&head, &head), "a.txt", &changes).unwrap();
    assert_eq!(map.new_path.as_deref(), Some("a.txt"));
    assert_eq!(map.map_line(4), Some(4));

    let unchanged = TreeChanges {
        changed: BTreeMap::new(),
    };
    let other = sha_of('b');
    let map = FileMap::read(Path::new("nowhere"), (&head, &other), "a.txt", &unchanged).unwrap();
    assert_eq!(map.new_path.as_deref(), Some("a.txt"));

    let deleted = TreeChanges {
        changed: BTreeMap::from([("a.txt".to_owned(), Change::Deleted)]),
    };
    let map = FileMap::read(Path::new("nowhere"), (&head, &other), "a.txt", &deleted).unwrap();
    assert_eq!(map.new_path, None);
}
