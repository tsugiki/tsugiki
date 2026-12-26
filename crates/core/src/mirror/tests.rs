use std::fmt::Write as _;
use std::fs;
use std::io::{self, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tsugiki_test_git::{git, pass_on, run_git, wait_for_message};

use super::*;
use crate::error::ErrorKind;
use crate::facts::CommitSha;
use crate::facts::patch_ids::PatchId;
use crate::facts::pull_requests::{PrHead, ReviewedCommit};
use crate::login::Login;
use crate::status::Account;
use crate::testing::TempPath;

/// Longer than any of these tests should wait on a working git.
const PLENTY: Duration = Duration::from_secs(60);

/// Longer than a worker with no git under way takes to end once it hears to stop, and short enough that a
/// test that waits it out fails within seconds.
const SOON: Duration = Duration::from_secs(5);

const RECORDED: &str = include_str!("../../tests/fixtures/git/clone-progress.txt");

/// Each Repository whose heads arrived, by name, with the PRs whose heads they were.
type Arrivals = Receiver<(String, Vec<u32>)>;

/// Each Repository with heads the worker stopped fetching, by name, with the PRs whose heads they were and
/// why.
type Failures = Receiver<(String, Vec<u32>, Unfetched)>;

/// Announcements that pass on each clone, and nothing of fetches.
fn cloning_only(announcing: Sender<Option<Cloning>>) -> Announce {
    Announce::cloning_only(Box::new(move |cloning| {
        pass_on(&announcing, cloning.cloned());
    }))
}

fn named(name: &str) -> RepositoryName {
    RepositoryName::parse(name).unwrap()
}

/// The answer of a user who has the mirror download everything.
#[expect(
    clippy::unnecessary_wraps,
    reason = "`clone_mirror` takes the `Option<MirrorSource>` the dialog answers, so the helper hands one back"
)]
fn download() -> Option<MirrorSource> {
    Some(MirrorSource::Download)
}

/// A test's folders: Tsugiki's data, and the remotes it clones from.
struct Place {
    folders: Folders,
    remotes: PathBuf,
    /// The folder around both, which a test drops after the worker that works in it.
    _root: TempPath,
}

impl Place {
    fn new(name: &str) -> Self {
        let root = crate::testing::temp_path(&format!("mirror-{name}"));
        let data = root.join("data");
        let remotes = root.join("remotes");
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&remotes).unwrap();
        Self {
            folders: Folders {
                data: data.clone(),
                settings: data.clone(),
                logs: data,
            },
            remotes,
            _root: root,
        }
    }

    /// A bare repository for `name` among the remotes, with one commit and a tag.
    fn remote(&self, name: &RepositoryName) {
        tsugiki_test_git::remote(&self.remotes, &name.to_string());
    }

    fn clone_source(&self) -> Remotes {
        Remotes::under(tsugiki_test_git::url(&self.remotes))
    }

    fn start(&self) -> (Mirrors, Receiver<Option<Cloning>>) {
        let (announcing, announced) = channel();
        let mirrors = Mirrors::start(
            Ok(self.folders.clone()),
            self.clone_source(),
            cloning_only(announcing),
        );
        (mirrors, announced)
    }
}

impl Place {
    /// A PR `number` on the remote for `name`, as GitHub keeps one: a commit of its own under
    /// `refs/pull/N/head`, on no branch. Gives the commit.
    fn pull_request(&self, name: &RepositoryName, number: u32) -> String {
        tsugiki_test_git::pull_request(&self.remotes, &name.to_string(), number)
    }
}

/// What the worker announced for one clone, from its start until it ended.
fn one_clone(announced: &Receiver<Option<Cloning>>) -> Vec<Cloning> {
    let mut clone = Vec::new();
    while let Some(cloning) = announced.recv_timeout(PLENTY).unwrap() {
        clone.push(cloning);
    }
    clone
}

/// Waits until the clone the worker announces has ended.
fn clone_ended(announced: &Receiver<Option<Cloning>>) {
    while announced.recv_timeout(PLENTY).unwrap().is_some() {}
}

#[test]
fn adding_a_repository_clones_its_mirror_and_shows_the_clone_until_it_ends() {
    let place = Place::new("clones");
    let hello = named("octo-org/hello");
    place.remote(&hello);
    let (mirrors, announced) = place.start();

    mirrors.requests().clone_mirror(hello.clone(), download());
    let clone = one_clone(&announced);
    mirrors.stop_cleanly(PLENTY);

    assert_eq!(
        clone.first(),
        Some(&Cloning {
            repository: hello.clone(),
            progress: CloneProgress::Starting,
        })
    );
    assert!(clone.contains(&Cloning {
        repository: hello.clone(),
        progress: CloneProgress::Receiving { percent: 100 },
    }));
    let mirror = place.folders.mirror(&hello);
    assert_eq!(
        git(&mirror, &["rev-parse", "--is-bare-repository"]),
        "true\n"
    );
    assert_eq!(git(&mirror, &["log", "--format=%s"]), "One\n");
    assert_eq!(
        git(&mirror, &["tag"]),
        "",
        "a mirror fetches no tags (ADR 0002)"
    );
    assert!(!place.folders.repository(&hello).join(PARTIAL).exists());
}

#[test]
fn a_mirror_sits_in_its_repositorys_folder() {
    let folders = Folders {
        data: PathBuf::from("data"),
        settings: PathBuf::from("settings"),
        logs: PathBuf::from("logs"),
    };

    assert_eq!(
        folders.mirror(&named("Python/CPython")),
        Path::new("data")
            .join("repos")
            .join("python__cpython")
            .join("mirror.git")
    );
}

/// Loopback hosts for `NO_PROXY` and `no_proxy` so local HTTP fixtures bypass any proxy inherited from the
/// shell.
const LOOPBACK_NO_PROXY: &str = "localhost,127.0.0.1,::1";

/// The real `git`, with loopback proxy bypass in its environment so local HTTP fixtures reach `127.0.0.1`
/// without affecting concurrent tests or the application's git commands.
struct LoopbackGit;

impl Git for LoopbackGit {
    fn start(&self, args: &[&OsStr], input: &[u8]) -> io::Result<Started> {
        let bypass = OsStr::new(LOOPBACK_NO_PROXY);
        let (git, output) =
            live::start_git_with_env(args, input, &[("NO_PROXY", bypass), ("no_proxy", bypass)])?;
        Ok(Started {
            run: Box::new(git),
            output: Box::new(output),
        })
    }

    fn read(&self, args: &[&OsStr]) -> io::Result<String> {
        LiveGit.read(args)
    }

    fn read_patch_ids(&self, mirror: &Path, of: &PatchesOf) -> io::Result<Vec<FilePatch>> {
        LiveGit.read_patch_ids(mirror, of)
    }
}

/// Accepts one connection on `server` before `patience` runs out, polling a nonblocking listener so a git
/// that fails to connect times out instead of hanging the test.
#[expect(
    clippy::disallowed_types,
    reason = "local loopback fixture for the mirror shutdown test"
)]
fn accept_within(server: &TcpListener, patience: Duration) -> io::Result<std::net::TcpStream> {
    server.set_nonblocking(true)?;
    let deadline = Instant::now() + patience;
    loop {
        match server.accept() {
            Ok((stream, _)) => {
                // An accepted socket can inherit nonblocking mode from the listener; restore blocking mode so
                // read timeouts work as expected.
                stream.set_nonblocking(false)?;
                return Ok(stream);
            }
            Err(cause) if cause.kind() == io::ErrorKind::WouldBlock => {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!(
                            "git did not connect to the local clone fixture within {patience:?}"
                        ),
                    ));
                }
                thread::sleep(Duration::from_millis(10).min(left));
            }
            Err(cause) => return Err(cause),
        }
    }
}

#[test]
fn quitting_stops_a_clone_under_way() {
    let place = Place::new("quits");
    // A server that takes git's request and never answers, so the clone would wait forever.
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let (announcing, announced) = channel();
    let mirrors = Mirrors::with_git(
        Box::new(LoopbackGit),
        Ok(place.folders.clone()),
        Remotes::under(format!("http://127.0.0.1:{}/", address.port())),
        cloning_only(announcing),
    );
    let hello = named("octo-org/hello");

    mirrors.requests().clone_mirror(hello.clone(), download());
    let mut waiting_git = accept_within(&server, Duration::from_secs(10)).unwrap();
    waiting_git
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        waiting_git.read_exact(&mut byte).unwrap();
        request.extend(byte);
    }
    assert!(announced.recv_timeout(PLENTY).unwrap().is_some());
    let quitting = Instant::now();
    mirrors.stop_cleanly(PLENTY);
    let quit_in = quitting.elapsed();
    // git hands the download to a helper of its own, which has to end with it.
    let after_quitting = waiting_git.read(&mut [0; 64]);

    assert!(quit_in < Duration::from_secs(10), "{quit_in:?}");
    assert!(
        matches!(after_quitting, Ok(0) | Err(_))
            && !matches!(&after_quitting, Err(e) if e.kind() == io::ErrorKind::TimedOut || e.kind() == io::ErrorKind::WouldBlock),
        "git's helper still holds the connection: {after_quitting:?}"
    );
    assert!(!place.folders.mirror(&hello).exists());
}

#[test]
fn accept_within_times_out_when_no_client_connects() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let started = Instant::now();

    let result = accept_within(&server, Duration::from_millis(50));

    let error = result.expect_err("accepting without a client should time out");
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert!(
        error
            .to_string()
            .contains("git did not connect to the local clone fixture"),
        "{error}"
    );
    assert!(started.elapsed() < SOON, "{:?}", started.elapsed());
}

#[test]
fn the_open_repositorys_mirror_goes_ahead_of_those_waiting() {
    let place = Place::new("order");
    let [first, second, open] = [
        named("octo-org/first"),
        named("octo-org/second"),
        named("octo-org/open"),
    ];
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();

    requests.clone_mirror(first.clone(), download());
    requests.clone_mirror(second.clone(), download());
    requests.clone_mirror(second.clone(), download());
    requests.clone_mirror_next(first.clone(), download());
    requests.clone_mirror(open.clone(), download());
    requests.clone_mirror_next(open.clone(), download());
    let order: Vec<RepositoryName> = (0..3)
        .map(|_| {
            let clone = starts.recv_timeout(PLENTY).unwrap();
            let cloned = clone.cloned();
            clone.fail();
            cloned
        })
        .collect();
    mirrors.stop_cleanly(PLENTY);

    assert_eq!(order, [first, open, second]);
}

#[test]
fn a_clone_under_way_goes_on_to_its_end_and_the_one_asked_for_next_starts_after_it() {
    let place = Place::new("next-after-running");
    let [running, waiting, next] = [
        named("octo-org/running"),
        named("octo-org/waiting"),
        named("octo-org/next"),
    ];
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();

    requests.clone_mirror(running.clone(), download());
    let mut under_way = starts.recv_timeout(PLENTY).unwrap();
    requests.clone_mirror(waiting.clone(), download());
    requests.clone_mirror_next(next.clone(), download());
    let mut order = vec![under_way.cloned()];
    // Read once the worker has heard how the clone ended, which comes after both requests.
    let stops = std::mem::replace(&mut under_way.stopped, channel().1);
    under_way.fail();
    let stopped = stops.try_recv();
    for _ in 0..2 {
        let clone = starts.recv_timeout(PLENTY).unwrap();
        order.push(clone.cloned());
        clone.fail();
    }
    mirrors.stop_cleanly(PLENTY);

    assert!(
        stopped.is_err(),
        "the clone under way was cut off: {stopped:?}"
    );
    assert_eq!(order, [running, next, waiting]);
}

