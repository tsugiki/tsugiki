use std::fs;
use std::path::Path;
use std::time::Duration;

use super::*;
use crate::diff::testing::Chain;
use crate::facts::issue_content::IssueContent;
use crate::facts::pull_request_content::{
    Anchor, Opening, PullRequestContent, Resolution, Side, ThreadPermissions,
};
use crate::facts::pull_requests::{NodeId, PullRequestFacts};
use crate::mirror::{Announce, HeardRequests, Mirrors, Remotes};
use crate::status::{Announced, Change};
use crate::store::{OpenReader, Store, StoreReader};
use crate::testing::{
    TempPath, cpython, empty_conversation, hours_ago, one_folder, pr_facts, sha_of, temp_path,
};

const BASE: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\n";
const OLD: &str = "one\ntwo\nthree\nfour\nFIVE\nsix\nseven\neight\nnine\nten\n";
const CHANGED: &str = "one\ntwo\nthree\nfour\nSIX\nsix\nseven\neight\nnine\nten\n";

struct Bench {
    root: TempPath,
    folders: Folders,
    store: Store,
    open: OpenReader,
    reader: StoreReader,
}

impl Bench {
    fn new(name: &str) -> Self {
        let root = temp_path(&format!("review-lines-{name}"));
        let data = root.join("data");
        fs::create_dir_all(&data).unwrap();
        let folders = one_folder(&data);
        let (to_open, reader) = crate::store::reader();
        let store = Store::open(&folders.database()).unwrap();
        let open = to_open.open(&folders.database()).unwrap();
        Self {
            root,
            folders,
            store,
            open,
            reader,
        }
    }

    fn lines(&self) -> ReviewLines {
        ReviewLines::new(Some(self.folders.clone()), self.reader.clone())
    }

    fn close(self) {
        self.open.close();
        self.store.close();
    }
}

fn target(path: &str, side: Side, line: u32, head: &CommitSha) -> NewThreadTarget {
    NewThreadTarget::Line {
        path: path.to_owned(),
        side,
        line,
        start: None,
        head: head.clone(),
    }
}

fn placed(path: &str, side: Side, line: u32) -> ThreadLine {
    ThreadLine {
        id: ThreadId::new("PRRT_1"),
        path: path.to_owned(),
        subject: Subject::Line {
            side,
            line: Some(line),
            original: Some(line),
            start: None,
        },
        opening: Opening::Words {
            words: "Looks good".to_owned(),
        },
        opening_comment: None,
        replies: 0,
        resolution: Resolution::Open,
        anchor: Anchor::Current,
        action: None,
        permissions: ThreadPermissions::default(),
        comments: vec![],
        hunk: None,
        line_check: None,
    }
}

fn seed_facts(
    bench: &Bench,
    repository: &RepositoryName,
    (number, head, branch): (u32, Option<CommitSha>, &str),
) {
    let facts = PullRequestFacts {
        head,
        target_branch: branch.to_owned(),
        ..pr_facts(number)
    };
    bench
        .store
        .save_pull_requests(repository, vec![facts])
        .unwrap();
}

fn seed_content(
    bench: &Bench,
    repository: &RepositoryName,
    (number, head, pending): (u32, Option<CommitSha>, Vec<ThreadLine>),
) {
    let content = PullRequestContent {
        conversation: IssueContent {
            id: Some(NodeId::new(format!("PR_{number}"))),
            ..empty_conversation()
        },
        reviews: Vec::new(),
        earlier_reviews: 0,
        head,
        pending,
        pending_review_id: None,
    };
    bench
        .store
        .save_pull_request_content(repository, number, (content, hours_ago(1)))
        .unwrap();
}

