# Local commands for Tsugiki, with the same names as gcmon's where they mean the same. `just` lists them.
# Each one calls an npm script, and CI calls those scripts itself, so a check is the same in both places.
#
# Install it with `cargo install just --locked --version 1.59.0`. It stays out of package.json because
# `npm ci` also runs in the release's build job, and that job gets no more dependencies than it needs.
#
# `sh` is not on PATH in PowerShell on Windows, and `bash` there may be WSL, so recipes run through Windows
# PowerShell. Keep every recipe a single command with no shell-specific syntax, so it works under both shells.
set windows-shell := ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "RemoteSigned", "-Command"]

# Someone is working on this computer while the checks run, so they leave cores free. Nextest starts a
# process per test, and `tsugiki-core`'s tests take 62 seconds on four threads where two take 103 (#1099).
export CARGO_BUILD_JOBS := env("CARGO_BUILD_JOBS", "4")
export NEXTEST_TEST_THREADS := env("NEXTEST_TEST_THREADS", "4")

# Show the available recipes
default:
    @just --list

# Install the npm dependencies
install:
    npm ci

# After GitHub merges a PR, switch to main, pull, and delete the PR's local branch, by default the current
# one. On main it only pulls, and it keeps a branch a worktree holds, saying which: `just worktree-remove`
# deletes the branch with the worktree.
merged branch="":
    node scripts/merged.ts {{quote(branch)}}

# It names the branch `<ticket>-<slug>`, from the ticket's title unless you name the slug, runs npm ci and
# copies target/tools. It refuses while CARGO_TARGET_DIR is set. `--main` asks for main, for a hotfix.
# Make .temp/wt-<ticket> on a new branch off the milestone branch when it exists, else main, ready to build
# the ticket
worktree ticket slug="" *args:
    node scripts/worktree.ts add {{quote(ticket)}} {{quote(slug)}} {{args}}

# Delete .temp/wt-<ticket> with its builds, and its branch once the PR merged
worktree-remove ticket:
    node scripts/worktree.ts remove {{quote(ticket)}}

# `just ship body.md` takes the PR's body from a file
# `--check` runs `just check` in place of `just quick`, `--main` targets main for a hotfix, and `--release`
# ships a release/ branch: ask first. A ticket branch targets the milestone branch when it exists.
# Run the gates for where the PR goes, then push the branch and open its PR
ship *args:
    node scripts/ship.ts {{args}}{{native_exit}}

# Start a release's PR on a clean, current main: make the branch, set the version, rename CHANGELOG's WIP
prepare-release version:
    node scripts/prepare-release.ts {{quote(version)}}

# Tag main with Cargo.toml's version once the release PR merged, and push the tag: ask first
release:
    node scripts/tag-release.ts

# List the open tickets of the earliest open milestone, each under its blockers, ready for an agent first;
# `just next 0.3.13` lists that milestone's instead, by title or number
next milestone="":
    node scripts/next.ts {{ if milestone == "" { "" } else { quote(milestone) } }}

# Make <blocker> block <ticket> in GitHub's issue dependencies, unless it does already: `just block 1340 1339`
block ticket blocker:
    node scripts/block.ts {{quote(ticket)}} {{quote(blocker)}}

# Draw the open tickets below each ticket named as a tree of blockers (all with none named), or --up above
tree *tickets:
    node scripts/print-tree.ts {{tickets}}

# Read a milestone's `## Waves` table back: `just waves` prints every wave of the release being built, and
# `just waves 2` that wave. Kept for the milestones that had waves; new milestones don't plan any (#1339).
waves *args:
    node scripts/print-waves.ts {{args}}

# Replace a milestone's description with the contents of a file.
milestone-description $milestone $description_file:
    node scripts/milestone-description.ts

# Run the app with hot reload
dev:
    npm run dev

# PowerShell's -Command maps a native failure to 1 unless the command exits explicitly.
native_exit := if os() == "windows" { "; exit $LASTEXITCODE" } else { "" }

# Build what a release ships for this computer: `tsg.exe` on Windows, the dmg on macOS
build:
    @node scripts/build.ts{{native_exit}}

# Build for Windows and zip the portable copy
portable-zip:
    @node scripts/build.ts portable-zip{{native_exit}}

