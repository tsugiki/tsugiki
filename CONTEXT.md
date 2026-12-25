# Tsugiki

A review workbench for a CPython core developer who also maintains projects of their own. For the
**Repositories** the user adds, it is the one place where they take in their GitHub work, in place of the
email inbox: it groups PRs under the Issues they fix and works out from GitHub's data, not from GitHub's
notifications, what is waiting on the user. A single Issue or PR may still be opened in the browser, but the
work happens in Tsugiki.

## Language

### Work structure

**Issue**:
A GitHub issue in the current **Repository** that one or more PRs fix. In CPython a PR names its Issue with
the `gh-NNNNN:` prefix in its title; elsewhere it links it the GitHub way ("Fixes #N"). A PR can fix several
Issues and then belongs to each of them. A PR that only mentions an Issue doesn't fix it.
_Avoid_: Ticket, bug

**Stacked PR**:
A PR whose **Target branch** is another PR's branch instead of the default branch; it is stacked on that PR,
and a chain of them is a stack. GitHub ignores "Closes #N" on such a PR, but Tsugiki still counts the Issues
it names.
_Avoid_: Dependent PR, child PR, chained PR

**Origin PR**:
A PR against `main` that fixes (part of) an **Issue**; any **Backports** are made from it.
_Avoid_: Main PR, parent PR, original PR

**Backport**:
A PR that carries an **Origin PR**'s change to a maintenance **Target branch**. It is opened either by
`miss-islington` or by hand, and its title carries `(GH-NNNNN)` pointing at its Origin PR; without that, its
"cherry picked from" line does. Only a **Repository** whose **Conventions** have Backports has them.
_Avoid_: Cherry-pick, child PR

