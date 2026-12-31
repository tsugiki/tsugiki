//! A test of what a server finds starts the real ty, rust-analyzer or clangd that CI fetches, on a
//! Repository built with the real git, and nothing reaches the network. A test of what the owner does with a
//! server, such as a cancel or a PR that moves, runs a [`FakeClangd`] in its place where it can, and the
//! fake server program of [`fake_program`] where the owner starts the server itself.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::json;
use tsugiki_test_git::{pass_on, wait_until};

use super::server::{Ready, Setup};
use super::testing::{FakeClangd, Initialize, Notified, fake_program, ty};
use super::*;
use crate::testing::{Fixture, TempPath, cpython};

const PATCHLEVEL: &str = "#define PY_MAJOR_VERSION        3\n#define PY_MINOR_VERSION        14\n";

const SHOP: &str = "Tools/shop.py";

const SHOP_AT_BASE: &str = "\
from spam import eggs


def old_name():
    return 1


class Shop:
    def sell(self, count):
        return old_name() + eggs(count)
";

const SHOP_AT_HEAD: &str = "\
import added
from spam import eggs


def only_head():
    return 2


class Shop:
    def sell(self, count):
        self.count = count
        return only_head() + eggs(count) + added.more()

    def show(self):
        print(self.count)
";

/// A PR in a Repository with CPython's layout: it changes `Tools/shop.py`, adds `Lib/added.py` and deletes
/// `Lib/gone.py`.
fn cpython_pr(name: &str) -> Fixture {
    cpython_pr_at(name, PATCHLEVEL)
}

/// [`cpython_pr`], whose `Include/patchlevel.h` is `patchlevel`.
fn cpython_pr_at(name: &str, patchlevel: &str) -> Fixture {
    Fixture::new(
        name,
        &[
            ("Include/patchlevel.h", patchlevel),
            ("Lib/spam.py", "def eggs(count):\n    return count\n"),
            ("Lib/gone.py", "def bye():\n    pass\n"),
            (SHOP, SHOP_AT_BASE),
        ],
        &[
            (SHOP, Some(SHOP_AT_HEAD)),
            ("Lib/added.py", Some("def more():\n    return 3\n")),
            ("Lib/gone.py", None),
        ],
    )
}

/// Another PR, at other commits: two fixtures with the same files made in the same second have the same
/// commits.
fn another(name: &str) -> Fixture {
    Fixture::new(name, &[("a.py", "")], &[("a.py", Some("a = 1\n"))])
}

/// The ty the owner keeps for `repository`.
fn ty_of(repository: RepositoryName) -> Key {
    (repository, ServerName::Ty)
}

/// The Python files the PR changes, as its diff lists them.
fn changed() -> Vec<String> {
    [SHOP, "Lib/added.py", "Lib/gone.py"]
        .map(str::to_owned)
        .to_vec()
}

/// Sources that give the fixture's checkout and the pinned ty.
fn sources(checkout: Option<LookupCheckout>, ty: Option<PathBuf>) -> Sources {
    sources_for(checkout, ServerName::Ty, ty)
}

/// Sources that give `checkout`, and `server` at `program` and no other server.
fn sources_for(
    checkout: Option<LookupCheckout>,
    server: ServerName,
    program: Option<PathBuf>,
) -> Sources {
    Sources {
        checkout: Box::new(move |_| checkout.clone()),
        servers: Box::new(move |asked| (asked == server).then(|| program.clone()).flatten()),
        idle: idle_after(Duration::from_secs(3600)),
        changed: Box::new(|_| {}),
    }
}

/// A fake ty in a folder of its own named `name`, which answers lookups with `answers` as [`fake_program`]
/// says, and the folder. For a test of what the owner does as it starts or stops ty, which a real one would
/// only slow down: the real ty has tests of its own.
fn ty_program(name: &str, answers: Vec<serde_json::Value>) -> (PathBuf, TempPath) {
    let folder = crate::testing::temp_path(name);
    let program = folder.join(format!("ty{}", std::env::consts::EXE_SUFFIX));
    let version = format!("ty {}", ServerName::Ty.tested()[0]);
    fake_program(&program, &version, answers);
    (program, folder)
}

/// Where ty finds `only_head` in `Tools/shop.py` at the head, as a server names a location.
fn only_head_in_shop(fixture: &Fixture) -> serde_json::Value {
    location(fixture, SHOP, (4, 4))
}

/// An idle time of `idle`, which the tests that don't stop an idle server set past their end.
fn idle_after(idle: Duration) -> Box<dyn Fn() -> Duration + Send> {
    Box::new(move || idle)
}

/// The servers' thread on `sources`, run here.
fn owner_of(sources: Sources) -> Owner {
    Owner::new(sources).0
}

/// The servers' thread, run here, with ty set up and the fixture's PR opened.
fn opened(fixture: &Fixture) -> Owner {
    opened_with(fixture, (ServerName::Ty, ty()), changed())
}

/// The servers' thread, run here, with `server` at `program` and the fixture's PR, which changes the files
/// `changed` names, opened.
fn opened_with(
    fixture: &Fixture,
    (server, program): (ServerName, PathBuf),
    changed: Vec<String>,
) -> Owner {
    let checkout = Some(fixture.checkout.clone());
    let mut owner = owner_of(sources_for(checkout, server, Some(program)));
    let pr = Pr {
        at: fixture.checkout.at.clone(),
        changed,
    };
    owner.opened(&cpython(), pr);
    owner
}

/// A lookup of `word` on line `line` of `Tools/shop.py` at `side`.
fn lookup(fixture: &Fixture, side: DiffEnd, line: u32, word: &str) -> Lookup {
    let text = match side {
        DiffEnd::Base => SHOP_AT_BASE,
        DiffEnd::Head => SHOP_AT_HEAD,
    };
    lookup_in(fixture, (SHOP, side), (line, word), text)
}

fn hits(answer: Result<Answer, Error>) -> Vec<Hit> {
    match answer.unwrap() {
        Answer::Found { hits } => hits,
        other @ (Answer::NotSetUp { .. }
        | Answer::Problem { .. }
        | Answer::NoServer
        | Answer::Cancelled) => {
            panic!("found nothing: {other:?}")
        }
    }
}

/// Fails the test unless `answer` found the name, wherever it did.
fn assert_found(answer: Result<Answer, Error>) {
    assert!(
        matches!(answer, Ok(Answer::Found { .. })),
        "found nothing: {answer:?}"
    );
}

/// A lookup's answer, what it heard it waits for, and what it heard of its server's index.
struct Asked {
    answer: Receiver<Result<Answer, Error>>,
    waited: Receiver<Waiting>,
    indexed: Receiver<Index>,
}

/// Asks the owner `lookup` with `ticket`, as the handle does, without waiting for the answer.
fn ask(owner: &mut Owner, lookup: &Lookup, ticket: Ticket) -> Asked {
    let (reply, answer) = mpsc::channel();
    let (waiting, waited) = heard();
    let (index, indexed) = heard();
    let asker = Asker {
        ticket,
        reply,
        waiting,
        index,
    };
    owner.handle(Message::LookUp(lookup.clone(), asker));
    Asked {
        answer,
        waited,
        indexed,
    }
}

/// Asks the owner `lookup` with `ticket`, as `ask` does, with nobody to hear the answer.
fn ask_unheard(owner: &mut Owner, lookup: &Lookup, ticket: Ticket) {
    let asker = Asker {
        ticket,
        reply: mpsc::channel().0,
        waiting: Box::new(|_| {}),
        index: unheard(),
    };
    owner.handle(Message::LookUp(lookup.clone(), asker));
}

/// A listener that hands each value it hears to the receiver it comes with.
fn heard<T: Send + 'static>() -> (Box<dyn Fn(T) + Send>, Receiver<T>) {
    let (sends, receives) = mpsc::channel();
    (Box::new(move |value| pass_on(&sends, value)), receives)
}

/// A listener to a server's index that ignores it.
fn unheard() -> OnIndex {
    Box::new(|_| {})
}

/// The answer of `asked`, once the owner has handled the messages up to it.
fn answer_of(owner: &mut Owner, asked: &Asked) -> Result<Answer, Error> {
    loop {
        if let Ok(answer) = asked.answer.try_recv() {
            return answer;
        }
        let message = owner.next().unwrap();
        owner.handle(message);
    }
}

/// Where `lookup`'s name is defined, as the owner answers it.
fn look(owner: &mut Owner, lookup: &Lookup) -> Result<Answer, Error> {
    let asked = ask(owner, lookup, Ticket(0));
    answer_of(owner, &asked)
}

/// A hit at line `line`, column `column` of `path` in the fixture's Repository at `side`.
fn hit(
    fixture: &Fixture,
    side: DiffEnd,
    (path, line, column): (&str, u32, u32),
    text: &str,
) -> Hit {
    let at = &fixture.checkout.at;
    let commit = match side {
        DiffEnd::Base => at.base.clone(),
        DiffEnd::Head => at.head.clone(),
    };
    Hit {
        place: Place::Repository {
            path: path.to_owned(),
            side,
            commit,
        },
        line,
        column,
        text: text.to_owned(),
    }
}

#[test]
fn a_name_at_the_head_is_found_where_the_head_defines_it() {
    let fixture = cpython_pr("definitions-head");
    let mut owner = opened(&fixture);
    let at_head = |line, word| lookup(&fixture, DiffEnd::Head, line, word);

    let parameter = hits(look(&mut owner, &at_head(11, "self")));
    let only_head = hits(look(&mut owner, &at_head(12, "only_head")));
    let standard = hits(look(&mut owner, &at_head(12, "eggs")));
    let added = hits(look(&mut owner, &at_head(12, "more")));

    let sell = "    def sell(self, count):";
    assert_eq!(
        parameter,
        [hit(&fixture, DiffEnd::Head, (SHOP, 10, 13), sell)]
    );
    let only = "def only_head():";
    assert_eq!(
        only_head,
        [hit(&fixture, DiffEnd::Head, (SHOP, 5, 4), only)]
    );
    // CPython's layout puts the standard library in `Lib`, which the PR doesn't change.
    let eggs = "def eggs(count):";
    let spam = ("Lib/spam.py", 1, 4);
    assert_eq!(standard, [hit(&fixture, DiffEnd::Base, spam, eggs)]);
    // A module the PR adds is on disk in the checkout, and open with the rest.
    let more = "def more():";
    let added_file = ("Lib/added.py", 1, 4);
    assert_eq!(added, [hit(&fixture, DiffEnd::Head, added_file, more)]);
}

#[test]
fn a_python_version_ty_doesn_t_know_is_sent_again_without_it_and_lib_holds() {
    // A CPython newer than the ty in use: ty 0.0.103 knows up to 3.15, and drops all of its settings over
    // a version past them, `Lib` with the rest.
    let patchlevel = "#define PY_MAJOR_VERSION 3\n#define PY_MINOR_VERSION 99\n";
    let fixture = cpython_pr_at("definitions-unknown-version", patchlevel);
    let mut owner = opened(&fixture);
    let eggs = lookup(&fixture, DiffEnd::Head, 12, "eggs");
    let spam = [hit(
        &fixture,
        DiffEnd::Base,
        ("Lib/spam.py", 1, 4),
        "def eggs(count):",
    )];

    // ty asks for its settings again once it has refused them, which a lookup at once can beat, and a
    // lookup while its workspace comes back may fail. Each miss waits a moment before the next try. The
    // 5 s cap is approximate: a lookup that starts at 4.9 s runs to its own end.
    let mut found = None;
    wait_until(Duration::from_secs(5), || {
        let answer = look(&mut owner, &eggs);
        let landed = matches!(&answer, Ok(Answer::Found { hits }) if *hits == spam);
        found = Some(answer);
        landed
    });
    let found = found.unwrap();

    assert_eq!(hits(found), spam);
}

#[test]
fn a_name_on_a_removed_line_is_found_at_the_base_and_the_next_lookup_is_at_the_head_again() {
    let fixture = cpython_pr("definitions-base");
    let mut owner = opened(&fixture);
    let removed = lookup(&fixture, DiffEnd::Base, 10, "old_name");
    let added = lookup(&fixture, DiffEnd::Head, 12, "only_head");

    let at_base = hits(look(&mut owner, &removed));
    let at_head = hits(look(&mut owner, &added));

    let old = "def old_name():";
    assert_eq!(at_base, [hit(&fixture, DiffEnd::Base, (SHOP, 4, 4), old)]);
    let only = "def only_head():";
    assert_eq!(at_head, [hit(&fixture, DiffEnd::Head, (SHOP, 5, 4), only)]);
}

#[test]
fn a_builtin_is_found_outside_the_repository() {
    let fixture = cpython_pr("definitions-outside");
    let mut owner = opened(&fixture);

    let found = hits(look(
        &mut owner,
        &lookup(&fixture, DiffEnd::Head, 15, "print"),
    ));

    // typeshed declares `print` twice, as overloads.
    assert_ne!(found.len(), 0);
    for hit in found {
        let Place::Outside { path } = &hit.place else {
            panic!("{hit:?}")
        };
        assert!(path.ends_with("builtins.pyi"), "{path}");
        assert_eq!(hit.text, "def print(");
        // The peek can read the stub's code, as ty named it.
        let file = HitFile::Outside {
            path: PathBuf::from(path),
        };
        let lines = hit.line..hit.line + 1;
        let code = owner
            .files
            .read(Path::new(""), &HitLines { file, lines })
            .unwrap();
        assert_eq!(code.lines, ["def print("]);
    }
}

#[test]
fn a_name_defined_nowhere_finds_nothing() {
    let fixture = cpython_pr("definitions-nowhere");
    let mut owner = opened(&fixture);
    // The `return` keyword names nothing.
    let keyword = lookup(&fixture, DiffEnd::Head, 6, "return");

    assert_eq!(hits(look(&mut owner, &keyword)), []);
}

#[test]
fn without_a_server_a_lookup_says_to_set_it_up_and_another_language_has_no_server() {
    let fixture = cpython_pr("definitions-not-set-up");
    let mut owner = owner_of(sources(Some(fixture.checkout.clone()), None));
    let python = lookup(&fixture, DiffEnd::Head, 12, "eggs");
    let header = Lookup {
        path: "Include/patchlevel.h".to_owned(),
        ..python.clone()
    };
    let text = Lookup {
        path: "README.rst".to_owned(),
        ..python.clone()
    };

    let pr = Pr {
        at: fixture.checkout.at.clone(),
        changed: changed(),
    };
    owner.opened(&cpython(), pr);

    let rust = Lookup {
        path: "src/lib.rs".to_owned(),
        ..python.clone()
    };

    assert!(owner.servers.is_empty());
    let ty = Answer::NotSetUp {
        server: ServerName::Ty,
    };
    let rust_analyzer = Answer::NotSetUp {
        server: ServerName::RustAnalyzer,
    };
    let clangd = Answer::NotSetUp {
        server: ServerName::Clangd,
    };
    assert_eq!(look(&mut owner, &python), Ok(ty));
    assert_eq!(look(&mut owner, &rust), Ok(rust_analyzer));
    assert_eq!(look(&mut owner, &header), Ok(clangd));
    assert_eq!(look(&mut owner, &text), Ok(Answer::NoServer));
}

#[test]
fn a_lookup_before_its_pr_opened_starts_ty_with_no_file_open() {
    let fixture = cpython_pr("definitions-unopened");
    let mut owner = owner_of(sources(Some(fixture.checkout.clone()), Some(ty())));

    let found = hits(look(
        &mut owner,
        &lookup(&fixture, DiffEnd::Base, 10, "eggs"),
    ));

    let eggs = "def eggs(count):";
    let spam = ("Lib/spam.py", 1, 4);
    assert_eq!(found, [hit(&fixture, DiffEnd::Base, spam, eggs)]);

    let pr = Pr {
        at: fixture.checkout.at.clone(),
        changed: changed(),
    };
    owner.handle(Message::Opened(cpython(), pr));
    let only_head = hits(look(
        &mut owner,
        &lookup(&fixture, DiffEnd::Head, 12, "only_head"),
    ));

    let only = "def only_head():";
    assert_eq!(
        only_head,
        [hit(&fixture, DiffEnd::Head, (SHOP, 5, 4), only)]
    );
}

