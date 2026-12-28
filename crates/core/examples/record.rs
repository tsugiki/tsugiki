//! Record mode (ADR 0009): `npm run record` asks real GitHub the client's read-only queries, with gh's
//! token, and writes the scrubbed answers to `tests/fixtures/github`. Read them before you commit them.
//! `npm run record -- conversation` records only a PR's Conversation.

#![expect(
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    reason = "a developer's command line: a failure should stop it and say why in the terminal"
)]

use std::collections::BTreeSet;
use std::path::Path;

use time::{Duration, OffsetDateTime};
use tsugiki_core::error::Error;
use tsugiki_core::facts::issues::ListedPr;
use tsugiki_core::facts::pull_request_content::{NewThreadStart, NewThreadTarget, Side};
use tsugiki_core::facts::pull_requests::{NodeId, SubmitEvent};
use tsugiki_core::filters::Filter;
use tsugiki_core::github::GitHub;
use tsugiki_core::github::filters::{FilterHitKind, FilterSearch};
use tsugiki_core::github::pull_requests::{PageRequest, PrFetch};
use tsugiki_core::github::record::Recorder;
use tsugiki_core::github::refresh::{ListCheck, ListPlace, PollRequest};
use tsugiki_core::links::{possible_numbers, possible_origin};
use tsugiki_core::repository::RepositoryName;
use tsugiki_core::sync::{FETCH_BATCH, SEARCH_PAGE, WORK_SEARCHES};
use tsugiki_core::token::{TokenFrom, read_token};
use tsugiki_token::Https;

// `WindowIssues.json` and `WindowPullRequests.json` aren't recorded here. A replay answers each page with the
// same recording, so a real page with more to read would never end, and those two hold an empty page by hand.

/// The Repository the first sync's recordings come from, which every signed-in user can read.
const WORK_REPOSITORY: &str = "python/cpython";
/// Tsugiki's own Repository, which proves the REST check on real GitHub. Recordings hold GraphQL only.
const CHECKED_REPOSITORY: &str = "tsugiki/tsugiki";
/// How far back the refresh's recordings look, far enough that CPython has something to list.
const REFRESH_WINDOW: Duration = Duration::days(1);
/// A merged CPython PR with comments, Reviews of each kind and resolved and Outdated threads, for the PR
/// view's Conversation.
const CONVERSATION: u32 = 152_326;
/// A recording's page of a refresh, kept short because each answer goes in the repo.
const REFRESH_PAGE: usize = 10;
const ONLY_PAGE: PageRequest<'static> = PageRequest {
    size: SEARCH_PAGE,
    after: None,
};

