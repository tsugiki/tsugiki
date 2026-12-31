# A milestone builds on its own branch

A milestone's tickets build on an integration branch, `milestone/<version>`, for example
`milestone/0.3.13`, and merge into it one at a time through one serial queue, the integrating session. The
branch merges to `main` when the milestone is complete. Agents branch from the milestone branch's head.
`main`'s dependabot bumps and hotfixes come into it as they land. A PR against `main` keeps the old flow,
for hotfixes.

Two sets of gates run (#1339, superseding the per-PR scope of ADR 0009's checks):

- Per ticket, before it enters the milestone branch: it compiles, the touched crates' tests and touched
  Vitest files pass, then `just quick`, `just lint`, `just typecheck`, `just stale-bindings` and
  `just dupes`.
- At the milestone's midpoint and before it merges to `main`: `just rust-coverage`, `just vitest`, the full
  Playwright suite, macOS CI, the Linux leg (#1340), and smoke when the release needs it.

CI splits the same way. A ticket PR against the milestone branch runs no heavy job — no coverage gate, no
full Vitest, no Playwright. A PR to `main`, or a push to the milestone branch, runs them all. Keeping `main`
green made each ticket pay for what only the end of a milestone needs: a wide ticket spent its time in
repeated gate rounds, and siblings racing to merge into `main` brought it in and resolved conflicts that
cost more than the parallelism gained.

Tickets split by behaviour: one behaviour a user can observe through the layers it needs, never by layer.
A type, storage or token change with no consumer belongs to the ticket that consumes it. The rule lives in
`docs/agents/issue-tracker.md`, where tickets are written and accepted.

The wave skill is retired. Several tickets at once run through a concurrency slot instead: start N tickets
at once, N=1 for the next milestone, raise N to 2 for tickets whose predicted file sets are disjoint. All
start from the same commit on the milestone branch, and the integrating session merges them one at a time.

## Considered options

- **Keeping every ticket against `main`.** Each ticket paid the full gate cost, and siblings raced to
  merge and bring `main` in. The conflicts cost more than the parallelism gained.
- **Splitting tickets by layer.** A layer with no consumer has no test at the app boundary to observe it,
  so its build proves nothing until the consumer lands.
