//! Maps a new review thread's target from the head its diff showed to the PR's latest head before the
//! write, and checks GitHub's placement against the head it returned after the write (#401).

use std::path::PathBuf;
use std::thread;

use crate::diff::{Held, Remap, held, remap_new_thread};
use crate::error::{Error, ErrorKind};
use crate::facts::CommitSha;
use crate::facts::pull_request_content::{
    DraftLineCheck, NewThreadTarget, Subject, ThreadId, ThreadLine,
};
use crate::facts::pull_requests::PrHead;
use crate::folders::Folders;
use crate::mirror::MirrorRequests;
use crate::repository::RepositoryName;
use crate::status::{Announced, Change};
use crate::store::{StoreHandle, StoreReader};

use super::Item;

/// Why a new review thread's selected line can't be mapped to the newer head: the selected code changed,
/// was removed, or is no longer commentable.
pub(crate) const CHANGED_LINES: &str = "These lines changed in the newer push.";

/// Why Tsugiki can't tell whether a new review thread's line is still at its selected code.
pub(crate) const UNCHECKED_LINE: &str = "Tsugiki couldn't check this line against the newer push.";

/// Why a new review thread's placement can't be confirmed before sending (#420). Both confirmed changed
/// lines and uncheckable lines use `Conflict`; only a changed selection strands the Unsent text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrepareRefusal {
    /// The selected code changed, was removed, or is no longer commentable at the newer head. The Unsent
    /// text keeps its old anchor and waits for the user to place it again (#420).
    Changed,
    /// Tsugiki couldn't tell whether the selected code is still there. The text keeps its place (#401).
    Unchecked,
}

impl PrepareRefusal {
    /// The error this refusal answers with, `Conflict` either way.
    pub(crate) fn error(self) -> Error {
        match self {
            Self::Changed => Error::new(ErrorKind::Conflict, CHANGED_LINES),
            Self::Unchecked => Error::new(ErrorKind::Conflict, UNCHECKED_LINE),
        }
    }

    /// Whether this refusal strands the Unsent text for re-placement (#420).
    pub(crate) const fn strands(self) -> bool {
        matches!(self, Self::Changed)
    }
}

/// The line mapping a new review thread may need, from the PR's latest stored head and the Mirror.
#[derive(Clone, Debug)]
pub(crate) struct ReviewLines {
    folders: Option<Folders>,
    reader: StoreReader,
}

impl ReviewLines {
    pub(crate) fn new(folders: Option<Folders>, reader: StoreReader) -> Self {
        Self { folders, reader }
    }
}

/// A new review thread prepared for sending: the target the user saw, which keys Unsent text, and the
/// target sent to GitHub, mapped to `target`'s head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreparedNewThread {
    pub(crate) anchor: NewThreadTarget,
    pub(crate) target: NewThreadTarget,
    pub(crate) target_branch: Option<String>,
}

/// Maps `target` from its displayed head to the latest head the Store holds, and says which target to send.
/// Whole-file targets need no mapping.
pub(crate) fn prepare(
    lines: Option<&ReviewLines>,
    mirrors: &MirrorRequests,
    item: &Item,
    target: NewThreadTarget,
) -> Result<PreparedNewThread, PrepareRefusal> {
    let NewThreadTarget::Line {
        head: displayed, ..
    } = &target
    else {
        return Ok(PreparedNewThread {
            anchor: target.clone(),
            target,
            target_branch: None,
        });
    };
    let lines = lines.ok_or(PrepareRefusal::Unchecked)?;
    let stored = lines
        .reader
        .pull_request_head(&item.repository, item.number)
        .unwrap_or(None)
        .ok_or(PrepareRefusal::Unchecked)?;
    let latest = stored.head.ok_or(PrepareRefusal::Unchecked)?;
    if *displayed == latest {
        return Ok(PreparedNewThread {
            anchor: target.clone(),
            target,
            target_branch: stored.target_branch,
        });
    }
    let branch = stored.target_branch.ok_or(PrepareRefusal::Unchecked)?;
    let mirror = lines
        .folders
        .as_ref()
        .map(|folders| folders.mirror(&item.repository))
        .filter(|mirror| mirror.exists())
        .ok_or(PrepareRefusal::Unchecked)?;
    let head = PrHead {
        number: item.number,
        commit: latest.clone(),
        target_branch: branch.clone(),
    };
    if !mirrors.ensure_head(item.repository.clone(), head) {
        return Err(PrepareRefusal::Unchecked);
    }
    match remap_new_thread(&mirror, &branch, &target, &latest) {
        Remap::Mapped(mapped) => Ok(PreparedNewThread {
            anchor: target,
            target: mapped,
            target_branch: Some(branch),
        }),
        Remap::Changed => Err(PrepareRefusal::Changed),
        Remap::Unavailable => Err(PrepareRefusal::Unchecked),
    }
}

