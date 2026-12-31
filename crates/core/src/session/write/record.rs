//! The live recording of write fixtures: each recorder reads the fixture PR, opens a scratch
//! store and saves the read, then runs its live writes through the accepted-write path in
//! [`super`] and saves the answers, so the recording harness lives beside the senders it
//! exercises rather than at the end of them. [`record_fixture_comment`] and its siblings are
//! re-exported from [`super`] under the recording gate, so the `record` example and the
//! recording recipes keep calling them where they did.

use time::OffsetDateTime;

use crate::error::{Error, ErrorKind};
use crate::facts::pull_request_content::{
    NewThreadTarget, Submission, ThreadAction, Viewed, ViewedAction, ViewedSnapshot,
};
use crate::facts::pull_requests::{PullRequestFacts, SubmitEvent, SubmitTarget};
use crate::facts::unsent::PostedId;
use crate::facts::unsent::{UnsentPlace, UnsentRevision};
use crate::fetching::Item;
use crate::github::GitHub;
use crate::github::pull_request_content::{PullRequestRead, ViewedRead};
use crate::latest::LatestReader;
use crate::login::Login;
use crate::repository::RepositoryName;
use crate::settings::SettingsView;
use crate::status::StatusBoard;
use crate::store::{OpenReader, Store, StoreReader};

use super::{
    SendFailure, WriteEnv, change_thread, change_viewed, discard_review, pending_review_id,
    post_comment, post_comment_now_thread, post_review_reply, post_review_thread, save_comment,
    save_discarded, save_item_edit, save_posted_edit, save_review_write, save_submitted,
    save_thread, save_viewed, start_pending_review, submit_review, update_issue_comment,
    update_item_with, update_review_comment, update_submitted_review_comment,
};

const FIXTURE_PR: u32 = 1173;
const FIXTURE_REPOSITORY: &str = "tsugiki/tsugiki";

/// A recording's scratch store, quiet board and settings, with the reader and store the write
/// environment reads and saves through. The scratch store is a file of the recording's own, so
/// the fixture's reads land in it and its writes take their names from it, as the live session's
/// would. The store and reader are `Option`s so dropping this value closes whatever it opened:
/// a recording whose write panics before [`record`] reaches its close must not leave the file
/// locked (#1389). `Store` has no `Drop` of its own, so this is the one place that owns closing.
struct Scratch {
    store: Option<Store>,
    reader: StoreReader,
    opened: Option<OpenReader>,
    settings: LatestReader<SettingsView>,
    board: StatusBoard,
}

impl Scratch {
    /// Opens the scratch store at `path` and the reader beside it.
    ///
    /// # Errors
    ///
    /// Returns an error when the store or reader can't open at `path`. A reader that fails to
    /// open closes the store it was opened beside, so the file is not left locked (#1389).
    fn open(path: &std::path::Path) -> Result<Self, Error> {
        let store = Store::open(path)?;
        let (to_open, reader) = crate::store::reader();
        Self::open_with(path, store, to_open, reader)
    }

    /// Opens the reader beside an already-open `store` at `path`. Split from `open` so a test
    /// can hand it a reader that fails where the same path would not (#1389).
    ///
    /// # Errors
    ///
    /// Returns the reader's error when it can't open, having closed `store` first.
    fn open_with(
        path: &std::path::Path,
        store: Store,
        to_open: crate::store::ReaderToOpen,
        reader: StoreReader,
    ) -> Result<Self, Error> {
        let opened = match to_open.open(path) {
            Ok(opened) => opened,
            Err(cause) => {
                store.close();
                return Err(cause);
            }
        };
        Ok(Self {
            store: Some(store),
            reader,
            opened: Some(opened),
            settings: crate::testing::listed(Vec::new()),
            board: StatusBoard::quiet(),
        })
    }