#[test]
fn a_repository_whose_mirror_is_there_isnt_cloned_again() {
    let place = Place::new("cloned");
    let [cloned, next] = [named("octo-org/cloned"), named("octo-org/next")];
    place.mirrored(&cloned);
    let (mirrors, starts) = place.start_faked();

    mirrors.requests().clone_mirror(cloned, download());
    mirrors
        .requests()
        .clone_mirror_next(next.clone(), download());
    let clone = starts.recv_timeout(PLENTY).unwrap();
    let repository = clone.cloned();
    clone.fail();
    mirrors.wait_idle();
    let another = starts.try_recv().is_ok();
    mirrors.stop_cleanly(PLENTY);

    assert_eq!(repository, next);
    assert!(!another, "another clone started");
}

#[test]
fn a_failed_clone_leaves_no_folder_and_the_next_one_goes_on() {
    let place = Place::new("fails");
    let [missing, next] = [named("octo-org/missing"), named("octo-org/next")];
    let (mirrors, starts) = place.start_faked();

    mirrors.requests().clone_mirror(missing.clone(), download());
    mirrors.requests().clone_mirror(next.clone(), download());
    // git fails after it has written part of the clone.
    let failed = starts.recv_timeout(PLENTY).unwrap();
    let written = PathBuf::from(failed.args.last().unwrap());
    fs::create_dir_all(written.join("objects")).unwrap();
    fs::write(written.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    let failed_clone = failed.cloned();
    failed.fail();
    let clone = starts.recv_timeout(PLENTY).unwrap();
    let cloned = clone.cloned();
    fs::create_dir_all(clone.args.last().unwrap()).unwrap();
    clone.succeed();
    mirrors.stop_cleanly(PLENTY);

    assert_eq!(failed_clone, missing);
    assert_eq!(cloned, next);
    let partial = place.folders.repository(&missing).join(PARTIAL);
    assert!(!partial.exists());
    assert!(!place.folders.mirror(&missing).exists());
    assert!(place.folders.mirror(&next).exists());
}

#[test]
fn a_clone_that_cant_start_leaves_only_a_trace() {
    let place = Place::new("cant-start");
    // A file where the Repositories' folders go, so no folder for a clone can be made.
    fs::write(place.folders.data.join("repos"), "not a folder").unwrap();
    let (mirrors, announced) = place.start();

    mirrors
        .requests()
        .clone_mirror(named("octo-org/hello"), download());
    mirrors.stop_cleanly(PLENTY);

    assert!(announced.try_recv().is_err());
}

#[test]
fn a_leftover_clone_that_cant_be_deleted_leaves_only_a_trace() {
    let place = Place::new("cant-delete");
    let hello = named("octo-org/hello");
    let partial = place.folders.repository(&hello).join(PARTIAL);
    fs::create_dir_all(partial.parent().unwrap()).unwrap();
    fs::write(&partial, "a file, which deleting a folder can't remove").unwrap();
    let (mirrors, announced) = place.start();

    mirrors.requests().clone_mirror(hello.clone(), download());
    mirrors.stop_cleanly(PLENTY);

    assert!(announced.try_recv().is_err());
    assert!(!place.folders.mirror(&hello).exists());
}

#[test]
fn asking_after_quitting_only_leaves_a_trace() {
    let place = Place::new("after-quitting");
    let (mirrors, announced) = place.start();
    let requests = mirrors.requests();

    mirrors.stop_cleanly(PLENTY);
    requests.clone_mirror(named("octo-org/hello"), download());

    assert!(announced.try_recv().is_err());
}

#[test]
fn without_its_data_folder_tsugiki_clones_nothing() {
    let (announcing, announced) = channel();
    let mirrors = Mirrors::start(
        Err(Error::new(ErrorKind::Internal, "There is no data folder.")),
        Remotes::github(),
        cloning_only(announcing),
    );

    mirrors
        .requests()
        .clone_mirror(named("python/cpython"), download());
    mirrors.stop_cleanly(PLENTY);

    assert!(announced.try_recv().is_err());
}

#[test]
fn a_recorded_clone_reads_as_receiving_then_resolving() {
    let read: Vec<CloneProgress> = RECORDED
        .split(['\r', '\n'])
        .filter_map(read_progress)
        .collect();

    let receiving: Vec<u8> = read
        .iter()
        .filter_map(|progress| match progress {
            CloneProgress::Receiving { percent } => Some(*percent),
            CloneProgress::Starting | CloneProgress::Resolving { .. } => None,
        })
        .collect();
    let resolving: Vec<u8> = read
        .iter()
        .filter_map(|progress| match progress {
            CloneProgress::Resolving { percent } => Some(*percent),
            CloneProgress::Starting | CloneProgress::Receiving { .. } => None,
        })
        .collect();
    assert_eq!(receiving, [0, 1, 38, 42, 78, 99, 100, 100]);
    assert_eq!(resolving, [0, 1, 38, 42, 78, 99, 100, 100]);
    assert_eq!(read.first(), Some(&CloneProgress::Receiving { percent: 0 }));
    assert_eq!(
        read.last(),
        Some(&CloneProgress::Resolving { percent: 100 })
    );
}

#[test]
fn lines_from_the_server_or_without_a_percentage_say_nothing() {
    for line in [
        "Cloning into bare repository 'big.git'...",
        "remote: Counting objects:  42% (1032/2455)",
        "remote: Total 2455 (delta 1514), reused 0 (delta 0), pack-reused 0 (from 0)",
        "Receiving objects: lots",
        "Receiving objects: 420% (1/2)",
        "Counting objects:  42% (1032/2455)",
        "",
    ] {
        assert_eq!(read_progress(line), None, "{line}");
    }
}

/// A git that tells the test each time the worker starts it, and ends when the test says.
struct FakeGit {
    starts: Sender<FakeStart>,
    /// Handed to each start, for the test to say where the refs landed.
    landed: Sender<String>,
    /// What each read of the mirror's refs gives, which a fetch that succeeds sends first.
    refs: Receiver<String>,
    /// The answer to each `git --version`, or nothing for a git that isn't there.
    versions: Receiver<Option<String>>,
    /// Hears each read of a commit's patch-ids. Once the test stops listening, each read fails.
    patch_reads: Sender<FakePatchRead>,
}

/// One read of a commit's patch-ids by the fake git, which waits for the test to answer it.
struct FakePatchRead {
    of: PatchesOf,
    answer: Sender<io::Result<Vec<FilePatch>>>,
}

impl FakePatchRead {
    /// Gives the commit a change to each file of `paths`.
    fn give(self, paths: &[&str]) {
        let id = |text: &str| PatchId::parse(&text.repeat(40)).unwrap();
        let files = paths.iter().map(|path| FilePatch {
            path: (*path).to_owned(),
            verbatim: id("a"),
            loose: id("b"),
            generated: false,
        });
        self.answer.send(Ok(files.collect())).unwrap();
    }

    /// Fails the read, as git does in a mirror that lacks the commit.
    fn fail(self) {
        let lacks = format!("fatal: bad object {}", self.of.commit.as_str());
        self.answer.send(Err(io::Error::other(lacks))).unwrap();
    }
}

/// One start of the fake git.
struct FakeStart {
    args: Vec<String>,
    input: String,
    output: FakeOutput,
    outcome: Sender<bool>,
    /// Hears when the worker has asked how git ended, so what the test sends next comes after.
    asked: Receiver<()>,
    /// Hears when the worker stops this git.
    stopped: Receiver<()>,
    /// What the worker reads back from the mirror's refs after this git.
    refs: Sender<String>,
}

impl FakeStart {
    /// Ends this git, and waits for the worker to hear how.
    fn end(self, outcome: Outcome) {
        self.outcome.send(outcome == Outcome::Succeeded).unwrap();
        self.output.close();
        self.asked.recv_timeout(PLENTY).unwrap();
    }

    /// A helper of this git, which holds its error output open until the test drops it, though git ends.
    fn helper(&self) -> io::PipeWriter {
        self.output.pipe().as_ref().unwrap().try_clone().unwrap()
    }

    /// Ends this git. A fetch leaves each head it asked for at the commit `head` gives it.
    fn succeed(self) {
        if self.args.iter().any(|arg| arg == "fetch") {
            let landed = self.numbers().into_iter().map(head).collect();
            self.succeed_with(landed);
        } else {
            self.end(Outcome::Succeeded);
        }
    }

    /// Ends this git, with the mirror's PR refs at `landed` after it.
    fn succeed_with(self, landed: Vec<PrHead>) {
        let mut refs = String::new();
        for PrHead { number, commit, .. } in &landed {
            writeln!(refs, "{} refs/tsugiki/pull/{number}/head", commit.as_str()).unwrap();
        }
        self.refs.send(refs).unwrap();
        self.end(Outcome::Succeeded);
    }

    /// Ends this git, and leaves the mirror's refs unreadable.
    fn succeed_unread(self) {
        self.end(Outcome::Succeeded);
    }

    /// The PRs whose heads this fetch asks for.
    fn numbers(&self) -> Vec<u32> {
        self.refspecs()
            .iter()
            .filter_map(|refspec| {
                refspec
                    .strip_prefix("+refs/pull/")?
                    .split('/')
                    .next()?
                    .parse()
                    .ok()
            })
            .collect()
    }

    fn fail(self) {
        self.end(Outcome::Failed);
    }

    /// The Repository this clone is of, from the URL it clones from: the argument before the folder.
    fn cloned(&self) -> RepositoryName {
        let url = self.args.iter().rev().nth(1).unwrap();
        let mut path = url.strip_suffix(".git").unwrap().rsplit('/');
        let name = path.next().unwrap();
        named(&format!("{}/{name}", path.next().unwrap()))
    }

    /// The refspecs of the PR heads this fetch asks for.
    fn refspecs(&self) -> Vec<&str> {
        let heads = self.input.lines();
        heads
            .filter(|line| line.starts_with("+refs/pull/"))
            .collect()
    }

    /// The refspecs of the branches this fetch brings up to date.
    fn branches(&self) -> Vec<&str> {
        let branches = self.input.lines();
        branches
            .filter(|line| line.starts_with("+refs/heads/"))
            .collect()
    }
}

/// Ends `start` as git does when it fails, with these lines of error output.
fn fail_saying(mut start: FakeStart, lines: &str) {
    start.output.write_all(lines.as_bytes()).unwrap();
    start.fail();
}

#[derive(PartialEq, Eq)]
enum Outcome {
    Succeeded,
    Failed,
}

/// git's error output, which closes as git ends or the worker stops it, unless a helper holds it.
#[derive(Clone)]
struct FakeOutput(Arc<Mutex<Option<io::PipeWriter>>>);

impl FakeOutput {
    /// The pipe's end, or `None` once it is closed.
    fn pipe(&self) -> std::sync::MutexGuard<'_, Option<io::PipeWriter>> {
        self.0.lock().unwrap()
    }

    fn close(&self) {
        drop(self.pipe().take());
    }
}