#[expect(
    clippy::too_many_lines,
    reason = "each recording the example makes is chosen here, in the order a reader meets them"
)]
fn main() {
    let fixtures = tsugiki_core::testing::recordings();
    let token = read_token(TokenFrom::LIVE).expect("read the token");
    let scout = GitHub::new(
        Box::new(Https::new()),
        read_token(TokenFrom::LIVE).expect("read the token"),
    );
    let writes = std::env::args().nth(1);
    if writes.as_deref() == Some("review-threads") {
        record_review_threads(&fixtures, &scout);
        println!("Recorded to {}", fixtures.display());
        return;
    }
    if writes.as_deref() == Some("submit-review") {
        record_submit_review(&fixtures, &scout);
        println!("Recorded to {}", fixtures.display());
        return;
    }
    if writes.as_deref() == Some("direct-submit") {
        record_direct_submit(&fixtures, &scout);
        println!("Recorded to {}", fixtures.display());
        return;
    }
    if writes.as_deref() == Some("discard-review") {
        record_discard_review(&fixtures, &scout);
        println!("Recorded to {}", fixtures.display());
        return;
    }
    if writes.as_deref() == Some("edit-draft") {
        record_edit_draft(&fixtures, &scout);
        println!("Recorded to {}", fixtures.display());
        return;
    }
    if writes.as_deref() == Some("edit-posted") {
        record_edit_posted(&fixtures, &scout);
        println!("Recorded to {}", fixtures.display());
        return;
    }
    if writes.as_deref() == Some("edit-submitted") {
        record_edit_submitted(&fixtures, &scout);
        println!("Recorded to {}", fixtures.display());
        return;
    }
    if writes.as_deref() == Some("edit-item") {
        record_edit_item(&fixtures, &scout);
        println!("Recorded to {}", fixtures.display());
        return;
    }
    if writes.as_deref() == Some("comment-now") {
        record_comment_now(&fixtures, &scout);
        println!("Recorded to {}", fixtures.display());
        return;
    }
    if matches!(
        writes.as_deref(),
        Some("conversation-comment" | "thread-resolution" | "file-viewed")
    ) {
        let viewer = scout.viewer().expect("ask GitHub who the user is");
        let recorder = Recorder::writes_only(
            Box::new(Https::new()),
            fixtures.clone(),
            viewer.login.as_str(),
        );
        let github = GitHub::new(Box::new(recorder), token);
        let name = writes.as_deref().unwrap_or_default();
        let scratch = tsugiki_test_git::temp_path(&format!("scratchpad/record-{name}"));
        std::fs::create_dir_all(&scratch).expect("create the recording scratch folder");
        let db = scratch.join("tsugiki.db");
        match name {
            "conversation-comment" => {
                tsugiki_core::session::write::record_fixture_comment(&github, &db)
                    .expect("post a comment on the write fixture PR");
            }
            "file-viewed" => {
                tsugiki_core::session::write::record_fixture_file_viewed(&github, &db)
                    .expect("mark and unmark a file Viewed on the write fixture PR");
            }
            _ => {
                tsugiki_core::session::write::record_fixture_thread_resolution(&github, &db)
                    .expect("resolve and unresolve a thread on the write fixture PR");
            }
        }
        println!("Recorded to {}", fixtures.display());
        return;
    }
    let recorder = Recorder::new(Box::new(Https::new()), fixtures.clone());
    let github = GitHub::new(Box::new(recorder), token);
    if std::env::args().nth(1).as_deref() == Some("conversation") {
        record_a_conversation(&github);
        println!("Recorded to {}", fixtures.display());
        return;
    }
    let viewer = github.viewer().expect("ask GitHub who the user is");
    println!("Recording as {}", viewer.login.as_str());
    let repository = RepositoryName::parse(WORK_REPOSITORY).expect("a Repository's name");
    record_a_refresh(&github, &repository);
    record_first_sync(&github, &scout);
    check_a_list(&scout);
    println!("Recorded to {}", fixtures.display());
}

/// Records review thread writes on the fixture PR: a reply that starts a Pending review, then new threads
/// on a line, a range and a file into it, and a reply that joins it. The Pending review and the new threads
/// stay on GitHub until someone discards them there.
#[expect(
    clippy::too_many_lines,
    reason = "the reply, the threads it starts, and the reply that joins them are one recording in order"
)]
fn record_review_threads(fixtures: &Path, scout: &GitHub) {
    let repository = RepositoryName::parse("tsugiki/tsugiki").expect("a Repository's name");
    let head = scout
        .pull_request_content(&repository, 1173)
        .expect("read the fixture PR")
        .content
        .head
        .expect("the fixture PR has a head");
    let viewer = scout.viewer().expect("ask GitHub who the user is");
    let path = "test-fixture.txt".to_owned();
    let github = |scenario: &str| {
        let recorder = Recorder::writes_only(
            Box::new(Https::new()),
            fixtures.join("pr-1173").join(scenario),
            viewer.login.as_str(),
        );
        GitHub::new(
            Box::new(recorder),
            read_token(TokenFrom::LIVE).expect("read the token"),
        )
    };
    let db = |scenario: &str| {
        let scratch =
            tsugiki_test_git::temp_path(&format!("scratchpad/record-review-threads-{scenario}"));
        std::fs::create_dir_all(&scratch).expect("create the recording scratch folder");
        scratch.join("tsugiki.db")
    };

    tsugiki_core::session::write::record_fixture_review_reply(
        &github("reply-start"),
        &db("reply-start"),
        "Fixture reply starting a pending review.",
    )
    .expect("reply starting a pending review on the write fixture PR");

    let single = NewThreadTarget::Line {
        path: path.clone(),
        side: Side::Right,
        line: 1,
        start: None,
        head: head.clone(),
    };
    tsugiki_core::session::write::record_fixture_review_thread(
        &github("thread-single-line"),
        &db("thread-single-line"),
        (single, "Fixture thread on a single line."),
    )
    .expect("post a single-line thread on the write fixture PR");

    // The fixture PR adds test-fixture.txt only, so its hunk has RIGHT lines alone here. A mixed-side
    // recording needs a fixture hunk whose LEFT and RIGHT lines both exist.
    let range = NewThreadTarget::Line {
        path: path.clone(),
        side: Side::Right,
        line: 3,
        start: Some(NewThreadStart {
            side: Side::Right,
            line: 1,
        }),
        head: head.clone(),
    };
    tsugiki_core::session::write::record_fixture_review_thread(
        &github("thread-range"),
        &db("thread-range"),
        (range, "Fixture thread on a range."),
    )
    .expect("post a range thread on the write fixture PR");

    let file = NewThreadTarget::File { path };
    tsugiki_core::session::write::record_fixture_review_thread(
        &github("thread-file"),
        &db("thread-file"),
        (file, "Fixture thread on a file."),
    )
    .expect("post a file thread on the write fixture PR");

    tsugiki_core::session::write::record_fixture_review_reply(
        &github("reply-pending"),
        &db("reply-pending"),
        "Fixture reply joining the pending review.",
    )
    .expect("reply in the pending review on the write fixture PR");
}

