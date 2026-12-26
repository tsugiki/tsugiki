//! A mirror with a PR, built with the real git (ADR 0009), whose diff the tests read.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tsugiki_test_git::{Snapshot, git, run_git};

use super::{Diff, MirrorDiff, Start, read};
use crate::facts::CommitSha;
use crate::testing::{TempPath, sha, temp_path};

fn numbered(lines: std::ops::RangeInclusive<u32>) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    for n in lines {
        writeln!(text, "line {n}").unwrap();
    }
    text
}

/// Python that sets `x1` to 1, and so on.
pub(crate) fn assigned(lines: std::ops::RangeInclusive<u32>) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    for n in lines {
        writeln!(text, "x{n} = {n}").unwrap();
    }
    text
}

/// A mirror with a branch `main`, and a PR branch `pr` started from main's first commit. main has moved on
/// since, in a file the PR doesn't touch.
pub(crate) struct Mirrored {
    pub(crate) mirror: PathBuf,
    pub(crate) head: CommitSha,
    pub(super) root: TempPath,
}

/// A NEWS entry main has before the PR starts, which a PR can delete.
pub(super) const OLD_NEWS: &str = "Misc/NEWS.d/next/Library/2026-01-01-00-00-00.gh-issue-2.Old.rst";

/// The mirror [`Mirrored::new`] copies, and its PR's head. Several gits build it, once in a test run.
static BUILT: OnceLock<(Snapshot, CommitSha)> = OnceLock::new();

impl Mirrored {
    /// A copy of the mirror, which the test can change: the copy shares nothing with another test's.
    pub(crate) fn new(name: &str) -> Self {
        let (snapshot, head) = BUILT.get_or_init(|| {
            let built = Self::with("built", |_| {});
            // A copy would point `origin` at the working copy, which goes once the mirror is read.
            run_git(&built.mirror, &["remote", "remove", "origin"]);
            (Snapshot::of(&built.mirror), built.head)
        });
        let root = crate::testing::temp_path(&format!("diff-{name}"));
        let mirror = root.join("mirror.git");
        snapshot.write(&mirror);
        Self {
            mirror,
            head: head.clone(),
            root,
        }
    }

    /// A mirror built for this test alone, with what `more` adds to the PR's commit in the folder it gets.
    pub(super) fn with(name: &str, more: impl FnOnce(&Path)) -> Self {
        let root = crate::testing::temp_path(&format!("diff-{name}"));
        let work = root.join("work");
        for folder in ["Lib", "Modules", "Doc", "Tools"] {
            fs::create_dir_all(work.join(folder)).unwrap();
        }
        run_git(&work, &["init", "-q", "-b", "main"]);
        // The PR sets run.sh's mode in the index only, which macOS's git would then see as a change on disk.
        run_git(&work, &["config", "core.fileMode", "false"]);
        fs::write(work.join("Lib/ast.py"), assigned(1..=10)).unwrap();
        fs::write(work.join("Modules/old.c"), "int x;\n").unwrap();
        fs::write(work.join("Doc/notes.txt"), numbered(1..=20)).unwrap();
        fs::write(work.join("logo.png"), b"\x89PNG\0\x01").unwrap();
        fs::write(work.join("Tools/run.sh"), "echo hi\n").unwrap();
        fs::create_dir_all(work.join("Misc/NEWS.d/next/Library")).unwrap();
        fs::write(work.join(OLD_NEWS), "Old news.\n").unwrap();
        run_git(&work, &["add", "."]);
        run_git(&work, &["commit", "-qm", "One"]);

        run_git(&work, &["switch", "-qc", "pr"]);
        let ast = assigned(1..=10).replace("x5 = 5\n", "x5 = 'five'\n") + "x11 = 11";
        fs::write(work.join("Lib/ast.py"), ast).unwrap();
        run_git(&work, &["rm", "-q", "Modules/old.c"]);
        run_git(&work, &["mv", "Doc/notes.txt", "Doc/news.txt"]);
        let news = numbered(1..=20).replace("line 20\n", "line twenty\n");
        fs::write(work.join("Doc/news.txt"), news).unwrap();
        fs::write(work.join("logo.png"), b"\x89PNG\0\x02").unwrap();
        fs::write(work.join("Lib/spaced name ü.py"), "pass\n").unwrap();
        more(&work);
        run_git(&work, &["add", "."]);
        run_git(&work, &["update-index", "--chmod=+x", "Tools/run.sh"]);
        run_git(&work, &["commit", "-qm", "The PR"]);

        run_git(&work, &["switch", "-q", "main"]);
        fs::write(work.join("README.rst"), "Moved on\n").unwrap();
        // Only main's newest commit marks files generated, so a diff reads them from there.
        let attributes = "[attr]generated linguist-generated=true\nLib/ast.py generated\n\
                          *.png linguist-generated\nDoc/** -linguist-generated\n";
        fs::write(work.join(".gitattributes"), attributes).unwrap();
        run_git(&work, &["add", "README.rst", ".gitattributes"]);
        run_git(&work, &["commit", "-qm", "Two"]);

        let mirror = root.join("mirror.git");
        run_git(
            &root,
            &[
                "clone",
                "-q",
                "--bare",
                &work.to_string_lossy(),
                &mirror.to_string_lossy(),
            ],
        );
        let head = sha(&git(&mirror, &["rev-parse", "refs/heads/pr"]));
        Self { mirror, head, root }
    }

