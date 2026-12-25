//! The command behind `just check-write` writes one draft thread on the permanent fixture PR, reads it back
//! in the viewer's Pending review, then deletes it. Deleting the last draft removes the Pending review, so
//! the check leaves the fixture PR as it was and notifies nobody.

use serde::Deserialize;
use serde_json::Value;

use crate::error::{Error, ErrorKind};
use crate::facts::pull_request_content::{NewThreadTarget, Side};
use crate::facts::pull_requests::NodeId;
use crate::github::pull_request_content::{
    DELETED_COMMENT, PendingDraft, PendingReview, PendingReviewRead,
};
use crate::github::{GitHub, Selection, ToItem, WriteError};
use crate::read_only::WritableRepository;
use crate::repository::RepositoryName;

/// The fixture PR the write check uses.
pub const FIXTURE_URL: &str = "https://github.com/tsugiki/tsugiki/pull/1173";

const FIXTURE_REPOSITORY: &str = "tsugiki/tsugiki";
const FIXTURE_PR: u32 = 1173;
const CHECK_PATH: &str = "test-fixture.txt";
const CHECK_LINE: u32 = 1;
const CHECK_BODY: &str = "Tsugiki release write check.";

const ADDED_THREAD: Selection<'static> = Selection {
    payload: "{ thread { id comments(first: 1) { nodes { id pullRequestReview { id } } } } }",
    fragments: "",
};

/// The IDs of the draft thread the check wrote, and the review it landed in.
#[derive(Debug, Clone)]
struct DraftIds {
    thread: Option<NodeId>,
    comment: NodeId,
    review: NodeId,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddedThreadAnswer {
    add_pull_request_review_thread: Option<AddedThreadPayload>,
}

#[derive(Deserialize)]
struct AddedThreadPayload {
    thread: Option<AddedThread>,
}

#[derive(Deserialize)]
struct AddedThread {
    id: NodeId,
    comments: AddedThreadComments,
}

#[derive(Deserialize)]
struct AddedThreadComments {
    nodes: Vec<AddedThreadComment>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddedThreadComment {
    id: NodeId,
    pull_request_review: Option<AddedReview>,
}

#[derive(Deserialize)]
struct AddedReview {
    id: NodeId,
}

impl AddedThreadAnswer {
    fn into_ids(self) -> Result<DraftIds, Error> {
        let thread = self
            .add_pull_request_review_thread
            .and_then(|payload| payload.thread)
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::WriteRefused,
                    "GitHub refused the fixture draft thread.",
                )
            })?;
        let comment = thread.comments.nodes.into_iter().next().ok_or_else(|| {
            Error::new(
                ErrorKind::QueryRefused,
                "GitHub returned no comment for the fixture draft thread.",
            )
        })?;
        let review = comment.pull_request_review.ok_or_else(|| {
            Error::new(
                ErrorKind::QueryRefused,
                "GitHub returned no review for the fixture draft thread.",
            )
        })?;
        Ok(DraftIds {
            thread: Some(thread.id),
            comment: comment.id,
            review: review.id,
        })
    }
}

enum AddOutcome {
    Returned(DraftIds),
    Lost(Error),
}

/// Writes one draft thread on the fixture PR, reads it back in the Pending review and deletes it.
///
/// # Errors
///
/// Returns an error when the fixture PR can't be read or already has a Pending review (`Conflict`), when
/// GitHub refuses or loses the write, or when the draft can't be confirmed or cleaned up. A failure
/// names the draft the check left behind, except the lost-response failures: those name the fixture PR
/// and what the read-back found, because no draft was recovered.
pub fn check_write(github: &GitHub) -> Result<(), Error> {
    let repository = RepositoryName::parse(FIXTURE_REPOSITORY)?;
    let before = github.pending_review(&repository, FIXTURE_PR)?;
    if let Some(review) = before.pending.first() {
        return Err(Error::new(
            ErrorKind::Conflict,
            &format!(
                "The fixture PR {FIXTURE_URL} already has a Pending review ({}), so the check left it \
                 alone.",
                review.id.as_str()
            ),
        ));
    }
    let target = NewThreadTarget::Line {
        path: CHECK_PATH.to_owned(),
        side: Side::Right,
        line: CHECK_LINE,
        start: None,
        head: before.head.clone(),
    };
    let draft = add_and_find(github, &repository, &before, target)?;
    let cleanup = delete_draft(github, &repository, &before.pull_request, &draft.comment);
    verify_cleanup(github, &repository, &draft, cleanup)
}

fn add_and_find(
    github: &GitHub,
    repository: &RepositoryName,
    before: &PendingReviewRead,
    target: NewThreadTarget,
) -> Result<DraftIds, Error> {
    let writable =
        WritableRepository::for_write_check(repository.clone(), before.pull_request.clone());
    let outcome = match github.write::<AddedThreadAnswer>(
        writable,
        ToItem::AddReviewThread {
            target,
            body: CHECK_BODY.to_owned(),
        },
        ADDED_THREAD,
    ) {
        Ok(answer) => answer
            .into_ids()
            .map(AddOutcome::Returned)
            .map_err(at_fixture)?,
        Err(WriteError::Other(problem)) if problem.kind == ErrorKind::WriteOutcomeUnknown => {
            AddOutcome::Lost(problem)
        }
        Err(WriteError::PermissionRefused(problem) | WriteError::Other(problem)) => {
            return Err(at_fixture(problem));
        }
    };
    match outcome {
        AddOutcome::Returned(ids) => confirm_returned(github, repository, ids),
        AddOutcome::Lost(problem) => recover_lost(github, repository, &problem),
    }
}

