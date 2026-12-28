# Plan the slots of a milestone

### 1. List the tickets and their blockers

List the milestone's open tickets with `just next <milestone>`, each under the open blockers it has.
`just tree <n>...` draws the open tickets below each one as a tree of blockers, with each one's depth. Note
each ticket blocked from outside the milestone: no run can start it, so it stays out of the plan.

Read each ticket's body for state that another open ticket adds. Where the tracker doesn't name that ticket
as a blocker, add it with `just block <ticket> <blocker>`, since the slots and `just tree` see only blockers.
It reports an edge that is there already.

### 2. List the files each ticket edits

Read each ticket, its `area:*` files in `docs/devel/` and `docs/architecture.md`, and name the files you
expect the build to change. Mark the files several tickets share. In 0.3.1 these conflicted run after run:
a central UI store (`ui/src/lib/state/pr-files.svelte.ts`), `settings.svelte.ts`, `docs/scope.md` and the
`docs/devel/` file of the area.

Apply the split rule here (`docs/agents/issue-tracker.md`): raise a ticket whose files lie in one crate or
module and whose only caller is another open ticket; the consumer ticket takes its body.

Done when each ticket has a list of files.

### 3. Draw the slots

Start **N** tickets at once: **N=1** for the next milestone, and raise N to **2** for tickets whose predicted
file sets are disjoint. All start from the same commit on the milestone branch, and the integrating session
merges them one at a time.

- No ticket in the same run as a ticket it depends on. A chain inside one run takes about as long as the
  chain in a row, and the squash merge makes the second branch conflict in every file both touched.
- Pair a big ticket, such as a new crate or a language server, with one that doesn't wait on it. The run
  ends at its slowest PR.
- Put the ticket that edits the most shared files in the earliest run it can go in, so later tickets build
  on it instead of merging it.

An unattended run is N=1: one ticket at a time, in `## Slots` table order, revisiting a ticket whose
in-run blocker lands and skipping one the defaults park. The pairing rules above apply only to a run the
user sits in on.

### 4. Write the plan

Show the user the slots. Once they agree, write them into the milestone's description:

```
## Slots

Tickets in one run start from the same commit on the milestone branch. The integrating session merges them
one at a time.

| Slot | Tickets | Start | End |
|---|---|---|---|
| 1 | #a | | |
| 2 | ... | | |

## Slot log
```

### 5. Name the milestone branch

The tickets build on `milestone/<version>`, for example `milestone/0.3.13`. Name it in the plan, and make
it from `main` when the milestone starts: `git push origin main:milestone/<version>`. It merges to `main`
when the milestone is complete, after the heavy gates run at its midpoint and before the merge.
