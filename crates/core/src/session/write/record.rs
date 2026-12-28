//! The live recording of write fixtures: each recorder reads the fixture PR, opens a scratch
//! store and saves the read, then runs its live writes through the accepted-write path in
//! [`super`] and saves the answers, so the recording harness lives beside the senders it
//! exercises rather than at the end of them. [`record_fixture_comment`] and its siblings are
//! re-exported from [`super`] under the recording gate, so the `record` example and the
//! recording recipes keep calling them where they did.

use time::OffsetDateTime;

use crate::error::{Error, ErrorKind};
use crate::facts::pull_request_content::{
    NewThreadTarget, Submission, ThreadAction, Viewed, ViewedAction,
};
use crate::facts::pull_requests::{SubmitEvent, SubmitTarget};
use crate::facts::unsent::{UnsentPlace, UnsentRevision};
use crate::fetching::Item;
use crate::github::GitHub;
use crate::repository::RepositoryName;
use crate::status::StatusBoard;
use crate::store::Store;

use super::{
    SendFailure, WriteEnv, change_thread, change_viewed, discard_review, pending_review_id,
    post_comment, post_comment_now_thread, post_review_reply, post_review_thread, save_comment,
    save_discarded, save_item_edit, save_posted_edit, save_review_write, save_submitted,
    save_thread, save_viewed, start_pending_review, submit_review, update_issue_comment,
    update_item_with, update_review_comment, update_submitted_review_comment,
};

/// Records a comment through the live write path on the repository's dedicated fixture PR.
///
/// # Errors
///
/// Returns an error when GitHub or the store fails while the comment is read, posted or saved on the
/// fixture PR.
pub fn record_fixture_comment(github: &GitHub, path: &std::path::Path) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let content = github
        .pull_request_content(&item.repository, item.number)?
        .content;
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let mut env = WriteEnv {
        github,
        settings: &settings,
        store: &store,
        reader: &reader,
        board: &mut board,
    };
    let result = store
        .save_issue_content(&item.repository, item.number, content.conversation)
        .and_then(|()| {
            post_comment(
                &mut env,
                (&item, "Conversation write fixture."),
                |_, _| Ok(()),
                |_, _| {},
            )
            .map_err(SendFailure::problem)
            .and_then(|comment| {
                save_comment(
                    &store,
                    &item,
                    comment,
                    (None, OffsetDateTime::now_utc(), None),
                )
            })
        });
    open.close();
    store.close();
    result
}

/// Records both review thread mutations through the live write path on the repository's dedicated fixture
/// PR, one after the other, and returns the thread to its starting resolution once both succeed.
///
/// # Errors
///
/// Returns an error when the fixture PR has no review thread the user may change (`Conflict`), or when
/// GitHub or the store fails while resolving or unresolving it and saving the result.
pub fn record_fixture_thread_resolution(
    github: &GitHub,
    path: &std::path::Path,
) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    let (thread, first) = read
        .content
        .reviews
        .iter()
        .flat_map(|review| &review.threads)
        .chain(&read.content.pending)
        .find_map(|thread| thread.action.map(|action| (thread.id.clone(), action)))
        .ok_or_else(|| {
            Error::new(
                ErrorKind::Conflict,
                "The fixture PR has no review thread the user may change.",
            )
        })?;
    let second = match first {
        ThreadAction::Resolve => ThreadAction::Unresolve,
        ThreadAction::Unresolve => ThreadAction::Resolve,
    };
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        let mut env = WriteEnv {
            github,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        for action in [first, second] {
            let state =
                change_thread(&mut env, &item, &thread, action).map_err(SendFailure::problem)?;
            save_thread(&store, &item, &state, OffsetDateTime::now_utc())?;
        }
        Ok(())
    });
    open.close();
    store.close();
    result
}

