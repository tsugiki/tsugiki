---
name: slots
description: >-
  Build a milestone's tickets at once, one background agent per ticket, through a concurrency slot. Use when
  the user asks to build several tickets of a milestone at once, or to run N tickets in parallel.
---

A **slot** is one ticket being built at the same time as the others. Start **N** tickets at once: **N=1** for
the next milestone, and raise N to **2** for tickets whose predicted file sets are disjoint. All start from
the same commit on the milestone branch, and the integrating session merges them one at a time. This skill
replaces the wave skill (#1339).

An **unattended run** is N=1, one ticket at a time, with nobody at the keyboard. It starts from a kickoff
message that approves the run's remaining tickets in the `## Slots` table, and takes the defaults below
instead of the user checks the steps name. A full-table kickoff reads:

```
Run the slots unattended until the Slots table is done.
```

A kickoff that names a subset ("Run unattended: #a only") approves only that subset. A later "continue
the unattended run from the slot log" resumes it. A ticket the defaults park keeps whatever step 2 had already
made for it (its branch, PR and worktree, or nothing yet), and the run moves to the next ticket in the
table; the park and its reason go in the slot log. A ticket whose blocker in the run has not landed yet
waits in the table: the run revisits it once that blocker merges by re-running step 1 for it, parks it if
the blocker parks, and loops until no ready ticket remains. An
unattended run does not merge the milestone branch to `main`, open a PR against `main`, force-push, or run
`just smoke`. Those stay manual.

The milestone's description holds what belongs to that release: a `## Slots` table and a `## Slot log`. This
skill holds the procedure. The session that runs the slots is the only one that edits the milestone's
description.

- To plan the slots of a milestone, follow [plan.md](plan.md).
- To run the slots, follow the steps below.

## Run the slots

A run of slots can outlive a `/clear`, so keep its record in the milestone's description, not in the session:
write each ticket's state and each merge into the `## Slot log` as it happens. A session that picks up a run
halfway reads the log and goes on from there. An unattended run updates the log before it starts the next
ticket, so a resume continues from the log alone.

Read the description with `gh api repos/tsugiki/tsugiki/milestones/<number> --jq .description`.
Save the edited description in `.temp/scratchpad/` and publish it with
`just milestone-description <number> <file>`.

### Defaults for an unattended run

Each step below names its user check first, then the unattended default that replaces it.

| Check | Unattended default |
|---|---|
| A ticket is blocked by a ticket outside the run | Park it and its dependents; take the next ready ticket from the Slots table. A ticket blocked by another ticket in the run starts after that ticket merges. |
| A merged blocker built part of the ticket | Fill in [builder.md](builder.md)'s "What a blocker built" and build the rest. A ticket its blockers finished parks, so the user can close it. |
| A ticket duplicates machinery the code already has | Park it; the log names the machinery it repeats. |
| A finding the builder declined, whose reason the session doesn't accept | Park the ticket. |
| Round 2's fixes added a mechanism of its own, such as a new table, channel or type | Park the ticket for a third review round (step 4): a break in a new mechanism surfaces only there. |
| The ticket can't be tested at the boundary its acceptance criteria name | Park it; the builder's layer-slice report (builder.md) names the boundary it could reach. |
| A shared-cause bug in behaviour other features share | Park the ticket. The session files a ticket for the one rule in the milestone being built and logs its number with the park reason; the user picks the rule there. |
| CI fails on the first push, then on the one fix push that follows | Park the ticket with the gate's log linked in the slot log. A push that only merges `origin/milestone/<version>` after another ticket lands does not count as the fix push. |
| `just ticket-gates` fails twice on the same gate | The builder stops and reports the gate and its log; the session parks the ticket. |
| A fix that needs a force push | Park the ticket; the force-push ban stands. |
| A PR that changes what `just smoke` covers | Park the PR unmerged; the user runs smoke, then merges. |

### 1. Check the tickets

Take the tickets from the `## Slots` table. For each, check that it's open and list its open blockers with
`just tree --up <n>`.

A ticket blocked by a ticket outside the run can't start. Offer the user a ready ticket from a later slot
for its place, one whose predicted files are disjoint from the others. A ticket blocked by another ticket
in the run starts after that ticket merges into the milestone branch, never on a branch off it.

For each ticket, read the PR body of each blocker that merged since the ticket was filed, its "What stays
open" part included, since a ticket filed before its blocker merged can ask for work the blocker did on the
way. `gh api repos/tsugiki/tsugiki/issues/<n>/dependencies/blocked_by` lists the blockers, closed ones too,
and `gh issue view <blocker> --json closedByPullRequestsReferences` names the PR. Where a blocker built part
of the ticket, or moved the code the ticket names, tell the user and fill in the "What a blocker built"
section of [builder.md](builder.md). A ticket its blockers finished goes back to the user, not to a builder.
Unattended, the "What a blocker built" section is still filled in, and a finished ticket parks (see the
defaults table).

A ticket that builds a view, reader or query path may duplicate machinery the code already has: #472's person
view repeated the Inbox's typed search, and the user rejected it after the build. Check each such ticket
against the existing machinery, and raise one that duplicates it with the user before a builder starts, so
the build reuses the existing path. Unattended, it parks instead (see the defaults table).

Done when the user has agreed to the run's tickets, each open and with no open blocker outside the run, and
has heard what their merged blockers already built. An unattended run's kickoff message is that agreement;
tickets the defaults park are out of the run, and the log says why.

### 2. Make the worktrees

All the tickets start from the same commit on the milestone branch. For each ticket, run `just worktree <n>`,
or `just worktree <n> <slug>` for a shorter branch name than the ticket's title gives. It branches from the
milestone branch when it exists, else from `main`, and prints the worktree's path and branch, which the
builder's prompt takes. An unattended run makes one worktree at a time, before its builder starts, so
each ticket branches from the milestone head the previous ticket left.

Add the run's entry to `## Slot log`, from the form in step 7.

Done when each ticket has a worktree with `node_modules` installed, and the log has the run's entry.
Unattended, done when the first ticket's worktree exists.

### 3. Start the agents

Start one background agent per ticket with the prompt in [builder.md](builder.md), its placeholders filled.
Start them in one message so they run at the same time. Note the time each agent starts: the log's build
minutes count from it to the message that reports the build done. Write that time in the table's `Start` cell,
local time with the date, as `12-27 20:05`.

### 4. Review each build

Once an agent reports its build, note the time: the log's build minutes run to it. Run `/code-review` on
its branch's diff over the milestone branch in its worktree. Send the findings to that agent with
SendMessage. It fixes each or declines it with a reason; judge the reasons, and send back any you don't
accept. Note the time each review round takes, from the `/code-review` prompt to the builder's report that
its fixes are in, and how many findings each found: the log's review minutes. Unattended, a decline the
session doesn't accept parks the ticket (see the defaults table).

Review a build at most twice. The second round reviews only the fix commits, from the commit the first round
reviewed to the branch's head, before any merge of the milestone branch, and asks for correctness: a bug a
fix brought in, or a finding a fix left half done. Name the findings already declined or kept in its prompt,
so it doesn't raise them again. Run a third round only when a fix added a mechanism of its own, such as a new
table, channel or type that other code goes through: in 0.3.2 a third round found a break only in such a
mechanism, and cleanups elsewhere. An unattended run parks a ticket instead of running that third round;
the user runs it, or judges the mechanism, on return.

When a round's findings share one cause, or a fix brings one in, ask the builder to change the cause once
and send no fix for each case: from 0.3.3 to 0.3.5, each such fix opened a new case. The causes so far,
with the change to ask for, and the rule in AGENTS.md it follows where there is one:

- Flags out of step: one value whose variants carry their data (make invalid states unrepresentable).
- Code that guesses which async answer belongs to which action: remove the guess.
- A second queue or scheduler beside one the code already has: fold its work into the existing one.
- A second view or reader beside machinery the code already has: route the ticket through the existing one.
- An owner's data reaching another thread out of save order: the owner sends it (one writer, many readers).
- A ticket that only moves code, with bugs the milestone branch has too: keep its behaviour and file a
  ticket for them.
- Code working around an answer it didn't read in full: read it where it enters (parse at the boundary).

Two kinds of finding would grow a fix past its ticket, so hold each back from the builder:

- File a finding that asks for behaviour the ticket doesn't name as a ticket in the milestone being built,
  without asking the user, since a fix for behaviour no ticket specified brings findings of its own. Send the
  builder what the build gets wrong, or leaves out of what the ticket asks.
- Take a bug of the ticket's own whose cause lies in behaviour other features share to the user first, since
  they may want one rule for that behaviour, built in a ticket of its own. Then either the builder fixes only
  what the ticket adds, the way the code already works, and that ticket takes the cause, or the user widens
  the ticket. Unattended, the ticket parks (see the defaults table).

Then tell it to run its per-ticket gates, `just ticket-gates`. Let one agent run them at a time, since they
run the full lint and type checks. `just ticket-gates` runs no Playwright, so the builder also runs the e2e
specs that drive what it changed, as [builder.md](builder.md) says.

Done when the agent reports the review fixed and its gates passed.

### 5. Ship, one at a time

From the worktree, run `just ship .temp/pr-body.md`. It takes the PR's title from the branch's first commit
and its body from the file the builder keeps. Report the PR and, once it finishes, CI's result to the user,
and write the result into the log. If CI fails, send the failed gate's log to the agent; it fixes the gate
and reruns only that gate, and you push again with `just ship`. A force push needs the user's say each time.
An unattended run waits for the checks itself, acts on the result, and writes it into the log instead of
reporting it. Its budget is one fix push after the first failure; if that push's CI also fails, the ticket
parks (see the defaults table).

A PR that changes the gates ships with `just ship --check`, as AGENTS.md says. Start no agent's
`just ticket-gates` while it runs, since its `just check` runs the same suites.

The integrating session merges one ticket at a time into the milestone branch. The user merges the milestone
branch to `main` when the milestone is complete. Stop at the report. An unattended run merges a green ticket
PR into `milestone/<version>` itself (`gh pr merge --squash`); the milestone branch to `main` merge and any
PR against `main` stay manual. If the branch gained commits after the push CI greened on, `just ship` runs
the gates for the milestone branch again before the merge; use it for that merge. After each unattended
merge, wait for that commit's milestone-branch push CI before making the next worktree: a red run parks the
remaining tickets and stops the run, with the milestone branch left for the user.

If a PR changes what `just smoke` covers (AGENTS.md names the files), ask the user before running it, and
run it only while no agent is building. First check that no Tsugiki is running: the single-instance lock
makes the run's Tsugiki exit at once with code 0, before any check. An unattended run parks before the merge
(see the defaults table): on return the user runs smoke on the parked PR and merges it, and the run log
names its dependents, which wait for that merge the way they wait for an in-run blocker.

### 6. After each merge

Once a ticket merges into the milestone branch, tell each other ticket still open to merge
`origin/milestone/<version>` and rerun its tests, as [builder.md](builder.md) says. Write into the log one
line for each such merge: which files conflicted, how hard each was, and each break the tests found with no
conflict.

Once those tests pass, push with `just ship`, which runs `just quick` first: CI runs the per-ticket gates on
the push. Ask for `just ticket-gates` again only when a resolution rewrote code, a moderate or hard
conflict, where a failed CI round trip costs more than the run.

When `main` moves while the milestone is being built — a dependabot bump or a hotfix — merge `origin/main`
into `milestone/<version>` and push the merge from a checkout of that branch. Then tell each open ticket's
builder to merge `origin/milestone/<version>` and rerun its tests, as after a ticket merge.

After the last merge of a run, look for copies the tickets made of each other. Run `just dupes` against
`origin/milestone/<version>` — in a scratch worktree of that branch, since the main checkout only pulls
`main`, which doesn't hold the run's merges. Each PR passed against the milestone branch it started from,
so a helper two tickets each wrote shows up only once both are in. Fold each copy it finds into one place
both use, in one small PR against the milestone branch, and wait for it to merge before the next run
starts. If a repeat has to stay, the PR adds it to `ALLOWED` in `scripts/copies.ts` with why.

### 7. Close the run

The run's entry in `## Slot log` takes this form:

```
### Slots: #a, #b

<A ticket that took another's slot, and why.>

Build and review: #a <build minutes> build, <review minutes> review. <For each ticket, its review rounds
and how many findings each found; findings an agent declined.>

CI: <which PRs passed on the first push; each failure and its cause. Per ticket, its fix pushes spent and
its `just ticket-gates` failures per gate, updated as each retry happens, so a resumed session keeps the
counts.>

Merge conflicts, merged in the order #x, #y:

- #y after #x: <files>, none | easy | moderate | hard. <Breaks with no conflict.>

Follow-ups: <tickets filed from the reviews, and their milestone.>

Parked: <each ticket the defaults parked and its reason. A park in step 1 created nothing; a later park
leaves the branch, PR and worktree it had made for the user.>
```

After the last merge:

1. Check the milestone branch's push CI on the last merge commit: when tickets merge back to back, a later
   PR's CI ran before the earlier one landed, so that run is the first over the combined tree. Unattended,
   a red run parks the whole run: log it, start no further ticket, and leave the milestone branch for the
   user.
2. Fill in the follow-ups, and cut the parts of the form the run had nothing for.
3. Fill in the row's `End` cell with the last merge's local time and date, as `12-27 20:05`.
4. Update the row's Tickets if a slot changed hands. A later row takes a ticket the run could not start:
   blocked from outside the run and its dependents, finished by its blockers, or waiting on an in-run
   blocker that parked. A ticket parked after its build started keeps its row, with the park in the log.
5. If the run taught something that holds for the next one, add it to this skill in a PR, as a rule with
   its reason in one clause. The story of how the run learned it stays in the slot log.
6. Remove each merged ticket's worktree with `just worktree-remove <n>`, which deletes its builds and, once
   its PR has merged, its local branch. A parked ticket's worktree stays.

Done when the entry follows the form, with unused parts cut. Each merged ticket's worktree is then removed;
a parked ticket's worktree stays.
