//! Maps a new review thread's line target from the head its diff showed to a newer head (#401). It reads
//! the commits' diffs from the Mirror, maps each unchanged selected line with the side it counts on, and
//! confirms the mapped lines remain commentable on the newer PR diff.

use std::collections::BTreeMap;
use std::path::Path;

use super::{Diff, DiffFile, DiffRow, Held, MirrorDiff, Start, held, read, row_of};
use crate::facts::CommitSha;
use crate::facts::pull_request_content::{NewThreadStart, NewThreadTarget, Side};

/// The result of mapping a new thread's target to a newer head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Remap {
    /// The target at the newer head.
    Mapped(NewThreadTarget),
    /// A selected line changed, was removed, is no longer commentable, or the mapping is ambiguous.
    Changed,
    /// The Mirror lacks a commit or branch, or git couldn't read the mapping.
    Unavailable,
}

/// Maps `target`, whose lines count in the head it names, to `newer_head` in the PR diff for
/// `target_branch`. A whole-file target maps as itself.
pub(crate) fn remap_new_thread(
    mirror: &Path,
    target_branch: &str,
    target: &NewThreadTarget,
    newer_head: &CommitSha,
) -> Remap {
    let NewThreadTarget::Line {
        path,
        side,
        line,
        start,
        head,
    } = target
    else {
        return Remap::Mapped(target.clone());
    };
    if head == newer_head {
        return Remap::Mapped(target.clone());
    }
    if !matches!(held(mirror, target_branch, head), Held::Both)
        || !matches!(held(mirror, target_branch, newer_head), Held::Both)
    {
        return Remap::Unavailable;
    }
    mapped_target(
        mirror,
        (target_branch, head),
        (target_branch, newer_head),
        (path, *side, *line, *start),
    )
    .unwrap_or(Remap::Unavailable)
}

/// Reads both PR diffs and maps `target` from the first head to the second.
fn mapped_target(
    mirror: &Path,
    (target_branch, displayed_head): (&str, &CommitSha),
    (newer_branch, newer_head): (&str, &CommitSha),
    target: (&str, Side, u32, Option<NewThreadStart>),
) -> Option<Remap> {
    let old = read(mirror, target_branch, &Start::TargetBranch, displayed_head).ok()?;
    let new = read(mirror, newer_branch, &Start::TargetBranch, newer_head).ok()?;
    map_target(mirror, (&old, &new), (displayed_head, newer_head), target).ok()
}