fn check_for(
    (mirror, branch): (&Path, &str),
    (item, target, returned_head): (&Item, NewThreadTarget, &CommitSha),
    placed: &ThreadLine,
    (requests, store, changes): (MirrorRequests, &StoreHandle, Announced<Change>),
) -> ReturnedCheck {
    ReturnedCheck {
        mirror: mirror.to_path_buf(),
        mirrors: requests,
        repository: item.repository.clone(),
        number: item.number,
        branch: branch.to_owned(),
        target,
        returned_head: returned_head.clone(),
        placed_path: placed.path.clone(),
        placed_subject: placed.subject,
        thread: placed.id.clone(),
        store: store.clone(),
        changes,
    }
}

fn refused(result: Result<PreparedNewThread, PrepareRefusal>) {
    assert_eq!(result.unwrap_err(), PrepareRefusal::Unchecked);
}

#[test]
fn prepare_refuses_when_the_target_cannot_be_checked() {
    let bench = Bench::new("prepare-missing");
    let repository = cpython();
    let number = 8;
    let item = Item {
        repository: repository.clone(),
        number,
    };
    let (requests, _heard) = HeardRequests::new();
    let old = sha_of('a');
    let latest = sha_of('b');
    let wanted = target("a.txt", Side::Right, 2, &old);

    refused(prepare(None, &requests, &item, wanted.clone()));

    let lines = bench.lines();
    refused(prepare(Some(&lines), &requests, &item, wanted.clone()));

    seed_facts(&bench, &repository, (number, None, "main"));
    refused(prepare(Some(&lines), &requests, &item, wanted.clone()));

    seed_facts(&bench, &repository, (number, Some(latest.clone()), "main"));
    refused(prepare(Some(&lines), &requests, &item, wanted.clone()));

    seed_content(&bench, &repository, (9, Some(latest), Vec::new()));
    let content_only = target("a.txt", Side::Right, 2, &old);
    refused(prepare(
        Some(&lines),
        &requests,
        &Item {
            repository,
            number: 9,
        },
        content_only,
    ));
    bench.close();
}

#[test]
fn prepare_refuses_when_the_mirror_cannot_answer() {
    let bench = Bench::new("prepare-ensure-false");
    let repository = cpython();
    let number = 8;
    let item = Item {
        repository: repository.clone(),
        number,
    };
    let old = sha_of('a');
    let latest = sha_of('b');
    seed_facts(&bench, &repository, (number, Some(latest), "main"));
    fs::create_dir_all(bench.folders.mirror(&repository)).unwrap();
    let (requests, heard) = HeardRequests::new();
    drop(heard);
    let lines = bench.lines();
    let wanted = target("a.txt", Side::Right, 2, &old);

    refused(prepare(Some(&lines), &requests, &item, wanted));
    bench.close();
}

#[test]
fn prepare_refuses_when_the_mirror_cannot_read_the_mapping() {
    let bench = Bench::new("prepare-unavailable");
    let repository = cpython();
    let number = 8;
    let item = Item {
        repository: repository.clone(),
        number,
    };
    let mut chain = Chain::unfamiliar(
        "review-lines-prepare",
        &[("a.txt", BASE)],
        &[("a.txt", OLD)],
        &[("a.txt", OLD)],
    );
    chain.relocate_mirror(&bench.folders.mirror(&repository));
    seed_facts(
        &bench,
        &repository,
        (number, Some(chain.new.clone()), "main"),
    );
    let remotes = bench.root.join("remotes");
    fs::create_dir_all(&remotes).unwrap();
    let mirrors = Mirrors::start(
        Ok(bench.folders.clone()),
        Remotes::under(tsugiki_test_git::url(&remotes)),
        Announce::cloning_only(Box::new(|_| {})),
    );
    let wanted = target("a.txt", Side::Right, 2, &chain.old);
    let lines = bench.lines();

    refused(prepare(Some(&lines), &mirrors.requests(), &item, wanted));
    mirrors.stop_cleanly(Duration::from_secs(60));
    bench.close();
}