/// Records a Submit of the fixture PR's Pending review for each choice (#402). Recording starts a
/// Pending review on github.com, or with the draft threads `record-review-threads` left there; each
/// submit consumes it, so start a new one (a thread write) between recordings, which this command's
/// output says when none is there.
fn record_submit_review(fixtures: &Path, scout: &GitHub) {
    let viewer = scout.viewer().expect("ask GitHub who the user is");
    let github = |scenario: &str| {
        let recorder = Recorder::writes_only(
            Box::new(Https::new()),
            fixtures.join("pr-1173").join(scenario),
            viewer.login.as_str(),
        );
        GitHub::new(
            Box::new(recorder),
            read_token(TokenFrom::LIVE).expect("read the token"),
        )
    };
    let db = |scenario: &str| {
        let scratch = tsugiki_test_git::temp_path(&format!("scratchpad/record-submit-{scenario}"));
        std::fs::create_dir_all(&scratch).expect("create the recording scratch folder");
        scratch.join("tsugiki.db")
    };

    for (scenario, event, body) in [
        ("submit-approve", SubmitEvent::Approve, None),
        (
            "submit-comment",
            SubmitEvent::Comment,
            Some("Fixture comment."),
        ),
        (
            "submit-request-changes",
            SubmitEvent::RequestChanges,
            Some("Fixture changes requested."),
        ),
    ] {
        match tsugiki_core::session::write::record_fixture_submit(
            &github(scenario),
            &db(scenario),
            (event, body),
        ) {
            Ok(()) => println!("Recorded {scenario}"),
            Err(problem) => {
                println!(
                    "Skipped {scenario}: {}. Start a Pending review on the fixture PR first.",
                    problem.message
                );
            }
        }
    }
}

/// Records a direct Submit (#1308, #1315): a new Review submitted in one write, with no Pending
/// review. The Approve goes to an open Dependabot PR in `sergey-miryanov/gcmon`, since GitHub
/// refuses an Approve on the maintainer's own fixture PR. The maintainer makes sure GitHub shows
/// no Pending review of theirs on that PR first.
fn record_direct_submit(fixtures: &Path, scout: &GitHub) {
    let viewer = scout.viewer().expect("ask GitHub who the user is");
    let recorder = Recorder::writes_only(
        Box::new(Https::new()),
        fixtures.join("pr-1173").join("direct-submit-approve"),
        viewer.login.as_str(),
    );
    let github = GitHub::new(
        Box::new(recorder),
        read_token(TokenFrom::LIVE).expect("read the token"),
    );
    let scratch = tsugiki_test_git::temp_path("scratchpad/record-direct-submit-approve");
    std::fs::create_dir_all(&scratch).expect("create the recording scratch folder");
    match tsugiki_core::session::write::record_fixture_direct_submit(
        &github,
        &scratch.join("tsugiki.db"),
        (SubmitEvent::Approve, None),
    ) {
        Ok(()) => println!("Recorded direct-submit-approve"),
        Err(problem) => {
            println!(
                "Skipped direct-submit-approve: {}. Make sure no Pending review is open on the \
                 recording PR.",
                problem.message
            );
        }
    }
}

