//! The servers the tests start, a fake server for what a real one does only at moments a test can't pick,
//! and a fake server program for the tests of what the owner does as it starts and stops one. The
//! Repository with a PR that they work in is [`crate::testing::Fixture`].

use std::collections::HashSet;
use std::fs;
use std::io::{BufRead, ErrorKind, PipeWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use serde_json::{Value, json};
use tsugiki_lsp::testing::{
    FAKE_SERVER_SCRIPT, fake_server_script, nth_answer, pipes, read_message, reply_to,
    write_message,
};
use tsugiki_lsp::{Event, Starting, Uri};
/// The ty, rust-analyzer and clangd that `just cargo-test` and `just rust-coverage` name.
pub(crate) use tsugiki_test_git::{clangd, rust_analyzer, ty};

use super::{Definitions, Sources};
use crate::mirror::LookupAt;
use crate::repository::RepositoryName;

impl Definitions {
    /// A handle whose [`Definitions::opened`] sends each PR it publishes to the returned receiver, with
    /// the files its servers read, for a test of the core's publication path (#785).
    pub(crate) fn recording(
        sources: Sources,
    ) -> (Self, Receiver<(RepositoryName, LookupAt, Vec<String>)>) {
        let (sender, receiver) = mpsc::channel();
        let mut definitions = Self::start(sources);
        definitions.recorded = Some(sender);
        (definitions, receiver)
    }
}

/// Puts the fake server program `tsugiki-lsp` builds at `program`, in place of any file there, beside a
/// script that has it print `version` for `--version` and answer lookups with `answers`, the first lookup
/// with the first and the rest as [`FakeClangd::start`] says. Unlike [`FakeClangd`] it runs as a process
/// that the owner starts from its path, so a test of the owner's own starts and stops can run it, and it
/// holds its working folder as a real server does. It answers a lookup in a document it wasn't sent, and
/// reports no problems in each document opened on it, which keeps events coming as a real server's do.
pub(crate) fn fake_program(program: &Path, version: &str, answers: Vec<Value>) {
    let folder = program.parent().unwrap();
    fs::create_dir_all(folder).unwrap();
    // A file there that can't go fails here, not as a copy that fails after.
    if let Err(error) = fs::remove_file(program) {
        assert_eq!(error.kind(), ErrorKind::NotFound, "{error}");
    }
    // A copy, not a link: the program is small, and the build may be on another drive.
    let built = tsugiki_test_git::fake_server();
    #[expect(
        unused_results,
        reason = "the copy fails unless it copies the whole program, so its size says nothing more"
    )]
    fs::copy(&built, program).unwrap();
    // A copy over a program the tests start keeps the built one's permissions on Windows, where there is no
    // exec bit outside `.exe`: off Windows the copy must be made executable again, or the OS refuses it.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = fs::metadata(&built).unwrap().permissions().mode();
        fs::set_permissions(program, fs::Permissions::from_mode(mode)).unwrap();
    }
    let script = fake_server_script(version, answers).to_string();
    fs::write(folder.join(FAKE_SERVER_SCRIPT), script).unwrap();
}

/// A fake clangd, which threads of the test play over in-memory pipes: it answers each lookup with the
/// locations it was given, and reports its index's progress when the test says. The real clangd indexes a
/// small Repository before a test could ask it anything. As clangd does, it refuses a lookup in a document
/// it wasn't sent.
pub(crate) struct FakeClangd {
    /// The messages the fake writes to the client, in order, and `None` to end its output as a crash does.
    says: Sender<Option<Value>>,
    /// The lookups the client has asked it.
    asked: Arc<AtomicUsize>,
    /// Each document the client has opened or closed on it, in order.
    documents: Arc<Mutex<Vec<Notified>>>,
    /// Its error output, until it ends.
    errors: Arc<Mutex<Option<PipeWriter>>>,
    /// The exit code its process ends with.
    code: Arc<AtomicI32>,
}

/// A document the client opened or closed on a [`FakeClangd`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Notified {
    Opened(Uri),
    Closed(Uri),
}