#[test]
fn check_head_strands_on_a_moved_head_and_stays_unchecked_on_a_missing_one() {
    let bench = Bench::new("check-head");
    let repository = cpython();
    let number = 8;
    let item = Item {
        repository: repository.clone(),
        number,
    };
    let lines = bench.lines();
    let old = sha_of('a');
    let latest = sha_of('b');
    let wanted = target("a.txt", Side::Right, 2, &old);

    // No head is stored, so the line can't be checked (#401).
    assert_eq!(
        check_head(Some(&lines), &item, &wanted).unwrap_err(),
        PrepareRefusal::Unchecked
    );
    assert_eq!(
        check_head(Some(&lines), &item, &wanted)
            .unwrap_err()
            .error()
            .message,
        UNCHECKED_LINE
    );
    seed_facts(&bench, &repository, (number, Some(latest.clone()), "main"));
    // The head moved after the target was prepared, so the text strands for re-placement (#420, #1331).
    let moved = check_head(Some(&lines), &item, &wanted).unwrap_err();
    assert_eq!(moved, PrepareRefusal::Changed);
    assert!(moved.strands());
    assert_eq!(moved.error().message, CHANGED_LINES);
    let fresh = target("a.txt", Side::Right, 2, &latest);
    check_head(Some(&lines), &item, &fresh).unwrap();
    check_head(
        None,
        &item,
        &NewThreadTarget::File {
            path: "a.txt".to_owned(),
        },
    )
    .unwrap();
    assert_eq!(
        check_head(None, &item, &wanted)
            .unwrap_err()
            .error()
            .message,
        UNCHECKED_LINE
    );
    bench.close();
}

#[test]
fn check_returned_pends_without_lines_or_folders() {
    let bench = Bench::new("returned-missing");
    let repository = cpython();
    let item = Item {
        repository,
        number: 8,
    };
    let old = sha_of('a');
    let returned = sha_of('b');
    let wanted = target("a.txt", Side::Right, 2, &old);
    let placed = placed("a.txt", Side::Right, 2);
    let (requests, _heard) = HeardRequests::new();
    let (board, _changes) = crate::status::testing::changes_board();

    let without_lines = check_returned(
        None,
        &requests,
        &item,
        &wanted,
        Some("main"),
        &returned,
        &placed,
        &bench.store.handle(),
        board.changes(),
    );
    assert_eq!(without_lines.line_check, Some(DraftLineCheck::Pending));
    without_lines.start_pending_check();

    let no_folders = ReviewLines::new(None, bench.reader.clone());
    let pending = check_returned(
        Some(&no_folders),
        &requests,
        &item,
        &wanted,
        Some("main"),
        &returned,
        &placed,
        &bench.store.handle(),
        board.changes(),
    );
    assert_eq!(pending.line_check, Some(DraftLineCheck::Pending));
    bench.close();
}

#[test]
fn verdict_reports_changed_unavailable_and_file_targets() {
    let chain = Chain::build(
        "review-lines-verdict",
        &[("a.txt", BASE)],
        &[("a.txt", OLD)],
        &[("a.txt", CHANGED)],
    );
    let new = &chain.new;
    let line = |line, head| target("a.txt", Side::Right, line, head);
    let subject = |line| Subject::Line {
        side: Side::Right,
        line: Some(line),
        original: Some(line),
        start: None,
    };
    let changed = line(5, &chain.old);
    assert_eq!(
        verdict(
            (&chain.mirror, "main"),
            (&changed, new),
            ("a.txt", subject(5))
        ),
        Some(DraftLineCheck::CheckItsLine)
    );

    let absent_head = sha_of('f');
    let absent = line(5, &absent_head);
    assert_eq!(
        verdict(
            (&chain.mirror, "main"),
            (&absent, new),
            ("a.txt", subject(5))
        ),
        Some(DraftLineCheck::Pending)
    );

    let file = NewThreadTarget::File {
        path: "a.txt".to_owned(),
    };
    assert_eq!(
        verdict(
            (&chain.mirror, "main"),
            (&file, new),
            ("a.txt", Subject::File)
        ),
        Some(DraftLineCheck::CheckItsLine)
    );

    let unchanged = line(7, &chain.old);
    assert_eq!(
        verdict(
            (&chain.mirror, "main"),
            (&unchanged, new),
            ("a.txt", subject(7))
        ),
        None
    );
}

