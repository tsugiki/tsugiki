# Scripts

The repo's tooling, in TypeScript that Node runs as it is (`node scripts/ship.ts`), with no build step. Each
script starts with a comment that says what it does and how to call it. You call most of them through `just`
or `npm run`, and CI calls the same npm scripts.

## What each one does

| Script                  | Called by                                              | What it does                                                                                                                                                    |
| ----------------------- | ------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `ship.ts`               | `just ship`                                            | Pushes the branch and opens the PR; `--check` and `--release` run `just check` first                                                                            |
| `merged.ts`             | `just merged`                                          | After GitHub merges a PR: switches to main, pulls, deletes the local branch. On main it only pulls, and it keeps a branch a worktree holds                      |
| `worktree.ts`           | `just worktree`, `just worktree-remove`                | Makes a worktree ready to build a ticket, and deletes it with its builds                                                                                        |
| `worktrees.ts`          | `worktree.ts`, `merged.ts`                             | Its branch names, ticket titles, worktree list and refusals                                                                                                     |
| `next.ts`               | `just next`                                            | Lists the open tickets of the release being built, each under its blockers                                                                                      |
| `tickets.ts`            | `next.ts`                                              | The order and indent of those tickets: blockers first, then ready-for-agent                                                                                     |
| `print-tree.ts`         | `just tree`                                            | Draws the open tickets below some tickets as a tree of their blockers, or with `--up` the open blockers above them                                              |
| `tree.ts`               | `print-tree.ts`                                        | Reads the open issues GitHub gives, and lays out either tree with each ticket's depth                                                                           |
| `print-waves.ts`        | `just waves`                                           | Prints a milestone's waves from its description's `## Waves` table, or one wave's tickets                                                                       |
| `waves.ts`              | `print-waves.ts`                                       | That table's parsing, the arguments, and the text and JSON it prints                                                                                            |
| `blockers.ts`           | `next.ts`, `tree.ts`                                   | Reads an issue's open blockers from GitHub, here and in other repositories                                                                                      |
| `pr.ts`                 | `ship.ts`, `merged.ts`, `worktree.ts`                  | Their arguments, branch rules, failure summary, a PR's fields and merged check                                                                                  |
| `run.ts`                | the scripts that run commands                          | Runs a command or git and stops with a message; lists the files git would add                                                                                   |
| `doc-width.ts`          | `just doc-width`                                       | Fails on a line of Markdown, a comment or a docstring past 110 columns                                                                                          |
| `doc-lines.ts`          | `doc-width.ts`, `prose-check.ts`                       | Picks out the lines of a file that hold prose                                                                                                                   |
| `dupes.ts`              | `just dupes`, `check`, `preflight`                     | Fails when two files hold the same block of code                                                                                                                |
| `copies.ts`             | `dupes.ts`                                             | The scans jscpd runs and the repeats that stay, each with why                                                                                                   |
| `prose-check.ts`        | `just prose-check`                                     | Lists prose to reread against /stop-slop; never fails                                                                                                           |
| `prose.ts`              | `prose-check.ts`                                       | The rules behind `just prose-check`                                                                                                                             |
| `gates.ts`              | `just quick`, `rust-gates`, `check`, `preflight`       | Runs each gate named whose CI job the branch reaches, one at a time, keeps its output in a log, and prints one line per gate and a failure's first diagnostic   |
| `gate-run.ts`           | `gates.ts`                                             | The order gates run in: each once, a skipped gate says so, and the first failure stops with its exit code                                                       |
| `gate-summary.ts`       | `gates.ts`, `gate-run.ts`                              | The lines that start a gate's failure report, and the line that reports a gate's outcome                                                                        |
| `log-excerpt.ts`        | `gates.ts`, `gate-summary.ts`, `crate-test-summary.ts` | A bounded failure excerpt from a log: the first diagnostic with two lines before it, or the log's end                                                           |
| `changes.ts`            | CI, the benchmarks                                     | Tells CI's `changes` job which jobs a push needs since the PR's last run that passed, and the benchmarks whether the PR reaches tsugiki-core's against its base |
| `scope.ts`              | `gates.ts`, `changes.ts`                               | Which jobs read each path, so CI and `just check` agree                                                                                                         |
| `rust-coverage.ts`      | `just rust-coverage`                                   | Rust's coverage gate: runs the tests and fails below 100%                                                                                                       |
| `coverage-gaps.ts`      | `rust-coverage.ts`                                     | Finds the lines and functions the Rust coverage gate fell short on                                                                                              |
| `test-servers.ts`       | `just test-servers`, the Rust tests                    | Fetches ty and finds rust-analyzer, and runs the Rust tests with their paths set                                                                                |
| `test-crate.ts`         | `just test-crate`                                      | Runs one crate's tests, keeps setup and test output in a log, and prints Nextest's summary and the first failure                                                |
| `crate-test-summary.ts` | `test-crate.ts`                                        | Nextest's summary line and the bounded excerpt of the first failure                                                                                             |
| `token-deps.ts`         | `just lint`                                            | Fails when `crates/token` gains a dependency off its list (ADR 0019)                                                                                            |
| `token-crate.ts`        | `token-deps.ts`                                        | That list, and how the check reads a Cargo manifest                                                                                                             |
| `bindings.ts`           | `just bindings`                                        | Regenerates the UI's TypeScript bindings from the Rust commands                                                                                                 |
| `release-check.ts`      | `just release-check`, CI                               | Checks a version against CHANGELOG.md and prints its release page                                                                                               |
| `release-notes.ts`      | `release-check.ts`, the release scripts                | The rules a version has to meet before a release builds, and the release page's text                                                                            |
| `prepare-release.ts`    | `just prepare-release`                                 | Starts a release's branch: sets the version, renames CHANGELOG.md's WIP                                                                                         |
| `tag-release.ts`        | `just release`                                         | Tags the merged release on main and pushes the tag; ask before you run it                                                                                       |
| `releasing.ts`          | release scripts, `ship.ts`, `next.ts`                  | Their refusals, release branches, version order, and how they rewrite Cargo.toml and CHANGELOG.md                                                               |
| `portable-zip.ts`       | `just portable-zip`, release                           | Zips the Windows portable copy, and with `--try` starts it                                                                                                      |
| `smoke.ts`              | `just smoke`                                           | Builds a release and drives its real window; ask before you run it                                                                                              |
| `shell-edits-hook.ts`   | `.claude/settings.json`                                | The hook that refuses a shell command editing code or docs in place                                                                                             |
| `shell-edits.ts`        | `shell-edits-hook.ts`                                  | The rules that hook applies                                                                                                                                     |

## Adding one

`ui/tsconfig.json` type-checks these files, and `npm run lint` runs ESLint and Prettier on them. Vitest runs
the `*.test.ts` files here, under the same 100% coverage gate as the UI.

Put the logic in a module that a `*.test.ts` file tests, as `prose.ts` and `pr.ts` do. Keep the part
that talks to git, GitHub, cargo or a window in a thin entry script, and list that script under `exclude` in
`ui/vite.config.ts` with a `// coverage:` line saying why no test can run it. Then give it a recipe in the
`justfile` and add a row to the table above.