/// Refuses a mutation whose target head no longer matches the Store's latest PR head, when the head moved
/// while the target was mapped. Reads only the Store, so the GitHub thread stays free. A moved head is a
/// changed refusal, which strands the Unsent text (#420, #1331); a missing head is unchecked, which keeps
/// its place (#401).
pub(crate) fn check_head(
    lines: Option<&ReviewLines>,
    item: &Item,
    target: &NewThreadTarget,
) -> Result<(), PrepareRefusal> {
    let NewThreadTarget::Line { head, .. } = target else {
        return Ok(());
    };
    let lines = lines.ok_or(PrepareRefusal::Unchecked)?;
    let stored = lines
        .reader
        .pull_request_head(&item.repository, item.number)
        .unwrap_or(None);
    match stored.and_then(|stored| stored.head) {
        Some(latest) if latest == *head => Ok(()),
        Some(_) => Err(PrepareRefusal::Changed),
        None => Err(PrepareRefusal::Unchecked),
    }
}

/// What checking a new thread's returned placement found, and the background check to start once the
/// draft is saved, if the Mirror must fetch the returned head first.
pub(crate) struct ReturnedPlacement {
    pub(crate) line_check: Option<DraftLineCheck>,
    check_later: Option<Box<dyn FnOnce() + Send>>,
}

impl ReturnedPlacement {
    fn now(line_check: Option<DraftLineCheck>) -> Self {
        Self {
            line_check,
            check_later: None,
        }
    }

    /// Starts the background fetch and check, once the pending draft is saved, so it can replace the check
    /// and announce its verdict.
    pub(crate) fn start_pending_check(self) {
        if let Some(start) = self.check_later {
            start();
        }
    }
}

/// The line check to save on a new thread after GitHub accepted it, if any. A returned head that differs
/// from the mutation's head is checked now against the Mirror when it holds both heads, and otherwise
/// left pending while a background fetch checks it.
#[expect(
    clippy::too_many_arguments,
    reason = "the accepted write's placement and the handles that check and announce it"
)]
pub(crate) fn check_returned(
    lines: Option<&ReviewLines>,
    mirrors: &MirrorRequests,
    item: &Item,
    target: &NewThreadTarget,
    target_branch: Option<&str>,
    returned_head: &CommitSha,
    placed: &ThreadLine,
    store: &StoreHandle,
    changes: Announced<Change>,
) -> ReturnedPlacement {
    let NewThreadTarget::Line { head: used, .. } = target else {
        return ReturnedPlacement::now(None);
    };
    if returned_head == used {
        return ReturnedPlacement::now(None);
    }
    let Some(lines) = lines else {
        return ReturnedPlacement::now(Some(DraftLineCheck::Pending));
    };
    let Some(branch) = target_branch else {
        return ReturnedPlacement::now(Some(DraftLineCheck::Pending));
    };
    let Some(folders) = &lines.folders else {
        return ReturnedPlacement::now(Some(DraftLineCheck::Pending));
    };
    let mirror = folders.mirror(&item.repository);
    if !mirror.exists() {
        return ReturnedPlacement::now(Some(DraftLineCheck::Pending));
    }
    if !both_held(&mirror, branch, used, returned_head) {
        let check = ReturnedCheck {
            mirror,
            mirrors: mirrors.clone(),
            repository: item.repository.clone(),
            number: item.number,
            branch: branch.to_owned(),
            target: target.clone(),
            returned_head: returned_head.clone(),
            placed_path: placed.path.clone(),
            placed_subject: placed.subject,
            thread: placed.id.clone(),
            store: store.clone(),
            changes,
        };
        return ReturnedPlacement {
            line_check: Some(DraftLineCheck::Pending),
            check_later: Some(Box::new(move || spawn_returned_check(check))),
        };
    }
    ReturnedPlacement::now(verdict(
        (&mirror, branch),
        (target, returned_head),
        (&placed.path, placed.subject),
    ))
}