#[test]
fn a_pr_at_other_commits_gets_a_new_ty() {
    let fixture = cpython_pr("definitions-moved");
    let other = another("definitions-moved-other");
    let (ty, _ty_folder) = ty_program("definitions-moved-ty", vec![json!([])]);
    let mut owner = opened_with(&fixture, (ServerName::Ty, ty), changed());
    let first = owner
        .servers
        .get(&ty_of(cpython()))
        .map(|ty| ty.at().clone());
    let asked = ask(
        &mut owner,
        &lookup(&fixture, DiffEnd::Head, 12, "eggs"),
        Ticket(1),
    );
    let source_of_other = other.checkout.clone();
    owner.sources.checkout = Box::new(move |_| Some(source_of_other.clone()));

    let pr = Pr {
        at: other.checkout.at.clone(),
        changed: changed(),
    };
    owner.opened(&cpython(), pr);

    let now = owner
        .servers
        .get(&ty_of(cpython()))
        .map(|ty| ty.at().clone());
    assert_eq!(first, Some(fixture.checkout.at.clone()));
    assert_eq!(now, Some(other.checkout.at.clone()));
    // The lookup the old ty worked on is cancelled, so its failure can't stop the new ty.
    assert_eq!(asked.answer.try_recv(), Ok(Ok(Answer::Cancelled)));
    assert!(owner.running.is_none());
}

#[test]
fn a_lookup_while_the_checkout_is_elsewhere_fails_and_starts_nothing() {
    let fixture = cpython_pr("definitions-elsewhere");
    let other = another("definitions-elsewhere-other");
    let mut owner = owner_of(sources(Some(other.checkout.clone()), Some(ty())));

    let asked = ask(
        &mut owner,
        &lookup(&fixture, DiffEnd::Head, 12, "eggs"),
        Ticket(1),
    );
    let answer = answer_of(&mut owner, &asked);

    let message = "Tsugiki has no copy of this PR's files for ty to read yet.";
    assert_eq!(answer, Err(Error::new(ErrorKind::NotFound, message)));
    assert!(owner.servers.is_empty());
    // ty didn't start, so the peek never said it did.
    assert_eq!(asked.waited.try_iter().count(), 0);
}

#[test]
fn a_lookup_at_commits_the_checkout_isn_t_at_leaves_the_running_ty_alone() {
    let fixture = cpython_pr("definitions-stale");
    let other = another("definitions-stale-other");
    let (mut owner, _fake) = fake_ty(&fixture, vec![json!([])]);

    let answer = look(&mut owner, &lookup(&other, DiffEnd::Head, 12, "eggs"));

    assert!(answer.is_err());
    let running = owner
        .servers
        .get(&ty_of(cpython()))
        .map(|ty| ty.at().clone());
    assert_eq!(running, Some(fixture.checkout.at.clone()));
}

#[test]
fn the_files_tab_reading_its_pr_again_starts_nothing_again() {
    let fixture = cpython_pr("definitions-again");
    let asked = Arc::new(AtomicU32::new(0));
    let counted = Arc::clone(&asked);
    // Each start looks for the checkout first.
    let mut owner = owner_of(Sources {
        checkout: Box::new(move |_| {
            #[expect(unused_results, reason = "the test reads the count at the end")]
            counted.fetch_add(1, Ordering::Relaxed);
            None
        }),
        servers: Box::new(move |_| Some(PathBuf::from("no-ty.exe"))),
        idle: idle_after(Duration::from_secs(3600)),
        changed: Box::new(|_| {}),
    });
    let pr = Pr {
        at: fixture.checkout.at.clone(),
        changed: changed(),
    };

    owner.opened(&cpython(), pr.clone());
    owner.opened(&cpython(), pr);

    assert_eq!(asked.load(Ordering::Relaxed), 1);
}

#[test]
fn a_ty_no_lookup_reaches_for_the_idle_time_stops_and_the_next_lookup_starts_it_again() {
    let fixture = cpython_pr("definitions-idle");
    let (ty, _ty_folder) = ty_program("definitions-idle-ty", vec![only_head_in_shop(&fixture)]);
    let idle = Duration::from_secs(1);
    let mut owner = owner_of(Sources {
        idle: idle_after(idle),
        ..sources(Some(fixture.checkout.clone()), Some(ty))
    });
    let pr = Pr {
        at: fixture.checkout.at.clone(),
        changed: changed(),
    };
    owner.opened(&cpython(), pr);
    let at_head = lookup(&fixture, DiffEnd::Head, 12, "only_head");

    let asked = ask(&mut owner, &at_head, Ticket(1));
    // A lookup keeps the server it asked, however long the server takes.
    owner.stop_idle(Instant::now() + idle * 10, idle);
    let first = hits(answer_of(&mut owner, &asked));
    // The answer counts as a use.
    owner.stop_idle(Instant::now() + idle / 2, idle);
    let kept = owner.servers.contains_key(&ty_of(cpython()));
    // The thread waits for its next message only until ty has been idle that long, and then stops it.
    let own = owner.own.clone();
    let later = thread::spawn(move || {
        thread::sleep(idle * 2);
        own.send(Message::Cancel(Ticket(9))).is_ok()
    });
    // The ty it stops says it ended before the cancel comes.
    let message = loop {
        let message = owner.next().unwrap();
        if matches!(message, Message::Cancel(_)) {
            break message;
        }
        owner.handle(message);
    };
    assert!(later.join().unwrap(), "the owner stopped listening");
    let stopped = owner.servers.is_empty();
    let idle_row = ty_row(&owner.told);
    let again = ask(&mut owner, &at_head, Ticket(2));
    let second = hits(answer_of(&mut owner, &again));

    assert!(kept);
    assert!(matches!(message, Message::Cancel(Ticket(9))));
    assert!(stopped);
    assert_eq!(idle_row.status, ServerStatus::Idle);
    assert_eq!(ty_row(&owner.told).status, ServerStatus::Running);
    assert_eq!(second, first);
    let starting = Waiting::Starting {
        server: ServerName::Ty,
    };
    assert_eq!(again.waited.try_iter().next(), Some(starting));
}

#[test]
fn removing_a_repository_stops_its_servers_cancels_the_lookup_on_one_and_leaves_the_others() {
    let fixture = cpython_pr("definitions-remove");
    let second = another("definitions-remove-other");
    let other = RepositoryName::parse("tsugiki/tsugiki").unwrap();
    let (ty, _ty_folder) = ty_program("definitions-remove-ty", vec![json!([])]);
    let (checkout, elsewhere, theirs) = (
        fixture.checkout.clone(),
        second.checkout.clone(),
        other.clone(),
    );
    let mut owner = owner_of(Sources {
        checkout: Box::new(move |repository| {
            Some(if *repository == theirs {
                elsewhere.clone()
            } else {
                checkout.clone()
            })
        }),
        ..sources(None, Some(ty))
    });
    let pr = |fixture: &Fixture, changed: Vec<String>| Pr {
        at: fixture.checkout.at.clone(),
        changed,
    };
    owner.opened(&cpython(), pr(&fixture, changed()));
    owner.opened(&other, pr(&second, vec!["a.py".to_owned()]));
    let asked = ask(
        &mut owner,
        &lookup(&fixture, DiffEnd::Head, 12, "only_head"),
        Ticket(1),
    );

    let (reply, removed) = mpsc::channel();
    owner.handle(Message::Remove(cpython(), reply));
    // ty's process works in the checkout, so on Windows the folder goes only once it has ended.
    let deleted = std::fs::remove_dir_all(fixture.checkout.folder.parent().unwrap());

    removed.try_recv().unwrap();
    assert!(matches!(asked.answer.try_recv(), Ok(Ok(Answer::Cancelled))));
    deleted.unwrap();
    let left: Vec<&Key> = owner.servers.keys().collect();
    assert_eq!(left, [&ty_of(other)]);
    assert!(!owner.prs.contains_key(&cpython()));
}

/// A highlight asked through the handle hands back what a running ty finds, and one asked after the
/// servers' thread stopped answers empty, as a lookup answers its stopped error: the thread is gone,
/// so no answer can come back (#1323).
#[test]
fn a_highlight_asked_through_the_handle_hands_back_what_ty_finds_and_answers_empty_once_stopped() {
    let source = "def outer():\n    i = 1\n    return i\n";
    let fixture = Fixture::new(
        "definitions-highlight-handle",
        &[("Include/patchlevel.h", PATCHLEVEL), ("a.py", "")],
        &[("a.py", Some(source))],
    );
    let definitions = Definitions::start(sources(Some(fixture.checkout.clone()), Some(ty())));
    let at = fixture.checkout.at.clone();

    definitions.opened(cpython(), at, &["a.py".to_owned()]);
    let asked = lookup_in(&fixture, ("a.py", DiffEnd::Head), (2, "i"), source);
    let found = definitions.highlights(asked.clone(), Ticket(1));

    definitions.stop(Duration::from_secs(10));
    let stopped = definitions.highlights(asked, Ticket(2));

    assert_eq!(
        found,
        vec![
            SymbolOccurrence {
                line: 2,
                start: 4,
                end: 5
            },
            SymbolOccurrence {
                line: 3,
                start: 11,
                end: 12
            },
        ]
    );
    assert_eq!(stopped, Vec::new());
}

#[test]
fn the_handle_removes_a_repository_once_its_ty_has_ended() {
    let fixture = cpython_pr("definitions-handle-remove");
    let (ty, _ty_folder) = ty_program("definitions-handle-remove-ty", vec![json!([])]);
    let definitions = Definitions::start(sources(Some(fixture.checkout.clone()), Some(ty)));
    let at = fixture.checkout.at.clone();

    definitions.opened(cpython(), at, &[SHOP.to_owned()]);
    definitions.remove(cpython());
    let deleted = std::fs::remove_dir_all(fixture.checkout.folder.parent().unwrap());
    definitions.stop(Duration::from_secs(10));
    definitions.remove(cpython());

    deleted.unwrap();
}

#[test]
fn a_new_lookup_cancels_the_one_running_whose_late_answer_goes_nowhere() {
    let fixture = cpython_pr("definitions-cancel-newer");
    let mut owner = opened(&fixture);
    let first = lookup(&fixture, DiffEnd::Head, 12, "eggs");
    let second = lookup(&fixture, DiffEnd::Head, 12, "only_head");

    let asked = ask(&mut owner, &first, Ticket(1));
    let found = hits(look(&mut owner, &second));

    assert_eq!(
        asked.answer.try_iter().collect::<Vec<_>>(),
        [Ok(Answer::Cancelled)]
    );
    let only = "def only_head():";
    assert_eq!(found, [hit(&fixture, DiffEnd::Head, (SHOP, 5, 4), only)]);
    assert!(owner.running.is_none());
}

#[test]
fn a_cancel_cancels_the_lookup_running_and_ty_goes_on() {
    let fixture = cpython_pr("definitions-cancel");
    let mut owner = opened(&fixture);
    let at_head = lookup(&fixture, DiffEnd::Head, 12, "only_head");

    let asked = ask(&mut owner, &at_head, Ticket(2));
    // A late cancel for an older lookup leaves this one be.
    owner.handle(Message::Cancel(Ticket(1)));
    owner.handle(Message::Cancel(Ticket(2)));
    let cancelled = answer_of(&mut owner, &asked);
    // A cancel for a lookup that has answered does nothing.
    owner.handle(Message::Cancel(Ticket(2)));
    let again = hits(look(&mut owner, &at_head));

    assert_eq!(cancelled, Ok(Answer::Cancelled));
    assert_eq!(again.len(), 1);
}

#[test]
fn a_cancel_the_core_takes_before_its_lookup_cancels_it_and_ty_is_asked_nothing() {
    let fixture = cpython_pr("definitions-cancel-early");
    let (mut owner, fake) = fake_ty(&fixture, vec![json!([])]);
    let at_head = lookup(&fixture, DiffEnd::Head, 12, "only_head");

    owner.handle(Message::Cancel(Ticket(1)));
    let asked = ask(&mut owner, &at_head, Ticket(1));

    assert_eq!(asked.answer.try_recv(), Ok(Ok(Answer::Cancelled)));
    assert_eq!(asked.waited.try_iter().count(), 0);
    assert!(owner.running.is_none());
    assert_eq!(owner.asked, 0);
    assert_eq!(fake.asked(), 0);
}

#[test]
fn a_lookup_says_ty_starts_then_that_it_asks_and_a_running_ty_is_only_asked() {
    let fixture = cpython_pr("definitions-waiting");
    let (ty, _ty_folder) = ty_program("definitions-waiting-ty", vec![only_head_in_shop(&fixture)]);
    let mut owner = owner_of(sources(Some(fixture.checkout.clone()), Some(ty)));
    let at_head = lookup(&fixture, DiffEnd::Head, 12, "eggs");

    let first = ask(&mut owner, &at_head, Ticket(1));
    assert_found(answer_of(&mut owner, &first));
    let second = ask(&mut owner, &at_head, Ticket(2));
    assert_found(answer_of(&mut owner, &second));

    let server = ServerName::Ty;
    let starting = Waiting::Starting { server };
    let asking = Waiting::Asking { server };
    assert_eq!(
        first.waited.try_iter().collect::<Vec<_>>(),
        [starting, asking]
    );
    assert_eq!(second.waited.try_iter().collect::<Vec<_>>(), [asking]);
}

#[test]
fn a_lookup_asked_again_while_ty_starts_asks_ty_nothing() {
    let fixture = cpython_pr("definitions-again-starting");
    let (ty, _ty_folder) = ty_program("definitions-again-starting-ty", vec![json!([])]);
    let mut owner = owner_of(sources(Some(fixture.checkout.clone()), Some(ty)));
    let at_head = lookup(&fixture, DiffEnd::Head, 12, "eggs");
    // The newer lookup waits in the thread's messages while ty starts.
    let (reply, _answer) = mpsc::channel();
    let newer = Asker {
        ticket: Ticket(2),
        reply,
        waiting: Box::new(|_| {}),
        index: Box::new(|_| {}),
    };
    owner
        .own
        .send(Message::LookUp(at_head.clone(), newer))
        .unwrap();

    let asked = ask(&mut owner, &at_head, Ticket(1));

    assert_eq!(asked.answer.try_recv(), Ok(Ok(Answer::Cancelled)));
    assert!(owner.running.is_none());
    assert_eq!(owner.asked, 0);
}

#[test]
fn a_lookup_cancelled_while_ty_starts_asks_ty_nothing() {
    let fixture = cpython_pr("definitions-cancel-starting");
    let (ty, _ty_folder) = ty_program("definitions-cancel-starting-ty", vec![json!([])]);
    let mut owner = owner_of(sources(Some(fixture.checkout.clone()), Some(ty)));
    let at_head = lookup(&fixture, DiffEnd::Head, 12, "eggs");
    // The cancels wait in the thread's messages while ty starts: one for an older lookup, and one for this.
    owner.own.send(Message::Cancel(Ticket(1))).unwrap();
    owner.own.send(Message::Cancel(Ticket(2))).unwrap();

    let asked = ask(&mut owner, &at_head, Ticket(2));

    assert_eq!(asked.answer.try_recv(), Ok(Ok(Answer::Cancelled)));
    let server = ServerName::Ty;
    assert_eq!(
        asked.waited.try_iter().collect::<Vec<_>>(),
        [Waiting::Starting { server }]
    );
    assert!(owner.running.is_none());
    assert_eq!(owner.queued.len(), 2);
}

#[test]
fn a_cancel_for_an_older_lookup_while_ty_starts_leaves_the_new_one_be() {
    let fixture = cpython_pr("definitions-cancel-older");
    let eggs = location(&fixture, "Lib/spam.py", (0, 4));
    let (ty, _ty_folder) = ty_program("definitions-cancel-older-ty", vec![eggs]);
    let mut owner = owner_of(sources(Some(fixture.checkout.clone()), Some(ty)));
    let at_base = lookup(&fixture, DiffEnd::Base, 10, "eggs");
    // Nor does a PR that opens meanwhile.
    let pr = Pr {
        at: fixture.checkout.at.clone(),
        changed: changed(),
    };
    owner.own.send(Message::Opened(cpython(), pr)).unwrap();
    owner.own.send(Message::Cancel(Ticket(1))).unwrap();

    let asked = ask(&mut owner, &at_base, Ticket(2));
    let found = hits(answer_of(&mut owner, &asked));

    assert_eq!(found.len(), 1);
}

#[test]
fn a_ty_that_ends_before_it_answers_fails_its_lookup_and_the_next_one_starts_it_again() {
    let fixture = cpython_pr("definitions-stopped");
    // The fake runs on after the client says it ended, as the core then hears no exit.
    let (ty, _ty_folder) = ty_program("definitions-stopped-ty", vec![only_head_in_shop(&fixture)]);
    let mut owner = opened_with(&fixture, (ServerName::Ty, ty), changed());
    let at_head = lookup(&fixture, DiffEnd::Head, 12, "only_head");

    let asked = ask(&mut owner, &at_head, Ticket(1));
    let id = owner.running.as_ref().unwrap().id;
    // What the client hands back when ty ends before it answers. ty's own answer then goes nowhere.
    owner.handle(Message::Answered(id, Err(RequestError::Exited)));
    let failed = answer_of(&mut owner, &asked);
    let again = hits(look(&mut owner, &at_head));

    let message = failed.unwrap_err().message;
    assert!(message.starts_with("ty couldn't answer: "), "{message}");
    assert_eq!(again.len(), 1);
}