/// Records a new review thread through the live write path on the repository's dedicated fixture PR.
///
/// # Errors
///
/// Returns an error when GitHub or the store fails while reading, creating or saving the thread on the
/// fixture PR, or when GitHub refuses the write.
pub fn record_fixture_review_thread(
    github: &GitHub,
    path: &std::path::Path,
    (target, body): (NewThreadTarget, &str),
) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        let mut env = WriteEnv {
            github,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        let accepted =
            post_review_thread(&mut env, (&item, &target, body), |_, _| Ok(()), |_, _| {})
                .map_err(SendFailure::problem)?;
        let place = UnsentPlace::NewThread {
            number: item.number,
            target,
        };
        save_review_write(
            &store,
            &item,
            accepted,
            (&place, UnsentRevision::new(1), OffsetDateTime::now_utc()),
        )
        .map(|_| ())
    });
    open.close();
    store.close();
    result
}

/// Records a Comment now thread through the live write path on the repository's dedicated fixture PR
/// (#419). The maintainer makes sure the fixture PR has no Pending review of theirs first, as the
/// send refuses one.
///
/// # Errors
///
/// Returns an error when the fixture PR has no head (`Conflict`), or when GitHub or the store fails
/// while reading, creating or saving the thread, or when GitHub refuses the write.
pub fn record_fixture_comment_now(
    github: &GitHub,
    path: &std::path::Path,
    (target, body): (NewThreadTarget, &str),
) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    let commit_oid = read.content.head.clone().ok_or_else(|| {
        Error::new(
            ErrorKind::Conflict,
            "The fixture PR has no head to comment on.",
        )
    })?;
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        let mut env = WriteEnv {
            github,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        let accepted = post_comment_now_thread(
            &mut env,
            (&item, &commit_oid, &target, body),
            |_, _| Ok(()),
            |_, _| {},
        )
        .map_err(SendFailure::problem)?;
        let place = UnsentPlace::NewThread {
            number: item.number,
            target,
        };
        save_review_write(
            &store,
            &item,
            accepted,
            (&place, UnsentRevision::new(1), OffsetDateTime::now_utc()),
        )
        .map(|_| ())
    });
    open.close();
    store.close();
    result
}

/// Records a reply to the fixture PR's first review thread through the live write path.
///
/// # Errors
///
/// Returns an error when the fixture PR has no review thread (`Conflict`), when no pending review exists
/// and one can't be started or saved, or when GitHub or the store fails while replying and saving.
#[expect(
    clippy::too_many_lines,
    reason = "the recording is one end-to-end scenario: read the fixture PR, open the store, reply \
              through the live path and save, kept together so the order reads in one place"
)]
pub fn record_fixture_review_reply(
    github: &GitHub,
    path: &std::path::Path,
    body: &str,
) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    let thread = read
        .content
        .threads()
        .map(|thread| thread.id.clone())
        .next()
        .ok_or_else(|| {
            Error::new(
                ErrorKind::Conflict,
                "The fixture PR has no review thread to reply in.",
            )
        })?;
    let (pending_review, head) = (
        read.content.pending_review_id.clone(),
        read.content.head.clone(),
    );
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        let mut env = WriteEnv {
            github,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        let review = if let Some(review) = pending_review {
            review
        } else {
            let review = start_pending_review(&mut env, &item, head.as_ref(), |_, _| {})
                .map_err(SendFailure::problem)?;
            store.save_pending_review_id((&item.repository, item.number), &review.id)?;
            review.id
        };
        let accepted = post_review_reply(
            &mut env,
            (&item, Some(&review), &thread, body),
            |_, _| Ok(()),
            |_, _| {},
        )
        .map_err(SendFailure::problem)?;
        let place = UnsentPlace::Reply {
            number: item.number,
            thread,
        };
        save_review_write(
            &store,
            &item,
            accepted,
            (&place, UnsentRevision::new(1), OffsetDateTime::now_utc()),
        )
        .map(|_| ())
    });
    open.close();
    store.close();
    result
}