**Bot backport**:
A **Backport** opened by `miss-islington` in which every commit is the bot's, apart from merges of the Target
branch (GitHub's Update branch). It shares its **Origin PR**'s review state instead of having its own.
_Avoid_: Auto backport, clean backport

**Manual backport**:
A **Backport** opened by a person, or a **Bot backport** to which someone else pushed a commit, even an
amended cherry-pick. It is reviewed on its own, because its diff can differ from the Origin PR's.
_Avoid_: Hand backport, conflicted backport

**Target branch**:
The branch a PR merges into: the default branch (`main`), a maintenance branch such as `3.14`, or, for a
**Stacked PR**, another PR's branch.
_Avoid_: Base, version

**Conventions**:
How a **Repository**'s PRs name the **Issues** they fix and the **Origin PRs** their **Backports** come from,
and which bot opens Bot backports. CPython's: the `gh-NNNNN:` title prefix, `(GH-NNNNN)` Backports and
`miss-islington`. Every other Repository starts with GitHub's: "Fixes #N" links and no Backports. The user can
edit them per Repository.
_Avoid_: Rules, repo config, preset

**Needs attention**:
The state of an Issue or PR that is waiting on the user. A PR needs it when it carries a **Review request**,
the user's **Review** of it is a **Stale review**, it is an **Own PR** whose CI failed, or it has **New
activity** and the user either reviewed it or wrote it. An open PR the user has not reviewed is listed but
does not need attention. A colleague's **Draft PR** needs attention only when it carries a Review request. In
a **Maintained repository**, every open PR someone else opened also needs attention until the user merges,
closes or reviews it; **Dependency updates** need it only when one is ready to merge or its CI failed.
An Issue, or a PR's conversation, also needs attention when someone else has posted since the user's **Last
seen** and the user is in the conversation: they opened it, it is assigned to them, they commented in it, or
the new posts mention them. An open Issue also needs attention as "New Issue" when it was created after the
Repository's first sync and the Issue's **Last seen**, if the user authored it or it belongs to a
**Maintained repository**. An Issue the user only follows through a **Filter** or a pin shows its New
activity but does not need attention. Any Issue or PR the user **Marked unseen** needs attention, followed
Issues included. Mark Seen, Archive and Mute acknowledge a Review request, a Stale review and failed CI that
stand on the item: each stops needing attention until something starts it again, a new request, a push that
makes the Review stale again, or a CI run that fails.
_Avoid_: Pending, todo

**Maintained repository**:
A **Repository** the user has marked for triage in its Settings (`maintained = true`), such as their own
projects. There new open Issues from any author need attention, and the user is the one who lands other
people's PRs, not one reviewer among many.
_Avoid_: Own repo, personal project

**Dependency updates**:
The open PRs a dependency bot (dependabot) opened in a **Maintained repository**, shown together as one item
instead of one item each.
_Avoid_: Bumps, bot PRs

**Draft PR**:
A PR its author has marked as not yet ready for review. Its review state is still tracked. When it becomes
ready for review, that counts as **New activity**.
_Avoid_: WIP PR

**Generated file**:
A file that `.gitattributes` on the PR's **Target branch** marks `linguist-generated`, as CPython's
`generated` macro does for Argument Clinic output or `Python/generated_cases.c.h`.
_Avoid_: Autogenerated, derived file

**Viewed**:
A file of a PR the user marked as viewed on github.com or in Tsugiki. GitHub keeps the mark for one head of
the PR: a Viewed file that changes since shows as Changed since viewed until the user marks it again. Tsugiki
reads and changes the mark on GitHub.
_Avoid_: Read, seen

**NEWS entry**:
A `Misc/NEWS.d/next/<section>/*.rst` blurb added by a PR, describing the change for the changelog. A PR can
add several of them, or none.
_Avoid_: Blurb, changelog entry

### Workbench

**Repository**:
A GitHub repository the user works in through Tsugiki, such as `python/cpython`. The user works in one
Repository at a time and switches between them; each has its own **Workbench**, **Filters** and **Pinned
issues**, and nothing is listed across Repositories.
_Avoid_: Project, workspace, repo list

**Mirror**:
Tsugiki's own copy of a **Repository**'s git history, from which it reads diffs and files. When it is first
made, it can borrow objects from a clone the user has.
_Avoid_: Cache, local clone

**Workbench**:
The home list of **Issues** the user is currently following in the current **Repository**: every Issue that a
**Filter** switched on the Workbench reaches, that is a **Pinned issue**, that has an open PR the user holds a
**Review** on, or that **Needs attention**. An Issue being closed on GitHub does not remove it. It is one
list, with no section of its own for the items that wait on nothing.
_Avoid_: Dashboard

**Reach**:
The Issues and PRs Tsugiki keeps ready to open in a **Repository**: their heads in the **Mirror** and their
Conversations read ahead. It is worked out from the **Workbench** and the links between Issues and PRs, never
from the rows the list draws. It holds each Issue and PR on the Workbench in its own right or carrying a
**Review request**, with the Origin PR and the Backports of such a PR, and each Issue one of those fixes,
less each **Muted** item's tree; then each PR that fixes a reached Issue, through the Repository's
**Conventions**, whether open, merged or closed; then each **Backport** whose **Origin PR** is reached, and
the Origin PR of each reached Backport; and no more. So a PR in a Muted tree comes back when it fixes a
reached Issue or shares a reached Backport family. Reach also holds the tree of each Muted item where a
Review request or an assignment to the user stands, acknowledged or not. An **Archived** item stays in it.
An item that only a **Filter** switched off the Workbench finds stays out of it.
_Avoid_: The PRs the user's work reaches

**Filter**:
A saved GitHub search the user defines, such as "PRs I opened" or "a colleague's open PRs". It can match
Issues or PRs. Its "On the Workbench" switch says whether its items go on the **Workbench**, where a
matching PR pulls its **Issue**, and so into **Reach**. A Filter switched off is a view the user
browses: its search still runs, and its view lists what it found. The view lists all the search found, as
a mail client's search finds archived mail: an **Archived** item in its place, marked Archived, and the
**Muted** items and those of **Muted authors** at the end, folded behind a line such as "Show 4 muted". Its
count in the Sidebar leaves both out, and neither goes on the Workbench. Clicking a person's name puts
`is:open author:<login>` in the Inbox's search box, in a Filter's shape: that person's Issues and the
Issues their PRs fix.
_Avoid_: Query, section

**Inbox**:
Every open item of a **Repository** that the user hasn't triaged, as a mail client's inbox holds the mail
not yet filed: each open **Issue** with its PRs under it, merged and closed ones too, grouped as on the
**Workbench**, and each **Standalone PR** with an open PR in its tree on its own, the latest update first. An
item that closes leaves it. A PR that opens on an **Archived** Issue brings the Issue back to it, closed or
not, until the user archives or mutes it. It leaves out the rows **Muted authors** wrote until the user turns
on "Show muted". It starts with the last two days and reads older items from the cache as the user scrolls.
It adds nothing to **Reach**. It is where the user finds an Issue to read, comment on or pin, or a PR to open.
_Avoid_: All issues, Issue browser, backlog

**Peek**:
A popup that shows an Issue or PR from outside the current **Repository**, rendered from the API, with a way
to open it in the browser, or in Tsugiki when its Repository has been added.
_Avoid_: Preview, quick look

**Built-in view**:
A **Workbench** list that Tsugiki defines from its own states, which GitHub search cannot express: Stale
reviews, New activity, Review requests, Archived (everything **Archived**) and Muted (everything **Muted**,
the **Muted authors**, and what they hide), each item with a way to bring it back.
_Avoid_: Smart filter, saved view

**Matched PR**:
A PR inside an **Issue**'s tree that one of the user's **Filters** matched. It is listed first, ahead of the
rest of the tree.
_Avoid_: Hit, result

**Pinned issue**:
An **Issue** the user has explicitly put on the **Workbench** in Tsugiki. It stays there whether or not any
**Filter** matches it. This is unrelated to GitHub's own "pin issue" feature on a repository.
_Avoid_: Watched issue, starred issue, subscribed issue

**Standalone PR**:
A PR that fixes no **Issue**, such as a CPython `skip issue` PR or a dependabot bump. It stands on the
**Workbench** as an item of its own, beside the Issues, instead of being grouped.
_Avoid_: No issue, orphan PR, unlinked PR

**Archived**:
A **Workbench** item (an Issue, a **Standalone PR** or **Dependency updates**) the user has put away until
something new needs their attention there; then it comes back by itself. Like archiving a mail thread,
which a search still finds: each **Filter** that matches it lists it, marked Archived. Archiving marks the
item seen and clears **Marked unseen**, so a reason to **Need attention** that starts after it brings the
item back: New activity that Needs attention, a Review request or a CI failure. New activity that doesn't,
as on an Issue the user only follows, leaves it archived. Mark Unseen on an Archived item unarchives it.
An Issue or a Standalone PR that closes or merges on GitHub, while on the Workbench or in **Reach**, is
Archived by itself, a closed Issue with an open PR too, and nothing is marked seen. A closed item stays
Archived while nothing in its tree Needs attention: it comes back while something does, and goes back to
Archived after Mark Seen. Reopening takes it out of Archived, and so does Unarchive until it closes again.
A PR that opens on an Archived Issue unarchives it, as Unarchive does, and brings it back to the **Inbox**.
The new PR alone doesn't make it Need attention, so it is on the Workbench only if something else puts it
there. A **Backport** carries an older change and brings nothing back.
Kept in Tsugiki only.
_Avoid_: Dismissed, done, snoozed

**Muted**:
A **Workbench** item the user has hidden until they unmute it, whatever happens to it. Muting marks the item
seen, as archiving does. Only someone asking the user by name gets through: a **Review request** or an
assignment to the user that starts after the mute shows the item on the Workbench, marked Muted, while it
stands, and one that stood at the mute keeps it, for a PR, in Review requests. Each **Filter** that matches
the item lists it in a fold at the end of its view, or in its place, marked Muted, while one of those
stands. Kept in Tsugiki only.
_Avoid_: Ignored, blocked

**Muted author**:
A person or bot the user has muted in one **Repository**, usually because their area is outside the user's
interest. Their Issues, **Standalone PRs** and **Standalone Backports** count as **Muted**, those they open
later too, and leave the **Workbench** the same way, with the same exceptions for a Review request or an
assignment to the user. Muting the author marks their open items seen. Tsugiki works this out from the author
and keeps no mute on each item, so unmuting the author brings their items back, and an item muted on its own
stays Muted. Their PRs inside another author's Issue stay as they are, apart from in the **Inbox**. Kept in
Tsugiki only.
_Avoid_: Blocked user, ignored user

### Reviewing

**Review**:
A record that the user looked at a PR as of a specific commit. It is either a review the user submitted on
GitHub (approve, request changes, or comment, line comments included) or a **Local mark**. Plain conversation
comments do not count, and neither does a review that only replies to existing threads.
_Avoid_: Approval, LGTM

**Review checkout**:
A single working tree that Tsugiki owns and switches to the head of whichever PR the user is reviewing, so an
editor can be opened on it. It is never one of the user's own worktrees.
_Avoid_: Sandbox, scratch worktree

**Lookup checkout**:
A second working tree of a **Repository**'s **Mirror**, which Tsugiki moves to the base of whichever PR is on
screen, with the PR's added files, for the language servers and text search to read. Nobody opens it in an
editor, so it moves without asking. It is not the **Review checkout**.
_Avoid_: Base checkout, index checkout

**Definition peek**:
An inline view, opened from a symbol in a diff, of where that symbol is defined at the commit the line comes
from. **Go to definition** opens the same place in full instead.
_Avoid_: Symbol peek, Peek (that word is the popup for an Issue or PR)

**Pending review**:
The user's unsubmitted GitHub review on a PR, holding their draft comments. It is not a **Review** until it is
submitted. Submitting it ends a **Review request** on that PR: Approve, Request changes and Comment count
the same, and a re-request after counts again.
_Avoid_: Draft review, local draft

**Submit**:
A user's act of submitting their **Pending review** on GitHub, as Approve, Request changes or Comment,
with an optional summary. With no Pending review open, a **direct Submit** creates the Review and
submits it in one write. It moves **Last seen** like any accepted write.
_Avoid_: Send review, post review

**Unsent text**:
Text the user typed in a composer that Tsugiki has not yet sent to GitHub. Kept in Tsugiki's database per
**Repository** and composer place so it survives navigation, reload and restart until GitHub accepts it or the
user clears it. A draft is a comment in GitHub's **Pending review**, not Unsent text.
_Avoid_: Draft, local draft

**Local mark**:
A **Review** the user records only inside Tsugiki, without leaving a trace on GitHub.
_Avoid_: Bookmark, seen flag

**Review request**:
A PR where the user is a requested reviewer or an assignee, even a **Bot backport**. It lasts until the user
submits a review on GitHub (a **Local mark** does not end it), and the Review requests view lists it until
then. It counts as **Needs attention** until the user marks the PR seen, archives or mutes it; a request that
comes after counts again.
_Avoid_: Assignment, ping

**Outdated thread**:
A comment thread whose lines no longer exist at the PR's current head. It stays visible together with the code
it was written against, and the user's own unresolved Outdated threads are listed first during a re-review.
_Avoid_: Stale thread, orphaned comment

**Unreviewed**:
The user has not yet reviewed the PR.

**Reviewed**:
The user has reviewed the PR, and the PR has not changed since then.

**Stale review**:
A **Review** taken before the PR's own diff changed in files other than **Generated files**, through new
commits or a rewritten history. A merge from `main`, a rebase that leaves the diff the same, or a change only
to Generated files does not make a review stale. While Tsugiki can't check, as when the mirror isn't cloned
yet, the Review counts as stale too.
_Avoid_: Outdated, dismissed

**Last seen**:
The moment up to which the user has seen a PR or an **Issue**, tracked per PR and per Issue. Mark Seen moves
it to the moment of the item's last sync that the window drew, so a comment that came in while the user read
stays **New activity**. Mark Seen on an Issue moves the Last seen of the Issue and of every PR in its tree; on
a PR, only that PR's. Archive, Mute and Unmute move it too, and an accepted write to GitHub moves it on the
written item alone to the original local submission time and clears **Marked unseen**. Opening an item, in
Tsugiki or on GitHub, and handing a PR to a review tool leave it alone. It never moves back. Beside it,
Tsugiki keeps the moment the user acknowledged the item, which Mark Seen, Archive and Mute move and a write to
GitHub and Unmute leave alone: a **Review request**, a **Stale review** or failed CI that started before it no
longer **Needs attention**.
_Avoid_: Last visited, read

**Marked unseen**:
An Issue or PR the user flagged with Mark Unseen, to come back to it. It **Needs attention** from the moment
of the flag, whatever its activity, until Mark Seen, Archive, Mute or a write to GitHub clears it. Flagging a
PR brings its Issue back with it. Kept in Tsugiki only, per **Repository** and item.
_Avoid_: Unread, flagged, starred, snoozed

**Read-only**:
Tsugiki shows a **Repository** but sends no write to GitHub there, for one of two reasons. The user chose it
for the Repository, which lasts until they choose otherwise. Or the token can't write there: a classic token
without `repo`, or with `public_repo` alone on a private Repository, which lasts until the token changes,
across restarts. It says nothing of the connection, which is **Offline**'s. Comments and reviews can still
be written in the composer and copied to GitHub by hand.
_Avoid_: View-only, guest mode

**Offline**:
GitHub can't be reached, or hasn't answered since it couldn't be. Tsugiki shows what it holds, and what waits
on GitHub, a write included, goes once GitHub answers. Every **Repository** is Offline at once, and none is
**Read-only** for it.
_Avoid_: Disconnected, read-only

**Alert**:
An OS notification that Tsugiki raises for what only the user can unblock: CI finished on an **Own PR**, a
**Review request**, a **Review** on an Own PR, a failed **Bot backport** of the user's **Origin PR**. The user
can turn each kind of Alert off. A missed Alert is found in the **Workbench**, where its item **Needs
attention**.
_Avoid_: Notification (that word means GitHub's notifications)

**Own PR**:
A PR the user authored.
_Avoid_: My PR

**New activity**:
Something that happened on a PR after the user's **Last seen**: commits, comments, or reviews by people other
than the user, a failed **Bot backport**, or a change in CI status on an **Own PR** or a PR the user has a
**Review** on. Other bot activity and label changes do not count. It is reported alongside the review state
and never changes it. A Bot backport has failed when the bot says it could not make it, which counts on the
**Origin PR**, or when its CI fails, which counts on it and on its Origin PR. On an item the user has never
marked seen, only what happened since the **Repository**'s first sync counts. Mark Seen clears it, and
opening the item doesn't.
_Avoid_: Unread, notifications

### Look

**Theme**:
A named set of colours for the whole window, for the light side or the dark side, never both. The window
shows the Theme the settings name, or follows the system and shows the Theme chosen for the side Windows is
on. Tsugiki builds some in, and the user can add their own as files.
_Avoid_: Palette, skin, colour scheme
