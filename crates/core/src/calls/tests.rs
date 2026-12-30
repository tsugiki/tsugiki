use std::fs;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use serde_json::json;
use tsugiki_test_git::run_git;

use super::*;
use crate::definitions::Sources;
use crate::diff::testing::Mirrored;
use crate::facts::pull_requests::PrHead;
use crate::fetching::testing::{handle_with_headless, named};
use crate::fetching::{Fetched, Headless, Item, NoHead, SessionMessage};
use crate::latest::{self, LatestWriter};
use crate::mirror::HeardRequests;
use crate::mirror_source::MirrorSources;
use crate::read_only::{ReadOnly, TokenSeen};
use crate::repository_settings::RepositorySettings;
use crate::settings::SettingsFiles;
use crate::status::{Account, ItemUnread};
use crate::store::testing::OpenStore;
use crate::testing::{cpython, cpython_settings, gcmon, listing, one_folder, temp_path};
use crate::token::TokenKind;
use crate::workbench::pr_files::testing::World;

/// PR 7's world, settings that list its Repository, and the queues and language servers its calls ask,
/// which only listen, with the writer of what the settings say and the PRs whose Conversation named no
/// head.
struct Setup {
    world: World,
    settings: LatestWriter<SettingsView>,
    view: LatestReader<SettingsView>,
    headless: Headless,
    fetching: Fetching,
    session: Receiver<SessionMessage>,
    heard: HeardRequests,
    definitions: Definitions,
    accepted: AcceptedDiffs,
    opened: Receiver<(RepositoryName, LookupAt, Vec<String>)>,
}

impl Setup {
    fn new(name: &str) -> Self {
        let (fetching, session, heard, headless) = handle_with_headless();
        let (definitions, opened) = Definitions::recording(sources());
        let world = World::new(&format!("calls-{name}"));
        let (settings, view) = latest::channel(listing(vec![
            crate::workbench::testing::ViewWorld::settings(),
        ]));
        Self {
            world,
            settings,
            view,
            headless,
            fetching,
            session,
            heard,
            definitions,
            accepted: AcceptedDiffs::default(),
            opened,
        }
    }

    fn work(&self) -> PullRequestWork<'_> {
        PullRequestWork {
            sources: Ok(self.world.sources()),
            settings: self.view.clone(),
            fetching: &self.fetching,
            definitions: &self.definitions,
            accepted: &self.accepted,
        }
    }

    /// What PR 7's Files tab shows.
    fn pr_files(&self) -> Option<PrFiles> {
        self.work().pr_files(&World::repository(), 7).unwrap()
    }

    /// The PRs whose Conversations the session was asked to read.
    fn conversations_read(&self) -> Vec<u32> {
        (self.session.try_iter())
            .filter_map(|message| match message {
                SessionMessage::Fetch(Fetched::PullRequest(item)) => Some(item.number),
                SessionMessage::Fetch(Fetched::Issue(_))
                | SessionMessage::Screen(_)
                | SessionMessage::Stop
                | SessionMessage::Check { .. }
                | SessionMessage::FetchUnstored { .. }
                | SessionMessage::Search(_)
                | SessionMessage::FillPlaceholders { .. }
                | SessionMessage::FilterSearch { .. }
                | SessionMessage::ShowMuted { .. }
                | SessionMessage::Undo { .. }
                | SessionMessage::ClearUndo
                | SessionMessage::Sync { .. }
                | SessionMessage::Refresh
                | SessionMessage::Write(_)
                | SessionMessage::SettingsChanged(..)
                | SessionMessage::Mark { .. }
                | SessionMessage::Patched(..)
                | SessionMessage::Saved(_)
                | SessionMessage::DisplayedPullRequests { .. } => None,
            })
            .collect()
    }

    fn finish(self) {
        self.world.finish();
    }
}

/// The status board's copy of `account`, with the gate open, and its writer.
fn shown(account: Account) -> (LatestWriter<Shown>, LatestReader<Shown>) {
    latest::channel(Shown {
        account,
        points_back: None,
    })
}

#[test]
fn a_repository_s_state_says_whether_the_token_can_write_there_and_whether_github_answers() {
    let root = temp_path("calls-repository-state");
    fs::create_dir_all(&root).unwrap();
    let folders = one_folder(&root);
    let settings = SettingsOwner::start(Ok(SettingsFiles::load(folders.clone())));
    let (fetching, _session, _heard, _headless) = handle_with_headless();
    let db = OpenStore::new("calls-repository-state-store");
    let online = Account::Online {
        login: Login::new("octocat"),
    };
    let (mut status, copy) = shown(online);
    let parts = CallParts {
        folders: Ok(folders),
        settings,
        definitions: no_servers(),
    };
    let calls = Calls::launched(
        fetching,
        (db.reader.clone(), db.unsent_writer.clone()),
        copy,
        parts,
    );
    let token = TokenSeen {
        kind: TokenKind::Classic,
        expires: None,
    };
    assert!(db.store.mark_read_only(token, &gcmon()).unwrap());

    let writable = calls.repository_state(&cpython()).unwrap();
    let read_only = calls.repository_state(&gcmon()).unwrap();
    status.set(&Shown {
        account: Account::Offline,
        points_back: None,
    });
    let offline = calls.repository_state(&cpython()).unwrap();
    db.close();

    assert_eq!(writable, RepositoryState::new([], Connection::Online));
    assert_eq!(
        read_only,
        RepositoryState::new([ReadOnly::Token], Connection::Online)
    );
    assert_eq!(offline, RepositoryState::new([], Connection::Offline));
}

#[test]
fn a_repository_s_state_gives_the_users_choice_of_read_only_and_the_tokens_each_as_a_reason() {
    let root = temp_path("calls-repository-state-chosen");
    fs::create_dir_all(&root).unwrap();
    let folders = one_folder(&root);
    let text = "[[repositories]]\nname = \"python/cpython\"\nread_only = true\n\n\
                [[repositories]]\nname = \"some-maintainer/gcmon\"\nread_only = true\n";
    fs::write(folders.settings_file(), text).unwrap();
    let settings = SettingsOwner::start(Ok(SettingsFiles::load(folders.clone())));
    let (fetching, _session, _heard, _headless) = handle_with_headless();
    let db = OpenStore::new("calls-repository-state-chosen-store");
    let online = Account::Online {
        login: Login::new("octocat"),
    };
    let (_status, copy) = shown(online);
    let parts = CallParts {
        folders: Ok(folders),
        settings,
        definitions: no_servers(),
    };
    let calls = Calls::launched(
        fetching,
        (db.reader.clone(), db.unsent_writer.clone()),
        copy,
        parts,
    );
    let token = TokenSeen {
        kind: TokenKind::Classic,
        expires: None,
    };
    assert!(db.store.mark_read_only(token, &gcmon()).unwrap());

    let chosen = calls.repository_state(&cpython()).unwrap();
    let both = calls.repository_state(&gcmon()).unwrap();
    db.close();

    let reasons = |reasons: Vec<ReadOnly>| RepositoryState::new(reasons, Connection::Online);
    assert_eq!(chosen, reasons(vec![ReadOnly::Chosen]));
    assert_eq!(both, reasons(vec![ReadOnly::Chosen, ReadOnly::Token]));
}