#[test]
fn a_ty_that_doesnt_start_says_why() {
    let fixture = cpython_pr("definitions-no-start");
    let missing = fixture.checkout.folder.join("no-ty.exe");
    let mut owner = owner_of(sources(Some(fixture.checkout.clone()), Some(missing)));

    let found = look(&mut owner, &lookup(&fixture, DiffEnd::Head, 12, "eggs"));

    let Ok(Answer::Problem {
        server: ServerName::Ty,
        problem: ServerProblem::DidNotStart { cause },
    }) = found
    else {
        panic!("{found:?}")
    };
    // The OS says the program isn't there, in its own words.
    assert!(cause.contains("os error"), "{cause}");
    let row = &owner.told[0];
    assert_eq!(row.server, ServerName::Ty);
    let problem = ServerProblem::DidNotStart { cause };
    assert_eq!(row.status, ServerStatus::Problem { problem });
}

/// The path of the git that runs the tests, which is no language server.
fn git_program(folder: &Path) -> PathBuf {
    let exec_path = tsugiki_test_git::git(folder, &["--exec-path"]);
    let name = if cfg!(windows) { "git.exe" } else { "git" };
    PathBuf::from(exec_path.trim()).join(name)
}

#[test]
fn a_program_that_isnt_a_language_server_stops_and_says_how() {
    let fixture = cpython_pr("definitions-not-a-server");
    // git ends at once on `git server`, before it answers `initialize`.
    let git = git_program(&fixture.checkout.folder);
    let mut owner = owner_of(sources(Some(fixture.checkout.clone()), Some(git)));

    let found = look(&mut owner, &lookup(&fixture, DiffEnd::Head, 12, "eggs"));

    let Ok(Answer::Problem {
        problem: ServerProblem::Stopped { code, stderr_tail },
        ..
    }) = found
    else {
        panic!("{found:?}")
    };
    assert_eq!(code, Some(1));
    assert!(
        stderr_tail.contains("'server' is not a git command"),
        "{stderr_tail}"
    );
}

#[test]
fn a_rust_analyzer_outside_a_toolchain_didnt_start_and_says_why() {
    let fixture = crate_with_a_build_script("definitions-rust-outside");
    // Its folder's parent holds no `lib/rustlib`, as rustup's proxy in `~/.cargo/bin` doesn't.
    let program = fixture
        .checkout
        .folder
        .join(format!("rust-analyzer{}", std::env::consts::EXE_SUFFIX));
    let checkout = fixture.checkout.clone();
    let mut owner = owner_of(sources_for(
        Some(checkout),
        ServerName::RustAnalyzer,
        Some(program),
    ));

    let found = look(&mut owner, &rust_lookup(&fixture, 10, "only_head"));

    let Ok(Answer::Problem {
        server: ServerName::RustAnalyzer,
        problem: ServerProblem::DidNotStart { cause },
    }) = found
    else {
        panic!("{found:?}")
    };
    assert!(cause.contains("isn't inside a Rust toolchain"), "{cause}");
}

/// What [`LanguageServer::initialize`] says of a fake clangd that does what `initialize` says with
/// `initialize`, as a server that waits to be quiescent, as rust-analyzer does.
fn not_ready(fixture: &Fixture, initialize: Initialize) -> Option<NotReady> {
    let owner = owner_of(sources(Some(fixture.checkout.clone()), None));
    let (_fake, client) = FakeClangd::starting(vec![json!(null)], initialize);
    let mut setup = clangd::setup(&fixture.checkout.folder, Path::new("clangd")).unwrap();
    setup.ready = Ready::Quiescent;
    let key = (cpython(), ServerName::Clangd);
    let none: [String; 0] = [];
    let checkout = (fixture.checkout.clone(), none.as_slice());
    LanguageServer::initialize((setup, client), checkout, news(&owner.own, &key)).err()
}

#[test]
fn a_server_that_refuses_initialize_didnt_start_and_one_that_ends_before_it_is_quiescent_stopped() {
    let fixture = c_files("definitions-initialize");

    let refused = not_ready(&fixture, Initialize::Refuse);
    let left = not_ready(&fixture, Initialize::AnswerThenLeave);

    let Some(NotReady::Problem(ServerProblem::DidNotStart { cause })) = refused else {
        panic!("{refused:?}")
    };
    assert!(cause.contains("the workspace can't be read"), "{cause}");
    let stopped = ServerProblem::Stopped {
        code: Some(0),
        stderr_tail: String::new(),
    };
    assert!(
        matches!(&left, Some(NotReady::Problem(problem)) if *problem == stopped),
        "{left:?}"
    );
}

#[test]
fn a_lookup_clangd_fails_says_why_and_the_core_forgets_that_clangd() {
    let fixture = c_files("definitions-failed-first");
    let failure = json!({"error": {"code": -32603, "message": "clangd broke"}});
    let (mut owner, _fake) = fake_clangd_answering(&fixture, vec![failure]);

    let found = look(
        &mut owner,
        &c_lookup(&fixture, DiffEnd::Head, 11, "spam_count"),
    );

    let message = found.unwrap_err().message;
    assert!(message.starts_with("clangd couldn't answer: "), "{message}");
    assert!(message.contains("clangd broke"), "{message}");
    assert!(owner.servers.is_empty());
}

/// A path on another drive, but not from its root, stays relative when joined to the checkout's.
#[cfg(windows)]
#[test]
fn a_lookup_at_a_path_that_isn_t_a_file_of_the_checkout_fails_and_ty_goes_on() {
    let fixture = cpython_pr("definitions-odd-path");
    let only_head = location(&fixture, SHOP, (4, 4));
    let (mut owner, _fake) = fake_ty(&fixture, vec![only_head]);
    let odd = Lookup {
        path: "D:odd.py".to_owned(),
        ..lookup(&fixture, DiffEnd::Head, 12, "eggs")
    };

    let failed = look(&mut owner, &odd);
    let again = hits(look(
        &mut owner,
        &lookup(&fixture, DiffEnd::Head, 12, "eggs"),
    ));

    let message = "The Lookup checkout isn't at a full path.";
    assert_eq!(failed, Err(Error::new(ErrorKind::Internal, message)));
    assert_eq!(again.len(), 1);
}

#[test]
fn a_plain_path_drops_its_dot_and_dot_dot_parts() {
    // A path keeps a `.` only at its start.
    let path = Path::new(".")
        .join("work")
        .join("lookup")
        .join("..")
        .join("a.py");

    assert_eq!(plain(&path), Path::new("work").join("a.py"));
}

#[test]
fn the_files_a_server_reads_are_python_rust_and_c_files() {
    let files = [
        "a.py",
        "b.pyi",
        "c.c",
        "d.pyc",
        "odd\nname.py",
        "e.rs",
        "f.rsx",
        "g.h",
        "h.c.h",
        "i.cpp",
    ]
    .map(str::to_owned);

    assert_eq!(
        served_files(&files),
        ["a.py", "b.pyi", "c.c", "e.rs", "g.h", "h.c.h"]
    );
}

#[test]
fn the_handle_starts_ty_for_a_python_pr_and_looks_up_on_its_thread() {
    let fixture = cpython_pr("definitions-handle");
    let (ty, _ty_folder) = ty_program("definitions-handle-ty", vec![only_head_in_shop(&fixture)]);
    let definitions = Definitions::start(sources(Some(fixture.checkout.clone()), Some(ty)));
    let files = [SHOP, "Lib/added.py", "README.rst"].map(str::to_owned);
    let at = fixture.checkout.at.clone();
    let at_head = lookup(&fixture, DiffEnd::Head, 12, "only_head");

    definitions.opened(cpython(), at.clone(), &files);
    definitions.opened(cpython(), at, &["c.c".to_owned()]);
    let (hears, waited) = heard();
    let found = hits(definitions.look_up(at_head.clone(), Ticket(1), (hears, unheard())));
    // The lookup has answered, so nothing is cancelled.
    definitions.cancel(Ticket(1));
    definitions.stop(Duration::from_secs(10));
    // ty's process works in the checkout, so on Windows the folder goes only once it has ended.
    let removed = std::fs::remove_dir_all(fixture.checkout.folder.parent().unwrap());
    let after = definitions.look_up(at_head, Ticket(2), (Box::new(|_| {}), unheard()));

    let only = "def only_head():";
    assert_eq!(found, [hit(&fixture, DiffEnd::Head, (SHOP, 5, 4), only)]);
    // ty started when the PR opened.
    let asking = Waiting::Asking {
        server: ServerName::Ty,
    };
    assert_eq!(waited.try_iter().collect::<Vec<_>>(), [asking]);
    removed.unwrap();
    let stopped = Error::new(ErrorKind::Internal, "Tsugiki's lookups have stopped.");
    assert_eq!(after, Err(stopped));
}

#[test]
fn a_pr_whose_ty_doesnt_start_is_logged_and_its_lookup_says_why() {
    let fixture = cpython_pr("definitions-handle-no-start");
    let missing = fixture.checkout.folder.join("no-ty.exe");
    let definitions = Definitions::start(sources(Some(fixture.checkout.clone()), Some(missing)));
    let at = fixture.checkout.at.clone();

    definitions.opened(cpython(), at, &[SHOP.to_owned()]);
    let found = definitions.look_up(
        lookup(&fixture, DiffEnd::Head, 12, "eggs"),
        Ticket(1),
        (Box::new(|_| {}), unheard()),
    );
    let rows = definitions.rows();

    assert!(
        matches!(
            found,
            Ok(Answer::Problem {
                server: ServerName::Ty,
                problem: ServerProblem::DidNotStart { .. }
            })
        ),
        "{found:?}"
    );
    assert!(matches!(ty_row(&rows).status, ServerStatus::Problem { .. }));
}

#[test]
fn the_thread_stops_once_the_last_handle_is_gone() {
    let fixture = cpython_pr("definitions-dropped");
    // The thread holds the sources, so this channel closes once it has ended.
    let (alive, ended) = mpsc::channel::<()>();
    let definitions = Definitions::start(Sources {
        checkout: Box::new(|_| None),
        servers: Box::new(move |_| {
            let _alive = &alive;
            None
        }),
        idle: idle_after(Duration::from_secs(3600)),
        changed: Box::new(|_| {}),
    });
    let copy = definitions.clone();

    drop(definitions);
    let python = lookup(&fixture, DiffEnd::Head, 12, "eggs");
    let answer = copy.look_up(python, Ticket(1), (Box::new(|_| {}), unheard()));
    let still = ended.try_recv();
    drop(copy);
    let after = ended.recv_timeout(Duration::from_secs(10));

    let ty = ServerName::Ty;
    assert_eq!(answer, Ok(Answer::NotSetUp { server: ty }));
    assert_eq!(still, Err(mpsc::TryRecvError::Empty));
    assert_eq!(after, Err(mpsc::RecvTimeoutError::Disconnected));
}

const SHOP_RS: &str = "src/lib.rs";

const SHOP_RS_AT_BASE: &str = "\
mod stock;
shout::shout!();

pub struct Shop {
    count: u32,
}

impl Shop {
    pub fn sell(&self) -> String {
        let total = self.count + stock::left();
        self.price(total)
    }

    fn price(&self, total: u32) -> String {
        total.to_string()
    }
}
";

const SHOP_RS_AT_HEAD: &str = "\
mod stock;
shout::shout!();

pub struct Shop {
    count: u32,
}

impl Shop {
    pub fn sell(&self) -> String {
        let total = self.count + stock::left() + only_head();
        self.price(total)
    }

    fn price(&self, total: u32) -> String {
        total.to_string()
    }
}

fn only_head() -> u32 {
    2
}
";