fn both_held(
    mirror: &std::path::Path,
    branch: &str,
    used: &CommitSha,
    returned: &CommitSha,
) -> bool {
    matches!(held(mirror, branch, used), Held::Both)
        && matches!(held(mirror, branch, returned), Held::Both)
}

/// What checking `target` against `returned_head` says about `placed`.
fn verdict(
    (mirror, branch): (&std::path::Path, &str),
    (target, returned_head): (&NewThreadTarget, &CommitSha),
    (placed_path, placed_subject): (&str, Subject),
) -> Option<DraftLineCheck> {
    match remap_new_thread(mirror, branch, target, returned_head) {
        Remap::Mapped(mapped) => {
            if placement_matches(&mapped, placed_path, placed_subject) {
                None
            } else {
                Some(DraftLineCheck::CheckItsLine)
            }
        }
        Remap::Changed => Some(DraftLineCheck::CheckItsLine),
        Remap::Unavailable => Some(DraftLineCheck::Pending),
    }
}

/// Whether `mapped` is the path, sides and lines GitHub placed `placed`.
fn placement_matches(mapped: &NewThreadTarget, path: &str, subject: Subject) -> bool {
    let NewThreadTarget::Line {
        path: mapped_path,
        side,
        line,
        start,
        ..
    } = mapped
    else {
        return false;
    };
    mapped_path == path
        && matches!(
            subject,
            Subject::Line {
                side: placed_side,
                line: Some(placed_line),
                start: placed_start,
                ..
            } if placed_side == *side
                && placed_line == *line
                && placed_start == *start
        )
}

/// A background fetch of a returned head, which checks the placement once the Mirror holds it and saves
/// the verdict over the pending check.
struct ReturnedCheck {
    mirror: PathBuf,
    mirrors: MirrorRequests,
    repository: RepositoryName,
    number: u32,
    branch: String,
    target: NewThreadTarget,
    returned_head: CommitSha,
    placed_path: String,
    placed_subject: Subject,
    thread: ThreadId,
    store: StoreHandle,
    changes: Announced<Change>,
}

fn spawn_returned_check(check: ReturnedCheck) {
    #[expect(
        unused_results,
        reason = "the check runs on its own and reports through the Store and the status board"
    )]
    thread::spawn(move || run_returned_check(check));
}

fn run_returned_check(check: ReturnedCheck) {
    let head = PrHead {
        number: check.number,
        commit: check.returned_head.clone(),
        target_branch: check.branch.clone(),
    };
    if !check.mirrors.ensure_head(check.repository.clone(), head) {
        return;
    }
    let Some(outcome) = verdict(
        (&check.mirror, &check.branch),
        (&check.target, &check.returned_head),
        (&check.placed_path, check.placed_subject),
    ) else {
        save_verdict(&check, None);
        return;
    };
    if outcome == DraftLineCheck::CheckItsLine {
        save_verdict(&check, Some(DraftLineCheck::CheckItsLine));
    }
}

fn save_verdict(check: &ReturnedCheck, outcome: Option<DraftLineCheck>) {
    let saved = check.store.set_review_line_check(
        (&check.repository, check.number),
        &check.thread,
        outcome,
    );
    match saved {
        Ok(true) => check.changes.announce(&Change {
            repository: check.repository.clone(),
            items: vec![check.number],
        }),
        Ok(false) => {}
        Err(problem) => log::warn!(
            "Tsugiki couldn't save a new review thread's line check: {}",
            problem.message
        ),
    }
}

#[cfg(test)]
mod tests;