/// The language servers' sources, with no server to start and no Lookup checkout.
fn sources() -> Sources {
    Sources {
        checkout: Box::new(|_| None),
        servers: Box::new(|_| None),
        idle: Box::new(|| Duration::from_secs(3600)),
        changed: Box::new(|_| {}),
    }
}

/// The language servers' thread, with no server to start and no Lookup checkout.
fn no_servers() -> Definitions {
    Definitions::start(sources())
}

/// What `messages` asked the session to sync and which settings they handed it, in words, in order.
fn synced_and_saved(messages: &Receiver<SessionMessage>) -> Vec<String> {
    (messages.try_iter())
        .filter_map(|message| match message {
            SessionMessage::Sync { repository } => Some(format!("sync {repository}")),
            SessionMessage::SettingsChanged(save) => {
                let filters = |settings: &RepositorySettings| settings.filters.len();
                let replaced = save.replaced().map(filters);
                Some(format!(
                    "{} saved by {:?}, {} Filter in place of {replaced:?}",
                    save.saved().name,
                    save.by(),
                    filters(save.saved())
                ))
            }
            SessionMessage::Fetch(_)
            | SessionMessage::Screen(_)
            | SessionMessage::Stop
            | SessionMessage::Check { .. }
            | SessionMessage::FetchUnstored { .. }
            | SessionMessage::Search(_)
            | SessionMessage::FillPlaceholders { .. }
            | SessionMessage::FilterSearch { .. }
            | SessionMessage::ShowMuted { .. }
            | SessionMessage::Undo { .. }
            | SessionMessage::ClearUndo
            | SessionMessage::Refresh
            | SessionMessage::Write(_)
            | SessionMessage::Mark { .. }
            | SessionMessage::Patched(..)
            | SessionMessage::Saved(_)
            | SessionMessage::DisplayedPullRequests { .. } => None,
        })
        .collect()
}

#[test]
fn the_handle_syncs_the_open_repository_and_clones_its_mirror_first_and_hands_the_session_each_save()
 {
    let root = crate::testing::temp_path("calls-launch");
    fs::create_dir_all(&root).unwrap();
    let folders = crate::testing::one_folder(&root);
    let two = "[[repositories]]\nname = \"a/b\"\n\n[[repositories]]\nname = \"c/d\"\n";
    fs::write(folders.settings_file(), two).unwrap();
    let settings = SettingsOwner::start(Ok(SettingsFiles::load(folders.clone())));
    let (fetching, session, heard, _headless) = handle_with_headless();
    let db = OpenStore::new("calls-launch-store");
    let parts = CallParts {
        folders: Ok(folders.clone()),
        settings,
        definitions: no_servers(),
    };

    let calls = Calls::launched(
        fetching,
        (db.reader.clone(), db.unsent_writer.clone()),
        shown(Account::Connecting).1,
        parts,
    );
    let at_launch = (synced_and_saved(&session), heard.clones());
    // The first hand edit since launch gives c/d a Filter, and adds e/f.
    let filter = "\n[[repositories.filters]]\nname = \"Bugs\"\nquery = \"label:bug\"\n";
    let added = "\n[[repositories]]\nname = \"e/f\"\n";
    fs::write(folders.settings_file(), format!("{two}{filter}{added}")).unwrap();
    let reread = calls.reread_settings().map(|loaded| loaded.problems.len());
    let after_edit = synced_and_saved(&session);
    db.close();

    let (synced, clones) = at_launch;
    assert_eq!(synced, ["sync a/b"]);
    let names: Vec<String> = clones.iter().map(ToString::to_string).collect();
    assert_eq!(
        names,
        ["a/b", "a/b", "c/d"],
        "the open one's clone goes next"
    );
    assert_eq!(reread.unwrap(), 0, "no problems in the files");
    // A Repository without Filters reads as having the two starter Filters.
    assert_eq!(
        after_edit,
        [
            "c/d saved by HandEdit, 1 Filter in place of Some(2)",
            "e/f saved by HandEdit, 2 Filter in place of None",
        ]
    );
}

#[test]
fn the_window_tells_the_session_what_the_user_did_with_an_item_and_with_itself() {
    let root = crate::testing::temp_path("calls-screen");
    fs::create_dir_all(&root).unwrap();
    let folders = crate::testing::one_folder(&root);
    let settings = SettingsOwner::start(Ok(SettingsFiles::load(folders.clone())));
    let (fetching, session, _heard, _headless) = handle_with_headless();
    let db = OpenStore::new("calls-screen-store");
    let parts = CallParts {
        folders: Ok(folders),
        settings,
        definitions: no_servers(),
    };
    let calls = Calls::launched(
        fetching,
        (db.reader.clone(), db.unsent_writer.clone()),
        shown(Account::Connecting).1,
        parts,
    );
    let cpython = || RepositoryName::parse("python/cpython").unwrap();

    calls.window_loaded();
    calls.open_issue(cpython(), 7);
    calls.hide_item(cpython(), 7);
    calls.window_hidden();
    calls.window_shown();
    calls.show_item(cpython(), 7);
    calls.close_item(cpython(), 7);
    db.close();

    let heard: Vec<String> = session.try_iter().map(named).collect();
    assert_eq!(
        heard,
        [
            "window loaded",
            "Issue #7",
            "opened Issue #7",
            "hid #7",
            "window hid",
            "window showed",
            "showed #7",
            "closed #7",
        ]
    );
}