/// Records both file Viewed mutations through the live write path on the repository's dedicated fixture PR,
/// one after the other, leaving the fixture file's Viewed state as it started.
///
/// # Errors
///
/// Returns an error when the fixture PR has no complete Viewed snapshot or no file whose Viewed mark
/// can be restored (`Conflict`), or when GitHub or the store fails while toggling it and saving.
#[expect(
    clippy::too_many_lines,
    reason = "the recording toggles the mark and restores it in one end-to-end scenario, kept together \
              so the toggle-and-restore order reads in one place"
)]
pub fn record_fixture_file_viewed(github: &GitHub, path: &std::path::Path) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    let snapshot = match read.viewed {
        crate::github::pull_request_content::ViewedRead::Complete(snapshot) => snapshot,
        crate::github::pull_request_content::ViewedRead::Unknown
        | crate::github::pull_request_content::ViewedRead::Partial(_) => {
            return Err(Error::new(
                ErrorKind::Conflict,
                "The fixture PR has no complete Viewed snapshot.",
            ));
        }
    };
    let (file, initial) = snapshot
        .files
        .iter()
        .find(|(_, state)| **state != Viewed::ChangedSinceViewed)
        .map(|(file, state)| (file.clone(), *state))
        .ok_or_else(|| {
            Error::new(
                ErrorKind::Conflict,
                "The fixture PR has no file whose Viewed mark can be restored.",
            )
        })?;
    let (first, second) = if initial == Viewed::Viewed {
        (ViewedAction::Unmark, ViewedAction::Mark)
    } else {
        (ViewedAction::Mark, ViewedAction::Unmark)
    };
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let head = snapshot.head.clone();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        store
            .save_pull_request_viewed(&item.repository, item.number, snapshot)
            .and_then(|()| {
                let mut env = WriteEnv {
                    github,
                    settings: &settings,
                    store: &store,
                    reader: &reader,
                    board: &mut board,
                };
                for action in [first, second] {
                    let state = change_viewed(&mut env, &item, (&file, &head, action))
                        .map_err(SendFailure::problem)?;
                    save_viewed(&store, &item, (&file, &head, state))?;
                }
                Ok(())
            })
    });
    open.close();
    store.close();
    result
}

/// Records a Submit of the fixture PR's Pending review through the live write path (#402). The
/// recording starts its Pending review on github.com, or with a draft thread first: recording all
/// three choices one after the other needs a fresh Pending review for each, so the maintainer
/// discards the submitted review's drafts on github.com between runs, or starts a new one with a
/// thread write.
///
/// # Errors
///
/// Returns an error when the fixture PR has no known Pending review to submit (`Conflict`), or when
/// GitHub or the store fails while submitting it or saving the result.
pub fn record_fixture_submit(
    github: &GitHub,
    path: &std::path::Path,
    (event, body): (SubmitEvent, Option<&str>),
) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        let review = pending_review_id(&reader, &item)?;
        let mut env = WriteEnv {
            github,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        let submitted = submit_review(
            &mut env,
            (&item, &SubmitTarget::Pending { review }, event, body),
            |_, _| Ok(()),
            |_, _| {},
        )
        .map_err(SendFailure::problem)?;
        let place = UnsentPlace::SubmitSummary {
            number: item.number,
        };
        save_submitted(
            &store,
            &item,
            submitted,
            (&place, None, OffsetDateTime::now_utc()),
        )
        .map(|_| ())
    });
    open.close();
    store.close();
    result
}