# Format everything
fmt:
    npm run fmt

rust_test_gates := "clippy rust-coverage"
rust_gates := rust_test_gates + " deny machete"

# Run every test CI runs, once each, one at a time. The coverage gate runs the Rust tests and checks the
# bindings, so `cargo-test` and `stale-bindings` stay out. It runs no doctests: nextest runs none, and the
# workspace has none. `smoke` isn't one: it opens a window and presses real keys.
# Like CI, it skips the Rust gates on a branch that changes only `ui/` and docs, and the Playwright specs on
# one that changes only scripts and docs
check:
    @node scripts/gate-run.ts check lint doc-width dupes filesize svelte-check vitest {{rust_gates}} release-check e2e{{native_exit}}

# The per-ticket gates a ticket runs before it enters the milestone branch (#1339): it compiles, the touched
# crates' tests and touched Vitest files pass — that part is the builder's own run, with `just test-crate`
# and `just vitest-file` — and then `just quick`, `just lint`, `just typecheck`, `just stale-bindings` and
# `just dupes`. The heavy gates — `just rust-coverage`, the full Vitest run and the full Playwright suite —
# run at the milestone's midpoint and before it merges to `main`, in `just check` and in CI's heavy runs.
# Run the gates a ticket runs before it enters the milestone branch
ticket-gates:
    @node scripts/gate-run.ts ticket-gates quick lint typecheck stale-bindings{{native_exit}}

# The fastest gates go first. The Vitest and Rust tests run in full: their coverage gates count every file,
# so a change can fail them in a file it never touched.
# Like `check`, it skips Clippy and `rust-coverage` on a branch that changes only `ui/` and docs. It leaves
# out the rest of `check`: ESLint, token-deps, deny, machete, release-check, e2e and pre-commit's hooks
# besides typos: zizmor, actionlint and the workflow and Dependabot schema checks. Those read only
# `.github/`: a PR that changes its workflows ships with `just ship --check`, and CI checks the rest.
# Run the gates a first push most often fails on, one at a time, and stop at the first that fails
preflight:
    @node scripts/gate-run.ts preflight svelte-check vitest {{rust_test_gates}}{{native_exit}}

# `just ship` runs it before each push. Each of these failed CI on its own often enough to be worth seconds.
# typos runs through pre-commit, which CONTRIBUTING.md says how to install. Its first run downloads the hook.
# Run the gates that take seconds: Rust and Prettier formatting, line width, copied code, file size and
# spelling
quick: rustfmt prettier doc-width dupes filesize typos

# Check the formatting, lint with ESLint, and run the pre-commit hooks on the workflows and the spelling
lint:
    npm run lint{{native_exit}}

# Check the Rust formatting
rustfmt:
    npm run rustfmt{{native_exit}}

# Check the formatting of the UI, the scripts and the workflows with Prettier
prettier:
    npm run prettier{{native_exit}}

# Fail on a line of Markdown, a comment or a docstring past 110 columns
doc-width:
    npm run doc-width{{native_exit}}

# Fail when two files hold the same block of code, unless scripts/copies.ts lets the repeat stay
dupes:
    npm run dupes{{native_exit}}

# Fail when a production file runs past 2,000 lines or a test file past 3,000, unless scripts/file-size.ts
# exempts it, and warn past 1,000 lines
filesize:
    npm run filesize{{native_exit}}

# It goes through pre-commit, as CI's `pre-commit` job does, so both run the typos that
# `.pre-commit-config.yaml` pins, with `_typos.toml`.
# Check the spelling with typos
typos:
    npm run typos{{native_exit}}

# List the prose this branch adds that's worth rereading, or that of the files you name. It never fails.
prose-check *files:
    node scripts/prose-check.ts {{files}}

# Type check with svelte-check, and lint Rust with Clippy
typecheck:
    @node scripts/typecheck.ts typecheck

# Type check the UI with svelte-check
svelte-check:
    @node scripts/typecheck.ts svelte-check{{native_exit}}

# Lint Rust with Clippy
clippy:
    @node scripts/typecheck.ts clippy{{native_exit}}