/// Records a Discard of the fixture PR's Pending review (#416). The maintainer starts a Pending
/// review on github.com first.
fn record_discard_review(fixtures: &Path, scout: &GitHub) {
    let viewer = scout.viewer().expect("ask GitHub who the user is");
    let recorder = Recorder::writes_only(
        Box::new(Https::new()),
        fixtures.join("pr-1173").join("discard-review"),
        viewer.login.as_str(),
    );
    let github = GitHub::new(
        Box::new(recorder),
        read_token(TokenFrom::LIVE).expect("read the token"),
    );
    let scratch = tsugiki_test_git::temp_path("scratchpad/record-discard-review");
    std::fs::create_dir_all(&scratch).expect("create the recording scratch folder");
    match tsugiki_core::session::write::record_fixture_discard(&github, &scratch.join("tsugiki.db"))
    {
        Ok(()) => println!("Recorded discard-review"),
        Err(problem) => {
            println!(
                "Skipped discard-review: {}. Start a Pending review on the fixture PR first.",
                problem.message
            );
        }
    }
}

/// Records an edit of a draft in the fixture PR's Pending review (#417). The maintainer starts a
/// Pending review with a draft on github.com first.
fn record_edit_draft(fixtures: &Path, scout: &GitHub) {
    let viewer = scout.viewer().expect("ask GitHub who the user is");
    let recorder = Recorder::writes_only(
        Box::new(Https::new()),
        fixtures.join("pr-1173").join("edit-draft"),
        viewer.login.as_str(),
    );
    let github = GitHub::new(
        Box::new(recorder),
        read_token(TokenFrom::LIVE).expect("read the token"),
    );
    let scratch = tsugiki_test_git::temp_path("scratchpad/record-edit-draft");
    std::fs::create_dir_all(&scratch).expect("create the recording scratch folder");
    match tsugiki_core::session::write::record_fixture_edit_draft(
        &github,
        &scratch.join("tsugiki.db"),
    ) {
        Ok(()) => println!("Recorded edit-draft"),
        Err(problem) => {
            println!(
                "Skipped edit-draft: {}. Add a draft to the fixture PR's Pending review first.",
                problem.message
            );
        }
    }
}

/// Records an edit of a posted Conversation comment on the fixture PR (#1327, #1329). Each run edits
/// the viewer's first Conversation comment among the last 30 the read returned to "Fixture edited
/// comment."; the maintainer runs it once, and deleting the comment's text afterwards is on
/// github.com.
fn record_edit_posted(fixtures: &Path, scout: &GitHub) {
    let viewer = scout.viewer().expect("ask GitHub who the user is");
    let recorder = Recorder::writes_only(
        Box::new(Https::new()),
        fixtures.join("pr-1173").join("edit-posted"),
        viewer.login.as_str(),
    );
    let github = GitHub::new(
        Box::new(recorder),
        read_token(TokenFrom::LIVE).expect("read the token"),
    );
    let scratch = tsugiki_test_git::temp_path("scratchpad/record-edit-posted");
    std::fs::create_dir_all(&scratch).expect("create the recording scratch folder");
    match tsugiki_core::session::write::record_fixture_edit_posted(
        &github,
        &scratch.join("tsugiki.db"),
    ) {
        Ok(()) => println!("Recorded edit-posted"),
        Err(problem) => {
            println!(
                "Skipped edit-posted: {}. Post a Conversation comment on the fixture PR first.",
                problem.message
            );
        }
    }
}

