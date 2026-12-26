//! Highlighting a C file about as long as CPython's `Objects/typeobject.c` (ADR 0001, ADR 0017). A chunk
//! should take about a millisecond, and a parse well under the 100 ms a jump into a file has. The same goes
//! for a file the Definition peek shows whole (#455).

use std::path::Path;

use tsugiki_core::diff::{Highlighter, HitFile, HitLines};
use tsugiki_core::facts::CommitSha;
use tsugiki_core::highlight::{Language, Parsed};

/// C, as Tsugiki highlights a `.c` file.
#[expect(clippy::expect_used, reason = "Tsugiki highlights C")]
fn c() -> Language {
    Language::of("typeobject.c").expect("Tsugiki highlights C")
}

fn main() {
    divan::main();
}

/// Functions in the file, of 20 lines each: 13,000 lines, as `typeobject.c` has.
const FUNCTIONS: u32 = 650;

/// The rows the webview asks for at a time, as `CHUNK` in `pr-files.svelte.ts`.
const CHUNK: u32 = 512;

/// Parsing the whole file, which a jump into a file Tsugiki hasn't parsed waits for.
#[divan::bench]
fn parse(bencher: divan::Bencher<'_, '_>) {
    let source = c_file();
    bencher.bench(|| Parsed::parse(c(), source.clone()));
}

/// The spans of a chunk from the middle of the file, once it's parsed.
#[expect(
    clippy::expect_used,
    reason = "a benchmark that timed a file that didn't parse would measure nothing the user waits for"
)]
#[divan::bench]
fn chunk(bencher: divan::Bencher<'_, '_>) {
    let parsed = Parsed::parse(c(), c_file()).expect("the C parses");
    let start = FUNCTIONS * 10;
    let spans = parsed.spans(start..start + CHUNK);
    assert!(spans.iter().filter(|line| !line.is_empty()).count() > 300);
    bencher.bench(|| parsed.spans(start..start + CHUNK));
}

/// The lines the Definition peek and the file view ask for at a time, as `CODE_CHUNK` in
/// `hit-code.svelte.ts`.
const CODE_CHUNK: u32 = 200;

/// The spans of a chunk of the same file, as the Definition peek or the file view shows it whole once the
/// highlighter keeps its tree (#455): each scroll of the peek asks this. `Objects/unicodeobject.c` has
/// 15,500 lines.
#[expect(
    clippy::expect_used,
    reason = "a benchmark that timed a file that wasn't highlighted would measure nothing the user waits for"
)]
#[divan::bench]
fn whole_file_chunk(bencher: divan::Bencher<'_, '_>) {
    let highlighter = Highlighter::start();
    let commit = CommitSha::parse(&"a".repeat(40)).expect("40 hex digits are a commit");
    let file = HitFile::Repository {
        path: "Objects/unicodeobject.c".to_owned(),
        commit,
    };
    let start = FUNCTIONS * 10;
    let wanted = HitLines {
        file,
        lines: start..start + CODE_CHUNK,
    };
    let nowhere = Path::new("");
    let first = highlighter.whole_spans(nowhere, &wanted, || Ok(c_file()));
    let painted = first
        .expect("the C parses")
        .iter()
        .filter(|line| !line.is_empty())
        .count();
    assert!(painted > 100);
    bencher.bench(|| highlighter.whole_spans(nowhere, &wanted, || Ok(String::new())));
}

/// Macros in the header below: four times as many as `Modules/clinic/posixmodule.c.h`, CPython's file with
/// the most.
const DEFINES: u32 = 3_000;

/// Parsing a header of macros, each of whose bodies Tsugiki parses as C of its own (#179).
#[divan::bench]
fn parse_defines(bencher: divan::Bencher<'_, '_>) {
    let source = defines();
    bencher.bench(|| Parsed::parse(c(), source.clone()));
}

/// The spans of a chunk of that header, once it's parsed: each of its lines is a layer of its own.
#[expect(
    clippy::expect_used,
    reason = "a benchmark that timed a file that didn't parse would measure nothing the user waits for"
)]
#[divan::bench]
fn chunk_defines(bencher: divan::Bencher<'_, '_>) {
    let parsed = Parsed::parse(c(), defines()).expect("the C parses");
    let start = DEFINES / 2;
    bencher.bench(|| parsed.spans(start..start + CHUNK));
}

/// A header of `DEFINES` macros, one to a line.
fn defines() -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    for define in 0..DEFINES {
        #[expect(
            clippy::let_underscore_must_use,
            reason = "writing to a String cannot fail"
        )]
        let _ = writeln!(
            text,
            "#define SLOT_{define} (((Py_ssize_t){define} << 2) | FLAG)"
        );
    }
    text
}

/// C in CPython's style: a comment, a function with a declaration, a call with a string, a branch and a
/// macro, 20 lines each.
fn c_file() -> String {
    let mut lines = vec!["#include \"Python.h\"".to_owned(), String::new()];
    for function in 0..FUNCTIONS {
        lines.extend([
            format!("/* Checks the object's slot {function}, and says why it can't. */"),
            "static int".to_owned(),
            format!("check_slot_{function}(PyTypeObject *type, PyObject *value)"),
            "{".to_owned(),
            "    Py_ssize_t size = PyTuple_GET_SIZE(value);".to_owned(),
            format!("    if (size > {function} && type->tp_flags & Py_TPFLAGS_HEAPTYPE) {{"),
            "        PyErr_Format(PyExc_TypeError,".to_owned(),
            "                     \"%s.__slots__ has %zd items\",".to_owned(),
            "                     type->tp_name, size);".to_owned(),
            "        return -1;".to_owned(),
            "    }".to_owned(),
            "    for (Py_ssize_t i = 0; i < size; i++) {".to_owned(),
            "        PyObject *item = PyTuple_GET_ITEM(value, i);".to_owned(),
            "        if (!PyUnicode_Check(item)) {".to_owned(),
            "            return 0;".to_owned(),
            "        }".to_owned(),
            "    }".to_owned(),
            "    return 1;".to_owned(),
            "}".to_owned(),
            String::new(),
        ]);
    }
    lines.join("\n")
}
