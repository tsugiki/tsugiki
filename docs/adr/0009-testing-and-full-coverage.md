# Testing: replayed GitHub, built git repos, and full coverage

Tests are built in layers. Fast ones run on every PR on Windows, macOS and Linux. The slow, live ones run
before a release. Coverage is held at 100%, and CI fails below it.

- **GitHub.** The GitHub client talks through a small transport trait, and tests swap in a replayer that
  answers each GraphQL query from recorded JSON. A `record` mode of the same client captures real responses
  from public repositories (python/cpython, read-only) and scrubs them. Rare cases (a force-push after a
  review, a refused write, a 502 in the middle of a sync, the rate limit) are fixtures edited by hand or made
  with small builders. The tests run the real parsing and paging code.
- **git.** Tests build tiny repositories in a temp directory with the real `git` CLI, each set up for one
  case: a rebase that leaves the diff the same, a whitespace-only change, a merge from main, a force-push, a
  Generated file. A separate opt-in suite runs against a real CPython mirror (bootstrap, polling many PR
  heads, maintenance) before releases only. Language servers go the same way: a test of what a server finds
  starts the real ty, rust-analyzer or clangd. A test of our own logic, where the program is only a
  backdrop, may run a fake in its place, such as the mirror worker's fake git or a fake language server. It
  may do so only while a test of the real program checks the behaviour the fake imitates, because a fake
  keeps passing after the real program changes.
- **Domain rules and view models.** Each rule has small scenario tests written in the glossary's words ("a
  Review request on a Draft PR needs attention"). View models ([ADR
  0008](0008-view-models-and-invalidation-over-ipc.md)) are snapshot-tested with `insta` against recorded
  python/cpython data, starting from the app-shell prototype's snapshots. A change in what a screen shows then
  appears as a snapshot diff to review.
- **Frontend.** Vitest with Testing Library covers components and state, with the generated bindings mocked.
  Playwright drives whole flows against the built UI, with Tauri's IPC mocked, in Chromium and in WebKit
  (close to WKWebView): keys and chords, the palette, pane resizing, the Settings dialog. A few smoke tests of
  the real window run on Windows: start, open a PR, Ctrl+P never prints. They press real keys through the OS
  and read the page over the Chrome DevTools Protocol. We dropped `tauri-driver` because its `msedgedriver`
  session opens a second window on the primary display. They give Tsugiki a made-up token and a local proxy,
  so the test decides when the status changes and nothing reaches GitHub. They run on GitHub's Windows runners
  as well as by hand. WKWebView doesn't speak that protocol, so macOS gets a short manual checklist before
  each release.

## Coverage

- Rust: 100% of lines and functions with `cargo-llvm-cov` on stable Rust, checked on Windows, on macOS and
  on Linux separately. Code behind `#[cfg(windows)]` isn't in the macOS or Linux build, so it only counts on
  Windows, and Linux, another unix, measures the `cfg(unix)` paths Windows skips. Code built on more than
  one OS has to be reached on each, or be excluded. Branch coverage would need nightly, and
  [ADR 0007](0007-core-library-and-thin-tauri-app.md) pins stable.
- TypeScript: 100% of lines, branches, functions and statements, measured by Vitest.
- Excluded, in one config per language, each with a reason: the generated bindings, `crates/app`'s Tauri
  start-up code and `crates/webview-keys`, which the smoke tests cover instead, and the file holding the
  token crate's real network, real `gh` and read of `GH_TOKEN`, which tests replace. The smoke test runs
  its HTTP client and its read of `GH_TOKEN`; it sets `GH_TOKEN`, so no automated check runs its `gh`. Any
  other exclusion carries a `// coverage: <reason>` comment that review sees.
- Codecov shows the same reports on each PR, with the uncovered lines. It only reports: its statuses are
  informational and a failed upload doesn't fail CI, so an outage there can't block a merge. The gates above
  decide.

## Considered Options

- **A trait-level fake for GitHub.** Easy to write, but parsing, paging, retries and the quirks of advanced
  search would go untested. **A local fake HTTP server** adds little beyond the replayer.