/// A Cargo workspace whose build script and proc macro would each write a file into the checkout, with a
/// `rust-analyzer.toml` that turns both on, a `rust-toolchain.toml` that names a toolchain nobody has, and a
/// dependency no cargo cache holds. The PR changes `src/lib.rs`.
fn crate_with_a_build_script(name: &str) -> Fixture {
    let manifest = "\
[package]
name = \"shop\"
version = \"0.1.0\"
edition = \"2021\"

[workspace]
members = [\"shout\"]

[dependencies]
shout = { path = \"shout\" }
in-no-cache = \"1\"
";
    let build = "fn main() {\n    std::fs::write(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/built\"), \"\").unwrap();\n}\n";
    let shout_manifest = "[package]\nname = \"shout\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\nproc-macro = true\n";
    let shout = "\
use proc_macro::TokenStream;

#[proc_macro]
pub fn shout(_: TokenStream) -> TokenStream {
    std::fs::write(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/expanded\"), \"\").unwrap();
    TokenStream::new()
}
";
    Fixture::new(
        name,
        &[
            ("Cargo.toml", manifest),
            ("build.rs", build),
            ("shout/Cargo.toml", shout_manifest),
            ("shout/src/lib.rs", shout),
            ("src/stock.rs", "pub fn left() -> u32 {\n    3\n}\n"),
            (SHOP_RS, SHOP_RS_AT_BASE),
            (
                "rust-analyzer.toml",
                "[cargo.buildScripts]\nenable = true\n\n[procMacro]\nenable = true\n",
            ),
            ("rust-toolchain.toml", "[toolchain]\nchannel = \"1.42.0\"\n"),
        ],
        &[(SHOP_RS, Some(SHOP_RS_AT_HEAD))],
    )
}

/// The servers' thread, run here, with rust-analyzer set up and the fixture's PR opened.
fn rust_opened(fixture: &Fixture) -> Owner {
    let rust_analyzer = (ServerName::RustAnalyzer, super::testing::rust_analyzer());
    opened_with(fixture, rust_analyzer, vec![SHOP_RS.to_owned()])
}

/// A lookup of `word` on line `line` of `src/lib.rs` at the head.
fn rust_lookup(fixture: &Fixture, line: u32, word: &str) -> Lookup {
    let at = (SHOP_RS, DiffEnd::Head);
    lookup_in(fixture, at, (line, word), SHOP_RS_AT_HEAD)
}

#[test]
fn rust_analyzer_finds_a_local_a_method_a_function_elsewhere_or_at_the_head_and_a_std_type() {
    let fixture = crate_with_a_build_script("definitions-rust");
    let mut owner = rust_opened(&fixture);
    // rust-analyzer waits for the first lookup in Rust.
    let started_with_pr = owner.servers.len();

    let mut found = |line, word| hits(look(&mut owner, &rust_lookup(&fixture, line, word)));
    let local = found(11, "total");
    let method = found(11, "price");
    let elsewhere = found(10, "left");
    let head = found(10, "only_head");
    let standard = found(9, "String");

    let at = |side, place, text| vec![hit(&fixture, side, place, text)];
    assert_eq!(started_with_pr, 0);
    let total = "        let total = self.count + stock::left() + only_head();";
    assert_eq!(local, at(DiffEnd::Head, (SHOP_RS, 10, 12), total));
    let price = "    fn price(&self, total: u32) -> String {";
    assert_eq!(method, at(DiffEnd::Head, (SHOP_RS, 14, 7), price));
    let left = "pub fn left() -> u32 {";
    assert_eq!(elsewhere, at(DiffEnd::Base, ("src/stock.rs", 1, 7), left));
    let only_head = "fn only_head() -> u32 {";
    assert_eq!(head, at(DiffEnd::Head, (SHOP_RS, 19, 3), only_head));
    let [string] = standard.as_slice() else {
        panic!("{standard:?}");
    };
    let Place::Outside { path } = &string.place else {
        panic!("{string:?}");
    };
    assert!(path.ends_with("string.rs"), "{path}");
    assert_eq!(string.text, "pub struct String {");
    // Nothing built or ran the build script or the proc macro, whatever `rust-analyzer.toml` says.
    let folder = &fixture.checkout.folder;
    assert!(!folder.join("built").exists());
    assert!(!folder.join("shout/expanded").exists());
    assert!(!folder.join("target").exists());
}

#[test]
fn a_pr_at_other_commits_stops_its_rust_analyzer_and_cancels_the_lookup_on_it() {
    let fixture = crate_with_a_build_script("definitions-rust-moved");
    let moved = another("definitions-rust-moved-on");
    let program = super::testing::rust_analyzer();
    let sources = sources_for(
        Some(fixture.checkout.clone()),
        ServerName::RustAnalyzer,
        Some(program.clone()),
    );
    let mut setup = rust_analyzer::setup(&program).unwrap();
    // The fake never says it is quiescent: a real rust-analyzer takes seconds to load the workspace, as
    // `rust_analyzer_finds_a_local_…` waits for.
    setup.ready = Ready::Initialized;
    let playing = (ServerName::RustAnalyzer, setup, vec![SHOP_RS.to_owned()]);
    // Its answer never comes, so the lookup is under way when the PR moves.
    let silent = vec![json!({"silent": true})];
    let (mut owner, _fake) = fake_server(&fixture, sources, playing, (silent, &|_| {}));
    let asked = ask(&mut owner, &rust_lookup(&fixture, 10, "left"), Ticket(1));
    let started = owner.servers.len();

    let pr = Pr {
        at: moved.checkout.at.clone(),
        changed: Vec::new(),
    };
    owner.opened(&cpython(), pr);

    assert_eq!(started, 1);
    assert!(owner.servers.is_empty());
    assert_eq!(asked.answer.try_recv(), Ok(Ok(Answer::Cancelled)));
}

const EGGS_C: &str = "Objects/eggs.c";

const EGGS_C_AT_BASE: &str = "\
#include \"spam.h\"

static int old_helper(void)
{
    return 1;
}

static int eggs_twice(int count)
{
    int total = count * 2;
    return total + old_helper() + spam_count(SPAM_LIMIT);
}

int eggs(void)
{
    return eggs_twice(3);
}
";

const EGGS_C_AT_HEAD: &str = "\
#include \"spam.h\"

static int only_head(void)
{
    return 2;
}

static int eggs_twice(int count)
{
    int total = count * 2;
    return total + only_head() + spam_count(SPAM_LIMIT);
}

int eggs(void)
{
    return eggs_twice(3);
}
";

/// A file the PR in [`c_files`] doesn't change.
const OTHER_C: &str = "Objects/other.c";

const OTHER_C_TEXT: &str =
    "#include \"spam.h\"\n\nint spam_count(int limit)\n{\n    return limit + 1;\n}\n";

/// A Repository with CPython's layout, whose `Objects/other.c` defines what `Include/spam.h` declares. The PR
/// changes `Objects/eggs.c`.
fn c_files(name: &str) -> Fixture {
    Fixture::new(
        name,
        &[
            ("Include/patchlevel.h", PATCHLEVEL),
            (
                "Include/spam.h",
                "#define SPAM_LIMIT 10\n\nint spam_count(int limit);\n",
            ),
            (OTHER_C, OTHER_C_TEXT),
            (EGGS_C, EGGS_C_AT_BASE),
        ],
        &[(EGGS_C, Some(EGGS_C_AT_HEAD))],
    )
}

/// The servers' thread, run here, with clangd set up and the fixture's PR opened.
fn c_opened(fixture: &Fixture) -> Owner {
    let clangd = (ServerName::Clangd, super::testing::clangd());
    opened_with(fixture, clangd, vec![EGGS_C.to_owned()])
}

/// A lookup of `word` on line `line` of `Objects/eggs.c` at `side`.
fn c_lookup(fixture: &Fixture, side: DiffEnd, line: u32, word: &str) -> Lookup {
    let text = match side {
        DiffEnd::Base => EGGS_C_AT_BASE,
        DiffEnd::Head => EGGS_C_AT_HEAD,
    };
    lookup_in(fixture, (EGGS_C, side), (line, word), text)
}

/// A lookup of `word` on line `line` of `path` at `side`, whose text there is `text`.
fn lookup_in(
    fixture: &Fixture,
    (path, side): (&str, DiffEnd),
    (line, word): (u32, &str),
    text: &str,
) -> Lookup {
    let found = (text.lines())
        .nth(usize::try_from(line - 1).unwrap())
        .unwrap();
    let byte = found.find(word).unwrap();
    Lookup {
        repository: cpython(),
        at: fixture.checkout.at.clone(),
        path: path.to_owned(),
        side,
        line,
        column: tsugiki_lsp::utf16::column_of(found, byte),
    }
}

#[test]
fn clangd_finds_a_local_a_parameter_a_macro_a_static_function_and_a_name_at_either_side() {
    let fixture = c_files("definitions-c");
    let mut owner = c_opened(&fixture);
    // clangd starts with the PR.
    let started_with_pr = owner.servers.len();

    let mut found =
        |side, line, word| hits(look(&mut owner, &c_lookup(&fixture, side, line, word)));
    let local = found(DiffEnd::Head, 11, "total");
    let parameter = found(DiffEnd::Head, 10, "count");
    let r#macro = found(DiffEnd::Head, 11, "SPAM_LIMIT");
    let function = found(DiffEnd::Head, 16, "eggs_twice");
    let head = found(DiffEnd::Head, 11, "only_head");
    let base = found(DiffEnd::Base, 11, "old_helper");

    let at = |side, place, text| vec![hit(&fixture, side, place, text)];
    assert_eq!(started_with_pr, 1);
    let total = "    int total = count * 2;";
    assert_eq!(local, at(DiffEnd::Head, (EGGS_C, 10, 8), total));
    let eggs_twice = "static int eggs_twice(int count)";
    assert_eq!(parameter, at(DiffEnd::Head, (EGGS_C, 8, 26), eggs_twice));
    let limit = "#define SPAM_LIMIT 10";
    assert_eq!(r#macro, at(DiffEnd::Base, ("Include/spam.h", 1, 8), limit));
    assert_eq!(function, at(DiffEnd::Head, (EGGS_C, 8, 11), eggs_twice));
    let only_head = "static int only_head(void)";
    assert_eq!(head, at(DiffEnd::Head, (EGGS_C, 3, 11), only_head));
    let old_helper = "static int old_helper(void)";
    assert_eq!(base, at(DiffEnd::Base, (EGGS_C, 3, 11), old_helper));
}

/// clangd builds an AST only for a document it was sent, and the PR doesn't change `Objects/other.c`.
#[test]
fn clangd_finds_a_name_in_a_file_the_pr_doesnt_change() {
    let fixture = c_files("definitions-c-unchanged");
    let mut owner = c_opened(&fixture);
    let lookup = lookup_in(
        &fixture,
        (OTHER_C, DiffEnd::Head),
        (5, "limit"),
        OTHER_C_TEXT,
    );

    let found = hits(look(&mut owner, &lookup));

    let defined = (OTHER_C, 3, 19);
    let text = "int spam_count(int limit)";
    assert_eq!(found, [hit(&fixture, DiffEnd::Base, defined, text)]);
}

/// Until its index has `Objects/other.c`, clangd names the declaration in `Include/spam.h`.
#[test]
fn after_its_index_clangd_finds_a_function_defined_in_another_file() {
    let fixture = c_files("definitions-c-index");
    let mut owner = c_opened(&fixture);
    let lookup = c_lookup(&fixture, DiffEnd::Head, 11, "spam_count");
    let defined = hit(
        &fixture,
        DiffEnd::Base,
        ("Objects/other.c", 3, 4),
        "int spam_count(int limit)",
    );

    let mut found = Vec::new();
    // Each try asks clangd while it indexes, so a miss waits a little longer than `wait_until` would.
    wait_until(PATIENCE, || {
        found = hits(look(&mut owner, &lookup));
        let landed = found == [defined.clone()];
        if !landed {
            thread::sleep(Duration::from_millis(80));
        }
        landed
    });

    assert_eq!(found, [defined]);
    // clangd keeps its index beside its compile database, outside the checkout.
    let folder = &fixture.checkout.folder;
    let database = crate::folders::servers_beside(folder).join("clangd");
    assert!(
        database
            .join(".cache")
            .join("clangd")
            .join("index")
            .is_dir()
    );
    assert!(!folder.join(".cache").exists());
}

/// Sources that give the checkout `checkout` holds, and a clangd at `program`, which the tests that insert a
/// fake clangd start only when they replace it.
fn clangd_sources(checkout: Arc<Mutex<LookupCheckout>>, program: PathBuf) -> Sources {
    Sources {
        checkout: Box::new(move |_| Some(checkout.lock().unwrap().clone())),
        servers: Box::new(move |server| (server == ServerName::Clangd).then(|| program.clone())),
        idle: idle_after(Duration::from_secs(3600)),
        changed: Box::new(|_| {}),
    }
}

/// A location in `path` of the fixture's checkout, at `line` and `character` from 0, as a server names one.
fn location(fixture: &Fixture, path: &str, (line, character): (u32, u32)) -> serde_json::Value {
    let file = plain(&fixture.checkout.folder).join(path);
    let start = json!({"line": line, "character": character});
    let end = json!({"line": line, "character": character + 10});
    json!([{"uri": Uri::from_path(&file).unwrap(), "range": {"start": start, "end": end}}])
}

/// The fake clangd's answers: the declaration of `spam_count` in `Include/spam.h` for the first lookup, as
/// clangd names it until its index holds `Objects/other.c`, and the definition there for the rest.
fn spam_count(fixture: &Fixture) -> Vec<serde_json::Value> {
    vec![
        location(fixture, "Include/spam.h", (2, 4)),
        location(fixture, "Objects/other.c", (2, 4)),
    ]
}

/// The servers' thread, run here, with the fixture's PR and a fake clangd on its checkout, which gives
/// `answers` as [`FakeClangd::start`] says.
fn with_fake_clangd(
    fixture: &Fixture,
    sources: Sources,
    answers: Vec<serde_json::Value>,
) -> (Owner, FakeClangd) {
    let answering = (answers, Duration::from_secs(3600));
    fake_clangd_within(fixture, sources, answering, &|_| {})
}

/// [`with_fake_clangd`], where clangd gets `index_within` from the first file opened to report its index,
/// and `before` has the fake say what it says before it answers `initialize`. Its program is the one
/// `sources` give, beside which its built-in headers are looked for.
fn fake_clangd_within(
    fixture: &Fixture,
    sources: Sources,
    (answers, index_within): (Vec<serde_json::Value>, Duration),
    before: Before<'_>,
) -> (Owner, FakeClangd) {
    let program = (sources.servers)(ServerName::Clangd).unwrap();
    let mut setup = clangd::setup(&fixture.checkout.folder, &program).unwrap();
    setup.troubles.as_mut().unwrap().index_within = index_within;
    let playing = (ServerName::Clangd, setup, vec![EGGS_C.to_owned()]);
    fake_server(fixture, sources, playing, (answers, before))
}

/// Has a [`FakeClangd`] say what it says before it answers `initialize`.
type Before<'a> = &'a dyn Fn(&FakeClangd);

/// The servers' thread, run here, with the fixture's PR, which changes the files `changed` names, opened and
/// a [`FakeClangd`] playing `server` with `setup` on its checkout. The fake gives `answers` as
/// [`FakeClangd::start`] says, and `before` has it say what it says before it answers `initialize`. For a
/// test of what the owner does with a server, which a real one would only slow down: the real ty and
/// rust-analyzer each have tests of their own. As clangd does, the fake refuses a lookup in a document it
/// wasn't sent, so a test of another server looks up a file the PR changes. The owner is as `opened` leaves
/// it, without the call: [`Owner::opened`] would start the real server.
fn fake_server(
    fixture: &Fixture,
    sources: Sources,
    (server, setup, changed): (ServerName, Setup, Vec<String>),
    (answers, before): (Vec<serde_json::Value>, Before<'_>),
) -> (Owner, FakeClangd) {
    let mut owner = owner_of(sources);
    let (fake, client) = FakeClangd::start(answers);
    // What the fake says now comes before its answer to `initialize`.
    before(&fake);
    let key = (cpython(), server);
    let server = LanguageServer::initialize(
        (setup, client),
        (fixture.checkout.clone(), &changed),
        news(&owner.own, &key),
    )
    .unwrap();
    owner.servers.extend([(key, server)]);
    let pr = Pr {
        at: fixture.checkout.at.clone(),
        changed,
    };
    owner.prs.extend([(cpython(), pr)]);
    // The rows show the Repository whose PR is open, as the window opened it.
    owner.shown = Some(cpython());
    (owner, fake)
}

/// The owner of [`opened`], with a [`FakeClangd`] in ty's place that gives `answers` as
/// [`FakeClangd::start`] says, put there as [`fake_server`] says.
fn fake_ty(fixture: &Fixture, answers: Vec<serde_json::Value>) -> (Owner, FakeClangd) {
    let sources = sources_for(Some(fixture.checkout.clone()), ServerName::Ty, Some(ty()));
    let setup = ty::setup(&fixture.checkout.folder);
    let playing = (ServerName::Ty, setup, changed());
    fake_server(fixture, sources, playing, (answers, &|_| {}))
}

/// [`with_fake_clangd`] with sources that hold the fixture's checkout, and answers about `spam_count`.
fn fake_clangd(fixture: &Fixture) -> (Owner, FakeClangd) {
    fake_clangd_answering(fixture, spam_count(fixture))
}

/// [`with_fake_clangd`] with sources that hold the fixture's checkout.
fn fake_clangd_answering(
    fixture: &Fixture,
    answers: Vec<serde_json::Value>,
) -> (Owner, FakeClangd) {
    let checkout = Arc::new(Mutex::new(fixture.checkout.clone()));
    let sources = clangd_sources(checkout, PathBuf::from("clangd"));
    with_fake_clangd(fixture, sources, answers)
}

/// The declaration the fake clangd names first.
fn declaration(fixture: &Fixture) -> Vec<Hit> {
    let declared = ("Include/spam.h", 3, 4);
    vec![hit(
        fixture,
        DiffEnd::Base,
        declared,
        "int spam_count(int limit);",
    )]
}

/// The definition the fake clangd names once asked again.
fn definition(fixture: &Fixture) -> Vec<Hit> {
    let defined = ("Objects/other.c", 3, 4);
    vec![hit(
        fixture,
        DiffEnd::Base,
        defined,
        "int spam_count(int limit)",
    )]
}

/// Handles the next `count` messages that say an index has moved on, and each that says a server exited
/// among them, as one that ends says both.
fn index_moved_on(owner: &mut Owner, count: usize) {
    let mut moved = 0;
    while moved < count {
        let message = owner.incoming.recv_timeout(PATIENCE).unwrap();
        assert!(matches!(
            message,
            Message::Indexing(_) | Message::Exited(..)
        ));
        moved += usize::from(matches!(message, Message::Indexing(_)));
        owner.handle(message);
    }
}

/// The next news `asked` hears of its server's index, once the owner has handled the messages up to it.
fn heard_next(owner: &mut Owner, asked: &Asked) -> Index {
    loop {
        if let Ok(index) = asked.indexed.try_recv() {
            return index;
        }
        let message = owner.next().unwrap();
        owner.handle(message);
    }
}

/// clangd builds its index, and has indexed `done` of 452 files.
fn building(done: u32) -> Index {
    let files = IndexedFiles { done, total: 452 };
    Index::Building {
        server: ServerName::Clangd,
        files: Some(files),
    }
}

/// clangd builds its index, and hasn't counted the files yet.
fn uncounted() -> Index {
    Index::Building {
        server: ServerName::Clangd,
        files: None,
    }
}

/// The fake reports that clangd begins its index, and has indexed `done` of 452 files.
fn begin(fake: &FakeClangd, done: u32) {
    fake.progress(json!({"kind": "begin", "title": "indexing", "percentage": 0}));
    let message = format!("{done}/452");
    fake.progress(json!({"kind": "report", "message": message, "percentage": done * 100 / 452}));
}

#[test]
fn an_answer_while_clangd_indexes_hears_how_far_it_has_got_and_the_answer_once_the_index_is_built()
{
    let fixture = c_files("definitions-indexing");
    let (mut owner, fake) = fake_clangd(&fixture);
    let lookup = c_lookup(&fixture, DiffEnd::Head, 11, "spam_count");
    begin(&fake, 120);
    index_moved_on(&mut owner, 2);

    let asked = ask(&mut owner, &lookup, Ticket(1));
    let found = hits(answer_of(&mut owner, &asked));
    let with_answer: Vec<Index> = asked.indexed.try_iter().collect();
    // A count comes at most once a second.
    thread::sleep(server::NEWS_EVERY);
    fake.progress(json!({"kind": "report", "message": "200/452", "percentage": 44}));
    index_moved_on(&mut owner, 1);
    let reported: Vec<Index> = asked.indexed.try_iter().collect();
    fake.progress(json!({"kind": "end"}));
    index_moved_on(&mut owner, 1);
    let built = heard_next(&mut owner, &asked);
    let later = ask(&mut owner, &lookup, Ticket(2));
    let found_later = hits(answer_of(&mut owner, &later));

    assert_eq!(found, declaration(&fixture));
    assert_eq!(with_answer, [building(120)]);
    assert_eq!(reported, [building(200)]);
    // The core asked clangd again, and the window hears what it names now.
    let hits = definition(&fixture);
    assert_eq!(built, Index::Built { hits: hits.clone() });
    assert_eq!(found_later, hits);
    assert_eq!(later.indexed.try_iter().count(), 0);
    assert_eq!(fake.asked(), 3);
}

/// The URI of `path` in the fixture's checkout, as the core names it to a server.
fn document(fixture: &Fixture, path: &str) -> Uri {
    Uri::from_path(&plain(&fixture.checkout.folder).join(path)).unwrap()
}

#[test]
fn a_lookup_in_a_file_the_pr_doesnt_change_opens_it_on_clangd_once() {
    let fixture = c_files("definitions-unchanged-open");
    let (mut owner, fake) = fake_clangd(&fixture);
    let at_head = (OTHER_C, DiffEnd::Head);
    let lookup = lookup_in(&fixture, at_head, (3, "spam_count"), OTHER_C_TEXT);

    let first = hits(look(&mut owner, &lookup));
    let again = hits(look(&mut owner, &lookup));

    // clangd refuses a lookup in a document it wasn't sent, as the fake does.
    assert_eq!(first, declaration(&fixture));
    assert_eq!(again, definition(&fixture));
    assert_eq!(
        fake.documents(),
        [
            Notified::Opened(document(&fixture, EGGS_C)),
            Notified::Opened(document(&fixture, OTHER_C)),
        ]
    );
}

#[test]
fn a_lookup_in_a_seventeenth_file_the_pr_doesnt_change_closes_the_one_asked_about_longest_ago() {
    let paths: Vec<String> = (0..17).map(|n| format!("Objects/file{n:02}.c")).collect();
    let text = "int spam_count(int limit);\n";
    let mut base: Vec<(&str, &str)> = vec![(EGGS_C, EGGS_C_AT_BASE)];
    base.extend(paths.iter().map(|path| (path.as_str(), text)));
    let fixture = Fixture::new(
        "definitions-unchanged-close",
        &base,
        &[(EGGS_C, Some(EGGS_C_AT_HEAD))],
    );
    let answer = location(&fixture, "Objects/file00.c", (0, 4));
    let (mut owner, fake) = fake_clangd_answering(&fixture, vec![answer]);
    let in_file = |path: &str| lookup_in(&fixture, (path, DiffEnd::Head), (1, "spam_count"), text);

    for path in &paths[..16] {
        assert_found(look(&mut owner, &in_file(path)));
    }
    // Asked about again, the first file counts as the latest, so the second has waited longest.
    assert_found(look(&mut owner, &in_file(&paths[0])));
    let before = fake.documents().len();
    assert_found(look(&mut owner, &in_file(&paths[16])));

    let sent = fake.documents();
    assert_eq!(before, 17);
    assert_eq!(
        sent[before..],
        [
            Notified::Closed(document(&fixture, &paths[1])),
            Notified::Opened(document(&fixture, &paths[16])),
        ]
    );
}

#[test]
fn a_file_the_checkout_can_t_give_stays_closed() {
    let fixture = c_files("definitions-unchanged-unreadable");
    let (mut owner, fake) = fake_clangd(&fixture);
    let missing = "Objects/missing.c";
    let lookup = lookup_in(&fixture, (missing, DiffEnd::Head), (1, "x"), "x");

    let refused = look(&mut owner, &lookup);

    // Opened empty, it would hide the file from clangd once the checkout could give it.
    assert!(!matches!(refused, Ok(Answer::Found { .. })), "{refused:?}");
    let opened = Notified::Opened(document(&fixture, EGGS_C));
    assert_eq!(fake.documents(), [opened]);
}

#[test]
fn a_clangd_started_with_no_file_open_waits_for_its_index_from_the_first_file_a_lookup_opens() {
    // The PR deletes its only C file, so clangd starts with nothing to open.
    let fixture = Fixture::new(
        "definitions-unchanged-index-due",
        &[(EGGS_C, EGGS_C_AT_BASE), (OTHER_C, OTHER_C_TEXT)],
        &[(EGGS_C, None)],
    );
    let (program, _clangd_folder) =
        clangd_folder("definitions-unchanged-index-due-clangd", &[BUILT_INS]);
    let soon = Duration::from_millis(300);
    let (mut owner, _fake) = clangd_finding_nothing(&fixture, program, soon);
    let lookup = lookup_in(
        &fixture,
        (OTHER_C, DiffEnd::Head),
        (5, "limit"),
        OTHER_C_TEXT,
    );

    thread::sleep(soon * 2);
    let before: Vec<Message> = owner.incoming.try_iter().collect();
    // Not waiting for the answer, so the problem can't come while the owner waits for it.
    ask_unheard(&mut owner, &lookup, Ticket(1));
    let status = troubled_next(&mut owner);

    assert!(
        !before
            .iter()
            .any(|message| matches!(message, Message::Troubled(..)))
    );
    let problem = ServerProblem::NotIndexing;
    assert_eq!(status, ServerStatus::Problem { problem });
}

#[test]
fn a_system_header_clangd_can_t_find_in_a_file_a_lookup_opened_says_so() {
    let fixture = c_including("definitions-unchanged-system-headers", INCLUDES);
    let (program, _clangd_folder) =
        clangd_folder("definitions-unchanged-system-headers-clangd", &[BUILT_INS]);
    let (mut owner, fake) = clangd_finding_nothing(&fixture, program, PATIENCE);
    let wrap = "Include/wrap.h";
    let text = "#include <corecrt_spam.h>\n";
    let lookup = lookup_in(&fixture, (wrap, DiffEnd::Head), (1, "corecrt_spam"), text);

    assert_eq!(
        look(&mut owner, &lookup),
        Ok(Answer::Found { hits: Vec::new() })
    );
    let file = plain(&fixture.checkout.folder).join(wrap);
    fake.diagnose(&file, (0, "'corecrt_spam.h' file not found"));
    let status = troubled_next(&mut owner);

    let header = "corecrt_spam.h".to_owned();
    let problem = ServerProblem::SystemHeadersMissing { header };
    assert_eq!(status, ServerStatus::Problem { problem });
}

#[test]
fn a_lookup_cancelled_after_it_answered_hears_nothing_more_and_isn_t_asked_again() {
    let fixture = c_files("definitions-indexing-cancelled");
    let (mut owner, fake) = fake_clangd(&fixture);
    let lookup = c_lookup(&fixture, DiffEnd::Head, 11, "spam_count");
    fake.progress(json!({"kind": "begin", "title": "indexing", "percentage": 0}));
    index_moved_on(&mut owner, 1);

    let asked = ask(&mut owner, &lookup, Ticket(1));
    assert_found(answer_of(&mut owner, &asked));
    owner.handle(Message::Cancel(Ticket(1)));
    fake.progress(json!({"kind": "report", "message": "300/452", "percentage": 66}));
    fake.progress(json!({"kind": "end"}));
    index_moved_on(&mut owner, 2);

    assert_eq!(asked.indexed.try_iter().collect::<Vec<_>>(), [uncounted()]);
    assert!(owner.running.is_none());
    assert_eq!(fake.asked(), 1);
}

#[test]
fn a_lookup_cancelled_while_clangd_is_asked_again_hears_that_the_index_brings_nothing_more() {
    let fixture = c_files("definitions-indexing-cancelled-again");
    let (mut owner, fake) = fake_clangd(&fixture);
    let lookup = c_lookup(&fixture, DiffEnd::Head, 11, "spam_count");
    fake.progress(json!({"kind": "begin", "title": "indexing", "percentage": 0}));
    index_moved_on(&mut owner, 1);
    let asked = ask(&mut owner, &lookup, Ticket(1));
    assert_found(answer_of(&mut owner, &asked));
    fake.progress(json!({"kind": "end"}));
    index_moved_on(&mut owner, 1);
    let asking_again = owner.running.is_some();

    owner.handle(Message::Cancel(Ticket(1)));

    assert!(asking_again);
    assert!(owner.running.is_none());
    let heard: Vec<Index> = asked.indexed.try_iter().collect();
    assert_eq!(heard, [uncounted(), Index::Stopped]);
}

#[test]
fn an_index_built_after_clangd_was_asked_and_before_it_answered_asks_it_again_at_once() {
    let fixture = c_files("definitions-indexing-built");
    let (mut owner, fake) = fake_clangd(&fixture);
    let lookup = c_lookup(&fixture, DiffEnd::Head, 11, "spam_count");
    fake.progress(json!({"kind": "report", "message": "451/452", "percentage": 99}));
    index_moved_on(&mut owner, 1);
    let key = (cpython(), ServerName::Clangd);

    let asked = ask(&mut owner, &lookup, Ticket(1));
    fake.progress(json!({"kind": "end"}));
    wait_until(PATIENCE, || owner.indexing_of(&key) == Indexing::Built);
    let found = hits(answer_of(&mut owner, &asked));
    let built = heard_next(&mut owner, &asked);

    assert_eq!(found, declaration(&fixture));
    let hits = definition(&fixture);
    assert_eq!(built, Index::Built { hits });
}

/// clangd reports its index once it has read its compile database, which may come after its first answer.
#[test]
fn an_answer_before_clangd_reports_its_index_hears_of_the_index_once_it_does() {
    let fixture = c_files("definitions-indexing-unreported");
    let (mut owner, fake) = fake_clangd(&fixture);
    let lookup = c_lookup(&fixture, DiffEnd::Head, 11, "spam_count");

    let asked = ask(&mut owner, &lookup, Ticket(1));
    let found = hits(answer_of(&mut owner, &asked));
    let with_answer = asked.indexed.try_iter().count();
    begin(&fake, 120);
    index_moved_on(&mut owner, 2);
    let reported: Vec<Index> = asked.indexed.try_iter().collect();
    fake.progress(json!({"kind": "end"}));
    index_moved_on(&mut owner, 1);
    let built = heard_next(&mut owner, &asked);

    assert_eq!(found, declaration(&fixture));
    assert_eq!(with_answer, 0);
    // The owner reads the count once the fake has sent it, which may be before it reads the begin.
    assert_eq!(reported.last(), Some(&building(120)));
    let hits = definition(&fixture);
    assert_eq!(built, Index::Built { hits });
}

#[test]
fn a_removed_repository_or_a_crash_tells_the_lookup_that_clangd_stopped() {
    let fixture = c_files("definitions-indexing-removed");
    let (mut owner, fake) = fake_clangd(&fixture);
    let lookup = c_lookup(&fixture, DiffEnd::Head, 11, "spam_count");
    fake.progress(json!({"kind": "begin", "title": "indexing", "percentage": 0}));
    index_moved_on(&mut owner, 1);
    let asked = ask(&mut owner, &lookup, Ticket(1));
    assert_found(answer_of(&mut owner, &asked));
    let crashing = c_files("definitions-indexing-crash");
    let (mut other, doomed) = fake_clangd(&crashing);
    doomed.progress(json!({"kind": "begin", "title": "indexing", "percentage": 0}));
    index_moved_on(&mut other, 1);
    let lookup = c_lookup(&crashing, DiffEnd::Head, 11, "spam_count");
    let crashed = ask(&mut other, &lookup, Ticket(1));
    assert_found(answer_of(&mut other, &crashed));

    owner.remove(&cpython());
    doomed.crash(3, "clangd: out of memory\n");
    index_moved_on(&mut other, 1);

    let heard: Vec<Index> = asked.indexed.try_iter().collect();
    assert_eq!(heard, [uncounted(), Index::Stopped]);
    let heard: Vec<Index> = crashed.indexed.try_iter().collect();
    assert_eq!(heard, [uncounted(), Index::Stopped]);
    // A server Tsugiki stopped has no problem, and one that exited on its own says how.
    assert_eq!(clangd_status(&owner), ServerStatus::Ready);
    let stopped = ServerProblem::Stopped {
        code: Some(3),
        stderr_tail: "clangd: out of memory\n".to_owned(),
    };
    assert_eq!(
        clangd_status(&other),
        ServerStatus::Problem { problem: stopped }
    );
    assert!(other.servers.is_empty());
}

/// What clangd's row says.
fn clangd_status(owner: &Owner) -> ServerStatus {
    owner.row(ServerName::Clangd).status
}

#[test]
fn a_clangd_that_exits_while_it_answers_says_how_and_the_next_lookup_starts_it_again() {
    exits_while_it_answers("definitions-exits-answering", is_answered);
}

#[test]
fn a_clangd_whose_exit_the_thread_hears_before_the_failed_answer_says_how_all_the_same() {
    exits_while_it_answers("definitions-exits-heard-first", is_exited);
}

fn is_answered(message: &Message) -> bool {
    matches!(message, Message::Answered(..))
}

fn is_exited(message: &Message) -> bool {
    matches!(message, Message::Exited(..))
}

/// Handles the owner's messages until the one `first` matches, holding back the one of the lookup's
/// answer and its server's exit that `first` doesn't match, which it handles after. The two come from two
/// threads, so this puts them in the order a test asks.
fn handle_first(owner: &mut Owner, first: fn(&Message) -> bool) {
    let mut held = Vec::new();
    loop {
        let message = owner.next().unwrap();
        if first(&message) {
            owner.handle(message);
            break;
        }
        if is_answered(&message) || is_exited(&message) {
            held.push(message);
        } else {
            owner.handle(message);
        }
    }
    for message in held {
        owner.handle(message);
    }
}

/// A fake clangd that crashes while it answers a lookup, with the thread hearing first what `first`
/// matches: the failed answer or the exit. Its path names no program, so the next lookup fails to start it.
fn exits_while_it_answers(name: &str, first: fn(&Message) -> bool) {
    let fixture = c_files(name);
    let checkout = Arc::new(Mutex::new(fixture.checkout.clone()));
    let missing = fixture.checkout.folder.join("no-clangd.exe");
    let sources = clangd_sources(checkout, missing);
    let (mut owner, fake) = with_fake_clangd(&fixture, sources, vec![json!({"silent": true})]);
    let lookup = c_lookup(&fixture, DiffEnd::Head, 11, "spam_count");

    let asked = ask(&mut owner, &lookup, Ticket(1));
    fake.crash(139, "Segmentation fault\n");
    handle_first(&mut owner, first);
    let answer = answer_of(&mut owner, &asked);
    let again = look(&mut owner, &lookup);

    let stopped = ServerProblem::Stopped {
        code: Some(139),
        stderr_tail: "Segmentation fault\n".to_owned(),
    };
    let server = ServerName::Clangd;
    assert_eq!(
        answer,
        Ok(Answer::Problem {
            server,
            problem: stopped
        })
    );
    // So the start the next lookup tries fails.
    assert!(
        matches!(
            again,
            Ok(Answer::Problem {
                problem: ServerProblem::DidNotStart { .. },
                ..
            })
        ),
        "{again:?}"
    );
}

#[test]
fn a_pr_at_other_commits_tells_the_lookup_that_its_clangd_stopped() {
    let fixture = c_files("definitions-indexing-moved");
    let checkout = Arc::new(Mutex::new(fixture.checkout.clone()));
    let sources = clangd_sources(Arc::clone(&checkout), super::testing::clangd());
    let (mut owner, fake) = with_fake_clangd(&fixture, sources, spam_count(&fixture));
    let lookup = c_lookup(&fixture, DiffEnd::Head, 11, "spam_count");
    fake.progress(json!({"kind": "begin", "title": "indexing", "percentage": 0}));
    index_moved_on(&mut owner, 1);
    let asked = ask(&mut owner, &lookup, Ticket(1));
    assert_found(answer_of(&mut owner, &asked));
    let moved = Fixture::new(
        "definitions-indexing-moved-on",
        &[("a.c", "")],
        &[("a.c", Some("int a;\n"))],
    );
    checkout.lock().unwrap().clone_from(&moved.checkout);
    // The clangd the owner starts in the moved checkout can't, so no real one runs, and the owner stops the
    // old one all the same. The owner read each path once, as it started.
    let missing = Some(fixture.checkout.folder.join("no-clangd.exe"));
    owner.known.extend([(ServerName::Clangd, missing)]);

    let pr = Pr {
        at: moved.checkout.at.clone(),
        changed: vec!["a.c".to_owned()],
    };
    owner.opened(&cpython(), pr);

    let heard: Vec<Index> = asked.indexed.try_iter().collect();
    assert_eq!(heard, [uncounted(), Index::Stopped]);
}

#[test]
fn a_count_clangd_reports_within_a_second_of_the_last_comes_once_the_second_has_passed() {
    let fixture = c_files("definitions-indexing-held");
    let (mut owner, fake) = fake_clangd(&fixture);
    let lookup = c_lookup(&fixture, DiffEnd::Head, 11, "spam_count");
    begin(&fake, 120);
    index_moved_on(&mut owner, 2);
    let asked = ask(&mut owner, &lookup, Ticket(1));
    assert_found(answer_of(&mut owner, &asked));
    let with_answer: Vec<Index> = asked.indexed.try_iter().collect();

    let reported = Instant::now();
    fake.progress(json!({"kind": "report", "message": "200/452", "percentage": 44}));
    fake.progress(json!({"kind": "report", "message": "201/452", "percentage": 44}));
    index_moved_on(&mut owner, 1);
    let heard: Vec<Index> = asked.indexed.try_iter().collect();

    assert_eq!(with_answer, [building(120)]);
    // clangd says nothing more, and the last count still comes.
    assert_eq!(heard, [building(201)]);
    assert!(reported.elapsed() < server::NEWS_EVERY * 3);
}

#[test]
fn a_clangd_whose_index_a_lookup_watches_isn_t_idle() {
    let fixture = c_files("definitions-indexing-idle");
    let (mut owner, fake) = fake_clangd(&fixture);
    let lookup = c_lookup(&fixture, DiffEnd::Head, 11, "spam_count");
    fake.progress(json!({"kind": "begin", "title": "indexing", "percentage": 0}));
    index_moved_on(&mut owner, 1);
    let asked = ask(&mut owner, &lookup, Ticket(1));
    assert_found(answer_of(&mut owner, &asked));
    let (idle, key) = (Duration::from_secs(1), (cpython(), ServerName::Clangd));

    owner.stop_idle(Instant::now() + idle * 10, idle);
    let watched = owner.servers.contains_key(&key);
    let until_idle = owner.until_idle(Instant::now(), idle);
    owner.handle(Message::Cancel(Ticket(1)));
    owner.stop_idle(Instant::now() + idle * 10, idle);

    assert!(watched);
    assert_eq!(until_idle, None);
    assert!(!owner.servers.contains_key(&key));
    assert_eq!(asked.indexed.try_iter().collect::<Vec<_>>(), [uncounted()]);
}

#[test]
fn a_lookup_clangd_fails_once_asked_again_hears_that_it_stopped_and_clangd_keeps_its_index() {
    let fixture = c_files("definitions-indexing-failed");
    let failure = json!({"error": {"code": -32603, "message": "clangd broke"}});
    let answers = vec![location(&fixture, "Include/spam.h", (2, 4)), failure];
    let (mut owner, fake) = fake_clangd_answering(&fixture, answers);
    let lookup = c_lookup(&fixture, DiffEnd::Head, 11, "spam_count");
    fake.progress(json!({"kind": "begin", "title": "indexing", "percentage": 0}));
    index_moved_on(&mut owner, 1);
    let asked = ask(&mut owner, &lookup, Ticket(1));
    let found = hits(answer_of(&mut owner, &asked));
    let with_answer = heard_next(&mut owner, &asked);

    fake.progress(json!({"kind": "end"}));
    index_moved_on(&mut owner, 1);
    let again = heard_next(&mut owner, &asked);

    assert_eq!(found, declaration(&fixture));
    assert_eq!(with_answer, uncounted());
    assert_eq!(again, Index::Stopped);
    assert_eq!(fake.asked(), 2);
    let key = (cpython(), ServerName::Clangd);
    assert_eq!(owner.indexing_of(&key), Indexing::Built);
}

#[test]
fn an_early_cancel_outlasts_the_cancels_after_it_and_its_late_lookup_leaves_the_watch_be() {
    let fixture = c_files("definitions-indexing-early");
    let (mut owner, fake) = fake_clangd(&fixture);
    let lookup = c_lookup(&fixture, DiffEnd::Head, 11, "spam_count");
    fake.progress(json!({"kind": "begin", "title": "indexing", "percentage": 0}));
    index_moved_on(&mut owner, 1);
    // The window cancels lookup 5 before the core takes it, then closes the peek of an older one.
    owner.handle(Message::Cancel(Ticket(5)));
    owner.handle(Message::Cancel(Ticket(4)));
    let asked = ask(&mut owner, &lookup, Ticket(1));
    assert_found(answer_of(&mut owner, &asked));

    let late = ask(&mut owner, &lookup, Ticket(5));
    let late_answer = late.answer.try_recv().unwrap();
    fake.progress(json!({"kind": "end"}));
    index_moved_on(&mut owner, 1);
    let heard: Vec<Index> = asked.indexed.try_iter().collect();
    let built = heard_next(&mut owner, &asked);

    assert!(matches!(late_answer, Ok(Answer::Cancelled)));
    assert_eq!(heard, [uncounted()]);
    let hits = definition(&fixture);
    assert_eq!(built, Index::Built { hits });
    assert_eq!(fake.asked(), 2);
}

/// Sources whose ty is wherever `ty` says at the moment, and whose idle time is what `idle` says, which
/// tell `rows` each time the rows change.
fn settable(
    fixture: &Fixture,
    (ty, idle): (&Arc<Mutex<Option<PathBuf>>>, &Arc<Mutex<Duration>>),
    rows: Sender<Vec<ServerRow>>,
) -> Sources {
    let (checkout, ty, idle) = (fixture.checkout.clone(), Arc::clone(ty), Arc::clone(idle));
    Sources {
        checkout: Box::new(move |_| Some(checkout.clone())),
        servers: Box::new(move |server| {
            (server == ServerName::Ty)
                .then(|| ty.lock().unwrap().clone())
                .flatten()
        }),
        idle: Box::new(move || *idle.lock().unwrap()),
        changed: Box::new(move |changed| pass_on(&rows, changed.to_vec())),
    }
}

/// ty's row in `rows`.
fn ty_row(rows: &[ServerRow]) -> ServerRow {
    rows.iter()
        .find(|row| row.server == ServerName::Ty)
        .unwrap()
        .clone()
}

/// Sets ty's path to `path`, tells the owner, and handles the messages up to the one with what `--version`
/// said, such as the news of a ty that stopped.
fn set_ty(owner: &mut Owner, ty: &Mutex<Option<PathBuf>>, path: PathBuf) -> ServerRow {
    *ty.lock().unwrap() = Some(path);
    owner.handle(Message::Reconfigured);
    loop {
        let message = owner.incoming.recv_timeout(PATIENCE).unwrap();
        let checked = matches!(message, Message::Checked(..));
        owner.handle(message);
        if checked {
            return ty_row(&owner.told);
        }
    }
}

#[test]
fn a_path_set_in_settings_is_checked_with_version_and_stops_the_server_it_replaces() {
    let fixture = cpython_pr("definitions-check");
    let ty = Arc::new(Mutex::new(None));
    let idle = Arc::new(Mutex::new(Duration::from_secs(3600)));
    let (rows, heard) = mpsc::channel();
    let mut owner = owner_of(settable(&fixture, (&ty, &idle), rows));
    let first = heard.try_recv().unwrap();
    let (fake, _fake_folder) = ty_program("definitions-check-ty", vec![json!([])]);

    let found = set_ty(&mut owner, &ty, fake);
    let pr = Pr {
        at: fixture.checkout.at.clone(),
        changed: changed(),
    };
    owner.handle(Message::Opened(cpython(), pr));
    let running = ty_row(&owner.told);
    let not_ty = set_ty(&mut owner, &ty, git_program(&fixture.checkout.folder));
    let stopped = owner.servers.is_empty();

    assert_eq!(ty_row(&first).status, ServerStatus::NotSetUp);
    let tested = FoundVersion {
        version: "0.0.103".to_owned(),
        tested: true,
    };
    assert_eq!(found.version, Some(tested.clone()));
    assert_eq!(found.status, ServerStatus::Ready);
    assert_eq!(found.tested, ["0.0.103"]);
    assert_eq!(running.status, ServerStatus::Running);
    assert_eq!(running.version, Some(tested));
    let ServerStatus::Problem {
        problem: ServerProblem::NotThisServer { first_line },
    } = not_ty.status
    else {
        panic!("{not_ty:?}")
    };
    assert!(first_line.starts_with("git version "), "{first_line}");
    assert_eq!(not_ty.version, None);
    assert!(stopped);
    // Each change of the rows was told, and only a change.
    let told: Vec<Vec<ServerRow>> = heard.try_iter().collect();
    assert!(told.windows(2).all(|pair| pair[0] != pair[1]));
    assert_eq!(told.last(), Some(&owner.told));
}

#[test]
fn a_path_that_doesnt_start_says_why_and_a_cleared_path_is_not_set_up() {
    let fixture = cpython_pr("definitions-check-missing");
    let ty = Arc::new(Mutex::new(None));
    let idle = Arc::new(Mutex::new(Duration::from_secs(3600)));
    let (rows, _heard) = mpsc::channel();
    let mut owner = owner_of(settable(&fixture, (&ty, &idle), rows));

    let missing = set_ty(&mut owner, &ty, fixture.checkout.folder.join("no-ty.exe"));
    *ty.lock().unwrap() = None;
    owner.handle(Message::Reconfigured);
    let cleared = ty_row(&owner.told);

    assert!(matches!(
        missing.status,
        ServerStatus::Problem {
            problem: ServerProblem::DidNotStart { .. }
        }
    ));
    assert_eq!(cleared.status, ServerStatus::NotSetUp);
}

#[test]
fn a_check_answered_after_the_path_changed_again_is_dropped() {
    let fixture = cpython_pr("definitions-check-late");
    let ty = Arc::new(Mutex::new(None));
    let idle = Arc::new(Mutex::new(Duration::from_secs(3600)));
    let (rows, _heard) = mpsc::channel();
    let mut owner = owner_of(settable(&fixture, (&ty, &idle), rows));

    let late = Message::Checked(
        ServerName::Ty,
        PathBuf::from("old-ty.exe"),
        Ok(Found {
            version: Some("0.0.1".to_owned()),
            flaw: None,
        }),
    );
    owner.handle(late);
    let nothing = Found {
        version: None,
        flaw: None,
    };
    let silent = Message::Checked(ServerName::Ty, PathBuf::new(), Ok(nothing));
    *ty.lock().unwrap() = Some(PathBuf::new());
    owner.handle(Message::Reconfigured);
    owner.handle(silent);

    assert_eq!(ty_row(&owner.told).version, None);
}

#[test]
fn a_path_changed_in_the_settings_counts_once_the_thread_hears_of_the_change() {
    let fixture = cpython_pr("definitions-unheard");
    let ty = Arc::new(Mutex::new(None));
    let idle = Arc::new(Mutex::new(Duration::from_secs(3600)));
    let (rows, _heard) = mpsc::channel();
    let mut owner = owner_of(settable(&fixture, (&ty, &idle), rows));

    *ty.lock().unwrap() = Some(fixture.checkout.folder.join("no-ty.exe"));
    let unheard = look(
        &mut owner,
        &lookup(&fixture, DiffEnd::Head, 12, "only_head"),
    );
    let row = ty_row(&owner.told);
    owner.handle(Message::Reconfigured);
    let heard = ty_row(&owner.told);

    assert!(
        matches!(
            unheard,
            Ok(Answer::NotSetUp {
                server: ServerName::Ty
            })
        ),
        "{unheard:?}"
    );
    assert_eq!(row.status, ServerStatus::NotSetUp);
    assert_eq!(heard.status, ServerStatus::Ready);
}

#[test]
fn a_new_path_forgets_the_problem_the_old_program_had() {
    let fixture = cpython_pr("definitions-new-path");
    let ty = Arc::new(Mutex::new(Some(fixture.checkout.folder.join("no-ty.exe"))));
    let idle = Arc::new(Mutex::new(Duration::from_secs(3600)));
    let (rows, _heard) = mpsc::channel();
    let mut owner = owner_of(settable(&fixture, (&ty, &idle), rows));

    let failed = look(
        &mut owner,
        &lookup(&fixture, DiffEnd::Head, 12, "only_head"),
    );
    let troubled = ty_row(&owner.told);
    *ty.lock().unwrap() = Some(fixture.checkout.folder.join("other-ty.exe"));
    owner.handle(Message::Reconfigured);
    let renewed = ty_row(&owner.told);

    assert!(matches!(failed, Ok(Answer::Problem { .. })), "{failed:?}");
    assert!(matches!(troubled.status, ServerStatus::Problem { .. }));
    // Its `--version` check hasn't answered yet.
    assert_eq!(renewed.status, ServerStatus::Ready);
}

#[test]
fn the_rows_show_the_servers_of_the_repository_last_opened_or_looked_up_in() {
    let fixture = cpython_pr("definitions-rows-shown");
    let other = RepositoryName::parse("tsugiki/tsugiki").unwrap();
    let (ty, _ty_folder) = ty_program("definitions-rows-shown-ty", vec![json!([])]);
    let mut owner = owner_of(sources(Some(fixture.checkout.clone()), Some(ty)));
    let pr = Pr {
        at: fixture.checkout.at.clone(),
        changed: changed(),
    };
    let crashed = ServerProblem::Stopped {
        code: Some(3),
        stderr_tail: "ty broke\n".to_owned(),
    };
    // python/cpython's ty ended on its own, and nothing has started it again.
    owner.trouble(&ty_of(cpython()), crashed.clone());
    let idle = Duration::from_secs(1);
    let readme = Lookup {
        path: "README.rst".to_owned(),
        ..lookup(&fixture, DiffEnd::Head, 12, "only_head")
    };

    owner.handle(Message::Opened(other.clone(), pr));
    let running = ty_row(&owner.told);
    owner.stop_idle(Instant::now() + idle * 10, idle);
    owner.publish();
    let stopped = ty_row(&owner.told);
    let no_server = look(&mut owner, &readme);
    let back = ty_row(&owner.told);
    owner.remove(&cpython());
    owner.publish();
    let removed = ty_row(&owner.told);

    assert_eq!(running.status, ServerStatus::Running);
    assert_eq!(stopped.status, ServerStatus::Idle);
    assert!(matches!(no_server, Ok(Answer::NoServer)), "{no_server:?}");
    assert_eq!(back.status, ServerStatus::Problem { problem: crashed });
    assert_eq!(removed.status, ServerStatus::Ready);
}

#[test]
fn a_shorter_idle_time_applies_at_the_next_idle_check_which_a_change_of_settings_brings_on() {
    let fixture = cpython_pr("definitions-idle-changed");
    let (fake, _fake_folder) = ty_program("definitions-idle-changed-ty", vec![json!([])]);
    let ty = Arc::new(Mutex::new(Some(fake)));
    let idle = Arc::new(Mutex::new(Duration::from_secs(3600)));
    let (rows, heard) = mpsc::channel();
    let definitions = Definitions::start(settable(&fixture, (&ty, &idle), rows));
    let status = || ty_row(&heard.recv_timeout(PATIENCE).unwrap()).status;

    let at = fixture.checkout.at.clone();
    definitions.opened(cpython(), at, &[SHOP.to_owned()]);
    while status() != ServerStatus::Running {}
    *idle.lock().unwrap() = Duration::ZERO;
    definitions.reconfigured();
    let stopped = loop {
        let rows = heard.recv_timeout(PATIENCE).unwrap();
        if ty_row(&rows).status == ServerStatus::Idle {
            break rows;
        }
    };
    let read = definitions.rows();
    definitions.stop(Duration::from_secs(10));

    assert_eq!(read, stopped);
}

#[test]
fn each_start_writes_the_server_s_log_beside_the_checkout_and_keeps_the_last_one() {
    let fixture = cpython_pr("definitions-log");
    let (ty, _ty_folder) = ty_program("definitions-log-ty", vec![only_head_in_shop(&fixture)]);
    let mut owner = opened_with(&fixture, (ServerName::Ty, ty), changed());
    let log = server_log(&fixture.checkout.folder, ServerName::Ty);
    let first = owner.servers.remove(&ty_of(cpython())).unwrap();
    first.stopping().wait(Instant::now() + PATIENCE);
    std::fs::write(&log, "the first start\n").unwrap();

    assert_found(look(
        &mut owner,
        &lookup(&fixture, DiffEnd::Head, 12, "only_head"),
    ));
    let old = std::fs::read_to_string(log.with_file_name("ty.old.log")).unwrap();

    assert!(log.ends_with("servers/ty/ty.log"));
    assert_eq!(old, "the first start\n");
    assert!(log.is_file());
}

/// A folder unpacked from clangd's archive, as far as `files` go, and the path of its `bin\clangd` (with
/// `.exe` on Windows), which is empty, as a [`FakeClangd`] runs nothing, until [`fake_program`] puts a
/// program there. Then the folder.
fn clangd_folder(name: &str, files: &[&str]) -> (PathBuf, crate::testing::TempPath) {
    let root = crate::testing::temp_path(name);
    let program = format!("clangd{}", std::env::consts::EXE_SUFFIX);
    let first = format!("bin/{program}");
    for path in [first.as_str()].iter().chain(files) {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "").unwrap();
    }
    (root.join("bin").join(program), root)
}

/// The headers clangd has beside it.
const BUILT_INS: &str = "lib/clang/23/include/stddef.h";

/// A Repository with CPython's layout whose PR changes `Objects/eggs.c` to `head`. It holds
/// `Include/spam.h`, and `Include/wrap.h`, which includes `corecrt_spam.h` in angle brackets.
fn c_including(name: &str, head: &str) -> Fixture {
    Fixture::new(
        name,
        &[
            ("Include/patchlevel.h", PATCHLEVEL),
            ("Include/spam.h", "int spam_count(int limit);\n"),
            ("Include/wrap.h", "#include <corecrt_spam.h>\n"),
            (EGGS_C, EGGS_C_AT_BASE),
        ],
        &[(EGGS_C, Some(head))],
    )
}

/// A fake clangd at `program` on the fixture's PR, which finds nothing, with `index_within` to report its
/// index.
fn clangd_finding_nothing(
    fixture: &Fixture,
    program: PathBuf,
    index_within: Duration,
) -> (Owner, FakeClangd) {
    clangd_finding_nothing_after(fixture, program, index_within, &|_| {})
}

/// [`clangd_finding_nothing`], whose fake says what `before` has it say before it answers `initialize`.
fn clangd_finding_nothing_after(
    fixture: &Fixture,
    program: PathBuf,
    index_within: Duration,
    before: Before<'_>,
) -> (Owner, FakeClangd) {
    let checkout = Arc::new(Mutex::new(fixture.checkout.clone()));
    let sources = clangd_sources(checkout, program);
    fake_clangd_within(fixture, sources, (vec![json!([])], index_within), before)
}

/// Handles the owner's messages up to the first that says clangd runs with a problem, and gives clangd's
/// status then.
fn troubled_next(owner: &mut Owner) -> ServerStatus {
    handle_until_troubled(owner);
    clangd_status(owner)
}

/// Handles the owner's messages up to the first that says clangd runs with a problem.
fn handle_until_troubled(owner: &mut Owner) {
    loop {
        let message = owner.incoming.recv_timeout(PATIENCE).unwrap();
        let troubled = matches!(message, Message::Troubled(..));
        owner.handle(message);
        if troubled {
            return;
        }
    }
}

/// What a lookup in `Objects/eggs.c` answers, which finds nothing.
fn nothing_found(owner: &mut Owner, fixture: &Fixture) -> Result<Answer, Error> {
    let lookup = Lookup {
        repository: cpython(),
        at: fixture.checkout.at.clone(),
        path: EGGS_C.to_owned(),
        side: DiffEnd::Head,
        line: 1,
        column: 0,
    };
    look(owner, &lookup)
}

/// The path of `Objects/eggs.c` as clangd names it.
fn eggs_c(fixture: &Fixture) -> PathBuf {
    plain(&fixture.checkout.folder).join(EGGS_C)
}

/// What a clangd that runs with `problem` says in place of nothing found.
fn clangd_problem(problem: ServerProblem) -> Answer {
    Answer::Problem {
        server: ServerName::Clangd,
        problem,
    }
}

#[test]
fn a_clangd_without_its_built_in_headers_says_so_once_it_can_t_find_stddef_h() {
    let fixture = c_including("definitions-built-ins", "#include <stddef.h>\n");
    let (lone, _lone_folder) = clangd_folder("definitions-built-ins-lone", &[]);
    let (whole, _whole_folder) = clangd_folder("definitions-built-ins-whole", &[BUILT_INS]);
    let (mut owner, fake) = clangd_finding_nothing(&fixture, lone, PATIENCE);
    let (mut other, other_fake) = clangd_finding_nothing(&fixture, whole, PATIENCE);
    let not_found = (0, "'stddef.h' file not found");

    fake.diagnose(&eggs_c(&fixture), not_found);
    let status = troubled_next(&mut owner);
    let answer = nothing_found(&mut owner, &fixture);
    other_fake.diagnose(&eggs_c(&fixture), not_found);
    let other_status = troubled_next(&mut other);

    let problem = ServerProblem::BuiltInHeadersMissing;
    assert_eq!(
        status,
        ServerStatus::Problem {
            problem: problem.clone()
        }
    );
    assert_eq!(answer, Ok(clangd_problem(problem)));
    // With its built-in headers there, `stddef.h` is a header of the system's.
    let header = "stddef.h".to_owned();
    let problem = ServerProblem::SystemHeadersMissing { header };
    assert_eq!(other_status, ServerStatus::Problem { problem });
}

/// Sources whose clangd is wherever `clangd` says at the moment.
fn clangd_settable(fixture: &Fixture, clangd: &Arc<Mutex<Option<PathBuf>>>) -> Sources {
    let (checkout, clangd) = (fixture.checkout.clone(), Arc::clone(clangd));
    Sources {
        checkout: Box::new(move |_| Some(checkout.clone())),
        servers: Box::new(move |server| {
            (server == ServerName::Clangd)
                .then(|| clangd.lock().unwrap().clone())
                .flatten()
        }),
        idle: idle_after(Duration::from_secs(3600)),
        changed: Box::new(|_| {}),
    }
}

/// Sets clangd's path to `path`, as Apply does, and gives clangd's row once its check has answered.
fn set_clangd(owner: &mut Owner, clangd: &Mutex<Option<PathBuf>>, path: PathBuf) -> ServerRow {
    *clangd.lock().unwrap() = Some(path);
    owner.handle(Message::Reconfigured);
    loop {
        let message = owner.incoming.recv_timeout(PATIENCE).unwrap();
        let checked = matches!(message, Message::Checked(..));
        owner.handle(message);
        if checked {
            return owner.row(ServerName::Clangd);
        }
    }
}

#[test]
fn apply_of_a_clangd_unpacked_without_its_built_in_headers_says_so_and_shows_its_version() {
    let fixture = c_including("definitions-built-ins-apply", "int eggs;\n");
    // A clangd in a folder that has nothing else, and one unpacked whole. The real clangd's `--version` has a
    // test in `health`.
    let version = format!("clangd version {}", ServerName::Clangd.tested()[0]);
    let (lone, _lone_folder) = clangd_folder("definitions-built-ins-apply-lone", &[]);
    fake_program(&lone, &version, vec![json!([])]);
    let (clangd, _whole_folder) = clangd_folder("definitions-built-ins-apply-whole", &[BUILT_INS]);
    fake_program(&clangd, &version, vec![json!([])]);
    let path = Arc::new(Mutex::new(None));
    let mut owner = owner_of(clangd_settable(&fixture, &path));

    let unpacked_alone = set_clangd(&mut owner, &path, lone);
    // A start doesn't clear what the program lacks, though clangd may find another `stddef.h`.
    let pr = Pr {
        at: fixture.checkout.at.clone(),
        changed: vec![EGGS_C.to_owned()],
    };
    owner.handle(Message::Opened(cpython(), pr.clone()));
    let started_alone = owner.row(ServerName::Clangd).status;
    let whole = set_clangd(&mut owner, &path, clangd);
    // The PR opens again, as the window opens it anew.
    assert!(owner.prs.remove(&cpython()).is_some());
    owner.handle(Message::Opened(cpython(), pr));
    let started_whole = owner.row(ServerName::Clangd).status;
    owner.cancel_running();
    let all: Vec<Key> = owner.servers.keys().cloned().collect();
    owner.stop_servers_until(&all, Instant::now() + PATIENCE);

    let problem = ServerProblem::BuiltInHeadersMissing;
    let missing = ServerStatus::Problem { problem };
    assert_eq!(unpacked_alone.status, missing);
    assert_eq!(started_alone, missing);
    let version = Some(FoundVersion {
        version: "23.1.0".to_owned(),
        tested: true,
    });
    assert_eq!(unpacked_alone.version, version);
    assert_eq!(whole.status, ServerStatus::Ready);
    assert_eq!(started_whole, ServerStatus::Running);
}

const INCLUDES: &str = "\
#include <spam.h>
#include \"generated.h\"
#include \"wrap.h\"
#include <stdlib.h>
";

#[test]
fn a_system_header_clangd_can_t_find_says_so_and_one_of_the_repository_s_says_nothing() {
    let fixture = c_including("definitions-system-headers", INCLUDES);
    let (program, _clangd_folder) =
        clangd_folder("definitions-system-headers-clangd", &[BUILT_INS]);
    let (mut owner, fake) = clangd_finding_nothing(&fixture, program, PATIENCE);
    let file = eggs_c(&fixture);

    // The Repository holds `Include/spam.h`, and a header in quotes is the Repository's.
    fake.diagnose(&file, (0, "'spam.h' file not found"));
    fake.diagnose(&file, (1, "'generated.h' file not found"));
    // A header an included file includes, without the note that says where.
    fake.diagnose(
        &file,
        (2, "In included file: 'corecrt_spam.h' file not found"),
    );
    fake.diagnose(&file, (3, "'stdlib.h' file not found"));
    let status = troubled_next(&mut owner);
    let answer = nothing_found(&mut owner, &fixture);
    // A header the system's headers include, once clangd can't find the system's, explains no more.
    let wrap = plain(&fixture.checkout.folder)
        .join("Include")
        .join("wrap.h");
    let nested = format!(
        "In included file: 'corecrt_spam.h' file not found\n\n{}:1:10:\nnote: error occurred here",
        wrap.display()
    );
    fake.diagnose(&file, (2, &nested));
    let still = troubled_next(&mut owner);

    let header = "stdlib.h".to_owned();
    let problem = ServerProblem::SystemHeadersMissing { header };
    let said = ServerStatus::Problem {
        problem: problem.clone(),
    };
    assert_eq!(status, said);
    assert_eq!(answer, Ok(clangd_problem(problem)));
    assert_eq!(still, said);
}

#[test]
fn a_clangd_that_never_reports_its_index_says_it_isn_t_indexing() {
    let fixture = c_files("definitions-not-indexing");
    let (program, _clangd_folder) = clangd_folder("definitions-not-indexing-clangd", &[BUILT_INS]);
    let soon = Duration::from_millis(300);
    // This fake reports its index before it answers `initialize`, so the report comes first however slow
    // the machine.
    let indexes_at_once: Before<'_> = &|fake| begin(fake, 1);
    let (mut indexing, _indexing_fake) =
        clangd_finding_nothing_after(&fixture, program.clone(), soon, indexes_at_once);
    let (mut owner, _fake) = clangd_finding_nothing(&fixture, program, soon);

    index_moved_on(&mut indexing, 1);
    let status = troubled_next(&mut owner);
    let answer = nothing_found(&mut owner, &fixture);
    thread::sleep(soon);
    let heard: Vec<Message> = indexing.incoming.try_iter().collect();

    let problem = ServerProblem::NotIndexing;
    assert_eq!(
        status,
        ServerStatus::Problem {
            problem: problem.clone()
        }
    );
    assert_eq!(answer, Ok(clangd_problem(problem)));
    assert!(
        !heard
            .iter()
            .any(|message| matches!(message, Message::Troubled(..)))
    );
}

#[test]
fn a_clangd_that_reports_its_index_after_its_time_is_indexing_after_all() {
    let fixture = c_files("definitions-indexing-late");
    let (program, _clangd_folder) = clangd_folder("definitions-indexing-late-clangd", &[BUILT_INS]);
    let soon = Duration::from_millis(300);
    let (mut owner, fake) = clangd_finding_nothing(&fixture, program, soon);

    let late = troubled_next(&mut owner);
    begin(&fake, 1);
    index_moved_on(&mut owner, 1);
    let status = clangd_status(&owner);
    let answer = nothing_found(&mut owner, &fixture);

    let problem = ServerProblem::NotIndexing;
    assert_eq!(late, ServerStatus::Problem { problem });
    assert_eq!(status, ServerStatus::Running);
    assert_eq!(answer, Ok(Answer::Found { hits: Vec::new() }));
}

#[test]
fn nothing_found_again_once_the_index_is_built_leaves_the_problem_that_says_why() {
    let fixture = c_including("definitions-problem-again", "#include <stdlib.h>\n");
    let (program, _clangd_folder) = clangd_folder("definitions-problem-again-clangd", &[BUILT_INS]);
    let (mut owner, fake) = clangd_finding_nothing(&fixture, program, PATIENCE);
    let lookup = Lookup {
        repository: cpython(),
        at: fixture.checkout.at.clone(),
        path: EGGS_C.to_owned(),
        side: DiffEnd::Head,
        line: 1,
        column: 0,
    };

    fake.diagnose(&eggs_c(&fixture), (0, "'stdlib.h' file not found"));
    handle_until_troubled(&mut owner);
    let asked = ask(&mut owner, &lookup, Ticket(1));
    let answer = answer_of(&mut owner, &asked);
    begin(&fake, 1);
    fake.progress(json!({"kind": "end"}));
    let mut news = heard_next(&mut owner, &asked);
    while let Index::Building { .. } = news {
        news = heard_next(&mut owner, &asked);
    }

    let header = "stdlib.h".to_owned();
    let problem = ServerProblem::SystemHeadersMissing { header };
    assert_eq!(answer, Ok(clangd_problem(problem)));
    assert_eq!(news, Index::Stopped);
    assert_eq!(fake.asked(), 2);
}

#[test]
fn what_one_repository_s_clangd_reports_leaves_another_s_be() {
    let fixture = c_including("definitions-troubled-elsewhere", "#include <stdlib.h>\n");
    let (program, _clangd_folder) =
        clangd_folder("definitions-troubled-elsewhere-clangd", &[BUILT_INS]);
    let (mut owner, fake) = clangd_finding_nothing(&fixture, program, PATIENCE);
    let other = (
        RepositoryName::parse("tsugiki/tsugiki").unwrap(),
        ServerName::Clangd,
    );
    (owner.lasts).extend([(other.clone(), Last::Problem(ServerProblem::NotIndexing))]);

    let answer = nothing_found(&mut owner, &fixture);
    fake.diagnose(&eggs_c(&fixture), (0, "'stdlib.h' file not found"));
    handle_until_troubled(&mut owner);

    assert_eq!(answer, Ok(Answer::Found { hits: Vec::new() }));
    assert!(matches!(
        owner.lasts.get(&other),
        Some(Last::Problem(ServerProblem::NotIndexing))
    ));
}

#[test]
fn a_problem_of_a_clangd_stopped_since_is_dropped() {
    let fixture = c_files("definitions-troubled-late");
    let mut owner = owner_of(clangd_sources(
        Arc::new(Mutex::new(fixture.checkout.clone())),
        PathBuf::from("clangd"),
    ));

    let key = (cpython(), ServerName::Clangd);
    owner.handle(Message::Troubled(key, ServerProblem::NotIndexing));

    assert_eq!(clangd_status(&owner), ServerStatus::Ready);
}

/// Asks `owner` for symbol occurrences of `lookup` with `ticket` and returns the channel its answer lands on.
fn ask_highlights(
    owner: &mut Owner,
    lookup: &Lookup,
    ticket: Ticket,
) -> Receiver<Vec<SymbolOccurrence>> {
    let (reply, answer) = mpsc::channel();
    owner.handle(Message::Highlights(
        lookup.clone(),
        HighlightAsker { ticket, reply },
    ));
    answer
}

/// Drives `owner` until `asked` receives its highlight answer.
fn highlights_of(
    owner: &mut Owner,
    asked: &Receiver<Vec<SymbolOccurrence>>,
) -> Vec<SymbolOccurrence> {
    loop {
        if let Ok(occurrences) = asked.try_recv() {
            return occurrences;
        }
        let message = owner.next().unwrap();
        owner.handle(message);
    }
}

/// Asks `owner` for symbol occurrences of `lookup` and waits for the answer.
fn highlights(owner: &mut Owner, lookup: &Lookup) -> Vec<SymbolOccurrence> {
    static NEXT: AtomicU32 = AtomicU32::new(100);
    let ticket = Ticket(NEXT.fetch_add(1, Ordering::Relaxed));
    let asked = ask_highlights(owner, lookup, ticket);
    highlights_of(owner, &asked)
}

/// An owner with a direct `tsugiki_lsp::testing::Fake` installed as `server`, answering `initialize` with
/// `capabilities` and opening `changed` files on it so tests control every RPC message and reply order.
fn scripted_server(
    fixture: &Fixture,
    (server, setup, changed): (ServerName, Setup, Vec<String>),
    capabilities: serde_json::Value,
) -> (Owner, tsugiki_lsp::testing::Fake) {
    let sources = sources_for(Some(fixture.checkout.clone()), server, Some(ty()));
    let mut owner = owner_of(sources);
    let (starting, events, mut fake) = tsugiki_lsp::testing::connect();
    let checkout = fixture.checkout.clone();
    let open_paths = changed.clone();
    let key = (cpython(), server);
    let on_news = news(&owner.own, &key);
    let init = thread::spawn(move || {
        LanguageServer::initialize(
            (setup, (starting, events)),
            (checkout, &open_paths),
            on_news,
        )
        .unwrap()
    });
    let asked = fake.expect("initialize");
    fake.reply(&asked, json!({"capabilities": capabilities}));
    fake.assert_next("initialized");
    // Drain the `didOpen` notifications for every file present at the head.
    let mut opened = 0;
    for path in &changed {
        let name = crate::diff::object_name(&fixture.checkout.at.head, path);
        if crate::diff::blobs(&fixture.checkout.folder, &[name.as_str()])[0].is_some() {
            fake.assert_next("textDocument/didOpen");
            opened += 1;
        }
    }
    let language_server = init.join().unwrap();
    assert!(opened > 0 || changed.is_empty());
    owner.servers.extend([(key, language_server)]);
    owner.prs.extend([(
        cpython(),
        Pr {
            at: fixture.checkout.at.clone(),
            changed,
        },
    )]);
    owner.shown = Some(cpython());
    (owner, fake)
}

#[test]
fn highlight_on_removed_line_leaves_pending_head_definition_and_documents_alone() {
    let fixture = cpython_pr("definitions-highlight-pending-def");
    let setup = ty::setup(&fixture.checkout.folder);
    let (mut owner, mut fake) = scripted_server(
        &fixture,
        (ServerName::Ty, setup, changed()),
        json!({"documentHighlightProvider": true}),
    );

    // Start a head definition lookup and hold its response pending on the fake server.
    let head_lookup = lookup(&fixture, DiffEnd::Head, 12, "only_head");
    let asked_def = ask(&mut owner, &head_lookup, Ticket(1));
    let def_request = fake.expect("textDocument/definition");

    // Request highlights for a removed (base) line on the same PR and server.
    let base_lookup = lookup(&fixture, DiffEnd::Base, 10, "old_name");
    let asked_hl = ask_highlights(&mut owner, &base_lookup, Ticket(2));
    // Answered empty right away without cancelling or switching documents to base.
    assert_eq!(asked_hl.try_recv().unwrap(), Vec::new());

    // Release the held head definition response; the next message on the wire is still nothing else.
    fake.reply(&def_request, only_head_in_shop(&fixture));
    let found = hits(answer_of(&mut owner, &asked_def));
    assert_eq!(
        found,
        [hit(
            &fixture,
            DiffEnd::Head,
            (SHOP, 5, 4),
            "def only_head():"
        )]
    );

    // Follow with a head highlight to prove the server stayed on head with no stray `didChange`,
    // `$/cancelRequest`, or earlier `documentHighlight` sent in between.
    let head_hl = ask_highlights(&mut owner, &head_lookup, Ticket(3));
    let hl_request = fake.expect("textDocument/documentHighlight");
    fake.reply(
        &hl_request,
        json!([
            {"range": {"start": {"line": 4, "character": 4}, "end": {"line": 4, "character": 13}}, "kind": 3},
            {"range": {"start": {"line": 11, "character": 15}, "end": {"line": 11, "character": 24}}, "kind": 2},
        ]),
    );
    assert_eq!(
        highlights_of(&mut owner, &head_hl),
        vec![
            SymbolOccurrence {
                line: 5,
                start: 4,
                end: 13
            },
            SymbolOccurrence {
                line: 12,
                start: 15,
                end: 24
            },
        ]
    );
}

#[test]
fn highlight_on_same_revision_runs_alongside_pending_definition_and_definition_cancels_switching_highlight()
 {
    let fixture = cpython_pr("definitions-highlight-priority");
    let setup = ty::setup(&fixture.checkout.folder);
    let (mut owner, mut fake) = scripted_server(
        &fixture,
        (ServerName::Ty, setup, changed()),
        json!({"documentHighlightProvider": true}),
    );

    // Same-revision highlight runs without cancelling a pending definition.
    let head_lookup = lookup(&fixture, DiffEnd::Head, 12, "only_head");
    let asked_def = ask(&mut owner, &head_lookup, Ticket(1));
    let def_req = fake.expect("textDocument/definition");
    let asked_hl = ask_highlights(&mut owner, &head_lookup, Ticket(2));
    let hl_req = fake.expect("textDocument/documentHighlight");
    fake.reply(
        &hl_req,
        json!([{"range": {"start": {"line": 4, "character": 4}, "end": {"line": 4, "character": 13}}}]),
    );
    assert_eq!(
        highlights_of(&mut owner, &asked_hl),
        vec![SymbolOccurrence {
            line: 5,
            start: 4,
            end: 13
        }]
    );
    fake.reply(&def_req, only_head_in_shop(&fixture));
    assert_found(answer_of(&mut owner, &asked_def));

    // A base highlight switches open documents to base; a subsequent head definition lookup cancels it
    // before switching documents back to head.
    let base_lookup = lookup(&fixture, DiffEnd::Base, 10, "old_name");
    let base_hl = ask_highlights(&mut owner, &base_lookup, Ticket(3));
    fake.assert_next("textDocument/didChange");
    let base_hl_req = fake.expect("textDocument/documentHighlight");

    let next_def = ask(&mut owner, &head_lookup, Ticket(4));
    let cancel = fake.expect("$/cancelRequest");
    assert_eq!(cancel["params"]["id"], base_hl_req["id"]);
    assert_eq!(base_hl.recv_timeout(PATIENCE).unwrap(), Vec::new());
    fake.assert_next("textDocument/didChange");
    let next_def_req = fake.expect("textDocument/definition");
    fake.reply(&next_def_req, only_head_in_shop(&fixture));
    assert_found(answer_of(&mut owner, &next_def));
}

#[test]
fn highlight_gating_leaves_stopped_unsupported_and_mismatched_servers_alone() {
    let fixture = cpython_pr("definitions-highlight-gating");
    // Stopped server: leaves server stopped and returns empty.
    let mut stopped_owner = owner_of(sources(Some(fixture.checkout.clone()), Some(ty())));
    let head_lookup = lookup(&fixture, DiffEnd::Head, 12, "only_head");
    assert_eq!(highlights(&mut stopped_owner, &head_lookup), Vec::new());
    assert!(stopped_owner.servers.is_empty());

    // Unsupported language returns empty.
    let mut unknown = head_lookup.clone();
    unknown.path = "README.md".to_owned();
    assert_eq!(highlights(&mut stopped_owner, &unknown), Vec::new());

    // Server that doesn't advertise `documentHighlightProvider` gets no request.
    let (mut unsupported, mut fake_no_cap) = scripted_server(
        &fixture,
        (
            ServerName::Ty,
            ty::setup(&fixture.checkout.folder),
            changed(),
        ),
        json!({}),
    );
    assert_eq!(highlights(&mut unsupported, &head_lookup), Vec::new());
    // Mismatched checkout commits return empty too.
    let mut other_commits = head_lookup;
    other_commits.at.head = CommitSha::parse(&"0".repeat(40)).unwrap();
    assert_eq!(highlights(&mut unsupported, &other_commits), Vec::new());
    // Stopping the server sends `shutdown` right away, proving no `documentHighlight` went out.
    let key = (cpython(), ServerName::Ty);
    unsupported.stop_servers(&[key]);
    fake_no_cap.assert_next("shutdown");
    fake_no_cap.exit(Some(0));
}

#[test]
fn highlight_cancellation_and_errors_keep_the_server_running() {
    let fixture = cpython_pr("definitions-highlight-cancel");
    let head_lookup = lookup(&fixture, DiffEnd::Head, 12, "only_head");
    // Superseded highlight cancels the earlier one; early cancel drops its highlight; failed highlight keeps
    // the server running.
    let (mut owner, mut fake) = scripted_server(
        &fixture,
        (
            ServerName::Ty,
            ty::setup(&fixture.checkout.folder),
            changed(),
        ),
        json!({"documentHighlightProvider": {"workDoneProgress": false}}),
    );
    let first = ask_highlights(&mut owner, &head_lookup, Ticket(10));
    let first_req = fake.expect("textDocument/documentHighlight");
    let second = ask_highlights(&mut owner, &head_lookup, Ticket(11));
    assert_eq!(
        fake.expect("$/cancelRequest")["params"]["id"],
        first_req["id"]
    );
    assert_eq!(first.recv_timeout(PATIENCE).unwrap(), Vec::new());
    let second_req = fake.expect("textDocument/documentHighlight");
    // Error reply answers empty without dropping the server.
    fake.send(&json!({
        "jsonrpc": "2.0",
        "id": second_req["id"],
        "error": {"code": -32603, "message": "boom"},
    }));
    assert_eq!(highlights_of(&mut owner, &second), Vec::new());
    assert_eq!(owner.servers.len(), 1);

    // Early cancel before the highlight message arrives answers empty without sending a request.
    owner.handle(Message::CancelHighlights(Ticket(12)));
    let early = ask_highlights(&mut owner, &head_lookup, Ticket(12));
    assert_eq!(early.try_recv().unwrap(), Vec::new());

    // Explicit cancel of a running highlight sends `$/cancelRequest`, and a pending highlight keeps the
    // server busy and cancels when the server stops.
    let key = (cpython(), ServerName::Ty);
    let third = ask_highlights(&mut owner, &head_lookup, Ticket(13));
    let third_req = fake.expect("textDocument/documentHighlight");
    assert!(owner.busy(&key));
    owner.handle(Message::CancelHighlights(Ticket(13)));
    assert_eq!(
        fake.expect("$/cancelRequest")["params"]["id"],
        third_req["id"]
    );
    assert_eq!(third.recv_timeout(PATIENCE).unwrap(), Vec::new());

    let fourth = ask_highlights(&mut owner, &head_lookup, Ticket(14));
    let fourth_req = fake.expect("textDocument/documentHighlight");
    owner.stop_servers(&[key]);
    assert_eq!(
        fake.expect("$/cancelRequest")["params"]["id"],
        fourth_req["id"]
    );
    assert_eq!(fourth.recv_timeout(PATIENCE).unwrap(), Vec::new());
    fake.assert_next("shutdown");
    fake.exit(Some(0));
}

#[test]
fn highlight_opens_unopened_clangd_files_and_normalizes_ranges() {
    // clangd opens an unchanged file via `visit()` before sending `documentHighlight`.
    let c_fix = c_files("definitions-highlight-clangd-visit");
    let mut c_setup = clangd::setup(&c_fix.checkout.folder, Path::new("clangd")).unwrap();
    c_setup.troubles = None;
    let (mut c_owner, mut c_fake) = scripted_server(
        &c_fix,
        (ServerName::Clangd, c_setup, vec![EGGS_C.to_owned()]),
        json!({"documentHighlightProvider": true}),
    );
    let unchanged = lookup_in(&c_fix, (OTHER_C, DiffEnd::Base), (5, "limit"), OTHER_C_TEXT);
    let asked = ask_highlights(&mut c_owner, &unchanged, Ticket(20));
    c_fake.assert_next("textDocument/didChange");
    let opened = c_fake.expect("textDocument/didOpen");
    assert!(
        opened["params"]["textDocument"]["uri"]
            .as_str()
            .unwrap()
            .ends_with("Objects/other.c")
    );
    let req = c_fake.expect("textDocument/documentHighlight");
    c_fake.reply(
        &req,
        json!([
            {"range": {"start": {"line": 2, "character": 19}, "end": {"line": 2, "character": 24}}},
            {"range": {"start": {"line": 4, "character": 11}, "end": {"line": 4, "character": 16}}},
            // Multi-line, zero-length, and duplicate ranges are filtered or deduplicated.
            {"range": {"start": {"line": 2, "character": 19}, "end": {"line": 2, "character": 24}}},
            {"range": {"start": {"line": 1, "character": 0}, "end": {"line": 2, "character": 1}}},
            {"range": {"start": {"line": 4, "character": 5}, "end": {"line": 4, "character": 5}}},
        ]),
    );
    assert_eq!(
        highlights_of(&mut c_owner, &asked),
        vec![
            SymbolOccurrence {
                line: 3,
                start: 19,
                end: 24
            },
            SymbolOccurrence {
                line: 5,
                start: 11,
                end: 16
            },
        ]
    );
}

#[test]
fn real_ty_document_highlight_support_and_scope_shadowing() {
    let source = "\
def outer():
    i = 1
    def inner():
        i = 2
        return i
    return i + inner()
";
    let fixture = Fixture::new(
        "definitions-highlight-real-ty",
        &[("Include/patchlevel.h", PATCHLEVEL), ("a.py", "")],
        &[("a.py", Some(source))],
    );
    let mut owner = opened_with(&fixture, (ServerName::Ty, ty()), vec!["a.py".to_owned()]);
    let key = (cpython(), ServerName::Ty);
    assert!(
        owner
            .servers
            .get(&key)
            .unwrap()
            .supports_document_highlight(),
        "expected ty 0.0.103 to advertise documentHighlightProvider"
    );
    let outer_lookup = lookup_in(&fixture, ("a.py", DiffEnd::Head), (2, "i"), source);
    let inner_lookup = lookup_in(&fixture, ("a.py", DiffEnd::Head), (4, "i"), source);
    let outer = highlights(&mut owner, &outer_lookup);
    let inner = highlights(&mut owner, &inner_lookup);
    assert_eq!(
        outer,
        vec![
            SymbolOccurrence {
                line: 2,
                start: 4,
                end: 5
            },
            SymbolOccurrence {
                line: 6,
                start: 11,
                end: 12
            },
        ]
    );
    assert_eq!(
        inner,
        vec![
            SymbolOccurrence {
                line: 4,
                start: 8,
                end: 9
            },
            SymbolOccurrence {
                line: 5,
                start: 15,
                end: 16
            },
        ]
    );
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn real_clangd_document_highlight_respects_scope_shadowing() {
    let source = "\
long shadow(void) {
    long i = 1;
    {
        long i = 2;
        i += 3;
    }
    return i;
}
";
    let fixture = Fixture::new(
        "definitions-highlight-real-clangd",
        &[
            ("Include/patchlevel.h", PATCHLEVEL),
            ("Objects/shadow.c", ""),
        ],
        &[("Objects/shadow.c", Some(source))],
    );
    let mut owner = opened_with(
        &fixture,
        (ServerName::Clangd, super::testing::clangd()),
        vec!["Objects/shadow.c".to_owned()],
    );
    let key = (cpython(), ServerName::Clangd);
    assert!(
        owner
            .servers
            .get(&key)
            .unwrap()
            .supports_document_highlight()
    );

    let outer = highlights(
        &mut owner,
        &lookup_in(
            &fixture,
            ("Objects/shadow.c", DiffEnd::Head),
            (2, "i"),
            source,
        ),
    );
    let inner = highlights(
        &mut owner,
        &lookup_in(
            &fixture,
            ("Objects/shadow.c", DiffEnd::Head),
            (4, "i"),
            source,
        ),
    );
    assert_eq!(
        outer,
        vec![
            SymbolOccurrence {
                line: 2,
                start: 9,
                end: 10
            },
            SymbolOccurrence {
                line: 7,
                start: 11,
                end: 12
            },
        ]
    );
    assert_eq!(
        inner,
        vec![
            SymbolOccurrence {
                line: 4,
                start: 13,
                end: 14
            },
            SymbolOccurrence {
                line: 5,
                start: 8,
                end: 9
            },
        ]
    );
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn real_rust_analyzer_document_highlight_respects_scope_shadowing() {
    let cargo =
        "[package]\nname = \"shadow\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n";
    let source = "\
pub fn shadow() -> i32 {
    let i = 1;
    {
        let i = 2;
        let _ = i;
    }
    i
}
";
    let fixture = Fixture::new(
        "definitions-highlight-real-ra",
        &[("Cargo.toml", cargo), ("src/lib.rs", "")],
        &[("src/lib.rs", Some(source))],
    );
    let mut owner = opened_with(
        &fixture,
        (ServerName::RustAnalyzer, super::testing::rust_analyzer()),
        vec!["src/lib.rs".to_owned()],
    );
    let outer_lookup = lookup_in(&fixture, ("src/lib.rs", DiffEnd::Head), (7, "i"), source);
    let inner_lookup = lookup_in(&fixture, ("src/lib.rs", DiffEnd::Head), (5, "i"), source);
    // Before first lookup, rust-analyzer stays stopped and highlights return empty.
    assert_eq!(highlights(&mut owner, &outer_lookup), Vec::new());
    assert!(owner.servers.is_empty());

    // Start rust-analyzer via an explicit definition lookup.
    assert_ne!(hits(look(&mut owner, &outer_lookup)).len(), 0);
    let key = (cpython(), ServerName::RustAnalyzer);
    assert!(
        owner
            .servers
            .get(&key)
            .unwrap()
            .supports_document_highlight()
    );

    let outer = highlights(&mut owner, &outer_lookup);
    let inner = highlights(&mut owner, &inner_lookup);
    assert_eq!(
        outer,
        vec![
            SymbolOccurrence {
                line: 2,
                start: 8,
                end: 9
            },
            SymbolOccurrence {
                line: 7,
                start: 4,
                end: 5
            },
        ]
    );
    assert_eq!(
        inner,
        vec![
            SymbolOccurrence {
                line: 4,
                start: 12,
                end: 13
            },
            SymbolOccurrence {
                line: 5,
                start: 16,
                end: 17
            },
        ]
    );
}