/// What a [`FakeClangd`] does with `initialize`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Initialize {
    Answer,
    /// Fails it with an error.
    Refuse,
    /// Answers it, then ends with exit code 0 once the client says it is initialized.
    AnswerThenLeave,
}

impl FakeClangd {
    /// A fake clangd that answers the client's first `textDocument/definition` with the first of `answers`,
    /// the next with the next, and the rest with the last, and the client that talks to it, which has yet
    /// to initialize it. An answer with an `error` field fails its request with that error, and one with a
    /// `silent` field never comes.
    pub(crate) fn start(answers: Vec<Value>) -> (Self, (Starting, Receiver<Event>)) {
        Self::starting(answers, Initialize::Answer)
    }

    /// [`FakeClangd::start`], with a fake that does what `initialize` says with the client's `initialize`.
    pub(crate) fn starting(
        answers: Vec<Value>,
        initialize: Initialize,
    ) -> (Self, (Starting, Receiver<Event>)) {
        let (starting, events, ends) = pipes(None);
        let errors = Arc::new(Mutex::new(Some(ends.errors)));
        let code = Arc::new(AtomicI32::new(0));
        let (says, said) = mpsc::channel();
        // The process ends with the code it holds once the fake stops writing, as a crash does, or reading.
        let (ended, crashed) = (
            Ended(ends.exit.clone(), Arc::clone(&code)),
            Ended(ends.exit, Arc::clone(&code)),
        );
        let mut writes = ends.writes;
        #[expect(
            unused_results,
            reason = "it ends once the fake and its reading thread have let go of `says`"
        )]
        thread::spawn(move || {
            write_messages(&mut writes, &said);
            crashed.end();
        });
        let (replies, asked) = (says.clone(), Arc::new(AtomicUsize::new(0)));
        let (counts, closes) = (Arc::clone(&asked), Arc::clone(&errors));
        let documents = Arc::new(Mutex::new(Vec::new()));
        let logs = Arc::clone(&documents);
        let mut reads = ends.reads;
        #[expect(
            unused_results,
            reason = "it ends when the client closes its input, as a server's process would"
        )]
        thread::spawn(move || {
            serve(&mut reads, &replies, (&answers, &counts, &logs), initialize);
            // Its error output ends with it.
            ended.end();
            drop(closes.lock().unwrap().take());
        });
        let client = (starting, events);
        let fake = Self {
            says,
            asked,
            documents,
            errors,
            code,
        };
        (fake, client)
    }

    /// Reports clangd's background index's progress as `value`, the value of a `$/progress`.
    pub(crate) fn progress(&self, value: Value) {
        let params = json!({"token": "backgroundIndexProgress", "value": value});
        let progress = json!({"jsonrpc": "2.0", "method": "$/progress", "params": params});
        self.says.send(Some(progress)).unwrap();
    }

    /// Reports an error with `message` on line `line`, from 0, of the open file at `file`, as clangd reports
    /// a header it can't find.
    pub(crate) fn diagnose(&self, file: &Path, (line, message): (u32, &str)) {
        let start = json!({"line": line, "character": 9});
        let end = json!({"line": line, "character": 19});
        let diagnostic = json!({
            "range": {"start": start, "end": end},
            "severity": 1,
            "code": "pp_file_not_found",
            "source": "clang",
            "message": message,
        });
        let uri = Uri::from_path(file).unwrap();
        let params = json!({"uri": uri, "version": 1, "diagnostics": [diagnostic]});
        let method = "textDocument/publishDiagnostics";
        let diagnostics = json!({"jsonrpc": "2.0", "method": method, "params": params});
        self.says.send(Some(diagnostics)).unwrap();
    }

    /// Writes `stderr` to the fake's error output and ends it, then ends its output and its process with
    /// exit code `code`, as a crash does.
    pub(crate) fn crash(&self, code: i32, stderr: &str) {
        if let Some(mut errors) = self.errors.lock().unwrap().take() {
            errors.write_all(stderr.as_bytes()).unwrap();
        }
        self.code.store(code, Ordering::SeqCst);
        self.says.send(None).unwrap();
    }

    /// The lookups the client has asked the fake.
    pub(crate) fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }

    /// Each document the client has opened or closed on the fake, in order.
    pub(crate) fn documents(&self) -> Vec<Notified> {
        self.documents.lock().unwrap().clone()
    }
}