    /// Its diff, read from where it was made.
    pub(crate) fn diff(&self) -> Diff {
        self.read().diff
    }

    /// Its diff and the merge base it starts from.
    pub(crate) fn read(&self) -> MirrorDiff {
        read(&self.mirror, "main", &Start::TargetBranch, &self.head).unwrap()
    }
}

fn chain_commit(work: &Path, message: &str) -> CommitSha {
    run_git(work, &["add", "-A"]);
    CommitSha::parse(&tsugiki_test_git::commit(work, message)).unwrap()
}

/// Replaces the files in `work` with `files`, leaving `.git` alone.
fn chain_put(work: &Path, files: &[(&str, &str)]) {
    for entry in fs::read_dir(work).unwrap() {
        let path = entry.unwrap().path();
        if path.file_name().is_some_and(|name| name == ".git") {
            continue;
        }
        if path.is_dir() {
            fs::remove_dir_all(path).unwrap();
        } else {
            fs::remove_file(path).unwrap();
        }
    }
    for (relative, text) in files {
        let path = work.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}

/// A bare mirror with `base` on main, and `old` and `new` PR commits on a branch.
pub(crate) struct Chain {
    pub(crate) mirror: PathBuf,
    pub(crate) old: CommitSha,
    pub(crate) new: CommitSha,
    _root: TempPath,
}

struct ChainStates<'a> {
    base: &'a [(&'a str, &'a str)],
    old: &'a [(&'a str, &'a str)],
    new: &'a [(&'a str, &'a str)],
}

enum MainBranch {
    Base,
    Unfamiliar,
}

impl Chain {
    pub(crate) fn build(
        name: &str,
        base: &[(&str, &str)],
        old: &[(&str, &str)],
        new: &[(&str, &str)],
    ) -> Self {
        Self::assemble(name, ChainStates { base, old, new }, MainBranch::Base)
    }

    /// A chain whose main branch is an unrelated commit instead of `base`.
    pub(crate) fn unfamiliar(
        name: &str,
        base: &[(&str, &str)],
        old: &[(&str, &str)],
        new: &[(&str, &str)],
    ) -> Self {
        Self::assemble(name, ChainStates { base, old, new }, MainBranch::Unfamiliar)
    }

    fn assemble(
        name: &str,
        ChainStates { base, old, new }: ChainStates<'_>,
        main: MainBranch,
    ) -> Self {
        let root = temp_path(&format!("chain-{name}"));
        let work = root.join("work");
        fs::create_dir_all(&work).unwrap();
        run_git(&work, &["init", "-q", "-b", "main"]);
        run_git(&work, &["config", "core.fileMode", "false"]);
        chain_put(&work, base);
        let _base = chain_commit(&work, "Base");
        run_git(&work, &["switch", "-qc", "pr"]);
        chain_put(&work, old);
        let old = chain_commit(&work, "Old");
        chain_put(&work, new);
        let new = chain_commit(&work, "New");
        if matches!(main, MainBranch::Unfamiliar) {
            run_git(&work, &["switch", "--orphan", "unrelated"]);
            chain_put(&work, &[("unrelated.txt", "elsewhere\n")]);
            let orphan = chain_commit(&work, "Unrelated");
            run_git(&work, &["branch", "-f", "main", orphan.as_str()]);
        }
        let mirror = root.join("mirror.git");
        let work_text = work.to_string_lossy().into_owned();
        let mirror_text = mirror.to_string_lossy().into_owned();
        run_git(&root, &["clone", "-q", "--bare", &work_text, &mirror_text]);
        run_git(&mirror, &["remote", "remove", "origin"]);
        Self {
            mirror,
            old,
            new,
            _root: root,
        }
    }

    pub(crate) fn old_diff(&self) -> MirrorDiff {
        read(&self.mirror, "main", &Start::TargetBranch, &self.old).unwrap()
    }

    /// Moves the mirror to `dest`, for a test whose Folders name another path.
    pub(crate) fn relocate_mirror(&mut self, dest: &Path) {
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::rename(&self.mirror, dest).unwrap();
        self.mirror = dest.to_path_buf();
    }
}