    /// The store, for the recording's saves. Set only between `open` and `close`.
    #[expect(
        clippy::expect_used,
        reason = "a recording that saves after closing its store has no answer worth an error"
    )]
    fn store(&self) -> &Store {
        self.store.as_ref().expect("the scratch store is open")
    }

    /// The write environment over this scratch store and `github`.
    #[expect(
        clippy::expect_used,
        reason = "a recording that writes after closing its store has no answer worth an error"
    )]
    fn env<'a>(&'a mut self, github: &'a GitHub) -> WriteEnv<'a> {
        let Self {
            store,
            settings,
            reader,
            board,
            ..
        } = self;
        WriteEnv {
            github,
            settings,
            store: store.as_ref().expect("the scratch store is open"),
            reader,
            board,
        }
    }

    /// Closes the reader and then the store, so the last connection to close removes the
    /// `-wal` and `-shm` files. Dropping a `Scratch` that was never closed closes it the same
    /// way, so a panic anywhere in the write still leaves the file unlocked (#1389).
    fn close(mut self) {
        self.close_inner();
    }

    /// Closes whatever is still open, reader first. Both `close` and `Drop` call it; whichever
    /// runs second finds nothing left to close.
    fn close_inner(&mut self) {
        if let Some(opened) = self.opened.take() {
            opened.close();
        }
        if let Some(store) = self.store.take() {
            store.close();
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        self.close_inner();
    }
}

/// The fixture PR proof: `tsugiki/tsugiki` #1173. Twelve recorders read it; the direct
/// submit records against another Repository, and `record` takes its item from its caller.
fn fixture_item() -> Result<Item, Error> {
    Ok(Item {
        repository: RepositoryName::parse(FIXTURE_REPOSITORY)?,
        number: FIXTURE_PR,
    })
}

/// A recording's pick: the part of its read its write needs.
type Pick<'a, Selection> = Box<dyn FnOnce(&PullRequestRead) -> Result<Selection, Error> + 'a>;

/// A recording's write: run its live writes for its pick and save the answers.
type Write<'a, Selection> =
    Box<dyn FnOnce(&mut Scratch, &Item, Selection) -> Result<(), Error> + 'a>;

/// One recording's parts: the item it reads, and the pick and write that carry its read
/// through the live path and save the answers.
struct Recording<'a, Selection> {
    item: Item,
    pick: Pick<'a, Selection>,
    write: Write<'a, Selection>,
}

/// Runs one recording end to end: read the recording's item at `github`, let its `pick` take
/// from the read what it needs, then open the scratch store at `path`, save the read into it,
/// and run its `write` through the write environment over the scratch store, which saves the
/// answers. A read or pick that fails leaves no new database at `path` — a database the
/// caller left there stands, untouched. The reader and store close when the write returns.
///
/// # Errors
///
/// Returns an error when the store can't open, when GitHub or the store fails while reading
/// or saving, or when the recording's own work fails.
fn record<Selection>(
    github: &GitHub,
    path: &std::path::Path,
    recording: Recording<'_, Selection>,
) -> Result<(), Error> {
    let item = &recording.item;
    let read = pr_read(github, item)?;
    let selection = (recording.pick)(&read)?;
    let mut scratch = Scratch::open(path)?;
    let result = (|| {
        let facts = (read.content.clone(), read.updated_at, read.merge.clone());
        let _ = scratch
            .store()
            .save_pull_request_read(&item.repository, item.number, facts)?;
        (recording.write)(&mut scratch, item, selection)
    })();
    scratch.close();
    result
}

/// Reads the recording's item's Conversation at `github`, as every recorder does.
///
/// # Errors
///
/// Returns an error when GitHub fails while reading.
fn pr_read(github: &GitHub, item: &Item) -> Result<PullRequestRead, Error> {
    github.pull_request_content(&item.repository, item.number)
}

