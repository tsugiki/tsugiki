//! The one way a write reaches GitHub (#914). It goes to a Repository no reason holds Read-only, the user's
//! choice or the token's mark, which it works out from the settings in force and the store as the write goes
//! out, and it names the item by the ID the store keeps for that number in that Repository.

use serde::de::DeserializeOwned;

use crate::error::{Error, ErrorKind};
use crate::fetching::Item;
use crate::github::in_flight::Asking;
use crate::github::issue_content::{ADDED_COMMENT, AddedComment};
use crate::github::{GitHub, Selection, ToItem};
use crate::latest::LatestReader;
use crate::read_only::{ReadOnly, Unwritable, WritableRepository};
use crate::repository::RepositoryName;
use crate::repository_settings::RepositorySettings;
use crate::settings::SettingsView;
use crate::store::{Store, StoreReader};

/// A write to item `number` of `repository`, whose payload asks for `selection`.
pub struct ItemWrite<'a> {
    pub repository: RepositoryName,
    pub number: u32,
    pub write: ToItem,
    pub selection: Selection<'a>,
}

/// The reasons that hold `repository` Read-only, from its settings and the store's mark, in no order: what
/// its state shows, and what refuses a write to it.
pub(crate) fn read_only_reasons(
    repository: &RepositorySettings,
    reader: &StoreReader,
) -> Result<Vec<ReadOnly>, Error> {
    let token = reader
        .token_cant_write(&repository.name)?
        .then_some(ReadOnly::Token);
    Ok([repository.chosen_read_only(), token]
        .into_iter()
        .flatten()
        .collect())
}

/// Sends `item_write` through `github`, and reads its answer as a read's. It reads the Repository's settings
/// from `settings` and its mark from `reader` as it sends, so a choice or a mark made since a control showed
/// Send counts. A Read-only Repository refuses the write before anything goes, as GitHub refuses one, so the
/// text stays in the composer with the reason. So does an item whose ID the store doesn't hold yet.
pub(crate) fn send<D: DeserializeOwned>(
    github: &GitHub,
    settings: &LatestReader<SettingsView>,
    reader: &StoreReader,
    item_write: ItemWrite<'_>,
) -> Result<D, Error> {
    github.space_writes();
    let ItemWrite {
        repository,
        number,
        write,
        selection,
    } = item_write;
    let in_force = settings.read(|view| view.repository(repository.clone()));
    let reasons = read_only_reasons(&in_force, reader)?;
    // A Read-only Repository says so before the store is asked for the item, so a failed read can't hide it.
    let subject = if reasons.is_empty() {
        reader.node_id(&repository, number)?
    } else {
        None
    };
    #[expect(
        clippy::disallowed_methods,
        reason = "the one caller clippy.toml allows, with the reasons read from the settings in force and the \
                  store just now"
    )]
    let writable = WritableRepository::new(repository.clone(), subject, reasons);
    let writable = writable.map_err(|why| refused(why, &repository, number))?;
    github.write(writable, write, selection)
}

/// Sends a Conversation comment, and acknowledges it after the Store has kept GitHub's answer.
pub(super) fn post_comment(
    github: &GitHub,
    settings: &LatestReader<SettingsView>,
    reader: &StoreReader,
    store: &Store,
    item: &Item,
    body: String,
) -> Result<(), Error> {
    let Item { repository, number } = item;
    let asked = Asking::Comment {
        repository: repository.clone(),
        number: *number,
    };
    let added: AddedComment = github.asking(asked, || {
        send(
            github,
            settings,
            reader,
            ItemWrite {
                repository: repository.clone(),
                number: *number,
                write: ToItem::AddComment { body },
                selection: ADDED_COMMENT,
            },
        )
    })?;
    store
        .save_accepted_comment(repository, *number, added.comment()?)
        .map_err(|problem| {
            Error::new(
                ErrorKind::WriteOutcomeUnknown,
                &format!("GitHub accepted the comment. {}", problem.message),
            )
        })
}

/// The error of a write to item `number` of `repository` that Tsugiki didn't send, for `why`.
fn refused(why: Unwritable, repository: &RepositoryName, number: u32) -> Error {
    let (kind, why) = match why {
        Unwritable::ReadOnly(ReadOnly::Chosen) => (
            ErrorKind::WriteRefused,
            format!("you chose Read-only in {repository}'s settings"),
        ),
        Unwritable::ReadOnly(ReadOnly::Token) => (
            ErrorKind::WriteRefused,
            format!("your token can't write to {repository}"),
        ),
        // Tsugiki's copy is behind what the write needs, and GitHub may well have the item.
        Unwritable::Unread => (
            ErrorKind::Conflict,
            format!(
                "it hasn't read #{number} of {repository} from GitHub yet. Open it again, and send once it \
                 has"
            ),
        ),
    };
    Error::new(kind, &format!("Tsugiki sent nothing, as {why}."))
}

/// Records a comment through the live write path on the repository's dedicated fixture PR.
#[cfg(any(test, feature = "testing"))]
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
    let result = store
        .save_issue_content(&item.repository, item.number, content.conversation)
        .and_then(|()| {
            post_comment(
                github,
                &settings,
                &reader,
                &store,
                &item,
                "Conversation write fixture.".to_owned(),
            )
        });
    open.close();
    store.close();
    result
}

#[cfg(test)]
mod tests;