/// A selected line or lines of one old diff row: the endpoint the user named, or the interior of a range.
struct Selection {
    coords: Vec<(Side, u32)>,
    tag: Tag,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tag {
    None,
    Start,
    End,
}

/// Maps a line target from the head `heads.0` to `heads.1`, given both PR diffs.
#[expect(
    clippy::too_many_lines,
    reason = "finding the target in the old diff, mapping its lines through both maps, and finding them in the new diff are one ordered mapping"
)]
fn map_target(
    mirror: &Path,
    (old, new): (&MirrorDiff, &MirrorDiff),
    (displayed_head, newer_head): (&CommitSha, &CommitSha),
    (path, side, line, start): (&str, Side, u32, Option<NewThreadStart>),
) -> Result<Remap, ()> {
    let old_matches: Vec<&DiffFile> = (old.diff.files().iter())
        .filter(|file| file.path == path || file.old_path.as_deref() == Some(path))
        .collect();
    let [old_file] = old_matches.as_slice() else {
        return Ok(Remap::Changed);
    };
    let old_rows = old.diff.rows_of(old_file);
    let Some(end_row) = row_of(&old.diff, old_rows.clone(), side, line) else {
        return Ok(Remap::Changed);
    };
    let start_row = match start {
        Some(start) => match row_of(&old.diff, old_rows.clone(), start.side, start.line) {
            Some(row) if row <= end_row => Some((row, start)),
            Some(_) | None => return Ok(Remap::Changed),
        },
        None => None,
    };
    let selections = match select(&old.diff, (start_row, end_row), (side, line)) {
        Some(selections) => selections,
        None => return Ok(Remap::Changed),
    };
    let head_changes = TreeChanges::read(mirror, displayed_head, newer_head)?;
    let base_changes = TreeChanges::read(mirror, &old.base, &new.base)?;
    let base_source = old_file.old_path.as_deref().unwrap_or(&old_file.path);
    let base_map = FileMap::read(mirror, (&old.base, &new.base), base_source, &base_changes)?;
    let head = (displayed_head, newer_head);
    let head_map = FileMap::read(mirror, head, &old_file.path, &head_changes)?;
    let Some(new_path) = head_map.new_path.clone() else {
        return Ok(Remap::Changed);
    };
    let new_matches: Vec<&DiffFile> = (new.diff.files().iter())
        .filter(|file| file.path == new_path)
        .collect();
    let [new_file] = new_matches.as_slice() else {
        return Ok(Remap::Changed);
    };
    let new_rows = new.diff.rows_of(new_file);
    let mut last_row = None;
    let mut mapped_start = None;
    let mut mapped_end = None;
    for selection in selections {
        let mut row_for_selection = None;
        for (coord_side, coord_line) in selection.coords {
            let map = match coord_side {
                Side::Left => &base_map,
                Side::Right => &head_map,
            };
            let Some(mapped_line) = map.map_line(coord_line) else {
                return Ok(Remap::Changed);
            };
            let Some(row) = row_of(&new.diff, new_rows.clone(), coord_side, mapped_line) else {
                return Ok(Remap::Changed);
            };
            if let Some(last) = last_row
                && row < last
            {
                return Ok(Remap::Changed);
            }
            if let Some(other) = row_for_selection
                && other != row
            {
                return Ok(Remap::Changed);
            }
            row_for_selection = Some(row);
            last_row = Some(row);
            match selection.tag {
                Tag::Start => mapped_start = Some(mapped_line),
                Tag::End => mapped_end = Some(mapped_line),
                Tag::None => {}
            }
        }
    }
    let line = mapped_end.ok_or(())?;
    let start = match start {
        Some(start) => Some(NewThreadStart {
            side: start.side,
            line: mapped_start.ok_or(())?,
        }),
        None => None,
    };
    Ok(Remap::Mapped(NewThreadTarget::Line {
        path: new_path,
        side,
        line,
        start,
        head: newer_head.clone(),
    }))
}

/// The selected lines of the old diff, in row order: the endpoints and every line between them.
fn select(
    diff: &Diff,
    (start, end_row): (Option<(u32, NewThreadStart)>, u32),
    (side, line): (Side, u32),
) -> Option<Vec<Selection>> {
    let Some((first, start)) = start else {
        return Some(vec![Selection {
            coords: vec![(side, line)],
            tag: Tag::End,
        }]);
    };
    let mut selections = vec![Selection {
        coords: vec![(start.side, start.line)],
        tag: Tag::Start,
    }];
    for row in first.saturating_add(1)..end_row {
        match diff.rows(row..row.saturating_add(1)).first()? {
            DiffRow::Hunk { .. } => return None,
            DiffRow::Context { old, new, .. } => selections.push(Selection {
                coords: vec![(Side::Left, *old), (Side::Right, *new)],
                tag: Tag::None,
            }),
            DiffRow::Added { new, .. } => selections.push(Selection {
                coords: vec![(Side::Right, *new)],
                tag: Tag::None,
            }),
            DiffRow::Removed { old, .. } => selections.push(Selection {
                coords: vec![(Side::Left, *old)],
                tag: Tag::None,
            }),
            DiffRow::File { .. } | DiffRow::Note { .. } => {}
        }
    }
    selections.push(Selection {
        coords: vec![(side, line)],
        tag: Tag::End,
    });
    Some(selections)
}

/// How each old path of one commit-to-commit diff changed.
struct TreeChanges {
    changed: BTreeMap<String, Change>,
}

enum Change {
    Deleted,
    Modified,
    Moved { new_path: String },
}

impl TreeChanges {
    fn read(mirror: &Path, old: &CommitSha, new: &CommitSha) -> Result<Self, ()> {
        if old == new {
            return Ok(Self {
                changed: BTreeMap::new(),
            });
        }
        let listing = super::git(
            mirror,
            &[
                "diff",
                "--name-status",
                "-z",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--no-relative",
                "--find-renames",
                old.as_str(),
                new.as_str(),
            ],
        )
        .map_err(|_error| ())?;
        let mut fields = listing.split('\0');
        let mut changed = BTreeMap::new();
        while let Some(status) = fields.next() {
            if status.is_empty() {
                continue;
            }
            let old_path = fields.next().ok_or(())?.to_owned();
            let kind = status.chars().next().ok_or(())?;
            let change = match kind {
                'R' | 'C' => Change::Moved {
                    new_path: fields.next().ok_or(())?.to_owned(),
                },
                'D' => Change::Deleted,
                _ => Change::Modified,
            };
            let _previous = changed.insert(old_path, change);
        }
        Ok(Self { changed })
    }
}