/// Records a comment through the live write path on the repository's dedicated fixture PR.
///
/// # Errors
///
/// Returns an error when GitHub or the store fails while the comment is read, posted or saved on the
/// fixture PR.
pub fn record_fixture_comment(github: &GitHub, path: &std::path::Path) -> Result<(), Error> {
    record(
        github,
        path,
        Recording {
            item: fixture_item()?,
            pick: Box::new(|_read| Ok(())),
            write: Box::new(|scratch, item, ()| {
                let mut env = scratch.env(github);
                let comment = post_comment(
                    &mut env,
                    (item, "Conversation write fixture."),
                    |_, _| Ok(()),
                    |_, _| {},
                )
                .map_err(SendFailure::problem)?;
                save_comment(
                    scratch.store(),
                    item,
                    comment,
                    (None, OffsetDateTime::now_utc(), None),
                )
            }),
        },
    )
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
    record(
        github,
        path,
        Recording {
            item: fixture_item()?,
            pick: Box::new(|read| {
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
                Ok((thread, [first, second]))
            }),
            write: Box::new(|scratch, item, (thread, actions)| {
                for action in actions {
                    let state = {
                        let mut env = scratch.env(github);
                        change_thread(&mut env, item, &thread, action)
                            .map_err(SendFailure::problem)?
                    };
                    save_thread(scratch.store(), item, &state, OffsetDateTime::now_utc())?;
                }
                Ok(())
            }),
        },
    )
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
    record(
        github,
        path,
        Recording {
            item: fixture_item()?,
            pick: Box::new(|_read| Ok(())),
            write: Box::new(|scratch, item, ()| {
                let mut env = scratch.env(github);
                let accepted =
                    post_review_thread(&mut env, (item, &target, body), |_, _| Ok(()), |_, _| {})
                        .map_err(SendFailure::problem)?;
                let place = UnsentPlace::NewThread {
                    number: item.number,
                    target,
                };
                save_review_write(
                    scratch.store(),
                    item,
                    accepted,
                    (&place, UnsentRevision::new(1), OffsetDateTime::now_utc()),
                )
                .map(|_| ())
            }),
        },
    )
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
    record(
        github,
        path,
        Recording {
            item: fixture_item()?,
            pick: Box::new(|read| {
                read.content.head.clone().ok_or_else(|| {
                    Error::new(
                        ErrorKind::Conflict,
                        "The fixture PR has no head to comment on.",
                    )
                })
            }),
            write: Box::new(|scratch, item, commit_oid| {
                let mut env = scratch.env(github);
                let accepted = post_comment_now_thread(
                    &mut env,
                    (item, &commit_oid, &target, body),
                    |_, _| Ok(()),
                    |_, _| {},
                )
                .map_err(SendFailure::problem)?;
                let place = UnsentPlace::NewThread {
                    number: item.number,
                    target,
                };
                save_review_write(
                    scratch.store(),
                    item,
                    accepted,
                    (&place, UnsentRevision::new(1), OffsetDateTime::now_utc()),
                )
                .map(|_| ())
            }),
        },
    )
}

/// Records a reply to the fixture PR's first review thread through the live write path.
///
/// # Errors
///
/// Returns an error when the fixture PR has no review thread (`Conflict`), when no pending review exists
/// and one can't be started or saved, or when GitHub or the store fails while replying and saving.
pub fn record_fixture_review_reply(
    github: &GitHub,
    path: &std::path::Path,
    body: &str,
) -> Result<(), Error> {
    record(
        github,
        path,
        Recording {
            item: fixture_item()?,
            pick: Box::new(reply_pick),
            write: Box::new(move |scratch, item, selection| {
                reply_write(scratch, github, item, body, selection)
            }),
        },
    )
}

/// The reply recording's pick: the fixture PR's first review thread, with the Pending review
/// and head its write needs beside it.
///
/// # Errors
///
/// Returns an error when the fixture PR has no review thread (`Conflict`).
fn reply_pick(read: &PullRequestRead) -> Result<ReplySelection, Error> {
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
    Ok((
        thread,
        read.content.pending_review_id.clone(),
        read.content.head.clone(),
    ))
}

/// The reply recording's pick.
type ReplySelection = (
    crate::facts::pull_request_content::ThreadId,
    Option<crate::facts::pull_requests::NodeId>,
    Option<crate::facts::CommitSha>,
);

/// Replies with `body` in `selection`'s thread, starting a Pending review first when the read
/// had none, and saves the accepted reply.
///
/// # Errors
///
/// Returns an error when GitHub or the store fails while starting the review, replying or saving.
#[expect(
    clippy::too_many_arguments,
    reason = "one reply, its body and the pick it starts from: splitting it would scatter one send"
)]
fn reply_write(
    scratch: &mut Scratch,
    github: &GitHub,
    item: &Item,
    body: &str,
    (thread, pending_review, head): ReplySelection,
) -> Result<(), Error> {
    let review = if let Some(review) = pending_review.clone() {
        review
    } else {
        let review = {
            let mut env = scratch.env(github);
            start_pending_review(&mut env, item, head.as_ref(), |_, _| {})
                .map_err(SendFailure::problem)?
        };
        scratch
            .store()
            .save_pending_review_id((&item.repository, item.number), &review.id)?;
        review.id
    };
    let accepted = {
        let mut env = scratch.env(github);
        post_review_reply(
            &mut env,
            (item, Some(&review), &thread, body),
            |_, _| Ok(()),
            |_, _| {},
        )
        .map_err(SendFailure::problem)?
    };
    let place = UnsentPlace::Reply {
        number: item.number,
        thread: thread.clone(),
    };
    save_review_write(
        scratch.store(),
        item,
        accepted,
        (&place, UnsentRevision::new(1), OffsetDateTime::now_utc()),
    )
    .map(|_| ())
}