#[test]
fn run_returned_check_stops_when_the_head_cannot_be_fetched() {
    let bench = Bench::new("returned-ensure-false");
    let repository = cpython();
    let item = Item {
        repository,
        number: 8,
    };
    let old = sha_of('a');
    let returned = sha_of('b');
    let wanted = target("a.txt", Side::Right, 2, &old);
    let placed = placed("a.txt", Side::Right, 2);
    let (requests, heard) = HeardRequests::new();
    drop(heard);
    let (board, changes) = crate::status::testing::changes_board();
    let check = check_for(
        (Path::new("nowhere"), "main"),
        (&item, wanted, &returned),
        &placed,
        (requests, &bench.store.handle(), board.changes()),
    );

    run_returned_check(check);

    assert!(changes.try_recv().is_err());
    bench.close();
}

#[test]
fn run_returned_check_clears_a_pending_check_when_the_placement_matches() {
    let bench = Bench::new("returned-match-fetched");
    let repository = cpython();
    let number = 8;
    let item = Item {
        repository: repository.clone(),
        number,
    };
    let mut chain = Chain::build(
        "review-lines-returned",
        &[("a.txt", BASE), ("other.txt", "before\n")],
        &[("a.txt", OLD), ("other.txt", "before\n")],
        &[("a.txt", OLD), ("other.txt", "after\n")],
    );
    chain.relocate_mirror(&bench.folders.mirror(&repository));
    let mut pending = placed("a.txt", Side::Right, 7);
    pending.line_check = Some(DraftLineCheck::Pending);
    seed_content(
        &bench,
        &repository,
        (number, Some(chain.new.clone()), vec![pending.clone()]),
    );
    let remotes = bench.root.join("remotes");
    fs::create_dir_all(&remotes).unwrap();
    let mirrors = Mirrors::start(
        Ok(bench.folders.clone()),
        Remotes::under(tsugiki_test_git::url(&remotes)),
        Announce::cloning_only(Box::new(|_| {})),
    );
    let wanted = target("a.txt", Side::Right, 7, &chain.old);
    let (board, changes) = crate::status::testing::changes_board();
    let check = check_for(
        (&chain.mirror, "main"),
        (&item, wanted, &chain.new),
        &pending,
        (mirrors.requests(), &bench.store.handle(), board.changes()),
    );

    run_returned_check(check);

    assert_eq!(
        changes.recv_timeout(Duration::from_secs(5)).unwrap().items,
        [number]
    );
    let saved = bench
        .reader
        .read_snapshot(&repository, move |snapshot| {
            snapshot.pull_request_content(number)
        })
        .unwrap()
        .unwrap();
    assert_eq!(saved.pending[0].line_check, None);
    mirrors.stop_cleanly(Duration::from_secs(60));
    bench.close();
}

#[test]
fn save_verdict_ignores_a_thread_without_a_pending_check_and_reports_a_closed_store() {
    let bench = Bench::new("save-verdict");
    let item = Item {
        repository: cpython(),
        number: 8,
    };
    let old = sha_of('a');
    let returned = sha_of('b');
    let wanted = target("a.txt", Side::Right, 2, &old);
    let placed = placed("a.txt", Side::Right, 2);
    let (requests, _heard) = HeardRequests::new();
    let (board, changes) = crate::status::testing::changes_board();
    let handle = bench.store.handle();
    let check = check_for(
        (Path::new("nowhere"), "main"),
        (&item, wanted, &returned),
        &placed,
        (requests, &handle, board.changes()),
    );

    save_verdict(&check, None);
    assert!(changes.try_recv().is_err());

    bench.close();
    save_verdict(&check, None);
}
