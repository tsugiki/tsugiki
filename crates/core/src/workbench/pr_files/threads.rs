//! Where Files shows each review thread: under its line (#184), at the top of its file when it is on the
//! whole file or Outdated, in the gap around a line no hunk shows, or after the last file when the diff no
//! longer holds its file (#185). The threads come in the order Files shows them, which `F8` follows.

use serde::Serialize;
use specta::Type;

use crate::diff::{Diff, DiffFile, FileNotes, row_of};
use crate::facts::pull_request_content::{
    Anchor, CodeRow, DiffHunk, DraftLineCheck, NewThreadStart, Resolution, Side, Subject,
    Submission, ThreadAction, ThreadComment, ThreadId, ThreadLine,
};
use crate::highlight::{Language, Parsed, Span};

/// A review thread, and where Files shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct DiffThread {
    pub id: ThreadId,
    pub at: Placement,
    /// Resolved also when GitHub hides each of its comments, which leaves nothing in it to answer.
    pub resolution: Resolution,
    /// The action the viewer may take on this thread, if any. A thread whose comments are all hidden still
    /// shows as resolved here, while its action is GitHub's.
    pub action: Option<ThreadAction>,
    /// Its first 100 comments, oldest first, with the user's drafts among them.
    pub comments: Vec<ThreadComment>,
    /// The count of later comments that only GitHub holds.
    pub later_comments: u32,
    /// The result of checking a draft's line after the PR head moved while GitHub placed it (#401).
    pub line_check: Option<DraftLineCheck>,
    /// The range it covers, when it covers more than one line (#407).
    pub range: Option<ThreadRange>,
    /// Original path and coordinates for restoring a deleted thread, including one outside the visible diff.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft_subject: Option<(String, Subject)>,
}

/// A review thread's range: its first and last line, each with its side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub struct ThreadRange {
    pub start: NewThreadStart,
    pub end: NewThreadStart,
}

/// Where Files shows a thread. A file is named by its place among the diff's files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Placement {
    /// Under the diff's row `row`, which shows its line, on `side`: `LEFT` or `RIGHT`, whose column of the
    /// side-by-side view holds the thread.
    Row { row: u32, side: Side },
    /// At the top of file `file`, as it is on the whole file, above the file's Outdated threads.
    File { file: u32 },
    /// At the top of file `file`, as the code under it has changed since, with the code it was written
    /// against.
    Outdated { file: u32, code: Option<ThreadCode> },
    /// Under line `head_line` of file `file` at the head, which no hunk shows, so the gap or the end of the
    /// file around it opens to show it. `line` is the line as the thread's side counts it, and `side` which
    /// column of the side-by-side view holds the thread.
    Outside {
        file: u32,
        line: u32,
        head_line: u32,
        side: Side,
    },
    /// After the last file, on file `path`, which the diff no longer holds, with the code it was written
    /// against.
    Gone {
        path: String,
        code: Option<ThreadCode>,
    },
}

/// The code a thread was written against, from the hunk GitHub stored with it: its rows, the last of them
/// the thread's line, and the spans that highlight each row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct ThreadCode {
    pub rows: Vec<CodeRow>,
    pub spans: Vec<Vec<Span>>,
}

/// Where a thread comes among the others: the diff's row it follows, its rank among the threads after that
/// row, its line at the head, and for a thread on a file the diff no longer holds, that file's name.
type Order = (u32, u8, u32, String);

/// `threads` in the order Files shows them. In each file come the threads on the file, then the Outdated
/// ones, then those on its lines; after the last file, the threads on files the diff no longer holds, by
/// file.
pub(super) fn place<'a>(
    diff: &Diff,
    threads: impl Iterator<Item = &'a ThreadLine>,
) -> Vec<DiffThread> {
    let mut placed: Vec<(Order, DiffThread)> = threads
        .map(|thread| {
            let all_hidden = thread
                .comments
                .iter()
                .all(|comment| comment.comment.hidden.is_some());
            let (order, at) = placement(diff, thread);
            let shown = DiffThread {
                id: thread.id.clone(),
                at,
                resolution: if all_hidden {
                    Resolution::Resolved
                } else {
                    thread.resolution
                },
                action: thread.action,
                comments: thread.comments.clone(),
                later_comments: thread.later_comments(),
                line_check: thread.line_check,
                range: range_of(thread.subject),
                draft_subject: thread
                    .comments
                    .first()
                    .filter(|one| one.submission == Submission::Pending)
                    .map(|_| (thread.path.clone(), thread.subject)),
            };
            (order, shown)
        })
        .collect();
    placed.sort_by(|(one, _), (other, _)| one.cmp(other));
    placed.into_iter().map(|(_, thread)| thread).collect()
}

/// The range `subject` covers, when it names both lines of one.
fn range_of(subject: Subject) -> Option<ThreadRange> {
    let Subject::Line {
        side,
        line,
        original,
        start: Some(start),
    } = subject
    else {
        return None;
    };
    let line = line.or(original)?;
    Some(ThreadRange {
        start,
        end: NewThreadStart { side, line },
    })
}