/// Records both file Viewed mutations through the live write path on the repository's dedicated fixture PR,
/// one after the other, leaving the fixture file's Viewed state as it started.
///
/// # Errors
///
/// Returns an error when the fixture PR has no complete Viewed snapshot or no file whose Viewed mark
/// can be restored (`Conflict`), or when GitHub or the store fails while toggling it and saving.
pub fn record_fixture_file_viewed(github: &GitHub, path: &std::path::Path) -> Result<(), Error> {
    record(
        github,
        path,
        Recording {
            item: fixture_item()?,
            pick: Box::new(|read| {
                let snapshot = match &read.viewed {
                    ViewedRead::Complete(snapshot) => snapshot.clone(),
                    ViewedRead::Unknown | ViewedRead::Partial(_) => {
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
                Ok((file, snapshot.head.clone(), snapshot, [first, second]))
            }),
            write: Box::new(|scratch, item, (file, head, snapshot, actions)| {
                save_viewed_snapshot(scratch.store(), item, snapshot.clone())?;
                for action in actions {
                    let state = {
                        let mut env = scratch.env(github);
                        change_viewed(&mut env, item, (&file, &head, action))
                            .map_err(SendFailure::problem)?
                    };
                    save_viewed(scratch.store(), item, (&file, &head, state))?;
                }
                Ok(())
            }),
        },
    )
}

/// Saves a read's Viewed snapshot into the scratch store. The recorder calls this by name, so
/// its `?` ends a call line. A lone `?` line counts unrun in the coverage gate (#1393).
fn save_viewed_snapshot(store: &Store, item: &Item, snapshot: ViewedSnapshot) -> Result<(), Error> {
    store.save_pull_request_viewed(&item.repository, item.number, snapshot)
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
    record(
        github,
        path,
        Recording {
            item: fixture_item()?,
            pick: Box::new(|_read| Ok(())),
            write: Box::new(|scratch, item, ()| {
                let review = pending_review_id(&scratch.reader, item)?;
                let mut env = scratch.env(github);
                let submitted = submit_review(
                    &mut env,
                    (item, &SubmitTarget::Pending { review }, event, body),
                    |_, _| Ok(()),
                    |_, _| {},
                )
                .map_err(SendFailure::problem)?;
                let place = UnsentPlace::SubmitSummary {
                    number: item.number,
                };
                save_submitted(
                    scratch.store(),
                    item,
                    submitted,
                    (&place, None, OffsetDateTime::now_utc()),
                )
                .map(|_| ())
            }),
        },
    )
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
    record(
        github,
        path,
        Recording {
            item: Item {
                repository: RepositoryName::parse("sergey-miryanov/gcmon")?,
                number: RECORDING_PR,
            },
            pick: Box::new(|read| {
                if read.content.pending_review_id.is_some() {
                    return Err(Error::new(
                        ErrorKind::Conflict,
                        "The recording PR already has a Pending review. Discard it on github.com first.",
                    ));
                }
                Ok(())
            }),
            write: Box::new(|scratch, item, ()| {
                let mut env = scratch.env(github);
                let submitted = submit_review(
                    &mut env,
                    (item, &SubmitTarget::New, event, body),
                    |_, _| Ok(()),
                    |_, _| {},
                )
                .map_err(SendFailure::problem)?;
                let place = UnsentPlace::SubmitSummary {
                    number: item.number,
                };
                save_submitted(
                    scratch.store(),
                    item,
                    submitted,
                    (&place, None, OffsetDateTime::now_utc()),
                )
                .map(|_| ())
            }),
        },
    )
}

/// Records a Discard of the fixture PR's Pending review through the live write path (#416). The
/// maintainer starts a Pending review on github.com first, as `record-submit-review` needs.
///
/// # Errors
///
/// Returns an error when the fixture PR has no known Pending review to discard (`Conflict`), or when
/// GitHub or the store fails while discarding it or saving the result.
pub fn record_fixture_discard(github: &GitHub, path: &std::path::Path) -> Result<(), Error> {
    record(
        github,
        path,
        Recording {
            item: fixture_item()?,
            pick: Box::new(|_read| Ok(())),
            write: Box::new(|scratch, item, ()| {
                let review = pending_review_id(&scratch.reader, item)?;
                {
                    let mut env = scratch.env(github);
                    discard_review(&mut env, (item, &review), |_, _| {})
                        .map_err(SendFailure::problem)?;
                }
                save_discarded(scratch.store(), item, &review, OffsetDateTime::now_utc())
            }),
        },
    )
}

/// Records an edit of a draft in the fixture PR's Pending review through the live write path (#417). The
/// maintainer starts a Pending review with a draft on github.com first, as `record-discard-review` needs.
///
/// # Errors
///
/// Returns an error when the fixture PR has no draft comment in its Pending review (`NotFound`), when
/// the store knows no Pending review for it yet (`Conflict`), or when GitHub or the store fails while
/// editing and saving it.
pub fn record_fixture_edit_draft(github: &GitHub, path: &std::path::Path) -> Result<(), Error> {
    const EDITED: &str = "Fixture edited draft.";
    record(
        github,
        path,
        Recording {
            item: fixture_item()?,
            pick: Box::new(|read| {
                read.content
                    .pending
                    .iter()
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
                    })
            }),
            write: Box::new(|scratch, item, draft| {
                let review = pending_review_id(&scratch.reader, item)?;
                let mut env = scratch.env(github);
                let accepted = update_review_comment(
                    &mut env,
                    (item, &review, &draft, EDITED),
                    |_, _| Ok(()),
                    |_, _| {},
                )
                .map_err(SendFailure::problem)?;
                let place = UnsentPlace::DraftEdit {
                    draft: draft.clone(),
                };
                save_review_write(
                    scratch.store(),
                    item,
                    accepted,
                    (&place, UnsentRevision::new(1), OffsetDateTime::now_utc()),
                )
                .map(|_| ())
            }),
        },
    )
}