impl Write for FakeOutput {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut pipe = self.pipe();
        pipe.as_mut().ok_or(io::ErrorKind::BrokenPipe)?.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.pipe().as_mut().map_or(Ok(()), Write::flush)
    }
}

struct FakeRun {
    outcome: Receiver<bool>,
    asking: Sender<()>,
    stopping: Sender<()>,
    output: FakeOutput,
}

impl Run for FakeRun {
    fn succeeded(&mut self) -> bool {
        let succeeded = self.outcome.recv().unwrap_or(false);
        self.asking.send(()).unwrap();
        succeeded
    }

    /// Says git succeeded if the test said so before the stop.
    fn stop_finished(&mut self) -> bool {
        #[expect(
            clippy::let_underscore_must_use,
            reason = "a test that has stopped listening doesn't hear the stop"
        )]
        let _ = self.stopping.send(());
        self.output.close();
        self.outcome.try_recv().unwrap_or(false)
    }
}

impl Git for FakeGit {
    fn start(&self, args: &[&OsStr], input: &[u8]) -> io::Result<Started> {
        let (output, writer) = io::pipe()?;
        let writer = FakeOutput(Arc::new(Mutex::new(Some(writer))));
        let (outcome, outcomes) = channel();
        let (stopping, stopped) = channel();
        let (asking, asked) = channel();
        // A test that has stopped listening has a git that can't start.
        self.starts
            .send(FakeStart {
                args: args
                    .iter()
                    .map(|arg| arg.to_string_lossy().into_owned())
                    .collect(),
                input: String::from_utf8_lossy(input).into_owned(),
                output: writer.clone(),
                outcome,
                asked,
                stopped,
                refs: self.landed.clone(),
            })
            .map_err(|_unheard| io::Error::other("the test has stopped listening"))?;
        Ok(Started {
            run: Box::new(FakeRun {
                outcome: outcomes,
                asking,
                stopping,
                output: writer,
            }),
            output: Box::new(output),
        })
    }

    fn read(&self, args: &[&OsStr]) -> io::Result<String> {
        if args == [OsStr::new("--version")] {
            return match self.versions.try_recv() {
                Ok(Some(version)) => Ok(version),
                Ok(None) => Err(io::Error::from(io::ErrorKind::NotFound)),
                Err(_none) => Ok("git version 2.43.0.windows.1".to_owned()),
            };
        }
        match args {
            [_, mirror, command, shas @ ..] if *command == "rev-list" => {
                return fake_rev_list(Path::new(mirror), shas);
            }
            // Each clone a user keeps has its objects in `.git`, as far as the fake can tell.
            [_, _, command, ..] if *command == "rev-parse" => return Ok(".git\n".to_owned()),
            [_, folder, command, ..] if *command == "config" => {
                return fake_remote_urls(Path::new(folder));
            }
            _ => {}
        }
        self.refs
            .try_recv()
            .map_err(|_none| io::Error::other("the test gave no refs"))
    }

    fn read_patch_ids(&self, _mirror: &Path, of: &PatchesOf) -> io::Result<Vec<FilePatch>> {
        let (answer, answered) = channel();
        let read = FakePatchRead {
            of: of.clone(),
            answer,
        };
        if self.patch_reads.send(read).is_err() {
            return Err(io::Error::other("the test reads no patch-ids"));
        }
        answered.recv().map_err(io::Error::other)?
    }
}

/// Where the fake git keeps `commit` in `mirror`: a file where git keeps a loose object.
fn fake_object(mirror: &Path, commit: &CommitSha) -> PathBuf {
    let (folder, file) = commit.as_str().split_at(2);
    mirror.join("objects").join(folder).join(file)
}

/// The commits of `args` that `mirror` holds, as `rev-list --no-walk --ignore-missing` lists them. git
/// can't look in a mirror that isn't a folder.
fn fake_rev_list(mirror: &Path, args: &[&OsStr]) -> io::Result<String> {
    if !mirror.is_dir() {
        let words = format!("fatal: cannot change to '{}'", mirror.display());
        return Err(io::Error::other(words));
    }
    let commits = args
        .iter()
        .filter_map(|arg| CommitSha::parse(arg.to_str()?));
    let held = commits.filter(|commit| fake_object(mirror, commit).exists());
    let mut text = String::new();
    for commit in held {
        #[expect(
            clippy::let_underscore_must_use,
            reason = "writing to a String cannot fail"
        )]
        let _ = writeln!(text, "{}", commit.as_str());
    }
    Ok(text)
}

/// The URL of each remote of a clone `fake_clone` made, as `config --get-regexp` lists them.
fn fake_remote_urls(folder: &Path) -> io::Result<String> {
    let config = fs::read_to_string(folder.join(".git").join("config"))?;
    let urls = config
        .lines()
        .filter_map(|line| line.trim().strip_prefix("url = "));
    let mut text = String::new();
    for url in urls {
        #[expect(
            clippy::let_underscore_must_use,
            reason = "writing to a String cannot fail"
        )]
        let _ = writeln!(text, "remote.origin.url {url}");
    }
    Ok(text)
}

impl Mirrors {
    /// Waits until the worker has handled each request sent before this, has read the patch-ids waiting,
    /// and has started what it would start now, so a test can then say that nothing else started. A git
    /// that waits for the one under way, or a fetch tried again after a wait, hasn't started yet.
    fn wait_idle(&self) {
        let (reply, idle) = channel();
        let sent = self.messages.send(Message::Idle(reply));
        match sent.map(|()| idle.recv_timeout(PLENTY)) {
            Ok(Ok(())) => {}
            Ok(Err(RecvTimeoutError::Timeout)) => {
                panic!("the mirror worker wasn't idle within {PLENTY:?}")
            }
            Err(_) | Ok(Err(RecvTimeoutError::Disconnected)) => {
                panic!("the mirror worker ended before it was idle")
            }
        }
    }
}

impl Place {
    /// The worker with the fake git, and each start of it. A head that is behind waits longer than a test.
    fn start_faked(&self) -> (Mirrors, Receiver<FakeStart>) {
        self.start_faked_with(PLENTY)
    }

    /// The worker with the fake git, fetching a head of python/cpython, and a helper of that fetch. Once
    /// stopped, the worker waits for the helper until the test drops it, or for `HELPERS_PATIENCE`.
    fn start_held_fetch(&self) -> (Mirrors, FakeStart, io::PipeWriter) {
        let cpython = named("python/cpython");
        self.mirrored(&cpython);
        let (mirrors, starts) = self.start_faked();
        mirrors.requests().fetch_heads(cpython, vec![head(1)]);
        let fetch = starts.recv_timeout(PLENTY).unwrap();
        let helper = fetch.helper();
        (mirrors, fetch, helper)
    }

    /// The worker with the fake git, whose heads that are behind wait `patience` to be fetched once more.
    fn start_faked_with(&self, patience: Duration) -> (Mirrors, Receiver<FakeStart>) {
        self.start_faked_announcing(patience, Announce::cloning_only(Box::new(|_| {})))
    }

    /// The worker with the fake git, each start of it, and each Repository's heads that arrived.
    fn start_faked_hearing(&self, patience: Duration) -> (Mirrors, Receiver<FakeStart>, Arrivals) {
        let (mirrors, starts, arrivals, _failures) = self.start_faked_hearing_all(patience);
        (mirrors, starts, arrivals)
    }

    /// The worker with the fake git, each start of it, and each Repository's heads it stopped fetching, with
    /// why. Heads that are behind wait `patience` to be fetched once more.
    fn start_faked_hearing_failures(
        &self,
        patience: Duration,
    ) -> (Mirrors, Receiver<FakeStart>, Failures) {
        let (mirrors, starts, _arrivals, failures) = self.start_faked_hearing_all(patience);
        (mirrors, starts, failures)
    }

    /// The worker with the fake git, each start of it, and each Repository's heads that arrived and that it
    /// stopped fetching. Heads that are behind wait `patience` to be fetched once more.
    fn start_faked_hearing_all(
        &self,
        patience: Duration,
    ) -> (Mirrors, Receiver<FakeStart>, Arrivals, Failures) {
        let (arriving, arrivals) = channel();
        let (failing, failures) = channel();
        let announce = Announce {
            fetched: Box::new(move |repository, numbers| {
                pass_on(&arriving, (repository.to_string(), numbers.to_vec()));
            }),
            failed: Box::new(move |repository, numbers, why| {
                pass_on(
                    &failing,
                    (repository.to_string(), numbers.to_vec(), why.clone()),
                );
            }),
            ..Announce::cloning_only(Box::new(|_| {}))
        };
        let (mirrors, starts) = self.start_faked_announcing(patience, announce);
        (mirrors, starts, arrivals, failures)
    }

    /// The worker with the fake git, which tells `announce` as it goes, and each start of it.
    fn start_faked_announcing(
        &self,
        patience: Duration,
        announce: Announce,
    ) -> (Mirrors, Receiver<FakeStart>) {
        let (_versions, answers) = channel();
        self.start_faked_from(self.clone_source().patient(patience), announce, answers)
    }

    /// The worker with the fake git, cloning from `remotes`, and each start of it. Each `git --version`
    /// takes the next of `versions`, where nothing is a git that isn't there, or git 2.43 once they run out.
    fn start_faked_from(
        &self,
        remotes: Remotes,
        announce: Announce,
        versions: Receiver<Option<String>>,
    ) -> (Mirrors, Receiver<FakeStart>) {
        let (mirrors, starts, reads) = self.faked(remotes, announce, versions);
        // Nobody hears the reads of patch-ids, so each fails.
        drop(reads);
        (mirrors, starts)
    }

    /// The worker with the fake git, each start of it, and each read of a commit's patch-ids, which waits
    /// for the test to answer it. A head that is behind waits longer than a test.
    fn start_faked_reading(&self) -> (Mirrors, Receiver<FakeStart>, Receiver<FakePatchRead>) {
        let (_versions, answers) = channel();
        let announce = Announce::cloning_only(Box::new(|_| {}));
        self.faked(self.clone_source().patient(PLENTY), announce, answers)
    }

    fn faked(
        &self,
        remotes: Remotes,
        announce: Announce,
        versions: Receiver<Option<String>>,
    ) -> (Mirrors, Receiver<FakeStart>, Receiver<FakePatchRead>) {
        let (starting, starts) = channel();
        let (landed, refs) = channel();
        let (patch_reads, reads) = channel();
        let mirrors = Mirrors::with_git(
            Box::new(FakeGit {
                starts: starting,
                landed,
                refs,
                versions,
                patch_reads,
            }),
            Ok(self.folders.clone()),
            remotes,
            announce,
        );
        (mirrors, starts, reads)
    }

    /// A mirror that is already there, as far as the worker can tell.
    fn mirrored(&self, repository: &RepositoryName) {
        fs::create_dir_all(self.folders.mirror(repository)).unwrap();
    }

    /// A mirror that is already there and holds `commit`, as far as the fake git can tell.
    fn mirrored_holding(&self, repository: &RepositoryName, commit: &CommitSha) {
        let object = fake_object(&self.folders.mirror(repository), commit);
        fs::create_dir_all(object.parent().unwrap()).unwrap();
        fs::write(object, "").unwrap();
    }
}

fn head(number: u32) -> PrHead {
    PrHead {
        number,
        commit: CommitSha::parse(&format!("{number:040x}")).unwrap(),
        target_branch: "main".to_owned(),
    }
}