/// Records an edit of a submitted review comment on the fixture PR (#1327, #1329). Each run edits
/// the viewer's first submitted review comment among the last 100 Reviews and last 100 threads the
/// read returned to "Fixture edited submitted comment."; the maintainer runs it once, and deleting
/// the comment's text afterwards is on github.com.
fn record_edit_submitted(fixtures: &Path, scout: &GitHub) {
    let viewer = scout.viewer().expect("ask GitHub who the user is");
    let recorder = Recorder::writes_only(
        Box::new(Https::new()),
        fixtures.join("pr-1173").join("edit-submitted"),
        viewer.login.as_str(),
    );
    let github = GitHub::new(
        Box::new(recorder),
        read_token(TokenFrom::LIVE).expect("read the token"),
    );
    let scratch = tsugiki_test_git::temp_path("scratchpad/record-edit-submitted");
    std::fs::create_dir_all(&scratch).expect("create the recording scratch folder");
    match tsugiki_core::session::write::record_fixture_edit_submitted(
        &github,
        &scratch.join("tsugiki.db"),
    ) {
        Ok(()) => println!("Recorded edit-submitted"),
        Err(problem) => {
            println!(
                "Skipped edit-submitted: {}. Submit a review comment on the fixture PR first.",
                problem.message
            );
        }
    }
}

/// Records an edit of the fixture PR's title and description (#1328), changing both and putting them
/// back, so the fixture PR reads as it did.
fn record_edit_item(fixtures: &Path, scout: &GitHub) {
    let viewer = scout.viewer().expect("ask GitHub who the user is");
    let recorder = Recorder::writes_only(
        Box::new(Https::new()),
        fixtures.join("pr-1173").join("edit-item"),
        viewer.login.as_str(),
    );
    let github = GitHub::new(
        Box::new(recorder),
        read_token(TokenFrom::LIVE).expect("read the token"),
    );
    let scratch = tsugiki_test_git::temp_path("scratchpad/record-edit-item");
    std::fs::create_dir_all(&scratch).expect("create the recording scratch folder");
    match tsugiki_core::session::write::record_fixture_edit_item(
        &github,
        scout,
        &scratch.join("tsugiki.db"),
    ) {
        Ok(()) => println!("Recorded edit-item"),
        Err(problem) => println!("Skipped edit-item: {}.", problem.message),
    }
}

/// Records a Comment now thread on the fixture PR (#419). The maintainer makes sure GitHub shows no
/// Pending review of theirs on the fixture PR first; the submitted Review and its thread stay there.
fn record_comment_now(fixtures: &Path, scout: &GitHub) {
    let repository = RepositoryName::parse("tsugiki/tsugiki").expect("a Repository's name");
    let head = scout
        .pull_request_content(&repository, 1173)
        .expect("read the fixture PR")
        .content
        .head
        .expect("the fixture PR has a head");
    let viewer = scout.viewer().expect("ask GitHub who the user is");
    let recorder = Recorder::writes_only(
        Box::new(Https::new()),
        fixtures.join("pr-1173").join("comment-now"),
        viewer.login.as_str(),
    );
    let github = GitHub::new(
        Box::new(recorder),
        read_token(TokenFrom::LIVE).expect("read the token"),
    );
    let scratch = tsugiki_test_git::temp_path("scratchpad/record-comment-now");
    std::fs::create_dir_all(&scratch).expect("create the recording scratch folder");
    let target = NewThreadTarget::Line {
        path: "test-fixture.txt".to_owned(),
        side: Side::Right,
        line: 1,
        start: None,
        head,
    };
    tsugiki_core::session::write::record_fixture_comment_now(
        &github,
        &scratch.join("tsugiki.db"),
        (target, "Fixture comment now, single line."),
    )
    .expect("comment now on the write fixture PR");
}

/// Reads the Conversation of a CPython PR, with its Reviews and their threads.
fn record_a_conversation(github: &GitHub) {
    let repository = RepositoryName::parse(WORK_REPOSITORY).expect("a Repository's name");
    let content = github
        .pull_request_content(&repository, CONVERSATION)
        .expect("read a PR's Conversation")
        .content;
    println!(
        "PR #{CONVERSATION}'s Conversation has {} comments and {} Reviews",
        content.conversation.comments.len(),
        content.reviews.len()
    );
}

