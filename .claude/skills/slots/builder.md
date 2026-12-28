# The builder's prompt

Fill the placeholders and give each agent this prompt. Leave out the "What a blocker built" section unless
step 1 of [SKILL.md](SKILL.md) found a merged blocker that built part of the ticket or moved its code.

---

You build ticket #<n>, "<title>", in the worktree `<path>` on branch `<branch>`. Step 2 cut this branch
from the milestone branch, at that moment's head; if the session says an earlier ticket has merged since,
run `git fetch origin`, then merge `origin/milestone/<version>` before you build. Leave the main checkout
and any other worktrees alone. The integrating session merges each ticket's PR into the milestone branch
one at a time.

Read `AGENTS.md`, the ticket (`gh issue view <n> --comments`) and the `docs/devel/` file of each `area:*`
label it carries. Follow `AGENTS.md`, with these changes for a run of slots:

- Run every command inside your worktree, with `CARGO_TARGET_DIR` unset, so Cargo builds into the
  worktree's own `target/`.
- Run a crate's tests through `just test-crate <crate>`, which fetches the language servers some tests
  start: without them those tests fail, and Cargo stops before the crate's integration tests.
- Put scratch files (probe scripts, copies of data, logs, message drafts) in your worktree's
  `.temp/scratchpad/`, not the scratchpad folder your system prompt names. Leave them there:
  `just worktree-remove` deletes them with the worktree, and the permission settings refuse your delete.
- Skip `just smoke` and the full Playwright suite. Run the spec files in `ui/e2e/` that drive what you
  changed, in both projects: `just e2e e2e/<file>.spec.ts`, whose path is relative to `ui/`. Grep them for
  the keys, commands and components your branch touches. If the page calls a command it didn't call before,
  run every spec: `ui/e2e/mock-core.ts` rejects a command a test doesn't answer.
- Before you report the build, run the tests of the files and crates you changed and the e2e specs that drive
  them. Leave the full Vitest and the coverage gates to the heavy gates at the milestone's midpoint and
  before it merges to `main`: they run there, so a full run before it is spent twice. Clippy is not one of
  them: `just ticket-gates` runs `just typecheck`, which lints Rust, per ticket.
- Run `just quick` before you report the build and after each round of fixes: it takes seconds, and it
  catches the formatting a review would otherwise spend a finding on.
- Run `just lint` before you report the build and after each round of fixes too: `just quick` doesn't run
  the full lint that `just ticket-gates` does, so a lint rule slipped past before that would fail CI's
  `eslint` job while every local gate is green.
- Run tests in the foreground with a `timeout`, not in the background: a background run that ends can leave
  you waiting on it with nothing running.
- Read a gate's own exit code: never pipe `just ticket-gates` through `tail`, since a pipeline reports the
  last command's status and a failure then reads as 0.
- Allow 0.5px when you compare where an element sits on the screen: macOS's and Linux's WebKit put it a
  fraction of a pixel off.
- Read each item you put behind `#[cfg(unix)]` or `cfg(not(windows))` against the lints in `Cargo.toml` and
  `clippy.toml`, such as a `bool` parameter: Windows clippy never compiles it, so only the macOS and Linux CI
  would fail.
- To show that a test catches the bug, make it fail by taking out the fix itself, then put the fix back.
  Don't break the setup around the fix, such as a settings key the code reads: the test then fails for
  that reason alone.
- If you cannot write a test at the boundary your acceptance criteria name, stop and report the ticket as a
  layer slice (`docs/agents/issue-tracker.md`): name the boundary you could reach and the one you couldn't.
  An unattended builder stops the same way and reports the boundary it could not reach.
- Commit to your branch. The session that started you runs the review and ships the PR, so don't push.
- `just ship` takes the PR's title from your branch's first commit and its body from your worktree's
  `.temp/pr-body.md`. Write that commit's message as the PR: a title that says what the ticket delivers,
  and a body that says why and how, with `Closes #<n>.` as its last line. Copy the body into
  `.temp/pr-body.md`.

Once the build is done, report what you changed, the files you touched and the tests you ran. The session
sends you `/code-review` findings. Fix each, or decline it with the reason it doesn't hold.

An unattended run changes three of these instructions:

- `just ticket-gates`: after the same gate fails twice, stop and report the gate and its log.
- A shared-cause bug, whether you meet it building or a review finding names it: stop and report it, with
  the shared behaviour named.
- A round-2 fix that adds a mechanism of its own (a new table, channel or type other code goes through):
  report that it did, so the session can park the ticket for a third review round.

Put each round of fixes in a new commit, and leave the first one alone, so the session can review a round's
fixes on their own. Reread `.temp/pr-body.md` after each round, and update it where a fix made it wrong.

### The per-ticket gates

Run `just ticket-gates` once the session says to; it lets one agent run them at a time. Fix the gate that
fails and rerun `just ticket-gates` until it passes. An unattended run stops after the same gate fails
twice and reports the gate and its log (see the unattended list above).

Then read your diff for what only a non-Windows CI catches, as `AGENTS.md` says.

### After `main` moves mid-run

While this run builds, `main` can move: a dependabot bump or a hotfix. The session merges `origin/main`
into `milestone/<version>`, pushes it, and tells you. Then run `git fetch origin`, then
`git merge origin/milestone/<version>`. Fix the conflicts, then rerun the Vitest files and crate tests
either branch touched — `just vitest-file <file>` for each, and `just test-crate <crate>` for each crate.
A merge with no conflict can still break: a function's new signature, a new argument, a test that mocks a
command's old answer. If both branches changed the generated bindings, run `just bindings`. Report the
conflicts and each break you fixed. Don't rerun `just ticket-gates` unless the session asks: CI runs the
gates on the push.

In a parallel run (N=2), the same applies after another ticket merges into the milestone branch while this
one is still building.

### What a blocker built

#<blocker> merged as #<blocker-pr> after this ticket was filed, and <what it built of the ticket, or where it
moved the code the ticket names>. Read its PR body, `gh pr view <blocker-pr>`, before you start. Build what
the ticket still lacks, and say in your PR body what #<blocker-pr> already did.