/// Records a direct Submit through the live write path (#1308, #1315): a new Review submitted in
/// one `addPullRequestReview` write, with no Pending review involved. The target is an open PR in
/// `sergey-miryanov/gcmon` authored by someone else, because GitHub refuses an Approve on the
/// maintainer's own PR (#1173); a Dependabot version-bump PR there is the recording's PR. The
/// maintainer makes sure GitHub shows no Pending review of theirs on it first. The recording lands
/// under `pr-1173/direct-submit-approve/` beside the other write fixtures, and its PR fields are
/// scrubbed onto the stand-in seeds the replay test uses (see `replays_the_direct_submit_recording`).
///
/// # Errors
///
/// Returns an error when the recording PR already has a known Pending review to submit over
/// (`Conflict`), or when GitHub or the store fails while submitting it or saving the result.
pub fn record_fixture_direct_submit(
    github: &GitHub,
    path: &std::path::Path,
    (event, body): (SubmitEvent, Option<&str>),
) -> Result<(), Error> {
    const RECORDING_PR: u32 = 278;
    let repository = RepositoryName::parse("sergey-miryanov/gcmon")?;
    let item = Item {
        repository,
        number: RECORDING_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    if read.content.pending_review_id.is_some() {
        return Err(Error::new(
            ErrorKind::Conflict,
            "The recording PR already has a Pending review. Discard it on github.com first.",
        ));
    }
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        let mut env = WriteEnv {
            github,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        let submitted = submit_review(
            &mut env,
            (&item, &SubmitTarget::New, event, body),
            |_, _| Ok(()),
            |_, _| {},
        )
        .map_err(SendFailure::problem)?;
        let place = UnsentPlace::SubmitSummary {
            number: item.number,
        };
        save_submitted(
            &store,
            &item,
            submitted,
            (&place, None, OffsetDateTime::now_utc()),
        )
        .map(|_| ())
    });
    open.close();
    store.close();
    result
}

/// Records a Discard of the fixture PR's Pending review through the live write path (#416). The
/// maintainer starts a Pending review on github.com first, as `record-submit-review` needs.
///
/// # Errors
///
/// Returns an error when the fixture PR has no known Pending review to discard (`Conflict`), or when
/// GitHub or the store fails while discarding it or saving the result.
pub fn record_fixture_discard(github: &GitHub, path: &std::path::Path) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        let review = pending_review_id(&reader, &item)?;
        let mut env = WriteEnv {
            github,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        discard_review(&mut env, (&item, &review), |_, _| {}).map_err(SendFailure::problem)?;
        save_discarded(&store, &item, &review, OffsetDateTime::now_utc())
    });
    open.close();
    store.close();
    result
}

/// Records an edit of a draft in the fixture PR's Pending review through the live write path (#417). The
/// maintainer starts a Pending review with a draft on github.com first, as `record-discard-review` needs.
///
/// # Errors
///
/// Returns an error when the fixture PR has no draft comment in its Pending review (`NotFound`), when
/// the store knows no Pending review for it yet (`Conflict`), or when GitHub or the store fails while
/// editing and saving it.
#[expect(
    clippy::too_many_lines,
    reason = "the recording is one end-to-end scenario: find the draft, open the store, edit through \
              the live path and save, kept together so the order reads in one place"
)]
pub fn record_fixture_edit_draft(github: &GitHub, path: &std::path::Path) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    const EDITED: &str = "Fixture edited draft.";
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    let draft = std::iter::once(&read.content.pending)
        .flat_map(|threads| threads.iter())
        .flat_map(|thread| &thread.comments)
        .chain(
            read.content
                .reviews
                .iter()
                .flat_map(|review| &review.threads)
                .flat_map(|thread| &thread.comments),
        )
        .find_map(|comment| {
            (comment.submission == Submission::Pending)
                .then(|| comment.draft.clone())
                .flatten()
        })
        .ok_or_else(|| {
            Error::new(
                ErrorKind::NotFound,
                "The fixture PR has no draft comment in its Pending review. Add a draft on the fixture \
                 PR first.",
            )
        })?;
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        let review = pending_review_id(&reader, &item)?;
        let mut env = WriteEnv {
            github,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        let accepted = update_review_comment(
            &mut env,
            (&item, &review, &draft, EDITED),
            |_, _| Ok(()),
            |_, _| {},
        )
        .map_err(SendFailure::problem)?;
        let place = UnsentPlace::DraftEdit { draft };
        save_review_write(
            &store,
            &item,
            accepted,
            (&place, UnsentRevision::new(1), OffsetDateTime::now_utc()),
        )
        .map(|_| ())
    });
    open.close();
    store.close();
    result
}