/// Asks for the list's tag and asks again with it, which real GitHub answers with a 304.
fn check_a_list(scout: &GitHub) {
    let repository = RepositoryName::parse(CHECKED_REPOSITORY).expect("a Repository's name");
    let Ok(ListCheck::Moved(Some(tag))) = scout.check_list(&repository, None) else {
        panic!("GitHub gave {CHECKED_REPOSITORY}'s list no tag");
    };
    assert_eq!(
        scout.check_list(&repository, Some(&tag)),
        Ok(ListCheck::Same)
    );
    println!("A list check with its tag answered 304");
}

/// One poll with both starter Filters, a fetch of what it found changed, and a probe of those PRs.
fn record_a_refresh(github: &GitHub, repository: &RepositoryName) {
    let starters = Filter::starters();
    let filters: Vec<_> = starters.into_iter().map(|filter| filter.query).collect();
    let start = ListPlace::Next(None);
    // A later page carries no searches, and GitHub refuses a query with a variable it doesn't use. The poll
    // below overwrites this recording.
    let no_searches = PollRequest {
        since: OffsetDateTime::now_utc() - REFRESH_WINDOW,
        issues: &start,
        pull_requests: &start,
        filters: &[],
        size: REFRESH_PAGE,
    };
    let proved = github
        .poll_repository(repository, &no_searches)
        .expect("poll with no searches");
    println!(
        "A poll with no searches found {} PRs",
        proved.pull_requests.len()
    );
    let asked = PollRequest {
        since: OffsetDateTime::now_utc() - REFRESH_WINDOW,
        issues: &start,
        pull_requests: &start,
        filters: &filters,
        size: REFRESH_PAGE,
    };
    let poll = github
        .poll_repository(repository, &asked)
        .expect("poll the Repository");
    println!(
        "A poll found {} Issues and {} PRs",
        poll.issues.len(),
        poll.pull_requests.len()
    );
    let ids: Vec<NodeId> = poll.pull_requests.iter().map(|pr| pr.id.clone()).collect();
    let numbers: Vec<u32> = poll.pull_requests.iter().map(|pr| pr.number).collect();
    let changed = github
        .fetch_pull_requests(PrFetch::Changed, &ids, REFRESH_PAGE)
        .expect("fetch what changed");
    println!(
        "{} PRs in the batch of changes",
        changed.pull_requests.len()
    );
    let checked = github
        .probe_pull_requests(repository, &numbers, REFRESH_PAGE)
        .expect("probe those PRs");
    println!("{} PRs probed", checked.probes.len());
}