/// Records an edit of a posted Conversation comment on the fixture PR through the live write path
/// (#1327, #1329). The comment is the viewer's own first Conversation comment among the last 30 the
/// fixture read returned; each run edits that real comment to "Fixture edited comment.".
///
/// # Errors
///
/// Returns an error when no Conversation comment by the viewer is among the last 30 the fixture read
/// returned (`NotFound`), or when GitHub or the store fails while editing and saving it.
pub fn record_fixture_edit_posted(github: &GitHub, path: &std::path::Path) -> Result<(), Error> {
    const EDITED: &str = "Fixture edited comment.";
    record(
        github,
        path,
        Recording {
            item: fixture_item()?,
            pick: Box::new(|read| {
                Ok(read
                    .content
                    .conversation
                    .comments
                    .iter()
                    .filter_map(|comment| {
                        comment
                            .node
                            .clone()
                            .map(|node| (comment.comment.author.clone(), node))
                    })
                    .collect::<Vec<(Option<Login>, PostedId)>>())
            }),
            write: Box::new(|scratch, item, candidates| {
                let viewer = github.viewer()?;
                let comment = candidates
                    .into_iter()
                    .find_map(|(author, node)| (author.as_ref() == Some(&viewer.login)).then_some(node))
                    .ok_or_else(|| {
                        Error::new(
                            ErrorKind::NotFound,
                            "No Conversation comment by the viewer is among the fixture PR's last 30 comments. \
                             Post one on the fixture PR first.",
                        )
                    })?;
                let mut env = scratch.env(github);
                let accepted = update_issue_comment(
                    &mut env,
                    (item, &comment, EDITED),
                    |_, _| Ok(()),
                    |_, _| {},
                )
                .map_err(SendFailure::problem)?;
                let place = UnsentPlace::PostedEdit {
                    comment: comment.clone(),
                };
                save_posted_edit(
                    scratch.store(),
                    item,
                    accepted,
                    (&place, UnsentRevision::new(1), OffsetDateTime::now_utc()),
                )
            }),
        },
    )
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
pub fn record_fixture_edit_submitted(github: &GitHub, path: &std::path::Path) -> Result<(), Error> {
    const EDITED: &str = "Fixture edited submitted comment.";
    record(
        github,
        path,
        Recording {
            item: fixture_item()?,
            pick: Box::new(|read| {
                Ok(read
                    .content
                    .reviews
                    .iter()
                    .flat_map(|review| review.threads.iter())
                    .flat_map(|thread| thread.comments.iter())
                    .filter(|comment| comment.submission == Submission::Submitted)
                    .filter_map(|comment| {
                        comment
                            .posted
                            .clone()
                            .map(|posted| (comment.comment.author.clone(), posted))
                    })
                    .collect::<Vec<(Option<Login>, PostedId)>>())
            }),
            write: Box::new(|scratch, item, candidates| {
                let viewer = github.viewer()?;
                let comment = candidates
                    .into_iter()
                    .find_map(|(author, posted)| (author.as_ref() == Some(&viewer.login)).then_some(posted))
                    .ok_or_else(|| {
                        Error::new(
                            ErrorKind::NotFound,
                            "No submitted review comment by the viewer is among the fixture PR's last 100 \
                             Reviews and last 100 threads. Submit one on the fixture PR first.",
                        )
                    })?;
                let mut env = scratch.env(github);
                let accepted = update_submitted_review_comment(
                    &mut env,
                    (item, &comment, EDITED),
                    |_, _| Ok(()),
                    |_, _| {},
                )
                .map_err(SendFailure::problem)?;
                let place = UnsentPlace::SubmittedEdit {
                    comment: comment.clone(),
                };
                save_review_write(
                    scratch.store(),
                    item,
                    accepted,
                    (&place, UnsentRevision::new(1), OffsetDateTime::now_utc()),
                )
                .map(|_| ())
            }),
        },
    )
}

/// Records an edit of the fixture PR's title and description through the live write path (#1328): it
/// changes both, records that answer, then changes them back, so the fixture PR reads as it did. The
/// restoring edit goes through `restore`, which the recording caller gives a transport that records
/// nothing, since one recording is kept per operation.
///
/// # Errors
///
/// Returns an error when GitHub or the store fails while editing and saving the title and description.
pub fn record_fixture_edit_item(
    github: &GitHub,
    restore: &GitHub,
    path: &std::path::Path,
) -> Result<(), Error> {
    const EDITED_TITLE: &str = "Permanent GitHub write fixture for tests (edited)";
    const EDITED_BODY: &str = "Fixture edited description.";
    const ORIGINAL_TITLE: &str = "Permanent GitHub write fixture for tests";
    record(
        github,
        path,
        Recording {
            item: fixture_item()?,
            pick: Box::new(|read| Ok(read.content.conversation.body.clone())),
            write: Box::new(move |scratch, item, original_body| {
                edit_item_write(
                    scratch,
                    github,
                    restore,
                    item,
                    (EDITED_TITLE, EDITED_BODY, ORIGINAL_TITLE),
                    original_body,
                )
            }),
        },
    )
}

/// Edits `item`'s title and body to `edited`'s pair through `github` and saves the accepted
/// edit at revision 1, then edits them back to the original title and body (the title from
/// `edited`'s third element, the body `original_body`) through `restore` and saves that at
/// revision 2. Both halves are inlined here, one scenario kept together.
///
/// # Errors
///
/// Returns an error when GitHub or the store fails while editing or saving either half.
#[expect(
    clippy::too_many_arguments,
    reason = "one edit, its save and its restore: splitting it would scatter one scenario"
)]
fn edit_item_write(
    scratch: &mut Scratch,
    github: &GitHub,
    restore: &GitHub,
    item: &Item,
    edited: (&str, &str, &str),
    original_body: String,
) -> Result<(), Error> {
    let (edited_title, edited_body, original_title) = edited;
    let facts = vec![PullRequestFacts {
        title: original_title.to_owned(),
        ..crate::testing::pr_facts(item.number)
    }];
    scratch
        .store()
        .save_pull_requests(&item.repository, facts)?;
    let title_place = UnsentPlace::ItemTitle {
        number: item.number,
    };
    let body_place = UnsentPlace::ItemBody {
        number: item.number,
    };
    let mut env = scratch.env(github);
    let accepted = update_item_with(
        &mut env,
        (item, Some(edited_title), Some(edited_body)),
        (edited_title, edited_body),
        |_, _| Ok(()),
        |_, _| {},
    )
    .map_err(SendFailure::problem)?;
    let one = UnsentRevision::new(1);
    let store = scratch.store();
    let (title, body) = (&title_place, &body_place);
    let now = OffsetDateTime::now_utc();
    save_item_edit(store, item, accepted, title, one, body, one, now)?;
    let mut env = scratch.env(restore);
    let restored = update_item_with(
        &mut env,
        (item, Some(original_title), Some(original_body.as_str())),
        (original_title, original_body.as_str()),
        |_, _| Ok(()),
        |_, _| {},
    )
    .map_err(SendFailure::problem)?;
    let two = UnsentRevision::new(2);
    let store = scratch.store();
    let (title, body) = (&title_place, &body_place);
    let now = OffsetDateTime::now_utc();
    save_item_edit(store, item, restored, title, two, body, two, now)
}

#[cfg(test)]
mod tests;