#[test]
fn saving_a_filter_appends_it_off_the_workbench_and_starts_its_search_ahead_of_the_sync() {
    let root = crate::testing::temp_path("calls-save-filter");
    fs::create_dir_all(&root).unwrap();
    let folders = crate::testing::one_folder(&root);
    let before = "[[repositories]]\nname = \"python/cpython\"\n";
    fs::write(folders.settings_file(), before).unwrap();
    let settings = SettingsOwner::start(Ok(SettingsFiles::load(folders.clone())));
    let (fetching, session, _heard, _headless) = handle_with_headless();
    let db = OpenStore::new("calls-save-filter-store");
    let parts = CallParts {
        folders: Ok(folders.clone()),
        settings,
        definitions: no_servers(),
    };
    let calls = Calls::launched(
        fetching,
        (db.reader.clone(), db.unsent_writer.clone()),
        shown(Account::Connecting).1,
        parts,
    );

    let name = "Needs review".to_owned().try_into().unwrap();
    let query = "review-requested:@me is:open"
        .to_owned()
        .try_into()
        .unwrap();
    calls.save_filter(cpython(), name, query).unwrap();
    let heard: Vec<String> = session.try_iter().map(named).collect();
    let after = fs::read_to_string(folders.settings_file()).unwrap();
    let reloaded = SettingsFiles::load(folders);
    let saved = &reloaded.loaded().settings.repositories[0].filters[2];
    db.close();

    // The save reaches the session before the demand that searches the new Filter, so the search the
    // session starts reads the Filter from the settings.
    assert_eq!(
        heard,
        [
            "other",
            "switch",
            "filter search review-requested:@me is:open"
        ]
    );
    assert!(
        after.contains(
            "[[repositories.filters]]\nname = \"Needs review\"\nquery = \
             \"review-requested:@me is:open\"\n"
        ),
        "{after}"
    );
    assert_eq!(saved.on_workbench, OnWorkbench::Off);
}

#[test]
fn a_fetch_of_an_unstored_item_asks_the_session_and_is_offline_once_it_drops_the_reply() {
    let calls = Setup::new("fetch-unstored");
    let fetching = calls.fetching.clone();
    let repository = World::repository();

    let asking = std::thread::spawn(move || fetching.fetch_unstored(repository, 12));
    let heard = named(calls.session.recv_timeout(Duration::from_secs(10)).unwrap());
    let answer = asking.join().unwrap();

    calls.finish();
    assert_eq!(heard, "fetch #12");
    assert_eq!(
        answer,
        ItemFetch::Unfetched {
            why: ItemUnfetched::Offline
        }
    );
}

#[test]
fn a_fill_of_inbox_placeholders_sends_their_numbers_to_the_session() {
    let calls = Setup::new("fill-placeholders");
    let fetching = calls.fetching.clone();
    let repository = World::repository();

    let asking = std::thread::spawn(move || fetching.fill_placeholders(repository, vec![7, 8]));
    let heard = named(calls.session.recv_timeout(Duration::from_secs(10)).unwrap());
    let answer = asking.join().unwrap();

    calls.finish();
    assert_eq!(heard, "fill placeholders [7, 8]");
    assert!(answer.is_err(), "the session dropped the reply");
}

#[test]
fn opening_a_pr_puts_it_on_screen_once_its_conversation_is_asked_for() {
    let calls = Setup::new("open-on-screen");
    let missing = Error::new(ErrorKind::NotFound, "No folder for the mirrors.");
    let work = PullRequestWork {
        sources: Err(missing),
        ..calls.work()
    };

    let opened = work.open_pull_request(&World::repository(), 7);

    let heard: Vec<String> = calls.session.try_iter().map(named).collect();
    assert!(opened.is_err(), "{opened:?}");
    assert_eq!(heard, ["PR #7", "opened PR #7"]);
    calls.finish();
}

/// PR 7's head at a commit no mirror holds.
fn elsewhere() -> PrHead {
    PrHead {
        number: 7,
        commit: CommitSha::parse(&"3".repeat(40)).unwrap(),
        target_branch: "main".to_owned(),
    }
}

#[test]
fn the_files_tab_of_a_pr_whose_head_tsugiki_doesnt_know_reads_its_conversation() {
    let calls = Setup::new("no-head");
    let mirrored = Mirrored::new("calls-no-head");
    calls.world.mirrors(&mirrored);
    calls.world.has_pr(None, "main");

    let files = calls.pr_files();

    assert!(
        matches!(files, Some(PrFiles::FindingHead { .. })),
        "{files:?}"
    );
    assert_eq!(
        serde_json::to_value(files).unwrap(),
        json!({ "state": "finding_head" })
    );
    assert_eq!(calls.conversations_read(), [7]);
    assert_eq!(calls.heard.clones(), [], "the mirror is there");
    assert_eq!(calls.heard.asked(), ["python/cpython awaits #7"]);
    calls.finish();
}

#[test]
fn the_files_tab_of_a_head_the_mirror_lacks_fetches_it_first() {
    let calls = Setup::new("missing");
    let mirrored = Mirrored::new("calls-missing");
    calls.world.mirrors(&mirrored);
    calls.world.has_pr(Some(elsewhere().commit), "main");

    let files = calls.pr_files();

    assert!(matches!(files, Some(PrFiles::Fetching { .. })), "{files:?}");
    assert_eq!(calls.heard.firsts(), [(World::repository(), elsewhere())]);
    assert_eq!(calls.conversations_read(), [0_u32; 0]);
    calls.finish();
}

#[test]
fn the_files_tab_of_a_head_the_mirror_holds_shows_its_diff_without_moving_the_checkout() {
    let calls = Setup::new("held");
    let mirrored = Mirrored::new("calls-held");
    calls.world.mirrors(&mirrored);
    calls.world.has_pr(Some(mirrored.head.clone()), "main");

    let files = calls.pr_files();

    assert_eq!(calls.heard.look_ups(), []);
    assert_eq!(calls.heard.asked(), ["python/cpython opened #7"]);
    assert!(calls.opened.try_iter().next().is_none());
    let shown = serde_json::to_value(&files).unwrap();
    assert_eq!(
        (&shown["state"], &shown["head"], &shown["threads"]),
        (
            &json!("ready"),
            &json!(mirrored.head.as_str()),
            &json!({ "kind": "shown", "threads": [] })
        ),
        "the diff's fields sit beside the state, as the window reads them"
    );
    calls.finish();
}