/// Ends the process a [`FakeClangd`] stands in for, with the exit code it holds then.
struct Ended(Sender<Option<i32>>, Arc<AtomicI32>);

impl Ended {
    fn end(&self) {
        #[expect(
            clippy::let_underscore_must_use,
            reason = "a client that has stopped waiting for the end doesn't need its exit code"
        )]
        let _ = self.0.send(Some(self.1.load(Ordering::SeqCst)));
    }
}

/// Answers each request the client writes to `input` until it sends `exit` or closes the input: each
/// `textDocument/definition` with the next of `answers`, or the last, counting them in `asked`, and the rest
/// with an empty result. A lookup in a document the client hasn't opened fails, as clangd's does, and
/// `documents` logs each the client opens or closes. It does what `initialize` says with `initialize`.
fn serve(
    input: &mut impl BufRead,
    replies: &Sender<Option<Value>>,
    (answers, asked, documents): (&[Value], &AtomicUsize, &Mutex<Vec<Notified>>),
    initialize: Initialize,
) {
    let mut open = HashSet::new();
    // The fake ends as a server does whose input breaks off.
    while let Ok(Some(message)) = read_message(input) {
        let (Some(method), id) = (message["method"].as_str(), message.get("id")) else {
            continue;
        };
        let document = message["params"]["textDocument"]["uri"].clone();
        let document = serde_json::from_value::<Uri>(document).ok();
        let result = match method {
            // A real server's output ends with its process. The test still holds a sender of the fake's, so
            // the client would wait out `EXIT_PATIENCE` for the end, then kill the fake.
            "exit" => {
                say(replies, None);
                return;
            }
            "initialized" if initialize == Initialize::AnswerThenLeave => {
                say(replies, None);
                return;
            }
            "initialize" if initialize == Initialize::Refuse => {
                json!({"error": {"code": -32603, "message": "the workspace can't be read"}})
            }
            "initialize" => json!({"capabilities": {}}),
            "textDocument/didOpen" => {
                let document = document.unwrap();
                open.extend([document.clone()]);
                documents.lock().unwrap().push(Notified::Opened(document));
                Value::Null
            }
            "textDocument/didClose" => {
                let document = document.unwrap();
                #[expect(
                    unused_results,
                    reason = "`documents` logs each close, and the tests read it there"
                )]
                open.remove(&document);
                documents.lock().unwrap().push(Notified::Closed(document));
                Value::Null
            }
            "textDocument/definition" if !document.is_some_and(|uri| open.contains(&uri)) => {
                let message = "trying to get AST for non-added document";
                json!({"error": {"code": -32602, "message": message}})
            }
            "textDocument/definition" => nth_answer(answers, asked.fetch_add(1, Ordering::SeqCst)),
            _ => Value::Null,
        };
        // A notification gets no answer.
        if let Some(reply) = id.and_then(|id| reply_to(id, result)) {
            say(replies, Some(reply));
        }
    }
}

/// Hands `said` to the fake's writer: a message, or `None` to end its output.
fn say(replies: &Sender<Option<Value>>, said: Option<Value>) {
    #[expect(
        clippy::let_underscore_must_use,
        reason = "the writer ends only once the client stops reading, and then nothing hears the fake"
    )]
    let _ = replies.send(said);
}

/// Writes each message `said` gives to `output`, framed, until the client stops reading.
fn write_messages(output: &mut impl Write, said: &Receiver<Option<Value>>) {
    // A `None` ends the output.
    while let Ok(Some(message)) = said.recv() {
        if write_message(output, &message).is_err() {
            return;
        }
    }
}