/// How each old line of one file maps through one commit-to-commit diff.
struct FileMap {
    new_path: Option<String>,
    hunks: Vec<Hunk>,
    binary: bool,
}

struct Hunk {
    old_start: u32,
    old_count: u32,
    new_count: u32,
}

impl FileMap {
    fn read(
        mirror: &Path,
        (old, new): (&CommitSha, &CommitSha),
        path: &str,
        changes: &TreeChanges,
    ) -> Result<Self, ()> {
        if old == new {
            return Ok(Self {
                new_path: Some(path.to_owned()),
                hunks: Vec::new(),
                binary: false,
            });
        }
        match changes.changed.get(path) {
            None => Ok(Self {
                new_path: Some(path.to_owned()),
                hunks: Vec::new(),
                binary: false,
            }),
            Some(Change::Deleted) => Ok(Self {
                new_path: None,
                hunks: Vec::new(),
                binary: false,
            }),
            Some(Change::Modified) => {
                let patch = pair_patch(mirror, (old, new), (path, path))?;
                Self::from_patch(Some(path.to_owned()), &patch)
            }
            Some(Change::Moved { new_path }) => {
                let patch = pair_patch(mirror, (old, new), (path, new_path))?;
                Self::from_patch(Some(new_path.clone()), &patch)
            }
        }
    }

    fn from_patch(new_path: Option<String>, patch: &str) -> Result<Self, ()> {
        let mut hunks = Vec::new();
        let mut binary = false;
        for line in patch.lines() {
            if line.starts_with("Binary files ") || line == "GIT binary patch" {
                binary = true;
            } else if line.starts_with("@@ ")
                && let Some(hunk) = parse_hunk(line)
            {
                hunks.push(hunk);
            }
        }
        Ok(Self {
            new_path,
            hunks,
            binary,
        })
    }

    fn map_line(&self, line: u32) -> Option<u32> {
        if self.binary {
            return None;
        }
        let mut offset = 0_i64;
        let mut next_old = 1_u32;
        for hunk in &self.hunks {
            if hunk.old_count == 0 {
                let end = hunk.old_start.saturating_add(1);
                if (next_old..end).contains(&line) {
                    return offset_line(line, offset);
                }
                next_old = next_old.max(end);
            } else {
                if (next_old..hunk.old_start).contains(&line) {
                    return offset_line(line, offset);
                }
                let end = hunk.old_start.saturating_add(hunk.old_count);
                if (hunk.old_start..end).contains(&line) {
                    return None;
                }
                next_old = next_old.max(end);
            }
            offset += i64::from(hunk.new_count) - i64::from(hunk.old_count);
        }
        offset_line(line, offset)
    }
}

fn offset_line(line: u32, offset: i64) -> Option<u32> {
    u32::try_from(i64::from(line) + offset)
        .ok()
        .filter(|line| *line > 0)
}

fn pair_patch(
    mirror: &Path,
    (old, new): (&CommitSha, &CommitSha),
    (old_path, new_path): (&str, &str),
) -> Result<String, ()> {
    let mut args = vec![
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--no-relative",
        "--find-renames",
        "--submodule=short",
        "--unified=0",
        old.as_str(),
        new.as_str(),
        "--",
        old_path,
    ];
    if new_path != old_path {
        args.push(new_path);
    }
    super::git(mirror, &args).map_err(|_error| ())
}

fn parse_hunk(header: &str) -> Option<Hunk> {
    let rest = header.strip_prefix("@@ ")?;
    let (ranges, _) = rest.split_once(" @@")?;
    let mut sides = ranges.split(' ');
    let old = sides.next()?.strip_prefix('-')?;
    let new = sides.next()?.strip_prefix('+')?;
    let (old_start, old_count) = parse_range(old)?;
    let (_, new_count) = parse_range(new)?;
    Some(Hunk {
        old_start,
        old_count,
        new_count,
    })
}

fn parse_range(text: &str) -> Option<(u32, u32)> {
    let (start, count) = text.split_once(',').unwrap_or((text, "1"));
    Some((start.parse().ok()?, count.parse().ok()?))
}

#[cfg(test)]
mod tests;