/// PR `number`'s head, at the commit `head(9)` gives: what its ref held before GitHub moved it.
fn older(number: u32) -> PrHead {
    PrHead {
        commit: head(9).commit,
        ..head(number)
    }
}

/// PR `number`'s head after a push the store hasn't heard of yet.
fn newer(number: u32) -> PrHead {
    PrHead {
        commit: CommitSha::parse(&"a".repeat(40)).unwrap(),
        ..head(number)
    }
}

fn refspec(number: u32) -> String {
    format!("+refs/pull/{number}/head*:refs/tsugiki/pull/{number}/head*")
}

/// The user's Review of PR `number` covered `commit`.
fn reviewed(number: u32, commit: &CommitSha) -> ReviewedCommit {
    ReviewedCommit {
        number,
        commit: commit.clone(),
    }
}

/// Waits until `done` says so, or a minute has gone.
fn wait_until(done: impl FnMut() -> bool) {
    tsugiki_test_git::wait_until(PLENTY, done);
}

#[test]
fn the_heads_handed_over_together_go_in_one_fetch_into_the_mirror() {
    let place = Place::new("one-batch");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked();

    mirrors
        .requests()
        .fetch_heads(cpython.clone(), vec![head(2), head(1)]);
    let fetch = starts.recv_timeout(PLENTY).unwrap();

    assert_eq!(fetch.refspecs(), [refspec(1), refspec(2)]);
    let mirror = place.folders.mirror(&cpython);
    assert_eq!(
        fetch.args,
        [
            "-c",
            "maintenance.auto=false",
            "-c",
            "http.lowSpeedLimit=1",
            "-c",
            "http.lowSpeedTime=60",
            "-C",
            &mirror.to_string_lossy(),
            "fetch",
            "--stdin",
            "--no-tags",
            "--no-write-fetch-head",
            "--prune",
            "origin"
        ]
    );
    fetch.succeed();
    mirrors.stop_cleanly(PLENTY);
    assert!(starts.recv().is_err(), "one fetch, and nothing after it");
}