#[test]
fn accepting_a_diff_moves_the_checkout_and_opens_the_language_servers_files_from_it() {
    let calls = Setup::new("accept-diff");
    let repository = World::repository();
    let base = CommitSha::parse(&"a".repeat(40)).unwrap();
    let head = CommitSha::parse(&"b".repeat(40)).unwrap();
    let files = ["Tools/shop.py", "Lib/os.py", "README.rst"].map(str::to_owned);

    calls.work().accept_diff(AcceptedDiff {
        sequence: 1,
        repository: repository.clone(),
        base: base.clone(),
        head: head.clone(),
        files: files.to_vec(),
    });

    let at = LookupAt {
        base: base.clone(),
        head: head.clone(),
    };
    assert_eq!(calls.heard.look_ups(), [(repository.clone(), at.clone())]);
    assert_eq!(
        calls.opened.try_iter().collect::<Vec<_>>(),
        [(
            repository,
            at,
            ["Tools/shop.py".to_owned(), "Lib/os.py".to_owned()].to_vec()
        )]
    );
    calls.finish();
}

#[test]
fn a_late_accepted_diff_cannot_move_the_checkout_or_the_language_servers_back() {
    let calls = Setup::new("accept-diff-late");
    let repository = World::repository();
    let sha = |letter: char| CommitSha::parse(&letter.to_string().repeat(40)).unwrap();
    let (newer, older) = (
        LookupAt {
            base: sha('b'),
            head: sha('c'),
        },
        LookupAt {
            base: sha('a'),
            head: sha('d'),
        },
    );

    calls.work().accept_diff(AcceptedDiff {
        sequence: 2,
        repository: repository.clone(),
        base: newer.base.clone(),
        head: newer.head.clone(),
        files: vec!["Lib/new.py".to_owned()],
    });
    calls.work().accept_diff(AcceptedDiff {
        sequence: 1,
        repository: repository.clone(),
        base: older.base.clone(),
        head: older.head.clone(),
        files: vec!["Lib/old.py".to_owned()],
    });

    assert_eq!(
        calls.heard.look_ups(),
        [(repository.clone(), newer.clone())]
    );
    assert_eq!(
        calls.opened.try_iter().collect::<Vec<_>>(),
        [(repository, newer, vec!["Lib/new.py".to_owned()])]
    );
    calls.finish();
}

#[test]
fn a_window_loaded_afresh_accepts_its_first_diff_again() {
    let root = crate::testing::temp_path("calls-reload");
    fs::create_dir_all(&root).unwrap();
    let folders = crate::testing::one_folder(&root);
    let settings = SettingsOwner::start(Ok(SettingsFiles::load(folders.clone())));
    let (fetching, _session, heard, _headless) = handle_with_headless();
    let db = OpenStore::new("calls-reload-store");
    let parts = CallParts {
        folders: Ok(folders),
        settings,
        definitions: no_servers(),
    };
    let calls = Calls::launched(
        fetching,
        (db.reader.clone(), db.unsent_writer.clone()),
        shown(Account::Connecting).1,
        parts,
    );
    let repository = RepositoryName::parse("python/cpython").unwrap();
    let sha = |letter: char| CommitSha::parse(&letter.to_string().repeat(40)).unwrap();
    let accept = |sequence, head| {
        calls.accept_diff(AcceptedDiff {
            sequence,
            repository: repository.clone(),
            base: sha('a'),
            head: sha(head),
            files: vec!["Lib/new.py".to_owned()],
        });
    };

    accept(2, 'b');
    calls.window_loaded();
    accept(1, 'c');
    db.close();

    let at = |head| LookupAt {
        base: sha('a'),
        head: sha(head),
    };
    assert_eq!(
        heard.look_ups(),
        [(repository.clone(), at('b')), (repository.clone(), at('c'))]
    );
}

#[test]
fn the_files_tab_of_a_moved_head_shows_the_diff_before_and_fetches_the_newer_first() {
    let calls = Setup::new("moved");
    let mirrored = Mirrored::new("calls-moved");
    let older = mirrored.head.clone();
    run_git(
        &mirrored.mirror,
        &["update-ref", "refs/tsugiki/pull/7/head", older.as_str()],
    );
    calls.world.mirrors(&mirrored);
    calls.world.has_pr(Some(elsewhere().commit), "main");

    let files = calls.pr_files();

    let Some(PrFiles::Ready { diff, threads, .. }) = files else {
        panic!("no diff in {files:?}");
    };
    assert_eq!(diff.head, older);
    assert!(
        matches!(&threads, DiffThreads::HeldBack { newer, count: 0, .. } if *newer == elsewhere().commit),
        "{threads:?}"
    );
    assert_eq!(calls.heard.firsts(), [(World::repository(), elsewhere())]);
    calls.finish();
}

#[test]
fn before_its_mirror_is_cloned_the_files_tab_shows_the_clone_it_queued() {
    let calls = Setup::new("cloning");
    calls.world.has_pr(None, "main");

    let files = calls.pr_files();

    assert!(matches!(files, Some(PrFiles::Cloning { .. })), "{files:?}");
    assert_eq!(
        serde_json::to_value(files).unwrap(),
        json!({ "state": "cloning" })
    );
    assert_eq!(calls.heard.clones(), [World::repository()]);
    calls.finish();
}

#[test]
fn a_clone_that_waits_for_the_user_asks_and_queues_nothing() {
    let calls = Setup::new("asking");

    let files = (calls.work()).answer(&World::repository(), 7, FilesRead::Asking);

    assert_eq!(files.unwrap(), PrFiles::Asking);
    assert_eq!(calls.heard.clones(), []);
    assert_eq!(calls.conversations_read(), [0_u32; 0]);
    calls.finish();
}

#[test]
fn the_files_tab_of_a_repository_the_settings_dont_list_queues_no_clone() {
    let mut calls = Setup::new("unlisted");
    calls.world.has_pr(None, "main");
    calls.settings.set(&listing(vec![]));

    let problem = calls.work().pr_files(&World::repository(), 7).unwrap_err();

    assert_eq!(
        problem.message,
        "Tsugiki keeps no mirror of python/cpython, which the settings don't list."
    );
    assert_eq!(calls.heard.clones(), []);
    calls.finish();
}