# Run Clippy, `rust-coverage`, `deny` and `machete`, unless the branch changes only `ui/` and docs
rust-gates:
    node scripts/gates.ts {{rust_gates}}

# Run the Vitest and Rust tests, and check the generated bindings
test: vitest cargo-test stale-bindings

# Run the Vitest tests with their coverage gate
vitest:
    @node scripts/coverage-run.ts vitest{{native_exit}}

# Run the Vitest files named, without the coverage gate, their paths relative to ui/
vitest-file +files:
    npm run test -w ui -- --maxWorkers=2 {{files}}

# Run the Rust tests, after fetching the ty and clangd they start and building their fake server
cargo-test:
    npm run cargo-test

# Run one crate's tests the same way, and pass anything after the crate to nextest, as a filter or a flag
test-crate crate *args:
    @node scripts/test-crate.ts {{quote(crate)}} {{args}}

# Fetch the ty and clangd that the Rust tests start into target/tools, unless they are there, build their
# fake server, and print the paths for TSUGIKI_TY, TSUGIKI_RUST_ANALYZER, TSUGIKI_CLANGD and
# TSUGIKI_FAKE_SERVER
test-servers:
    npm run test-servers

# Check that the generated bindings match the Rust code
stale-bindings:
    npm run stale-bindings

# Post one comment to the dedicated test PR and record GitHub's scrubbed response
record-conversation-comment:
    npm run record -- conversation-comment

# Resolve and unresolve one thread on the dedicated test PR, recording both scrubbed responses
record-thread-resolution:
    npm run record -- thread-resolution

# Mark and unmark a file Viewed on the dedicated test PR, recording both scrubbed responses
record-file-viewed:
    npm run record -- file-viewed

# Record new review threads on a line, a range and a file, and replies with and without a Pending review
record-review-threads:
    npm run record -- review-threads

# Record a Submit of the fixture PR's Pending review as Approve, Comment and Request changes
record-submit-review:
    npm run record -- submit-review

# Record a direct Submit, a new Review in one write, on an open gcmon PR by another author
record-direct-submit:
    npm run record -- direct-submit

# Record a Discard of the fixture PR's Pending review
record-discard-review:
    npm run record -- discard-review

# Record an edit of a draft in the fixture PR's Pending review
record-edit-draft:
    npm run record -- edit-draft

# Record an edit of a posted Conversation comment on the fixture PR
record-edit-posted:
    npm run record -- edit-posted

# Record an edit of a submitted review comment on the fixture PR
record-edit-submitted:
    npm run record -- edit-submitted

# Record an edit of the fixture PR's title and description, putting them back after
record-edit-item:
    npm run record -- edit-item

# Comment now on the fixture PR, with no Pending review open
record-comment-now:
    npm run record -- comment-now

# Write one draft thread on the dedicated test PR, read it back in the Pending review and delete it
check-write:
    npm run check-write

# Regenerate the bindings
bindings:
    npm run bindings

# Draw docs/schema.md afresh from the migrations, after a PR adds one
schema $TSUGIKI_UPDATE_SCHEMA="1":
    cargo nextest run -p tsugiki-core --lib store::schema

# Write the snapshot of each sample in crates/core/src/highlight/samples afresh, for you to read in git's diff
highlight-samples $INSTA_UPDATE="always" $INSTA_FORCE_PASS="1":
    npm run highlight-samples

alias coverage := rust-coverage

# Run the Rust tests with their coverage gate, and check the generated bindings
rust-coverage:
    @node scripts/coverage-run.ts rust-coverage{{native_exit}}

# Check the Rust dependencies with cargo-deny
deny:
    npm run deny{{native_exit}}

# Look for unused Rust dependencies
machete:
    npm run machete{{native_exit}}

# Print a tag's release notes, or those of the version in Cargo.toml, and fail if they're missing
release-check tag="":
    node scripts/release-check.ts {{tag}}{{native_exit}}

# Run the Playwright tests, all of them or the specs named, whose paths are relative to ui/
e2e *args:
    @npm run e2e:local -- {{args}}{{native_exit}}

# Open a real window and press real keys, which takes the foreground. `just smoke --at 3520,80` places it.
smoke *args:
    npm run smoke -- {{args}}

# Run the benchmarks
bench:
    npm run bench