/// Records an edit of a posted Conversation comment on the fixture PR through the live write path
/// (#1327, #1329). The comment is the viewer's own first Conversation comment among the last 30 the
/// fixture read returned; each run edits that real comment to "Fixture edited comment.".
///
/// # Errors
///
/// Returns an error when no Conversation comment by the viewer is among the last 30 the fixture read
/// returned (`NotFound`), or when GitHub or the store fails while editing and saving it.
#[expect(
    clippy::too_many_lines,
    reason = "the recording is one end-to-end scenario: find the comment, open the store, edit through \
              the live path and save, kept together so the order reads in one place"
)]
pub fn record_fixture_edit_posted(github: &GitHub, path: &std::path::Path) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    const EDITED: &str = "Fixture edited comment.";
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    let viewer = github.viewer()?;
    let comment = read
        .content
        .conversation
        .comments
        .iter()
        .find_map(|comment| {
            (comment.comment.author.as_ref() == Some(&viewer.login))
                .then(|| comment.node.clone())
                .flatten()
        })
        .ok_or_else(|| {
            Error::new(
                ErrorKind::NotFound,
                "No Conversation comment by the viewer is among the fixture PR's last 30 comments. \
                 Post one on the fixture PR first.",
            )
        })?;
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        let mut env = WriteEnv {
            github,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        let accepted = update_issue_comment(
            &mut env,
            (&item, &comment, EDITED),
            |_, _| Ok(()),
            |_, _| {},
        )
        .map_err(SendFailure::problem)?;
        let place = UnsentPlace::PostedEdit { comment };
        save_posted_edit(
            &store,
            &item,
            accepted,
            (&place, UnsentRevision::new(1), OffsetDateTime::now_utc()),
        )
    });
    open.close();
    store.close();
    result
}

/// Records an edit of a submitted review comment on the fixture PR through the live write path
/// (#1327, #1329). The comment is the viewer's own first submitted comment among the last 100
/// Reviews and last 100 threads (the first 100 comments of each) the fixture read returned; each
/// run edits that real comment to "Fixture edited submitted comment.".
///
/// # Errors
///
/// Returns an error when no submitted review comment by the viewer is among those Reviews and
/// threads the read returned (`NotFound`), or when GitHub or the store fails while editing and
/// saving it.
#[expect(
    clippy::too_many_lines,
    reason = "the recording is one end-to-end scenario: find the comment, open the store, edit through \
              the live path and save, kept together so the order reads in one place"
)]
pub fn record_fixture_edit_submitted(github: &GitHub, path: &std::path::Path) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    const EDITED: &str = "Fixture edited submitted comment.";
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    let viewer = github.viewer()?;
    let comment = read
        .content
        .reviews
        .iter()
        .flat_map(|review| review.threads.iter())
        .flat_map(|thread| thread.comments.iter())
        .find_map(|comment| {
            (comment.submission == Submission::Submitted
                && comment.comment.author.as_ref() == Some(&viewer.login))
            .then(|| comment.posted.clone())
            .flatten()
        })
        .ok_or_else(|| {
            Error::new(
                ErrorKind::NotFound,
                "No submitted review comment by the viewer is among the fixture PR's last 100 \
                 Reviews and last 100 threads. Submit one on the fixture PR first.",
            )
        })?;
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        let mut env = WriteEnv {
            github,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        let accepted = update_submitted_review_comment(
            &mut env,
            (&item, &comment, EDITED),
            |_, _| Ok(()),
            |_, _| {},
        )
        .map_err(SendFailure::problem)?;
        let place = UnsentPlace::SubmittedEdit { comment };
        save_review_write(
            &store,
            &item,
            accepted,
            (&place, UnsentRevision::new(1), OffsetDateTime::now_utc()),
        )
        .map(|_| ())
    });
    open.close();
    store.close();
    result
}