#[test]
fn the_files_tab_of_a_pr_whose_conversation_named_no_head_asks_github_no_more() {
    let calls = Setup::new("no-head-named");
    let mirrored = Mirrored::new("calls-no-head-named");
    calls.world.mirrors(&mirrored);
    calls.world.has_pr(None, "main");
    calls.world.has_conversation(None);
    let read_this_launch = Item {
        repository: World::repository(),
        number: 7,
    };
    calls.headless.note(&read_this_launch, NoHead::Unnamed);

    let problem = calls.work().pr_files(&World::repository(), 7).unwrap_err();

    assert_eq!(
        problem.message,
        "GitHub named no head commit of PR #7 when Tsugiki read its Conversation, so it has no diff to \
         show."
    );
    assert_eq!(calls.conversations_read(), [0_u32; 0]);
    assert!(calls.heard.asked().is_empty(), "{:?}", calls.heard.asked());
    calls.finish();
}

#[test]
fn the_files_tab_of_a_pr_whose_conversation_read_failed_says_why_and_leaves_the_next_read_to_the_minute()
 {
    let calls = Setup::new("no-head-unread");
    let mirrored = Mirrored::new("calls-no-head-unread");
    calls.world.mirrors(&mirrored);
    calls.world.has_pr(None, "main");
    let read_this_launch = Item {
        repository: World::repository(),
        number: 7,
    };
    calls
        .headless
        .note(&read_this_launch, NoHead::Unread(ItemUnread::Other));

    let files = calls.work().pr_files(&World::repository(), 7).unwrap();

    assert_eq!(
        files,
        Some(PrFiles::Unread {
            why: ItemUnread::Other
        })
    );
    assert_eq!(calls.conversations_read(), [0_u32; 0]);
    assert!(calls.heard.asked().is_empty(), "{:?}", calls.heard.asked());
    calls.finish();
}

#[test]
fn the_files_tab_of_a_pr_whose_conversation_an_older_tsugiki_saved_without_a_head_reads_it_again() {
    let calls = Setup::new("no-head-kept");
    let mirrored = Mirrored::new("calls-no-head-kept");
    calls.world.mirrors(&mirrored);
    calls.world.has_pr(None, "main");
    calls.world.has_conversation(None);

    let files = calls.pr_files();

    assert!(
        matches!(files, Some(PrFiles::FindingHead { .. })),
        "{files:?}"
    );
    assert_eq!(calls.conversations_read(), [7]);
    calls.finish();
}

#[test]
fn opening_a_pr_reads_its_conversation_though_the_mirrors_folder_cant_be_found() {
    let calls = Setup::new("open-no-folders");
    let missing = Error::new(ErrorKind::NotFound, "No folder for the mirrors.");
    let work = PullRequestWork {
        sources: Err(missing.clone()),
        ..calls.work()
    };

    let opened = work.open_pull_request(&World::repository(), 7);

    assert_eq!(opened.unwrap_err(), missing);
    assert_eq!(calls.conversations_read(), [7]);
    calls.finish();
}

#[test]
fn the_files_tab_of_a_pr_tsugiki_doesnt_hold_shows_nothing_and_asks_nothing() {
    let calls = Setup::new("none");

    assert_eq!(calls.pr_files(), None);
    assert_eq!(calls.heard.clones(), []);
    assert_eq!(calls.conversations_read(), [0_u32; 0]);
    calls.finish();
}

#[test]
fn opening_a_pr_reads_its_conversation_and_fetches_a_head_the_mirror_lacks_first() {
    let calls = Setup::new("open-missing");
    let mirrored = Mirrored::new("calls-open-missing");
    calls.world.mirrors(&mirrored);
    calls.world.has_pr(Some(elsewhere().commit), "main");

    calls
        .work()
        .open_pull_request(&World::repository(), 7)
        .unwrap();

    assert_eq!(calls.conversations_read(), [7]);
    assert_eq!(calls.heard.firsts(), [(World::repository(), elsewhere())]);
    calls.finish();
}

#[test]
fn opening_a_pr_whose_head_tsugiki_doesnt_know_reads_its_conversation_once() {
    let calls = Setup::new("open-no-head");
    let mirrored = Mirrored::new("calls-open-no-head");
    calls.world.mirrors(&mirrored);
    calls.world.has_pr(None, "main");

    calls
        .work()
        .open_pull_request(&World::repository(), 7)
        .unwrap();

    assert_eq!(calls.conversations_read(), [7]);
    assert_eq!(calls.heard.asked(), ["python/cpython awaits #7"]);
    calls.finish();
}

#[test]
fn each_repository_says_where_its_mirror_gets_its_objects_and_how_much_of_the_disk_it_takes() {
    let root = temp_path("calls-on-this-machine");
    let folders = one_folder(&root);
    let mirror = folders.mirror(&cpython());
    fs::create_dir_all(&mirror).unwrap();
    fs::write(mirror.join("pack"), vec![b'x'; 3 << 20]).unwrap();
    let clone = PathBuf::from("/src/cpython");
    let borrow = MirrorSource::Borrow { folder: clone };
    let mut view = listing(vec![cpython_settings(), RepositorySettings::new(gcmon())]);
    view.mirror_sources = MirrorSources::new(vec![(cpython(), borrow.clone())]);

    let found = on_this_machine(&view, &folders);

    let borrowing = OnThisMachine {
        repository: cpython(),
        source: Some(borrow),
        mirror: FolderSize::Measured { mb: 3 },
    };
    let unasked = OnThisMachine {
        repository: gcmon(),
        source: None,
        mirror: FolderSize::Missing,
    };
    assert_eq!(found, [borrowing, unasked]);
}

#[test]
fn a_search_the_window_types_goes_to_the_session_with_its_text_and_a_blank_one_sends_nothing() {
    let root = temp_path("calls-inbox-search");
    fs::create_dir_all(&root).unwrap();
    let folders = one_folder(&root);
    let settings = SettingsOwner::start(Ok(SettingsFiles::load(folders.clone())));
    let (fetching, session, _heard, _headless) = handle_with_headless();
    let db = OpenStore::new("calls-inbox-search-store");
    let (_status, copy) = shown(Account::Offline);
    let parts = CallParts {
        folders: Ok(folders),
        settings,
        definitions: no_servers(),
    };
    let calls = Calls::launched(
        fetching,
        (db.reader.clone(), db.unsent_writer.clone()),
        copy,
        parts,
    );

    calls.search_inbox(cpython(), "   ").unwrap();
    let searching =
        std::thread::spawn(move || calls.search_inbox(cpython(), "  review:approved  "));
    let SessionMessage::Search(ask) = session.recv_timeout(Duration::from_secs(10)).unwrap() else {
        panic!("expected the Inbox search");
    };
    ask.reply.send(Ok(())).unwrap();
    searching.join().unwrap().unwrap();
    db.close();

    assert_eq!(ask.repository, cpython());
    assert_eq!(named(SessionMessage::Search(ask)), "search review:approved");
    assert_eq!(session.try_iter().count(), 0);
}