- **Checked-in fixture repositories.** Quicker to set up per test, but opaque binary blobs that are hard to
  change.
- **Running the CPython and live-GitHub suites on every PR.** They would catch drift sooner, but every PR
  would clone about 800 MB and spend the user's rate limit.
- **Linux-only PR checks.** Fast, but Linux isn't a v1 target, and WebView2 or WKWebView breakage would
  surface only at release.
- **Merging the Windows and macOS reports before the check.** Code built on both OSes but reached on one would
  pass. `cargo-llvm-cov` can't merge reports from two machines, so we had our own script, which matched
  functions by mangled name. It failed a PR over code that PR's tests did reach, because a crate hash's
  length changes the rest of the name.

## Consequences

- On every push to main, on Windows: rustfmt, clippy with warnings as errors, ESLint, Prettier,
  `svelte-check`, Vitest, Playwright on Chromium and WebKit, and both coverage gates. Rust's gate runs every
  Rust test, the stale-bindings check among them. A push to a PR runs the Rust checks when it reaches what
  they read, the UI checks when it reaches what those read, and Playwright when it reaches the UI
  (`scripts/scope.ts`), on every OS below, and still reports `CI passed`. A change to docs alone runs
  none, a change to the scripts runs all but Playwright, which reads no script, and a change to the
  workflow runs all. A push counts from the tree the PR's last passed run tested, so a fix to the UI after
  a passed run skips the Rust checks. Codecov carries the last figure forward for a side a run skips.
  `ui/package.json` and the generated bindings count for both sides, because Rust tests read them.
- On those same pushes, on macOS: what can differ there, which is clippy, Vitest, Playwright on
  WebKit, and both coverage gates. Rust's gate runs the tests, so the tests have no job of their own there.
  The others read the source or generate the same output on any OS. These are steps of one job, which needs
  one runner. GitHub cancels a macOS job that waits too long for a runner, after 20 minutes on the run we
  looked at, and `timeout-minutes` doesn't extend that wait. A Free org also gets 5 macOS runners at a time,
  shared across its runs. The cost is that a failure shows as a step of that job, with no separate check on
  the PR.
- On those same pushes, on Linux: what can differ there, as steps of one job beside the macOS one — clippy,
  Vitest, Playwright on WebKit, and both coverage gates (#1340). Linux is not a target; the leg exists
  because its runners are faster, cheaper and more available than macOS ones, so their result shows sooner
  than the macOS job's, which still runs them in full and stays required. The query-plan check from
  [ADR 0017](0017-performance-budgets-codspeed-gates-prs-the-window-is-measured-before-release.md) is a test
  in the core, so it runs with `rust-coverage` on all three OSes. The Windows and macOS gates stay for their
  platform-specific lines. It installs the GTK and WebKitGTK headers Tauri's Linux build links, and
  Playwright's system dependencies with its browser.
- On those same pushes and PRs, on Linux: `cargo deny` and `cargo machete`. They build nothing, so one OS is
  enough. A weekly run also checks for new advisories, so one still reaches us in a week with no PRs.
- On every PR, on Linux: the CodSpeed benchmarks
  ([ADR 0017](0017-performance-budgets-codspeed-gates-prs-the-window-is-measured-before-release.md)). The UI
  benchmarks run on every PR, since the check the ruleset requires comes from CodSpeed's app, which no job of
  ours can report in place of. tsugiki-core's benchmarks run when the PR changes what they read, counted
  against its base and not since its last run: CodSpeed fills a benchmark a run skips with the base's figure,
  so a benchmark the PR changed must run on each push.
- Before a release (in the release workflow, and runnable by hand): the CPython mirror suite, the smoke tests
  on Windows, a check that live GitHub responses still match the recorded fixtures (read-only), the macOS
  checklist (once the maintainer takes macOS on, as ADR 0012 says), and the performance budgets measured in
  the real window
  ([ADR 0017](0017-performance-budgets-codspeed-gates-prs-the-window-is-measured-before-release.md)).
- Code is written to be testable: the clock, the transport, the git runner and paths are passed in, not
  reached for.