/// Records an edit of the fixture PR's title and description through the live write path (#1328): it
/// changes both, records that answer, then changes them back, so the fixture PR reads as it did. The
/// restoring edit goes through `restore`, which the recording caller gives a transport that records
/// nothing, since one recording is kept per operation.
///
/// # Errors
///
/// Returns an error when GitHub or the store fails while editing and saving the title and description.
#[expect(
    clippy::too_many_lines,
    reason = "the recording is one end-to-end scenario: read the PR, edit both parts, save, restore \
              them, kept together so the order reads in one place"
)]
pub fn record_fixture_edit_item(
    github: &GitHub,
    restore: &GitHub,
    path: &std::path::Path,
) -> Result<(), Error> {
    const FIXTURE_PR: u32 = 1173;
    const EDITED_TITLE: &str = "Permanent GitHub write fixture for tests (edited)";
    const EDITED_BODY: &str = "Fixture edited description.";
    let repository = RepositoryName::parse("tsugiki/tsugiki")?;
    let item = Item {
        repository,
        number: FIXTURE_PR,
    };
    let read = github.pull_request_content(&item.repository, item.number)?;
    let original_body = read.content.conversation.body.clone();
    let store = Store::open(path)?;
    let (to_open, reader) = crate::store::reader();
    let open = to_open.open(path)?;
    let settings = crate::testing::listed(Vec::new());
    let mut board = StatusBoard::quiet();
    let saved = store
        .save_pull_request_read(
            &item.repository,
            item.number,
            (read.content, read.updated_at, read.merge),
        )
        .map(|_| ());
    let result = saved.and_then(|()| {
        let saved_facts = store.save_pull_requests(
            &item.repository,
            vec![crate::facts::pull_requests::PullRequestFacts {
                title: "Permanent GitHub write fixture for tests".to_owned(),
                ..crate::testing::pr_facts(FIXTURE_PR)
            }],
        );
        saved_facts?;
        let title_place = UnsentPlace::ItemTitle {
            number: item.number,
        };
        let body_place = UnsentPlace::ItemBody {
            number: item.number,
        };
        let mut env = WriteEnv {
            github,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        let accepted = update_item_with(
            &mut env,
            (&item, Some(EDITED_TITLE), Some(EDITED_BODY)),
            (EDITED_TITLE, EDITED_BODY),
            |_, _| Ok(()),
            |_, _| {},
        )
        .map_err(SendFailure::problem)?;
        let saved_edit = save_item_edit(
            &store,
            &item,
            accepted,
            &title_place,
            UnsentRevision::new(1),
            &body_place,
            UnsentRevision::new(1),
            OffsetDateTime::now_utc(),
        );
        saved_edit?;
        let mut env = WriteEnv {
            github: restore,
            settings: &settings,
            store: &store,
            reader: &reader,
            board: &mut board,
        };
        let restored = update_item_with(
            &mut env,
            (
                &item,
                Some("Permanent GitHub write fixture for tests"),
                Some(original_body.as_str()),
            ),
            (
                "Permanent GitHub write fixture for tests",
                original_body.as_str(),
            ),
            |_, _| Ok(()),
            |_, _| {},
        )
        .map_err(SendFailure::problem)?;
        save_item_edit(
            &store,
            &item,
            restored,
            &title_place,
            UnsentRevision::new(2),
            &body_place,
            UnsentRevision::new(2),
            OffsetDateTime::now_utc(),
        )
    });
    open.close();
    store.close();
    result
}