#[test]
fn heads_handed_over_during_a_fetch_go_in_the_next() {
    let place = Place::new("next-batch");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();

    requests.fetch_heads(cpython.clone(), vec![head(1)]);
    let first = starts.recv_timeout(PLENTY).unwrap();
    requests.fetch_heads(cpython.clone(), vec![head(1), head(2), head(3)]);
    first.succeed();
    let next = starts.recv_timeout(PLENTY).unwrap();

    assert_eq!(next.refspecs(), [refspec(2), refspec(3)]);
    next.succeed();
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn a_want_replaces_the_last_so_a_head_that_leaves_it_before_its_turn_isnt_fetched() {
    let place = Place::new("want-replaces");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();
    let backport = PrHead {
        target_branch: "3.14".to_owned(),
        ..head(2)
    };

    requests.fetch_heads(cpython.clone(), vec![head(1)]);
    let first = starts.recv_timeout(PLENTY).unwrap();
    requests.fetch_heads(cpython.clone(), vec![head(1), backport]);
    requests.fetch_heads(cpython, vec![head(1), head(3)]);
    first.succeed();
    let next = starts.recv_timeout(PLENTY).unwrap();

    assert_eq!(next.refspecs(), [refspec(3)]);
    assert_eq!(next.branches(), ["+refs/heads/main*:refs/heads/main*"]);
    next.succeed();
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn a_failed_fetch_puts_back_only_the_heads_still_wanted() {
    let place = Place::new("failed-want");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();

    requests.fetch_heads(cpython.clone(), vec![head(1), head(2)]);
    let first = starts.recv_timeout(PLENTY).unwrap();
    requests.fetch_heads(cpython, vec![head(2)]);
    first.fail();
    let next = starts.recv_timeout(PLENTY).unwrap();

    assert_eq!(next.refspecs(), [refspec(2)]);
    next.succeed();
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn a_fetched_head_isnt_fetched_again_and_a_failed_one_is() {
    let place = Place::new("fetched-once");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();

    requests.fetch_heads(cpython.clone(), vec![head(1)]);
    starts.recv_timeout(PLENTY).unwrap().succeed();
    requests.fetch_heads(cpython.clone(), vec![head(1), head(2)]);
    let second = starts.recv_timeout(PLENTY).unwrap();
    assert_eq!(second.refspecs(), [refspec(2)]);
    second.fail();
    requests.fetch_heads(cpython.clone(), vec![head(1), head(2)]);
    let third = starts.recv_timeout(PLENTY).unwrap();

    assert_eq!(third.refspecs(), [refspec(2)]);
    third.succeed();
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn a_failed_fetch_tries_again_when_github_is_back() {
    let place = Place::new("fetch-again");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();

    requests.fetch_heads(cpython.clone(), vec![head(1)]);
    starts.recv_timeout(PLENTY).unwrap().fail();
    requests.follow(&Account::Offline);
    requests.follow(&Account::Online {
        login: Login::new("octocat"),
    });
    let again = starts.recv_timeout(PLENTY).unwrap();

    assert_eq!(again.refspecs(), [refspec(1)]);
    assert_eq!(again.branches(), ["+refs/heads/main*:refs/heads/main*"]);
    again.succeed();
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn a_head_that_is_behind_waits_out_its_moment_though_handed_over_again() {
    let place = Place::new("older-head");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();

    requests.fetch_heads(cpython.clone(), vec![head(1)]);
    // GitHub hadn't moved `refs/pull/1/head` yet, so the fetch brought what it was before.
    let older = older(1);
    starts
        .recv_timeout(PLENTY)
        .unwrap()
        .succeed_with(vec![older]);
    requests.fetch_heads(cpython, vec![head(1), head(2)]);
    let next = starts.recv_timeout(PLENTY).unwrap();

    assert_eq!(next.refspecs(), [refspec(2)]);
    next.succeed();
    mirrors.stop_cleanly(PLENTY);
    assert!(starts.recv().is_err(), "head 1 waits longer than the test");
}

#[test]
fn a_head_that_is_behind_is_fetched_once_more_after_a_moment_then_waits_for_a_hand_over() {
    let place = Place::new("behind-retry");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked_with(Duration::from_millis(50));
    let requests = mirrors.requests();
    let older = older(1);

    requests.fetch_heads(cpython.clone(), vec![head(1)]);
    starts
        .recv_timeout(PLENTY)
        .unwrap()
        .succeed_with(vec![older.clone()]);
    let again = starts.recv_timeout(PLENTY).unwrap();
    assert_eq!(again.refspecs(), [refspec(1)]);
    again.succeed_with(vec![older]);
    requests.fetch_heads(cpython, vec![head(2)]);
    let next = starts.recv_timeout(PLENTY).unwrap();

    assert_eq!(
        next.refspecs(),
        [refspec(2)],
        "head 1 waits for a hand-over"
    );
    next.succeed();
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn a_head_handed_over_during_its_fetch_that_comes_back_behind_isnt_asked_for_at_once() {
    let place = Place::new("behind-during");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();

    requests.fetch_heads(cpython.clone(), vec![head(1)]);
    let fetch = starts.recv_timeout(PLENTY).unwrap();
    requests.fetch_heads(cpython, vec![head(1)]);
    fetch.succeed_with(vec![older(1)]);
    mirrors.stop_cleanly(PLENTY);

    assert!(starts.recv().is_err());
}

#[test]
fn a_head_github_doesnt_have_is_fetched_once_more_then_not_at_a_hand_over() {
    let place = Place::new("missing-head");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked_with(Duration::from_millis(50));
    let requests = mirrors.requests();

    requests.fetch_heads(cpython.clone(), vec![head(1), head(2)]);
    starts
        .recv_timeout(PLENTY)
        .unwrap()
        .succeed_with(vec![head(1)]);
    let again = starts.recv_timeout(PLENTY).unwrap();
    assert_eq!(again.refspecs(), [refspec(2)]);
    again.succeed_with(vec![head(1)]);
    requests.fetch_heads(cpython, vec![head(1), head(2)]);
    mirrors.stop_cleanly(PLENTY);

    assert!(starts.recv().is_err());
}

#[test]
fn heads_whose_refs_cant_be_read_back_at_their_retry_are_fetched_at_the_next_hand_over() {
    let place = Place::new("unread-refs");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked_with(Duration::from_millis(50));
    let requests = mirrors.requests();

    requests.fetch_heads(cpython.clone(), vec![head(1)]);
    starts.recv_timeout(PLENTY).unwrap().succeed_unread();
    starts.recv_timeout(PLENTY).unwrap().succeed_unread();
    requests.fetch_heads(cpython, vec![head(1)]);
    let again = starts.recv_timeout(PLENTY).unwrap();

    assert_eq!(again.refspecs(), [refspec(1)]);
    assert_eq!(again.branches(), ["+refs/heads/main*:refs/heads/main*"]);
    again.succeed();
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn a_fetch_brings_the_target_branches_of_its_heads_up_to_date_with_them() {
    let place = Place::new("target-branches");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked();
    let backport = PrHead {
        target_branch: "3.14".to_owned(),
        ..head(2)
    };

    mirrors
        .requests()
        .fetch_heads(cpython, vec![head(1), backport, head(3)]);
    let fetch = starts.recv_timeout(PLENTY).unwrap();

    assert_eq!(
        fetch.branches(),
        [
            "+refs/heads/3.14*:refs/heads/3.14*",
            "+refs/heads/main*:refs/heads/main*"
        ]
    );
    fetch.succeed();
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn an_opened_prs_head_goes_ahead_of_the_other_repositories_heads() {
    let place = Place::new("opened-first");
    let (cpython, hello) = (named("python/cpython"), named("octo-org/hello"));
    place.mirrored(&cpython);
    place.mirrored(&hello);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();
    let cpython_mirror = place.folders.mirror(&cpython);

    requests.fetch_heads(cpython.clone(), vec![head(1)]);
    let first = starts.recv_timeout(PLENTY).unwrap();
    requests.fetch_heads(hello, vec![head(5)]);
    requests.fetch_first(cpython, head(2));
    first.succeed();
    let opened = starts.recv_timeout(PLENTY).unwrap();

    assert!(
        opened
            .args
            .contains(&cpython_mirror.to_string_lossy().into_owned())
    );
    assert_eq!(opened.refspecs(), [refspec(2)]);
    assert_eq!(opened.branches(), ["+refs/heads/main*:refs/heads/main*"]);
    opened.succeed();
    let hellos = starts.recv_timeout(PLENTY).unwrap();
    assert_eq!(hellos.refspecs(), [refspec(5)]);
    hellos.succeed();
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn repositories_take_turns_with_their_heads() {
    let place = Place::new("heads-turns");
    let (cpython, hello) = (named("python/cpython"), named("octo-org/hello"));
    place.mirrored(&cpython);
    place.mirrored(&hello);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();
    let hello_mirror = place.folders.mirror(&hello);

    requests.fetch_heads(cpython.clone(), vec![head(1)]);
    let first = starts.recv_timeout(PLENTY).unwrap();
    requests.fetch_heads(hello, vec![head(5)]);
    requests.fetch_heads(cpython, vec![head(2)]);
    first.succeed();
    let next = starts.recv_timeout(PLENTY).unwrap();

    assert!(
        next.args
            .contains(&hello_mirror.to_string_lossy().into_owned())
    );
    assert_eq!(next.refspecs(), [refspec(5)]);
    next.succeed();
    let last = starts.recv_timeout(PLENTY).unwrap();
    assert_eq!(last.refspecs(), [refspec(2)]);
    last.succeed();
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn an_opened_prs_head_is_fetched_whatever_the_worker_noted_of_it() {
    let place = Place::new("opened-again");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();

    requests.fetch_heads(cpython.clone(), vec![head(1)]);
    starts.recv_timeout(PLENTY).unwrap().succeed_with(vec![]);
    requests.fetch_first(cpython, head(1));
    let opened = starts.recv_timeout(PLENTY).unwrap();

    assert_eq!(opened.refspecs(), [refspec(1)]);
    opened.succeed();
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn an_opened_pr_wakes_a_stalled_worker() {
    let place = Place::new("opened-wakes");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();

    requests.fetch_heads(cpython.clone(), vec![head(1)]);
    starts.recv_timeout(PLENTY).unwrap().fail();
    requests.fetch_first(cpython, head(2));
    let opened = starts.recv_timeout(PLENTY).unwrap();

    assert_eq!(opened.refspecs(), [refspec(2)]);
    opened.succeed();
    let wanted = starts.recv_timeout(PLENTY).unwrap();
    assert_eq!(wanted.refspecs(), [refspec(1)]);
    wanted.succeed();
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn a_hand_over_of_a_head_the_mirror_holds_leaves_no_fetch_of_its_target_branch_alone() {
    let place = Place::new("opened-settled");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();

    let retargeted = PrHead {
        target_branch: "3.14".to_owned(),
        ..head(5)
    };

    requests.fetch_heads(cpython.clone(), vec![head(5)]);
    starts.recv_timeout(PLENTY).unwrap().succeed();
    requests.fetch_heads(cpython, vec![retargeted]);
    mirrors.wait_idle();
    let started = starts.try_recv();
    mirrors.stop_cleanly(PLENTY);

    assert!(started.is_err(), "{:?}", started.map(|start| start.args));
}

#[test]
fn an_opened_prs_head_goes_in_a_fetch_of_its_own_ahead_of_the_heads_wanted() {
    let place = Place::new("opened-alone");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();
    let backport = PrHead {
        target_branch: "3.14".to_owned(),
        ..head(4)
    };

    requests.fetch_heads(cpython.clone(), vec![head(1)]);
    let first = starts.recv_timeout(PLENTY).unwrap();
    requests.fetch_heads(cpython.clone(), vec![head(1), head(2), head(3)]);
    requests.fetch_first(cpython.clone(), backport);
    // The rules no longer want it, but the user still does.
    requests.fetch_heads(cpython, vec![head(1), head(2), head(3)]);
    first.succeed();
    let opened = starts.recv_timeout(PLENTY).unwrap();

    assert_eq!(opened.refspecs(), [refspec(4)]);
    assert_eq!(opened.branches(), ["+refs/heads/3.14*:refs/heads/3.14*"]);
    opened.succeed();
    let wanted = starts.recv_timeout(PLENTY).unwrap();
    assert_eq!(wanted.refspecs(), [refspec(2), refspec(3)]);
    wanted.succeed();
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn an_opened_prs_head_whose_fetch_failed_stays_ahead_of_the_heads_wanted() {
    let place = Place::new("opened-failed");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();

    requests.fetch_first(cpython.clone(), head(4));
    let opened = starts.recv_timeout(PLENTY).unwrap();
    requests.fetch_heads(cpython, vec![head(2)]);
    opened.fail();
    let again = starts.recv_timeout(PLENTY).unwrap();

    assert_eq!(again.refspecs(), [refspec(4)]);
    again.succeed();
    let wanted = starts.recv_timeout(PLENTY).unwrap();
    assert_eq!(wanted.refspecs(), [refspec(2)]);
    wanted.succeed();
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn an_opened_prs_head_that_the_fetch_under_way_brings_needs_no_fetch_of_its_own() {
    let place = Place::new("opened-brought");
    let (cpython, hello) = (named("python/cpython"), named("octo-org/hello"));
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();

    requests.fetch_heads(cpython.clone(), vec![head(4)]);
    let wanted = starts.recv_timeout(PLENTY).unwrap();
    requests.fetch_first(cpython, head(4));
    wanted.succeed();
    // A Repository whose heads the worker knows nothing of has nothing awaited.
    requests.heads_saved(hello, vec![head(5)]);
    mirrors.stop_cleanly(PLENTY);

    assert!(starts.recv().is_err(), "the fetch under way brought head 4");
}

#[test]
fn a_saved_head_of_an_awaited_pr_that_the_mirror_fetched_since_launch_needs_no_fetch() {
    let place = Place::new("awaited-fetched");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();

    requests.fetch_heads(cpython.clone(), vec![head(7)]);
    starts.recv_timeout(PLENTY).unwrap().succeed();
    requests.await_head(cpython.clone(), 7);
    requests.heads_saved(cpython, vec![head(7)]);
    mirrors.stop_cleanly(PLENTY);

    assert!(starts.recv().is_err(), "the mirror holds head 7");
}

#[test]
fn an_opened_pr_out_of_reach_whose_head_came_back_behind_is_fetched_once_more_after_a_want() {
    let place = Place::new("opened-behind");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked_with(Duration::from_millis(200));
    let requests = mirrors.requests();

    requests.fetch_first(cpython.clone(), head(4));
    starts
        .recv_timeout(PLENTY)
        .unwrap()
        .succeed_with(vec![older(4)]);
    // The rules' want doesn't hold PR 4, which is out of Reach.
    requests.fetch_heads(cpython, vec![head(2)]);
    let wanted = starts.recv_timeout(PLENTY).unwrap();
    assert_eq!(wanted.refspecs(), [refspec(2)]);
    wanted.succeed();
    let again = starts.recv_timeout(PLENTY).unwrap();

    assert_eq!(again.refspecs(), [refspec(4)]);
    again.succeed();
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn a_pr_opened_before_its_head_is_known_gets_its_head_ahead_of_the_want_once_it_is_saved() {
    let place = Place::new("awaited-head");
    let (cpython, hello) = (named("python/cpython"), named("octo-org/hello"));
    place.mirrored(&cpython);
    place.mirrored(&hello);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();

    requests.fetch_heads(cpython.clone(), vec![head(1)]);
    let first = starts.recv_timeout(PLENTY).unwrap();
    requests.await_head(cpython.clone(), 7);
    requests.fetch_heads(hello, vec![head(5)]);
    requests.fetch_heads(cpython.clone(), vec![head(1), head(2), head(7)]);
    requests.heads_saved(cpython, vec![head(2), head(7)]);
    first.succeed();
    let opened = starts.recv_timeout(PLENTY).unwrap();

    assert_eq!(opened.refspecs(), [refspec(7)]);
    opened.succeed();
    let hellos = starts.recv_timeout(PLENTY).unwrap();
    assert_eq!(hellos.refspecs(), [refspec(5)]);
    hellos.succeed();
    let wanted = starts.recv_timeout(PLENTY).unwrap();
    assert_eq!(wanted.refspecs(), [refspec(2)]);
    wanted.succeed();
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn a_pr_whose_head_no_read_names_awaits_it_no_more() {
    let place = Place::new("awaited-no-head");
    let (cpython, hello) = (named("python/cpython"), named("octo-org/hello"));
    place.mirrored(&cpython);
    place.mirrored(&hello);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();

    requests.fetch_heads(cpython.clone(), vec![head(1)]);
    let first = starts.recv_timeout(PLENTY).unwrap();
    requests.await_head(cpython.clone(), 7);
    requests.no_head(cpython.clone(), 7);
    requests.fetch_heads(hello, vec![head(5)]);
    requests.fetch_heads(cpython.clone(), vec![head(1), head(7)]);
    requests.heads_saved(cpython, vec![head(7)]);
    first.succeed();
    let next = starts.recv_timeout(PLENTY).unwrap();

    assert_eq!(next.refspecs(), [refspec(5)], "PR 7's head takes its turn");
    next.succeed();
    let wanted = starts.recv_timeout(PLENTY).unwrap();
    assert_eq!(wanted.refspecs(), [refspec(7)]);
    wanted.succeed();
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn a_saved_head_of_a_pr_nobody_awaits_waits_for_the_want() {
    let place = Place::new("saved-unawaited");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();

    requests.opened(cpython.clone(), 7);
    requests.heads_saved(cpython, vec![head(7)]);
    mirrors.stop_cleanly(PLENTY);

    assert!(starts.recv().is_err(), "no fetch");
}

#[test]
fn the_app_hears_which_heads_arrived_and_not_those_behind_or_missing() {
    let place = Place::new("arrivals");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts, arrivals) = place.start_faked_hearing(PLENTY);
    let requests = mirrors.requests();

    requests.fetch_heads(cpython.clone(), vec![head(1), head(2), head(3)]);
    let fetch = starts.recv_timeout(PLENTY).unwrap();
    fetch.succeed_with(vec![head(1), older(2)]);
    requests.fetch_heads(cpython, vec![head(4)]);
    starts
        .recv_timeout(PLENTY)
        .unwrap()
        .succeed_with(vec![older(4)]);
    mirrors.stop_cleanly(PLENTY);

    let heard: Vec<_> = arrivals.iter().collect();
    assert_eq!(heard, [("python/cpython".to_owned(), vec![1])]);
}

#[test]
fn the_app_hears_which_heads_are_behind_or_not_on_github_once_they_were_fetched_once_more() {
    let place = Place::new("stuck-heads");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts, failures) = place.start_faked_hearing_failures(Duration::from_millis(50));

    mirrors
        .requests()
        .fetch_heads(cpython, vec![head(1), head(2), head(3)]);
    starts
        .recv_timeout(PLENTY)
        .unwrap()
        .succeed_with(vec![head(1), older(2)]);
    let again = starts.recv_timeout(PLENTY).unwrap();
    assert_eq!(again.refspecs(), [refspec(2), refspec(3)]);
    assert!(failures.try_recv().is_err(), "nothing before the retry");
    again.succeed_with(vec![head(1), older(2)]);
    mirrors.stop_cleanly(PLENTY);

    let heard: Vec<_> = failures.iter().collect();
    let cpython = "python/cpython".to_owned();
    assert_eq!(
        heard,
        [
            (cpython.clone(), vec![2], Unfetched::Behind),
            (cpython, vec![3], Unfetched::NotOnGitHub),
        ]
    );
}

#[test]
fn the_app_hears_why_refs_cant_be_read_back_once_their_heads_were_fetched_once_more() {
    let place = Place::new("unread-heard");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts, failures) = place.start_faked_hearing_failures(Duration::from_millis(50));

    mirrors.requests().fetch_heads(cpython, vec![head(1)]);
    starts.recv_timeout(PLENTY).unwrap().succeed_unread();
    let again = starts.recv_timeout(PLENTY).unwrap();
    assert!(failures.try_recv().is_err(), "nothing before the retry");
    again.succeed_unread();
    mirrors.stop_cleanly(PLENTY);

    let heard: Vec<_> = failures.iter().collect();
    let why = Unfetched::Git {
        words: "the test gave no refs".to_owned(),
    };
    assert_eq!(heard, [("python/cpython".to_owned(), vec![1], why)]);
}

#[test]
fn the_app_hears_which_heads_failed_and_why_once_they_wait_for_news() {
    let place = Place::new("failures");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts, failures) = place.start_faked_hearing_failures(PLENTY);
    let requests = mirrors.requests();
    let unreachable = "fatal: unable to access 'https://github.com/python/cpython.git/': \
                       Could not resolve host: github.com";

    requests.fetch_heads(cpython.clone(), vec![head(1), head(2)]);
    let first = starts.recv_timeout(PLENTY).unwrap();
    // Heads that come while the fetch runs are news, so the worker fetches again at once.
    requests.fetch_heads(cpython, vec![head(1), head(2)]);
    fail_saying(first, &format!("{unreachable}\n"));
    let again = starts.recv_timeout(PLENTY).unwrap();
    fail_saying(again, &format!("{unreachable}\n"));
    mirrors.stop_cleanly(PLENTY);

    let heard: Vec<_> = failures.iter().collect();
    let why = Unfetched::Git {
        words: unreachable.to_owned(),
    };
    assert_eq!(heard, [("python/cpython".to_owned(), vec![1, 2], why)]);
}

#[test]
fn heads_wait_for_their_mirror_to_be_cloned() {
    let place = Place::new("heads-wait");
    let cpython = named("python/cpython");
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();

    requests.clone_mirror(cpython.clone(), download());
    let clone = starts.recv_timeout(PLENTY).unwrap();
    requests.fetch_heads(cpython.clone(), vec![head(1)]);
    // What a real clone leaves, for the worker to move into place.
    fs::create_dir_all(clone.args.last().unwrap()).unwrap();
    clone.succeed();
    let fetch = starts.recv_timeout(PLENTY).unwrap();

    assert_eq!(fetch.refspecs(), [refspec(1)]);
    fetch.succeed();
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn heads_without_a_mirror_wait_and_start_nothing() {
    let place = Place::new("no-mirror");
    let (mirrors, starts) = place.start_faked();

    mirrors
        .requests()
        .fetch_heads(named("python/cpython"), vec![head(1)]);
    mirrors.stop_cleanly(PLENTY);

    assert!(starts.recv().is_err());
}

/// git's helpers hold its error output, so it closes once the last of them has ended (#208).
#[test]
fn quitting_stops_a_fetch_under_way_and_waits_for_its_error_output_to_close() {
    let place = Place::new("stop-fetch");
    let (mirrors, fetch, helper) = place.start_held_fetch();

    let (ending, ended) = channel();
    let stopping = std::thread::spawn(move || {
        mirrors.stop_cleanly(PLENTY);
        ending.send(()).unwrap();
    });
    let stopped = fetch.stopped.recv_timeout(PLENTY);
    let early = ended.recv_timeout(Duration::from_millis(300));
    drop(helper);
    let late = ended.recv_timeout(PLENTY);
    stopping.join().unwrap();

    assert_eq!(stopped, Ok(()));
    assert!(
        early.is_err(),
        "stopping waits while a helper holds git's error output"
    );
    assert_eq!(late, Ok(()));
}

#[test]
fn quitting_carries_on_while_the_worker_is_stuck() {
    let place = Place::new("stuck-worker");
    let (mirrors, _fetch, helper) = place.start_held_fetch();

    let (ending, ended) = channel();
    let stopping = std::thread::spawn(move || {
        mirrors.stop(Duration::from_millis(300));
        ending.send(()).unwrap();
        mirrors
    });
    // Well short of `HELPERS_PATIENCE`, after which the worker gives up on the helper and ends anyway.
    let carried_on = ended.recv_timeout(Duration::from_secs(3));
    drop(helper);
    stopping.join().unwrap().stop_cleanly(PLENTY);

    assert_eq!(carried_on, Ok(()), "quitting waits only as long as it said");
}

#[test]
fn a_test_hears_of_a_worker_that_panicked() {
    let place = Place::new("worker-panics");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let announce = Announce {
        failed: Box::new(|_, _, _| panic!("the fake announcement panicked")),
        ..Announce::cloning_only(Box::new(|_| {}))
    };
    let (mirrors, starts) = place.start_faked_announcing(PLENTY, announce);
    drop(starts);

    mirrors.requests().fetch_heads(cpython, vec![head(1)]);
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        mirrors.stop_cleanly(PLENTY);
    }))
    .unwrap_err();

    assert_eq!(
        panic.downcast_ref::<&str>(),
        Some(&"the fake announcement panicked")
    );
}

#[test]
fn a_test_hears_of_a_worker_that_outlasts_its_patience() {
    let place = Place::new("worker-outlasts");
    let (mirrors, _fetch, helper) = place.start_held_fetch();

    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        mirrors.stop_cleanly(Duration::from_millis(300));
    }))
    .unwrap_err();
    drop(helper);

    let message = panic.downcast_ref::<String>().unwrap();
    assert!(message.contains("didn't end"), "{message}");
}

#[test]
fn a_fetch_that_cant_start_waits_for_news_to_try_again() {
    let place = Place::new("cant-fetch");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts, failures) = place.start_faked_hearing_failures(PLENTY);
    drop(starts);
    let requests = mirrors.requests();

    // The second hand-over is the news a stalled worker waits for, and it tries once more.
    requests.fetch_heads(cpython.clone(), vec![head(1)]);
    requests.fetch_heads(cpython, vec![head(1)]);
    // A worker that tried again and again without news wouldn't hear the stop.
    mirrors.stop_cleanly(SOON);

    let failed: Vec<(String, Vec<u32>)> = failures
        .try_iter()
        .map(|(repository, numbers, _why)| (repository, numbers))
        .collect();
    let once = ("python/cpython".to_owned(), vec![1]);
    assert_eq!(failed, [once.clone(), once]);
}

#[test]
fn offline_holds_the_worker() {
    let place = Place::new("offline");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();

    requests.follow(&Account::Offline);
    requests.fetch_heads(cpython.clone(), vec![head(1)]);
    requests.clone_mirror(named("octo-org/hello"), download());
    mirrors.stop_cleanly(PLENTY);

    assert!(starts.recv().is_err());
}

#[test]
fn the_window_hears_when_the_worker_holds_back_git_and_when_it_goes_on() {
    let place = Place::new("held-told");
    let (telling, told) = channel();
    let announce = Announce {
        held: Box::new(move |held| telling.send(held).unwrap_or(())),
        ..Announce::cloning_only(Box::new(|_| {}))
    };
    let (mirrors, _starts) = place.start_faked_announcing(PLENTY, announce);
    let requests = mirrors.requests();

    requests.follow(&Account::Offline);
    requests.follow(&Account::Offline);
    requests.follow(&Account::Online {
        login: Login::new("octocat"),
    });
    requests.follow(&Account::Connecting);
    mirrors.stop_cleanly(PLENTY);

    assert_eq!(told.try_iter().collect::<Vec<_>>(), [true, false]);
}

#[test]
fn back_online_the_worker_fetches_the_heads_it_held_back() {
    let place = Place::new("back-online");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();

    requests.follow(&Account::Offline);
    requests.fetch_heads(cpython.clone(), vec![head(1)]);
    requests.follow(&Account::Online {
        login: Login::new("octocat"),
    });
    let fetch = starts.recv_timeout(PLENTY).unwrap();

    assert_eq!(fetch.refspecs(), [refspec(1)]);
    fetch.succeed();
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn asking_github_again_keeps_the_worker_held_until_it_answers() {
    let place = Place::new("reconnecting");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (telling, told) = channel();
    let announce = Announce {
        held: Box::new(move |held| telling.send(held).unwrap_or(())),
        ..Announce::cloning_only(Box::new(|_| {}))
    };
    let (mirrors, starts) = place.start_faked_announcing(PLENTY, announce);
    let requests = mirrors.requests();

    requests.follow(&Account::Offline);
    requests.fetch_heads(cpython.clone(), vec![head(1)]);
    requests.follow(&Account::Reconnecting);
    requests.follow(&Account::ReconnectingAs {
        last_login: Login::new("octocat"),
    });
    // Back to Offline, so a hold let go while asking again would show as a second hold.
    requests.follow(&Account::Offline);
    if let Ok(early) = starts.try_recv() {
        early.succeed();
        mirrors.stop_cleanly(PLENTY);
        panic!("a fetch started while Tsugiki asked again");
    }
    requests.follow(&Account::Online {
        login: Login::new("octocat"),
    });
    let fetch = starts.recv_timeout(PLENTY).unwrap();
    fetch.succeed();
    mirrors.stop_cleanly(PLENTY);

    assert_eq!(told.try_iter().collect::<Vec<_>>(), [true, false]);
}

#[test]
fn a_rate_limit_doesnt_hold_the_worker() {
    let place = Place::new("rate-limited");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();

    requests.follow(&Account::OfflineAs {
        last_login: Login::new("octocat"),
    });
    requests.fetch_heads(cpython.clone(), vec![head(1)]);
    // A status check that GitHub refused for its rate limit leaves who is signed in unconfirmed, and the
    // limit beside it as a problem, which the worker doesn't hear.
    requests.follow(&Account::UnconfirmedAs {
        last_login: Login::new("octocat"),
    });
    let fetch = starts.recv_timeout(PLENTY).unwrap();

    assert_eq!(fetch.refspecs(), [refspec(1)]);
    fetch.succeed();
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn a_fetch_brings_a_prs_head_into_the_mirror_and_a_head_github_lacks_fails_nothing_and_loses_its_ref()
 {
    let place = Place::new("real-heads");
    let hello = named("octo-org/hello");
    place.remote(&hello);
    let (mirrors, announced) = place.start();
    mirrors.requests().clone_mirror(hello.clone(), download());
    clone_ended(&announced);
    let commit = place.pull_request(&hello, 1);
    let mirror = place.folders.mirror(&hello);
    // What an earlier fetch left of a PR whose head GitHub has since dropped.
    run_git(&mirror, &["update-ref", "refs/tsugiki/pull/2/head", "HEAD"]);
    let dropped = mirror.join("refs/tsugiki/pull/2/head");

    let heads = vec![
        PrHead {
            commit: CommitSha::parse(&commit).unwrap(),
            ..head(1)
        },
        head(2),
    ];
    mirrors.requests().fetch_heads(hello.clone(), heads);
    let fetched = mirror.join("refs/tsugiki/pull/1/head");
    wait_until(|| fetched.exists() && !dropped.exists());
    mirrors.stop_cleanly(PLENTY);

    assert_eq!(
        git(&mirror, &["rev-parse", "refs/tsugiki/pull/1/head"]).trim(),
        commit
    );
    assert_eq!(
        git(
            &mirror,
            &["for-each-ref", "--format=%(refname)", "refs/tsugiki"]
        ),
        "refs/tsugiki/pull/1/head
"
    );
    let read = LiveGit.read(&[
        OsStr::new("-C"),
        mirror.as_os_str(),
        OsStr::new("for-each-ref"),
        OsStr::new("--format=%(objectname) %(refname)"),
        OsStr::new("refs/tsugiki/pull/"),
    ]);
    assert_eq!(
        pull_refs(&read.unwrap()),
        BTreeMap::from([(1, CommitSha::parse(&commit).unwrap())])
    );
}

#[test]
fn only_a_prs_head_ref_reads_as_where_its_head_landed() {
    let listing = format!(
        "{one} refs/tsugiki/pull/1/head
{one} refs/tsugiki/pull/2/head-x
not a commit          refs/tsugiki/pull/3/head
{one} refs/tsugiki/pull/four/head
",
        one = head(1).commit.as_str()
    );

    assert_eq!(pull_refs(&listing), BTreeMap::from([(1, head(1).commit)]));
}

mod asks;
mod borrowing;
mod lookup;
mod patches;
mod reviewed;
mod states;
#[test]
fn ensure_head_reports_a_mirror_that_is_missing_or_held_offline() {
    let missing = Place::new("ensure-missing");
    let cpython = named("python/cpython");
    let (mirrors, _announced) = missing.start();
    assert!(!mirrors.requests().ensure_head(cpython.clone(), head(1)));
    mirrors.stop_cleanly(PLENTY);

    let held = Place::new("ensure-held");
    held.mirrored(&cpython);
    let (mirrors, _announced) = held.start();
    let requests = mirrors.requests();
    requests.follow(&Account::Offline);
    assert!(!requests.ensure_head(cpython, head(1)));
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn ensure_head_refuses_when_the_worker_has_stopped() {
    let (requests, heard) = HeardRequests::new();
    drop(heard);

    assert!(!requests.ensure_head(named("python/cpython"), head(1)));
}

#[test]
fn ensure_head_fetches_a_missing_head_and_answers_whether_it_arrived() {
    let place = Place::new("ensure-fetch");
    let hello = named("octo-org/hello");
    place.remote(&hello);
    let (mirrors, announced) = place.start();
    let requests = mirrors.requests();
    requests.clone_mirror(hello.clone(), download());
    clone_ended(&announced);
    let commit = CommitSha::parse(&place.pull_request(&hello, 1)).unwrap();
    let wanted = PrHead { commit, ..head(1) };

    assert!(requests.ensure_head(hello.clone(), wanted));
    assert!(!requests.ensure_head(hello, head(1)));
    mirrors.stop_cleanly(PLENTY);
}

#[test]
fn a_hold_answers_waiting_ensures_with_missing() {
    let place = Place::new("ensure-hold-waiter");
    let cpython = named("python/cpython");
    place.mirrored(&cpython);
    let (mirrors, starts) = place.start_faked();
    let requests = mirrors.requests();
    let waiting = std::thread::spawn({
        let requests = requests.clone();
        let cpython = cpython.clone();
        move || requests.ensure_head(cpython, head(1))
    });
    let fetch = starts.recv_timeout(PLENTY).unwrap();
    requests.follow(&Account::Offline);

    assert!(!waiting.join().unwrap());
    fetch.succeed();
    mirrors.stop_cleanly(PLENTY);
}

mod upkeep;

mod problems {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    const GIB: u64 = 1 << 30;

    /// Announces each problem the worker finds, and nothing else.
    fn hearing_problems() -> (Announce, Receiver<Option<MirrorProblem>>) {
        let (telling, told) = channel();
        let announce = Announce {
            problem: Box::new(move |problem| pass_on(&telling, problem.cloned())),
            ..Announce::cloning_only(Box::new(|_| {}))
        };
        (announce, told)
    }

    /// Whether `start` runs `git clone`. A fetch runs `git fetch`.
    fn clones(start: &FakeStart) -> bool {
        start.args.first().is_some_and(|arg| arg == "clone")
    }

    #[test]
    fn githubs_remotes_measure_the_disk_their_folder_is_on() {
        let place = Place::new("live-room");

        let free = (Remotes::github().free_space)(&place.folders.data).unwrap();

        assert!(free > 0);
    }

    #[test]
    fn githubs_remotes_ask_no_size_before_the_session_hands_them_its_way() {
        let mut remotes = Remotes::github();

        let unasked = remotes.size_of.size_of(&named("octo-org/hello"));
        remotes.size_of.take(Box::new(|_| Ok(2048)));

        assert_eq!(unasked.unwrap_err().kind, ErrorKind::Offline);
        assert_eq!(remotes.size_of.size_of(&named("octo-org/hello")), Ok(2048));
    }

    #[test]
    fn remotes_with_sizes_of_their_own_keep_them_when_the_session_hands_its_way() {
        let mut remotes = Remotes::under("http://127.0.0.1/".to_owned());

        remotes.size_of.take(Box::new(|_| Ok(2048)));

        assert_eq!(remotes.size_of.size_of(&named("octo-org/hello")), Ok(0));
    }

    #[test]
    fn git_version_reads_the_major_and_minor_version() {
        assert_eq!(git_version("git version 2.43.0.windows.1\n"), Some((2, 43)));
        assert_eq!(
            git_version("git version 2.39.3 (Apple Git-146)"),
            Some((2, 39))
        );
        assert_eq!(git_version("git version 3"), None);
        assert_eq!(git_version("hub version 2.14.2"), None);
    }

    #[test]
    fn without_git_no_git_starts_until_a_check_finds_one() {
        let place = Place::new("no-git");
        let cpython = named("python/cpython");
        place.mirrored(&cpython);
        let (versions, answers) = channel();
        versions.send(None).unwrap();
        let (announce, told) = hearing_problems();
        let (mirrors, starts) = place.start_faked_from(place.clone_source(), announce, answers);

        mirrors
            .requests()
            .clone_mirror(named("octo-org/hello"), download());
        mirrors.requests().fetch_heads(cpython, vec![head(1)]);
        let missing = told.recv_timeout(PLENTY).unwrap();
        mirrors.wait_idle();
        let held = starts.try_recv().is_err();
        mirrors.requests().check_again();
        let found = told.recv_timeout(PLENTY).unwrap();
        let fetch = starts.recv_timeout(PLENTY).unwrap();
        mirrors.stop_cleanly(PLENTY);

        assert_eq!(missing, Some(MirrorProblem::NoGit));
        assert!(held);
        assert_eq!(found, None);
        assert!(!clones(&fetch), "{:?}", fetch.args);
    }

    #[test]
    fn a_git_older_than_2_30_is_named_by_what_it_says() {
        let place = Place::new("old-git");
        let (versions, answers) = channel();
        versions
            .send(Some("git version 2.29.2\n".to_owned()))
            .unwrap();
        let (announce, told) = hearing_problems();
        let (mirrors, starts) = place.start_faked_from(place.clone_source(), announce, answers);

        mirrors
            .requests()
            .clone_mirror(named("octo-org/hello"), download());
        let old = told.recv_timeout(PLENTY).unwrap();
        mirrors.wait_idle();
        let held = starts.try_recv().is_err();
        mirrors.stop_cleanly(PLENTY);

        let version = "git version 2.29.2".to_owned();
        assert_eq!(old, Some(MirrorProblem::OldGit { version }));
        assert!(held);
    }

    #[test]
    fn short_of_disk_a_clone_waits_for_a_check_and_a_fetch_goes_on() {
        let place = Place::new("disk-short");
        let [cpython, hello] = [named("python/cpython"), named("octo-org/hello")];
        place.mirrored(&cpython);
        let free = Arc::new(AtomicU64::new(GIB));
        let measured = Arc::clone(&free);
        let remotes = place.clone_source().on_disk(
            Box::new(|_| Ok(5 * GIB)),
            Box::new(move |_| Ok(measured.load(Ordering::SeqCst))),
        );
        let (announce, told) = hearing_problems();
        let (_versions, answers) = channel();
        let (mirrors, starts) = place.start_faked_from(remotes, announce, answers);

        mirrors.requests().clone_mirror(hello.clone(), download());
        let short = told.recv_timeout(PLENTY).unwrap();
        mirrors.requests().fetch_heads(cpython, vec![head(1)]);
        let fetch = starts.recv_timeout(PLENTY).unwrap();
        let fetched = !clones(&fetch);
        fetch.fail();
        free.store(10 * GIB, Ordering::SeqCst);
        mirrors.requests().check_again();
        let cleared = told.recv_timeout(PLENTY).unwrap();
        let clone = starts.recv_timeout(PLENTY).unwrap();
        mirrors.stop_cleanly(PLENTY);

        let folder = place.folders.data.display().to_string();
        let needed = MirrorProblem::DiskShort {
            repository: hello,
            folder,
            needed_mb: 6 * 1024,
            free_mb: 1024,
        };
        assert_eq!(short, Some(needed));
        assert!(fetched);
        assert_eq!(cleared, None);
        assert!(clones(&clone), "{:?}", clone.args);
    }

    #[test]
    fn a_check_that_finds_the_disk_still_short_tells_the_window_nothing_new() {
        let place = Place::new("disk-still-short");
        let [cpython, hello] = [named("python/cpython"), named("octo-org/hello")];
        place.mirrored(&cpython);
        let remotes = place
            .clone_source()
            .on_disk(Box::new(|_| Ok(5 * GIB)), Box::new(|_| Ok(GIB)));
        let (announce, told) = hearing_problems();
        let (_versions, answers) = channel();
        let (mirrors, starts) = place.start_faked_from(remotes, announce, answers);

        mirrors.requests().clone_mirror(hello, download());
        let short = told.recv_timeout(PLENTY).unwrap();
        mirrors.requests().check_again();
        // The worker looks again before it reads the next request, so the fetch starts after the check.
        mirrors.requests().fetch_heads(cpython, vec![head(1)]);
        let fetch = starts.recv_timeout(PLENTY).unwrap();
        let heard = told.try_recv();
        let fetched = !clones(&fetch);
        fetch.fail();
        mirrors.stop_cleanly(PLENTY);

        assert!(short.is_some());
        assert!(fetched);
        assert!(heard.is_err(), "{heard:?}");
    }

    #[test]
    fn a_clone_asks_its_size_the_way_the_session_handed_the_worker() {
        let place = Place::new("size-handed");
        let remotes = Remotes {
            size_of: Sizes::FromSession(None),
            ..place.clone_source()
        };
        let (_versions, answers) = channel();
        let (mirrors, starts) =
            place.start_faked_from(remotes, Announce::cloning_only(Box::new(|_| {})), answers);
        let (asking, asked) = channel();

        mirrors.requests().size_through(Box::new(move |repository| {
            asking.send(repository.clone()).unwrap();
            Ok(0)
        }));
        mirrors
            .requests()
            .clone_mirror(named("octo-org/hello"), download());
        starts.recv_timeout(PLENTY).unwrap().fail();
        mirrors.stop_cleanly(PLENTY);

        assert_eq!(
            asked.try_iter().collect::<Vec<_>>(),
            [named("octo-org/hello")]
        );
    }

    #[test]
    fn a_clone_the_rate_limit_holds_back_waits_for_the_reset_and_not_its_doubled_retry() {
        let place = Place::new("size-points-out");
        let reset = OffsetDateTime::now_utc() + time::Duration::seconds(2);
        let resets_at = u32::try_from(reset.unix_timestamp()).unwrap();
        let mut asked = 0;
        let size_of = Box::new(move |_: &RepositoryName| {
            asked += 1;
            if asked > 1 {
                return Ok(0);
            }
            let limited = ErrorKind::RateLimited {
                resets_at: Some(resets_at),
            };
            Err(Error::new(limited, "GitHub's points are out"))
        });
        let remotes = (place.clone_source())
            .on_disk(size_of, Box::new(|_| Ok(u64::MAX)))
            .retrying(PLENTY * 10);
        let (_versions, answers) = channel();
        let (mirrors, starts) =
            place.start_faked_from(remotes, Announce::cloning_only(Box::new(|_| {})), answers);
        let asked_at = Instant::now();

        mirrors
            .requests()
            .clone_mirror(named("octo-org/hello"), download());
        let clone = starts.recv_timeout(PLENTY).unwrap();
        let waited = asked_at.elapsed();
        clone.fail();
        mirrors.stop_cleanly(PLENTY);

        // The reset's second, a whole one at most after it was asked, comes a second or two later.
        assert!(waited >= Duration::from_millis(500), "{waited:?}");
    }

    #[test]
    fn a_clone_cut_off_by_quitting_is_deleted_before_the_disk_is_measured() {
        let place = Place::new("partial-measured");
        let hello = named("octo-org/hello");
        let partial = place.folders.repository(&hello).join(PARTIAL);
        fs::create_dir_all(&partial).unwrap();
        fs::write(partial.join("half-a-pack"), "what a quit left").unwrap();
        let left = Arc::new(AtomicBool::new(true));
        let seen = Arc::clone(&left);
        let looked = partial.clone();
        let remotes = place.clone_source().on_disk(
            Box::new(|_| Ok(0)),
            Box::new(move |_| {
                seen.store(looked.exists(), Ordering::SeqCst);
                Ok(u64::MAX)
            }),
        );
        let (_versions, answers) = channel();
        let (mirrors, starts) =
            place.start_faked_from(remotes, Announce::cloning_only(Box::new(|_| {})), answers);

        mirrors.requests().clone_mirror(hello, download());
        let clone = starts.recv_timeout(PLENTY).unwrap();
        clone.fail();
        mirrors.stop_cleanly(PLENTY);

        assert!(!left.load(Ordering::SeqCst));
    }

    /// Leaves a file in `repository`'s clone under way, as git does as it clones.
    fn clone_a_file(place: &Place, repository: &RepositoryName) {
        let partial = place.folders.repository(repository).join(PARTIAL);
        fs::create_dir_all(&partial).unwrap();
        fs::write(partial.join("packed-refs"), "what git cloned").unwrap();
    }

    #[test]
    fn a_finished_clone_that_cant_be_moved_is_moved_on_its_retry_and_not_cloned_again() {
        let place = Place::new("move-retry");
        let hello = named("octo-org/hello");
        let mirror = place.folders.mirror(&hello);
        let remotes = place.clone_source().retrying(PLENTY * 10);
        let (_versions, answers) = channel();
        let (announcing, announced) = channel();
        let (mirrors, starts) = place.start_faked_from(remotes, cloning_only(announcing), answers);

        mirrors.requests().clone_mirror(hello.clone(), download());
        let clone = starts.recv_timeout(PLENTY).unwrap();
        clone_a_file(&place, &hello);
        // A folder with a file in the mirror's place, which a move can't replace.
        fs::create_dir_all(&mirror).unwrap();
        fs::write(mirror.join("in-the-way"), "").unwrap();
        clone.succeed();
        clone_ended(&announced);
        fs::remove_dir_all(&mirror).unwrap();
        mirrors.requests().clone_mirror_next(hello, download());
        mirrors.stop_cleanly(PLENTY);

        assert!(starts.try_recv().is_err(), "a second clone started");
        let moved = fs::read_to_string(mirror.join("packed-refs")).unwrap();
        assert_eq!(moved, "what git cloned");
        assert!(!mirror.join(CLONED).exists());
    }

    #[test]
    fn a_clone_that_left_no_folder_to_mark_is_cloned_again() {
        let place = Place::new("no-folder-to-mark");
        let remotes = place.clone_source().retrying(Duration::from_millis(10));
        let (_versions, answers) = channel();
        let (mirrors, starts) =
            place.start_faked_from(remotes, Announce::cloning_only(Box::new(|_| {})), answers);

        mirrors
            .requests()
            .clone_mirror(named("octo-org/hello"), download());
        // git says it succeeded but cloned nothing, so there is no folder to move or mark.
        starts.recv_timeout(PLENTY).unwrap().succeed();
        let again = starts.recv_timeout(PLENTY).unwrap();
        mirrors.stop_cleanly(PLENTY);

        assert!(clones(&again), "{:?}", again.args);
    }

    #[test]
    fn a_mark_that_cant_be_deleted_stays_in_the_moved_mirror() {
        let place = Place::new("mark-stays");
        let hello = named("octo-org/hello");
        clone_a_file(&place, &hello);
        // A folder where the mark goes, which deleting a file can't remove.
        let partial = place.folders.repository(&hello).join(PARTIAL);
        fs::create_dir_all(partial.join(CLONED)).unwrap();
        let (mirrors, starts) = place.start_faked();

        mirrors.requests().clone_mirror(hello.clone(), download());
        mirrors.stop_cleanly(PLENTY);

        assert!(starts.try_recv().is_err(), "a clone started");
        let mirror = place.folders.mirror(&hello);
        assert!(mirror.join("packed-refs").exists());
        assert!(mirror.join(CLONED).exists());
    }

    #[test]
    fn a_clone_git_finished_as_quitting_came_is_kept_for_the_next_launch() {
        let place = Place::new("quit-as-cloned");
        let hello = named("octo-org/hello");
        let (mirrors, starts) = place.start_faked();
        mirrors.requests().clone_mirror(hello.clone(), download());
        let clone = starts.recv_timeout(PLENTY).unwrap();
        clone_a_file(&place, &hello);
        // git has ended, and the stop reaches the worker before git's error output closes.
        clone.outcome.send(true).unwrap();
        mirrors.stop_cleanly(PLENTY);

        let (mirrors, starts) = place.start_faked();
        mirrors.requests().clone_mirror(hello.clone(), download());
        mirrors.stop_cleanly(PLENTY);

        assert!(starts.try_recv().is_err(), "a second clone started");
        let mirror = place.folders.mirror(&hello);
        let moved = fs::read_to_string(mirror.join("packed-refs")).unwrap();
        assert_eq!(moved, "what git cloned");
    }

    #[test]
    fn a_clone_waiting_after_a_failure_starts_when_its_repository_opens_and_waits_in_one_place() {
        let place = Place::new("clone-one-place");
        let [cpython, hello] = [named("python/cpython"), named("octo-org/hello")];
        place.mirrored(&cpython);
        let remotes = place.clone_source().retrying(PLENTY * 10);
        let (_versions, answers) = channel();
        let (mirrors, starts) =
            place.start_faked_from(remotes, Announce::cloning_only(Box::new(|_| {})), answers);
        let requests = mirrors.requests();

        requests.clone_mirror(hello.clone(), download());
        let first = starts.recv_timeout(PLENTY).unwrap();
        let first_cloned = clones(&first);
        first.fail();
        requests.clone_mirror(hello.clone(), download());
        requests.clone_mirror_next(hello, download());
        let opened = starts.recv_timeout(PLENTY).unwrap();
        let opened_cloned = clones(&opened);
        opened.fail();
        requests.check_again();
        let checked = starts.recv_timeout(PLENTY).unwrap();
        let checked_cloned = clones(&checked);
        checked.fail();
        // A second place in line would start its clone before the worker reads this.
        requests.fetch_heads(cpython, vec![head(1)]);
        let next = starts.recv_timeout(PLENTY).unwrap();
        let next_cloned = clones(&next);
        let next_args = format!("{:?}", next.args);
        next.fail();
        mirrors.stop_cleanly(PLENTY);

        assert!(first_cloned && opened_cloned && checked_cloned);
        assert!(!next_cloned, "{next_args}");
    }

    #[test]
    fn a_clone_that_keeps_failing_waits_twice_as_long_each_time_up_to_an_hour() {
        let minute = Duration::from_secs(60);

        assert_eq!(clone_wait(minute, 1), minute);
        assert_eq!(clone_wait(minute, 2), minute * 2);
        assert_eq!(clone_wait(minute, 3), minute * 4);
        assert_eq!(clone_wait(minute, 7), minute * 64);
        assert_eq!(clone_wait(minute, u32::MAX), minute * 64);
    }

    #[test]
    fn a_clone_that_fails_is_tried_again_after_a_while() {
        let place = Place::new("clone-retry");
        let remotes = place.clone_source().retrying(Duration::from_millis(10));
        let (_versions, answers) = channel();
        let (mirrors, starts) =
            place.start_faked_from(remotes, Announce::cloning_only(Box::new(|_| {})), answers);

        mirrors
            .requests()
            .clone_mirror(named("octo-org/hello"), download());
        let first = starts.recv_timeout(PLENTY).unwrap();
        let cloned = clones(&first);
        first.fail();
        let again = starts.recv_timeout(PLENTY).unwrap();
        mirrors.stop_cleanly(PLENTY);

        assert!(cloned && clones(&again));
    }

    #[test]
    fn a_size_github_cant_give_tries_the_clone_again_later() {
        let place = Place::new("size-retry");
        let mut asked = 0;
        let remotes = place
            .clone_source()
            .retrying(Duration::from_millis(10))
            .on_disk(
                Box::new(move |_| {
                    asked += 1;
                    if asked == 1 {
                        Err(Error::new(ErrorKind::Offline, "offline"))
                    } else {
                        Ok(0)
                    }
                }),
                Box::new(|_| Ok(u64::MAX)),
            );
        let (_versions, answers) = channel();
        let (mirrors, starts) =
            place.start_faked_from(remotes, Announce::cloning_only(Box::new(|_| {})), answers);

        mirrors
            .requests()
            .clone_mirror(named("octo-org/hello"), download());
        let clone = starts.recv_timeout(PLENTY).unwrap();
        mirrors.stop_cleanly(PLENTY);

        assert!(clones(&clone), "{:?}", clone.args);
    }

    #[test]
    fn a_disk_that_cant_be_measured_tries_the_clone_again_later() {
        let place = Place::new("free-retry");
        let asked = AtomicU64::new(0);
        let remotes = place
            .clone_source()
            .retrying(Duration::from_millis(10))
            .on_disk(
                Box::new(|_| Ok(0)),
                Box::new(move |_| {
                    if asked.fetch_add(1, Ordering::SeqCst) == 0 {
                        Err(io::Error::other("the disk went away"))
                    } else {
                        Ok(u64::MAX)
                    }
                }),
            );
        let (_versions, answers) = channel();
        let (mirrors, starts) =
            place.start_faked_from(remotes, Announce::cloning_only(Box::new(|_| {})), answers);

        mirrors
            .requests()
            .clone_mirror(named("octo-org/hello"), download());
        let clone = starts.recv_timeout(PLENTY).unwrap();
        mirrors.stop_cleanly(PLENTY);

        assert!(clones(&clone), "{:?}", clone.args);
    }

    #[test]
    fn an_app_that_hears_only_of_clones_still_starts_none_without_git() {
        let place = Place::new("no-git-quiet");
        let (versions, answers) = channel();
        versions.send(None).unwrap();
        let (mirrors, starts) = place.start_faked_from(
            place.clone_source(),
            Announce::cloning_only(Box::new(|_| {})),
            answers,
        );

        mirrors
            .requests()
            .clone_mirror(named("octo-org/hello"), download());
        mirrors.wait_idle();
        let held = starts.try_recv().is_err();
        mirrors.stop_cleanly(PLENTY);

        assert!(held);
    }
}