/// What each of `files` holds of `threads`, which `place` placed among them, by the file's place: the
/// threads others can read, and the drafts of the user's Pending review. A thread on a file the diff no
/// longer holds counts on none.
pub(super) fn notes(files: &[DiffFile], threads: &[DiffThread]) -> Vec<FileNotes> {
    let mut notes = vec![FileNotes::default(); files.len()];
    for thread in threads {
        let file = match &thread.at {
            Placement::Row { row, .. } => files.iter().rposition(|file| file.row <= *row),
            Placement::File { file }
            | Placement::Outdated { file, .. }
            | Placement::Outside { file, .. } => usize::try_from(*file).ok(),
            Placement::Gone { .. } => None,
        };
        let Some(held) = file.and_then(|file| notes.get_mut(file)) else {
            continue;
        };
        let pending = |comment: &&ThreadComment| comment.submission == Submission::Pending;
        let drafts = thread.comments.iter().filter(pending).count();
        held.drafts = held
            .drafts
            .saturating_add(u32::try_from(drafts).unwrap_or(u32::MAX));
        if drafts < thread.comments.len() {
            held.threads = held.threads.saturating_add(1);
        }
    }
    notes
}

/// Where Files shows `thread`, and where that comes among the others. A thread names its file as it is at
/// the head, or else as it was before a rename: a PR can rename a file and add another by its old name.
fn placement(diff: &Diff, thread: &ThreadLine) -> (Order, Placement) {
    let files = diff.files();
    let named =
        |matches: &dyn Fn(&DiffFile) -> bool| (0_u32..).zip(files).find(|(_, file)| matches(file));
    let found = named(&|file| file.path == thread.path)
        .or_else(|| named(&|file| file.old_path.as_deref() == Some(thread.path.as_str())));
    let code = || thread.hunk.as_ref().map(|hunk| code_of(hunk, &thread.path));
    let Some((index, file)) = found else {
        let order = (u32::MAX, 0, 0, thread.path.clone());
        let path = thread.path.clone();
        return (order, Placement::Gone { path, code: code() });
    };
    let rows = diff.rows_of(file);
    let outdated = || {
        let at = Placement::Outdated {
            file: index,
            code: code(),
        };
        ((file.row, 1, 0, String::new()), at)
    };
    let (side, line) = match thread.subject {
        Subject::File => {
            return (
                (file.row, 0, 0, String::new()),
                Placement::File { file: index },
            );
        }
        Subject::Line {
            side,
            line: Some(line),
            ..
        } if thread.anchor == Anchor::Current => (side, line),
        Subject::Line { .. } => return outdated(),
    };
    if let Some(row) = row_of(diff, rows.clone(), side, line) {
        return ((row, 2, 0, String::new()), Placement::Row { row, side });
    }
    // A line in no row, no gap and not after the last hunk has nowhere to show, so it counts as Outdated.
    let Some((row, rank, head_line)) = outside(file, rows.end, side, line) else {
        return outdated();
    };
    let at = Placement::Outside {
        file: index,
        line,
        head_line,
        side,
    };
    ((row, rank, head_line, String::new()), at)
}

/// The gap or the end of `file` that holds line `line` of `side`, which no hunk shows: the row a thread
/// there comes before or after, its rank there, and the line at the head. A gap's lines show above its
/// hunk's rows, and the end of a file after its last row, whose rows end at `end`.
pub(super) fn outside(file: &DiffFile, end: u32, side: Side, line: u32) -> Option<(u32, u8, u32)> {
    let on_side = |old: u32, new: u32| match side {
        Side::Left => old,
        Side::Right => new,
    };
    for gap in &file.gaps {
        let first = on_side(gap.old, gap.new);
        if (first..first.saturating_add(gap.lines)).contains(&line) {
            return Some((gap.row, 2, gap.new.saturating_add(line - first)));
        }
    }
    let rest = file.rest?;
    let first = on_side(rest.old, rest.new);
    let head_line = rest.new.saturating_add(line.checked_sub(first)?);
    Some((end.saturating_sub(1), 3, head_line))
}

/// The rows of `hunk`, highlighted as code of file `path`.
fn code_of(hunk: &DiffHunk, path: &str) -> ThreadCode {
    let rows = hunk.rows().to_vec();
    // The code of the rows after the `@@` line, one line each, which parses as one piece.
    let mut source = String::new();
    for row in rows.iter().skip(1) {
        if let CodeRow::Context { text, .. }
        | CodeRow::Added { text, .. }
        | CodeRow::Removed { text, .. } = row
        {
            source.push_str(text);
        }
        source.push('\n');
    }
    let count = u32::try_from(rows.len()).unwrap_or(u32::MAX);
    let parsed = Language::of(path).and_then(|language| Parsed::parse(language, source));
    // The `@@` line has no code, so the code's line 1 is row 1.
    let mut spans = vec![Vec::new()];
    spans.extend(parsed.map_or_else(Vec::new, |parsed| parsed.spans(1..count)));
    spans.resize(rows.len(), Vec::new());
    ThreadCode { rows, spans }
}

#[cfg(test)]
mod tests;