/// One page of each search, one batch of what they found, one batch of the Issues those PRs name, and one of
/// those Issues' trees. Each recording holds one answer, so more pages would only keep the last.
fn record_first_sync(github: &GitHub, scout: &GitHub) {
    let repository = RepositoryName::parse(WORK_REPOSITORY).expect("a Repository's name");
    let checked = github
        .check_repository(&repository, OffsetDateTime::now_utc().date())
        .expect("check the Repository");
    println!("{} has {} open PRs", checked.name, checked.counts.open_prs);
    let mut ids = Vec::new();
    let first_page = PageRequest {
        size: SEARCH_PAGE,
        after: None,
    };
    for search in &WORK_SEARCHES {
        let page = github
            .search_pull_requests(search, &repository, first_page)
            .expect("search for the user's work");
        println!("{} IDs on the first page of a search", page.ids.len());
        for id in page.ids {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    let mut named = BTreeSet::new();
    record_a_filter(github, &repository, &mut ids, &mut named);
    let batch = github
        .fetch_pull_requests(PrFetch::Work, &ids, FETCH_BATCH)
        .expect("fetch the user's PRs");
    println!("{} PRs in the batch", batch.pull_requests.len());
    for pull_request in &batch.pull_requests {
        named.extend(possible_numbers(pull_request, &repository));
    }
    let numbers: Vec<u32> = named.into_iter().collect();
    if numbers.is_empty() {
        println!("Those PRs name no Issues, so FetchIssues.json stays as it was");
        return;
    }
    let issues = github
        .fetch_issues(&repository, &numbers, FETCH_BATCH)
        .expect("fetch the Issues the PRs name");
    println!(
        "{} Issues of {} numbers asked for",
        issues.issues.len(),
        issues.asked_for
    );
    let work: BTreeSet<u32> = batch.pull_requests.iter().map(|pr| pr.number).collect();
    let shown: Vec<u32> = issues.issues.iter().map(|issue| issue.number).collect();
    let references = github
        .fetch_issue_references(&repository, &shown, FETCH_BATCH)
        .expect("read the cross-references of the Issues the PRs name");
    println!(
        "{} Issues' cross-references read",
        references.references.len()
    );
    let chosen = issue_with_a_backport(scout, &repository, shown, &work)
        .expect("look for an Issue with a Backport");
    let Some(issue) = chosen else {
        println!("No Issue has a Backport on one page, so the tree's recordings stay as they were");
        return;
    };
    record_a_tree(github, &repository, issue, &work).expect("record an Issue's tree");
}

/// The first page of the first starter Filter. Each Filter replays this one answer.
fn record_a_filter(
    github: &GitHub,
    repository: &RepositoryName,
    ids: &mut Vec<NodeId>,
    named: &mut BTreeSet<u32>,
) {
    let starters = Filter::starters();
    let starter = starters.first().expect("a starter Filter");
    let search = FilterSearch {
        query: &starter.query,
        created: None,
        since: None,
        page: ONLY_PAGE,
    };
    let page = github
        .search_filter(repository, &search)
        .expect("search a starter Filter");
    println!("{} items of {} in a Filter", page.hits.len(), page.total);
    for hit in page.hits {
        match hit.kind {
            FilterHitKind::Issue => named.extend([hit.number]),
            FilterHitKind::PullRequest(id) => {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
    }
}

/// The first Issue whose cross-references fit on one page and list a Backport. Replay answers every Issue
/// with one recorded page, so that page has to be the last, or a replayed sync would ask for the next one
/// forever. This asks through `scout`, which records nothing, so an Issue it passes over leaves no recording
/// behind.
fn issue_with_a_backport(
    scout: &GitHub,
    repository: &RepositoryName,
    shown: Vec<u32>,
    work: &BTreeSet<u32>,
) -> Result<Option<u32>, Error> {
    for issue in shown {
        let page = scout.fetch_cross_references(repository, issue, ONLY_PAGE)?;
        let ids = new_ids(page.listed, work);
        if page.next.is_some() || ids.is_empty() {
            continue;
        }
        let tree = scout.fetch_pull_requests(PrFetch::Tree, &ids, FETCH_BATCH)?;
        if tree
            .pull_requests
            .iter()
            .any(|pr| possible_origin(pr).is_some())
        {
            return Ok(Some(issue));
        }
    }
    Ok(None)
}

/// The IDs of the PRs in `listed` outside `work`, each once.
fn new_ids(listed: Vec<ListedPr>, work: &BTreeSet<u32>) -> Vec<NodeId> {
    let mut seen = work.clone();
    listed
        .into_iter()
        .filter(|pr| seen.insert(pr.number))
        .map(|pr| pr.id)
        .collect()
}

/// `issue`'s cross-references, the first batch of its tree and the Origin PRs that batch is missing.
fn record_a_tree(
    github: &GitHub,
    repository: &RepositoryName,
    issue: u32,
    work: &BTreeSet<u32>,
) -> Result<(), Error> {
    let page = github.fetch_cross_references(repository, issue, ONLY_PAGE)?;
    let ids = new_ids(page.listed, work);
    let tree = github.fetch_pull_requests(PrFetch::Tree, &ids, FETCH_BATCH)?;
    println!(
        "{} PRs in the tree of Issue {issue}",
        tree.pull_requests.len()
    );
    let origins: BTreeSet<u32> = tree
        .pull_requests
        .iter()
        .filter_map(possible_origin)
        .collect();
    let held: BTreeSet<u32> = tree.pull_requests.iter().map(|pr| pr.number).collect();
    for origin in origins
        .difference(&held)
        .filter(|number| !work.contains(number))
    {
        let answer = github.fetch_origin_pull_request(repository, *origin)?;
        println!(
            "Origin PR {origin}: found {}",
            answer.pull_request.is_some()
        );
    }
    Ok(())
}
