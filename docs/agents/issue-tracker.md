# Issue tracker: GitHub

Issues and PRDs for this repo live as GitHub issues. Use the `gh` CLI for all operations.

## Conventions

- **Create an issue**: `gh issue create --title "..." --body "..."`. Use a heredoc for multi-line bodies.
- **Read an issue**: `gh issue view <number> --comments`, filtering comments by `jq` and also fetching labels.
- **List issues**: `gh issue list --state open --json number,title,body,labels,comments --jq '[.[] | {number,
  title, body, labels: [.labels[].name], comments: [.comments[].body]}]'` with appropriate `--label` and
  `--state` filters.
- **Comment on an issue**: `gh issue comment <number> --body "..."`
- **Apply / remove labels**: `gh issue edit <number> --add-label "..."` / `--remove-label "..."`
- **Close**: `gh issue close <number> --comment "..."`

Infer the repo from `git remote -v` — `gh` does this automatically when run inside a clone.

## Two kinds of "issue"

In `CONTEXT.md`, **Issue** means a GitHub issue in a Repository that Tsugiki's user reviews, such as
`python/cpython`. Issues in tsugiki/tsugiki are project tasks. Keep the two apart in ticket titles and bodies:
write **Issue** in bold only for the glossary sense.

## Area labels

Each `area:*` label names a file in `docs/devel/`: `area:sync` is `docs/devel/sync.md`. Give a ticket the
label of each file its work reads or changes, so a ticket can carry several: a Settings page for the sync
intervals is `area:settings` and `area:sync`. A ticket about the repo itself, such as CI, the build or these
docs, takes none. Read the labelled files before you start the ticket.

`gh label list --search area:` lists them, and each label's description names its file. A ticket that adds a
file to `docs/devel/` also adds its label with `gh label create`.

The labels on a ticket may change after it is filed. Go by the labels it has now.

## Split tickets by behaviour

A ticket delivers one behaviour a user can observe through the layers it needs. Split a ticket when its
behaviour has independent parts, each with its own observation and test at the app boundary. Don't split by
layer: a type, storage or token change with no consumer belongs to the ticket that consumes it.

- `ready-for-agent` needs at least one acceptance criterion stated as something observable at the app
  boundary.
- The planning step that lists each ticket's files raises a ticket whose files lie in one crate or module
  and whose only caller is another open ticket; the consumer ticket takes its body.
- A builder that cannot write a test at the boundary its acceptance criteria name stops and reports the
  ticket as a layer slice.
- A follow-up ticket filed from a review follows the same rule.

## Pull requests as a triage surface

**PRs as a request surface: no.** _(Set to `yes` if this repo treats external PRs as feature requests;
`/triage` reads this flag.)_

When set to `yes`, PRs run through the same labels and states as issues, using the `gh pr` equivalents:

- **Read a PR**: `gh pr view <number> --comments` and `gh pr diff <number>` for the diff.
- **List external PRs for triage**: `gh pr list --state open --json
  number,title,body,labels,author,authorAssociation,comments` then keep only `authorAssociation` of
  `CONTRIBUTOR`, `FIRST_TIME_CONTRIBUTOR`, or `NONE` (drop `OWNER`/`MEMBER`/`COLLABORATOR`).
- **Comment / label / close**: `gh pr comment`, `gh pr edit --add-label`/`--remove-label`, `gh pr close`.

GitHub shares one number space across issues and PRs, so a bare `#42` may be either — resolve with `gh pr view
42` and fall back to `gh issue view 42`.

## When a skill says "publish to the issue tracker"

Create a GitHub issue.

## When a skill says "fetch the relevant ticket"

Run `gh issue view <number> --comments`.

## Wayfinding operations

Used by `/wayfinder`. The **map** is a single issue with **child** issues as tickets.

- **Map**: a single issue labelled `wayfinder:map`, holding the Notes / Decisions-so-far / Fog body. `gh issue
  create --label wayfinder:map`.
- **Child ticket**: an issue linked to the map as a GitHub sub-issue (`gh api` on the sub-issues endpoint).
  Where sub-issues aren't enabled, add the child to a task list in the map body and put `Part of #<map>` at
  the top of the child body. Labels: `wayfinder:<type>` (`research`/`prototype`/`grilling`/`task`). Once
  claimed, the ticket is assigned to the driving dev.
- **Blocking**: GitHub's **native issue dependencies** — the canonical, UI-visible representation. Add an edge
  with `gh api --method POST repos/<owner>/<repo>/issues/<child>/dependencies/blocked_by -F
  issue_id=<blocker-db-id>`, where `<blocker-db-id>` is the blocker's numeric **database id** (`gh api
  repos/<owner>/<repo>/issues/<n> --jq .id`, _not_ the `#number` or `node_id`). GitHub reports
  `issue_dependencies_summary.blocked_by` (open blockers only — the live gate). Where dependencies aren't
  available, fall back to a `Blocked by: #<n>, #<n>` line at the top of the child body. A ticket is unblocked
  when every blocker is closed.
- **Frontier query**: list the map's open children (`gh issue list --state open`, scoped to the map's
  sub-issues / task list), drop any with an open blocker (`issue_dependencies_summary.blocked_by > 0`, or an
  open issue in the `Blocked by` line) or an assignee; first in map order wins.
- **Claim**: `gh issue edit <n> --add-assignee @me` — the session's first write.
- **Resolve**: `gh issue comment <n> --body "<answer>"`, then `gh issue close <n>`, then append a context
  pointer (gist + link) to the map's Decisions-so-far.