fn confirm_returned(
    github: &GitHub,
    repository: &RepositoryName,
    ids: DraftIds,
) -> Result<DraftIds, Error> {
    let read = github
        .pending_review(repository, FIXTURE_PR)
        .map_err(|problem| {
            with_draft(
                problem,
                &ids,
                "Couldn't read the Pending review back to find the draft.",
            )
        })?;
    if find_comment(&read, &ids.comment).is_none() {
        return Err(with_draft(
            Error::new(
                ErrorKind::Conflict,
                "GitHub did not return the draft in the Pending review after the write.",
            ),
            &ids,
            "The write check could not find its draft in the Pending review.",
        ));
    }
    Ok(ids)
}

fn recover_lost(
    github: &GitHub,
    repository: &RepositoryName,
    lost: &Error,
) -> Result<DraftIds, Error> {
    let read = github.pending_review(repository, FIXTURE_PR).map_err(|problem| Error {
        kind: problem.kind,
        message: format!(
            "The draft write's response was lost ({}), and reading the Pending review back failed. \
             Fixture PR: {FIXTURE_URL}. {}",
            lost.message, problem.message
        ),
    })?;
    let matches = matching_drafts(&read);
    match matches.as_slice() {
        [(review, draft)] => Ok(DraftIds {
            thread: None,
            comment: draft.id.clone(),
            review: review.id.clone(),
        }),
        [] => Err(Error::new(
            ErrorKind::Conflict,
            &format!(
                "The draft write's response was lost ({}), and reading the Pending review back found no \
                 matching draft. Known: {}. Fixture PR: {FIXTURE_URL}.",
                lost.message,
                known_from_read(&read)
            ),
        )),
        _ => Err(Error::new(
            ErrorKind::Conflict,
            &format!(
                "The draft write's response was lost ({}), and reading the Pending review back found \
                 more than one matching draft. Known: {}. Fixture PR: {FIXTURE_URL}.",
                lost.message,
                known_from_read(&read)
            ),
        )),
    }
}

fn delete_draft(
    github: &GitHub,
    repository: &RepositoryName,
    pull_request: &NodeId,
    comment: &NodeId,
) -> Result<(), Error> {
    let writable = WritableRepository::for_write_check(repository.clone(), pull_request.clone());
    github
        .write::<Value>(
            writable,
            ToItem::DeleteReviewComment {
                comment: comment.clone(),
            },
            DELETED_COMMENT,
        )
        .map(|_| ())
        .map_err(delete_error)
}

fn delete_error(failure: WriteError) -> Error {
    match failure {
        WriteError::PermissionRefused(problem) | WriteError::Other(problem) => problem,
    }
}

fn verify_cleanup(
    github: &GitHub,
    repository: &RepositoryName,
    draft: &DraftIds,
    delete_result: Result<(), Error>,
) -> Result<(), Error> {
    let after = github
        .pending_review(repository, FIXTURE_PR)
        .map_err(|problem| {
            with_draft(
                problem,
                draft,
                "Couldn't read the Pending review back to verify cleanup.",
            )
        })?;
    if find_comment(&after, &draft.comment).is_some() {
        let problem = match delete_result {
            Ok(()) => Error::new(
                ErrorKind::Conflict,
                "GitHub accepted the deletion, but the draft is still in the Pending review.",
            ),
            Err(problem) => problem,
        };
        return Err(with_draft(
            problem,
            draft,
            "The write check couldn't clean up its draft.",
        ));
    }
    if !after.pending.is_empty() {
        return Err(Error::new(
            ErrorKind::Conflict,
            &format!(
                "A Pending review remains after the write check deleted its draft. Known: {}; {}. Fixture \
                 PR: {FIXTURE_URL}.",
                known_from_read(&after),
                describe(draft)
            ),
        ));
    }
    Ok(())
}

fn find_comment<'a>(
    read: &'a PendingReviewRead,
    comment: &NodeId,
) -> Option<(&'a PendingReview, &'a PendingDraft)> {
    read.pending.iter().find_map(|review| {
        review
            .comments
            .iter()
            .find(|draft| &draft.id == comment)
            .map(|draft| (review, draft))
    })
}

fn matching_drafts(read: &PendingReviewRead) -> Vec<(&PendingReview, &PendingDraft)> {
    read.pending
        .iter()
        .flat_map(|review| {
            review.comments.iter().filter_map(move |draft| {
                (draft.body == CHECK_BODY
                    && draft.path == CHECK_PATH
                    && draft.line == Some(CHECK_LINE))
                .then_some((review, draft))
            })
        })
        .collect()
}

fn at_fixture(mut problem: Error) -> Error {
    problem.message = format!("{} Fixture PR: {FIXTURE_URL}.", problem.message);
    problem
}

fn with_draft(problem: Error, draft: &DraftIds, context: &str) -> Error {
    Error {
        kind: problem.kind,
        message: format!(
            "{context} Known {}. Fixture PR: {FIXTURE_URL}. {}",
            describe(draft),
            problem.message
        ),
    }
}

fn describe(draft: &DraftIds) -> String {
    let mut parts = vec![
        format!("draft comment {}", draft.comment.as_str()),
        format!("review {}", draft.review.as_str()),
    ];
    if let Some(thread) = &draft.thread {
        parts.push(format!("thread {}", thread.as_str()));
    }
    parts.join(", ")
}

fn known_from_read(read: &PendingReviewRead) -> String {
    let mut known = Vec::new();
    for review in &read.pending {
        known.push(format!("review {}", review.id.as_str()));
        for draft in &review.comments {
            known.push(format!("draft comment {}", draft.id.as_str()));
        }
    }
    if known.is_empty() {
        "no draft or review IDs".to_owned()
    } else {
        known.join(", ")
    }
}

#[cfg(test)]
mod tests;