#[test]
fn action_history_reads_recorded_entries_from_the_store_reader() {
    use crate::facts::activity::{ActionHistoryPage, ItemAction, ItemKey, RecordedAction};

    let root = temp_path("calls-action-history");
    fs::create_dir_all(&root).unwrap();
    let folders = one_folder(&root);
    let settings = SettingsOwner::start(Ok(SettingsFiles::load(folders.clone())));
    let (fetching, _session, _heard, _headless) = handle_with_headless();
    let db = OpenStore::new("calls-action-history-store");
    db.store.pin(&cpython(), 42).unwrap();
    let (_status, copy) = shown(Account::Offline);
    let parts = CallParts {
        folders: Ok(folders),
        settings,
        definitions: no_servers(),
    };
    let calls = Calls::launched(
        fetching,
        (db.reader.clone(), db.unsent_writer.clone()),
        copy,
        parts,
    );

    let history = calls
        .action_history(&cpython(), ActionHistoryPage::Latest)
        .unwrap();
    db.close();

    assert_eq!(history.older, None);
    assert_eq!(history.entries.len(), 1);
    assert_eq!(
        history.entries[0].action,
        RecordedAction::Item {
            action: ItemAction::Pin,
            key: ItemKey::Issue { number: 42 },
            title: None,
        }
    );
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn saving_unsent_text_goes_straight_to_the_store_without_using_the_session_thread() {
    use crate::facts::unsent::{
        SaveOutcome, SavedUnsent, UnsentKey, UnsentPlace, UnsentRevision, UnsentState,
    };

    let root = temp_path("calls-unsent-direct");
    fs::create_dir_all(&root).unwrap();
    let folders = one_folder(&root);
    let settings = SettingsOwner::start(Ok(SettingsFiles::load(folders.clone())));
    let (fetching, session, _heard, _headless) = handle_with_headless();
    let db = OpenStore::new("calls-unsent-direct-store");
    let (_status, copy) = shown(Account::Offline);
    let parts = CallParts {
        folders: Ok(folders),
        settings,
        definitions: no_servers(),
    };
    let calls = Calls::launched(
        fetching,
        (db.reader.clone(), db.unsent_writer.clone()),
        copy,
        parts,
    );

    let key = UnsentKey::conversation(cpython(), 42);
    // Rejects non-positive revisions.
    assert_eq!(
        calls
            .save_unsent_text(
                key.clone(),
                Some("bad".to_owned()),
                UnsentRevision::new(0),
                UnsentRevision::new(0)
            )
            .unwrap_err()
            .kind,
        ErrorKind::QueryRefused
    );
    // Rejects a base that is negative or not below the revision it carries (#1400).
    for based_on in [UnsentRevision::new(-1), UnsentRevision::new(2)] {
        assert_eq!(
            calls
                .save_unsent_text(
                    key.clone(),
                    Some("bad".to_owned()),
                    UnsentRevision::new(2),
                    based_on,
                )
                .unwrap_err()
                .kind,
            ErrorKind::QueryRefused
        );
    }
    assert_eq!(
        calls
            .post_comment(
                (cpython(), 42),
                (
                    "hello".to_owned(),
                    UnsentRevision::new(0),
                    SubmittedAt::now(),
                    None,
                ),
                None,
            )
            .unwrap_err()
            .kind,
        ErrorKind::QueryRefused
    );

    assert_eq!(
        calls
            .save_unsent_text(
                key,
                Some("Direct to Store".to_owned()),
                UnsentRevision::new(1),
                UnsentRevision::new(0),
            )
            .unwrap(),
        SaveOutcome::Saved
    );

    // No session message was sent: the save went straight to the Store thread.
    assert!(session.try_recv().is_err());
    let saved = db
        .reader
        .read_snapshot(&cpython(), |snapshot| {
            snapshot.unsent_text(&UnsentPlace::Conversation { number: 42 })
        })
        .unwrap();
    db.close();
    assert_eq!(
        saved,
        Some(SavedUnsent {
            revision: UnsentRevision::new(1),
            state: UnsentState::Draft {
                body: "Direct to Store".to_owned(),
                not_sent: false,
            },
        })
    );
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn moving_stranded_text_refuses_bad_places_and_places_good_ones() {
    use crate::facts::pull_request_content::{NewThreadTarget, Side};
    use crate::facts::unsent::{SavedUnsent, UnsentKey, UnsentRevision, UnsentState};

    let root = temp_path("calls-move-unsent");
    fs::create_dir_all(&root).unwrap();
    let folders = one_folder(&root);
    let settings = SettingsOwner::start(Ok(SettingsFiles::load(folders.clone())));
    let (fetching, _session, _heard, _headless) = handle_with_headless();
    let db = OpenStore::new("calls-move-unsent-store");
    let (_status, copy) = shown(Account::Offline);
    let parts = CallParts {
        folders: Ok(folders),
        settings,
        definitions: no_servers(),
    };
    let calls = Calls::launched(
        fetching,
        (db.reader.clone(), db.unsent_writer.clone()),
        copy,
        parts,
    );

    let head = crate::facts::CommitSha::parse("0123abc").unwrap();
    let line_target = |number: u32| NewThreadTarget::Line {
        path: "Lib/ast.py".to_owned(),
        side: Side::Right,
        line: number,
        start: None,
        head: head.clone(),
    };
    let source = UnsentKey::new_thread(cpython(), 42, line_target(45));
    let destination = UnsentKey::new_thread(cpython(), 42, line_target(50));
    let refused = |from: UnsentKey, to: UnsentKey, revision: UnsentRevision| {
        calls.move_unsent_text(from, to, revision).unwrap_err().kind
    };

    // A non-positive revision, a source on another Repository or PR, a source that isn't a new
    // review thread, a destination no thread can anchor to, and a whole-file destination all
    // refuse before the Store is asked: stranded text lands on a single line, never elsewhere.
    let elsewhere = UnsentKey::new_thread(
        RepositoryName::parse("some-maintainer/gcmon").unwrap(),
        42,
        line_target(45),
    );
    let conversation = UnsentKey::conversation(cpython(), 42);
    let other_pr = UnsentKey::new_thread(cpython(), 43, line_target(50));
    let unanchored = UnsentKey::new_thread(
        cpython(),
        42,
        NewThreadTarget::Line {
            path: String::new(),
            side: Side::Right,
            line: 50,
            start: None,
            head: head.clone(),
        },
    );
    let whole_file = UnsentKey::new_thread(
        cpython(),
        42,
        NewThreadTarget::File {
            path: "Lib/ast.py".to_owned(),
        },
    );
    let refusals = [
        refused(source.clone(), destination.clone(), UnsentRevision::new(0)),
        refused(elsewhere, destination.clone(), UnsentRevision::new(1)),
        refused(conversation, destination.clone(), UnsentRevision::new(1)),
        refused(source.clone(), other_pr, UnsentRevision::new(1)),
        refused(source.clone(), unanchored, UnsentRevision::new(1)),
        refused(source.clone(), whole_file, UnsentRevision::new(1)),
    ];
    assert_eq!(refusals, [ErrorKind::QueryRefused; 6]);

    // Text that was never stranded keeps its place.
    drop(
        calls
            .save_unsent_text(
                source.clone(),
                Some("Keep me".to_owned()),
                UnsentRevision::new(1),
                UnsentRevision::new(0),
            )
            .unwrap(),
    );
    assert_eq!(
        calls
            .move_unsent_text(source.clone(), destination.clone(), UnsentRevision::new(1))
            .unwrap_err()
            .message,
        "This comment is no longer waiting to be placed."
    );

    // Stranded text moves: the destination reports the revision it landed at, and the
    // source keeps a newer cleared revision so a late save can't recreate it.
    db.unsent_writer
        .mark_needs_placement(source.clone(), UnsentRevision::new(1))
        .unwrap();
    assert_eq!(
        calls
            .move_unsent_text(source.clone(), destination.clone(), UnsentRevision::new(1))
            .unwrap(),
        UnsentRevision::new(2)
    );
    let read = |key: &UnsentKey| {
        let (repository, place) = (key.repository.clone(), key.place.clone());
        db.reader
            .read_snapshot(&repository, move |snapshot| snapshot.unsent_text(&place))
            .unwrap()
    };
    assert_eq!(
        read(&destination),
        Some(SavedUnsent {
            revision: UnsentRevision::new(2),
            state: UnsentState::Draft {
                body: "Keep me".to_owned(),
                not_sent: false,
            },
        })
    );
    assert_eq!(
        read(&source),
        Some(SavedUnsent {
            revision: UnsentRevision::new(2),
            state: UnsentState::Empty,
        })
    );
    db.close();

    // With the store stopped, the move can't be asked at all.
    let stopped = calls
        .move_unsent_text(source, destination, UnsentRevision::new(2))
        .unwrap_err();
    assert_eq!(stopped.kind, ErrorKind::Internal);
    assert_eq!(
        stopped.message,
        "Tsugiki's database stopped working. Restart Tsugiki to open it again."
    );
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn post_comment_enforces_the_utf8_byte_limit_while_unsent_text_keeps_oversized_drafts() {
    use crate::facts::unsent::{
        COMMENT_BODY_MAX_BYTES, CloseAction, SavedUnsent, UnsentKey, UnsentPlace, UnsentRevision,
        UnsentState,
    };

    let root = temp_path("calls-comment-byte-limit");
    fs::create_dir_all(&root).unwrap();
    let folders = one_folder(&root);
    let settings = SettingsOwner::start(Ok(SettingsFiles::load(folders.clone())));
    let (fetching, session, _heard, _headless) = handle_with_headless();
    let db = OpenStore::new("calls-comment-byte-limit-store");
    let (_status, copy) = shown(Account::Offline);
    let parts = CallParts {
        folders: Ok(folders),
        settings,
        definitions: no_servers(),
    };
    let calls = Calls::launched(
        fetching,
        (db.reader.clone(), db.unsent_writer.clone()),
        copy,
        parts,
    );

    // 4-byte UTF-8 text 1 byte over the 262,144-byte limit is rejected for Send and Comment and close.
    let mut over_multibyte = "😀".repeat(COMMENT_BODY_MAX_BYTES / 4);
    over_multibyte.push('a');
    assert_eq!(over_multibyte.len(), COMMENT_BODY_MAX_BYTES + 1);

    for close in [None, Some(CloseAction::Completed)] {
        let error = calls
            .post_comment(
                (cpython(), 42),
                (
                    over_multibyte.clone(),
                    UnsentRevision::new(1),
                    SubmittedAt::now(),
                    close,
                ),
                None,
            )
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::QueryRefused);
        assert!(error.message.contains("262,144"));
    }
    assert!(session.try_recv().is_err());

    // Saving oversized Unsent text still succeeds so the user keeps their full draft while editing.
    let key = UnsentKey::conversation(cpython(), 42);
    drop(
        calls
            .save_unsent_text(
                key,
                Some(over_multibyte.clone()),
                UnsentRevision::new(1),
                UnsentRevision::new(0),
            )
            .unwrap(),
    );
    let saved = db
        .reader
        .read_snapshot(&cpython(), |snapshot| {
            snapshot.unsent_text(&UnsentPlace::Conversation { number: 42 })
        })
        .unwrap();
    assert_eq!(
        saved,
        Some(SavedUnsent {
            revision: UnsentRevision::new(1),
            state: UnsentState::Draft {
                body: over_multibyte,
                not_sent: false,
            },
        })
    );

    // A 262,144-byte UTF-8 body (2-byte characters) passes the size guard and reaches the session channel.
    let at_limit = "é".repeat(COMMENT_BODY_MAX_BYTES / 2);
    assert_eq!(at_limit.len(), COMMENT_BODY_MAX_BYTES);
    let handle = std::thread::spawn(move || {
        let SessionMessage::Write(ask) = session.recv().unwrap() else {
            panic!("expected Write message");
        };
        let crate::fetching::WriteAction::Comment { body, .. } = ask.action else {
            panic!("expected Comment write action");
        };
        assert_eq!(body.len(), COMMENT_BODY_MAX_BYTES);
        ask.wait.reply.send(Ok(())).unwrap();
    });
    calls
        .post_comment(
            (cpython(), 42),
            (at_limit, UnsentRevision::new(2), SubmittedAt::now(), None),
            None,
        )
        .unwrap();
    handle.join().unwrap();
    db.close();
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn workbench_inbox_and_issue_reads_report_displayed_open_prs() {
    use crate::facts::pull_requests::PrState;
    use crate::fetching::DisplayedSurface;
    use crate::testing::{issue_facts, pr_facts};
    use crate::workbench::WorkbenchView;
    use crate::workbench::inbox::InboxPage;

    let root = temp_path("calls-displayed-prs");
    fs::create_dir_all(&root).unwrap();
    let folders = one_folder(&root);
    let settings = SettingsOwner::start(Ok(SettingsFiles::load(folders.clone())));
    let (fetching, session, _heard, _headless) = handle_with_headless();
    let db = OpenStore::new("calls-displayed-prs-store");
    db.store.remember_login(&Login::new("octocat")).unwrap();
    db.store
        .save_issues(&cpython(), vec![issue_facts(10)])
        .unwrap();
    let mut linked_open = pr_facts(11);
    linked_open.closing_issues = vec![10];
    linked_open.author = Some(Login::new("octocat"));
    let mut linked_closed = pr_facts(12);
    linked_closed.closing_issues = vec![10];
    linked_closed.state = PrState::Closed;
    let mut standalone_open = pr_facts(13);
    standalone_open.author = Some(Login::new("octocat"));
    db.store
        .save_pull_requests(
            &cpython(),
            vec![linked_open, linked_closed, standalone_open],
        )
        .unwrap();

    let (_status, copy) = shown(Account::Offline);
    let parts = CallParts {
        folders: Ok(folders),
        settings,
        definitions: no_servers(),
    };
    let calls = Calls::launched(
        fetching,
        (db.reader.clone(), db.unsent_writer.clone()),
        copy,
        parts,
    );

    drop(calls.workbench(cpython(), &WorkbenchView::Whole).unwrap());
    let counts = calls.workbench(cpython(), &WorkbenchView::Counts).unwrap();
    assert_eq!(counts.items.len(), 0);
    assert_eq!(counts.muted.len(), 0);
    drop(calls.inbox(cpython(), InboxPage::All, "").unwrap());
    drop(calls.issue(cpython(), 10).unwrap());
    db.close();

    let reported: Vec<(DisplayedSurface, Vec<u32>)> = session
        .try_iter()
        .filter_map(|msg| {
            if let SessionMessage::DisplayedPullRequests {
                surface, numbers, ..
            } = msg
            {
                Some((surface, numbers))
            } else {
                None
            }
        })
        .collect();
    // WorkbenchView::Counts reports nothing so Inbox stays active during Sidebar count refreshes.
    assert_eq!(reported.len(), 3);
    assert_eq!(reported[0].0, DisplayedSurface::Workbench);
    assert!(reported[0].1.contains(&11));
    assert!(reported[0].1.contains(&13));
    assert!(!reported[0].1.contains(&12));
    assert_eq!(reported[1].0, DisplayedSurface::Inbox { append: false });
    assert!(reported[1].1.contains(&11));
    assert!(reported[1].1.contains(&13));
    assert_eq!(reported[2], (DisplayedSurface::Issue(10), vec![11]));
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn applying_maintained_recomputes_workbench_offline_and_keeps_read_only_for_writes() {
    use crate::facts::issues::IssueFacts;
    use crate::read_only::ReadOnly;
    use crate::settings::{MaintainedChoice, SettingsChanges};
    use crate::store::{ChangeCheck, SyncState};
    use crate::testing::{hours_ago, issue_facts};
    use crate::work::Why;
    use crate::workbench::WorkbenchView;

    let root = temp_path("calls-maintained-offline");
    fs::create_dir_all(&root).unwrap();
    let folders = one_folder(&root);
    fs::write(
        folders.settings_file(),
        "[[repositories]]\nname = \"python/cpython\"\nfilters = []\nread_only = true\n",
    )
    .unwrap();
    let settings = SettingsOwner::start(Ok(SettingsFiles::load(folders.clone())));
    let (fetching, session, _heard, _headless) = handle_with_headless();
    let db = OpenStore::new("calls-maintained-offline-store");
    db.store.remember_login(&Login::new("octocat")).unwrap();
    let synced_at = hours_ago(48);
    db.store
        .save_sync_state(
            &cpython(),
            SyncState {
                started_at: synced_at,
                finished_at: synced_at,
                check: ChangeCheck::Skipped,
                refresh_under_way: false,
            },
        )
        .unwrap();
    let created = hours_ago(2);
    db.store
        .save_issues(
            &cpython(),
            vec![IssueFacts {
                author: Some(Login::new("colleague")),
                created_at: Some(created),
                updated_at: created,
                ..issue_facts(10)
            }],
        )
        .unwrap();

    let (_status, copy) = shown(Account::Offline);
    let parts = CallParts {
        folders: Ok(folders),
        settings: settings.clone(),
        definitions: no_servers(),
    };
    let calls = Calls::launched(
        fetching,
        (db.reader.clone(), db.unsent_writer.clone()),
        copy,
        parts,
    );

    let before = calls.workbench(cpython(), &WorkbenchView::Whole).unwrap();
    assert_eq!(before.count, 0);
    assert_eq!(before.items.len(), 0);

    let applied = settings
        .apply(SettingsChanges {
            maintained: vec![MaintainedChoice {
                repository: cpython(),
                maintained: true,
            }],
            ..SettingsChanges::default()
        })
        .unwrap();
    assert!(applied.loaded.settings.repositories[0].maintained);

    // Offline, before any sync, the Workbench recomputes attention from cached Issues.
    let after = calls.workbench(cpython(), &WorkbenchView::Whole).unwrap();
    assert_eq!(after.count, 1);
    assert_eq!(
        after.items[0].attention.as_ref().unwrap().why,
        [Why::NewIssue]
    );
    // Read-only still governs writes on a Maintained repository.
    let state = calls.repository_state(&cpython()).unwrap();
    assert_eq!(state.read_only, [ReadOnly::Chosen]);

    // Turning Maintained off removes the creation reason from cached Issues too.
    drop(
        settings
            .apply(SettingsChanges {
                maintained: vec![MaintainedChoice {
                    repository: cpython(),
                    maintained: false,
                }],
                ..SettingsChanges::default()
            })
            .unwrap(),
    );
    let reverted = calls.workbench(cpython(), &WorkbenchView::Whole).unwrap();
    assert_eq!(reverted.count, 0);
    assert_eq!(reverted.items.len(), 0);
    assert!(session.try_iter().next().is_some());
    db.close();
}
