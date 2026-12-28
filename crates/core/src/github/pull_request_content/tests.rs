use std::fmt::Write as _;

use serde_json::{Value, json};

use super::*;
use crate::error::ErrorKind;
use crate::facts::issue_content::HiddenReason;
use crate::facts::pull_request_content::{
    CodeRow, NewThreadStart, ThreadAction, ThreadPermissions, ThreadState,
};
use crate::github::replay::Replayer;
use crate::github::testing::{
    RATE_LIMIT, Scripted, WrittenThread, answer, files_page, github, page_info, pr_content,
    pr_node, pull_request_answer, read_back_threads_page, stamp_line_comment, written_comment,
    written_thread,
};
use crate::github::{Reply, Unreachable};
use crate::login::Login;
use crate::testing::{cpython, moment};

/// The shared Markdown normalization cases agree with `normalized_markdown` (#417).
#[test]
fn markdown_normalization_matches_the_shared_cases() {
    let cases: Vec<(String, String)> = serde_json::from_str(include_str!(
        "../../../../../ui/src/lib/testing/markdown-normalization.json"
    ))
    .unwrap();
    for (text, expected) in cases {
        assert_eq!(normalized_markdown(&text), expected, "{text:?}");
    }
}

/// A Review as GitHub answers with it.
fn review(id: &str, state: &str, at: &str, body_html: &str) -> Value {
    json!({
        "id": id,
        "author": { "login": "some-reviewer" },
        "state": state,
        "submittedAt": at,
        "bodyHTML": body_html,
        "isMinimized": false,
        "minimizedReason": null,
        "commit": { "oid": "0123abcdef0123abcdef0123abcdef0123abcdef" },
    })
}

/// A thread on line `line` of `Lib/ast.py` at the head, started by Review `review`, with `comments` in all
/// and its first one read.
fn thread(review: &str, line: u32, words: &str, comments: u32) -> Value {
    json!({
        "id": format!("T{line}"),
        "path": "Lib/ast.py",
        "line": line,
        "originalLine": line,
        "diffSide": "RIGHT",
        "subjectType": "LINE",
        "isResolved": false,
        "isOutdated": false,
        "comments": { "totalCount": comments, "nodes": [comment(review, words)] },
    })
}

/// A comment in a thread, as GitHub answers with it.
fn comment(review: &str, words: &str) -> Value {
    json!({
        "pullRequestReview": { "id": review },
        "author": { "login": "some-reviewer" },
        "createdAt": "2026-11-04T10:00:00Z",
        "bodyHTML": format!("<p>{words}</p>"),
        "bodyText": words,
        "isMinimized": false,
        "minimizedReason": null,
        "diffHunk": HUNK,
    })
}

/// The hunk GitHub stores with each comment in [`thread`]'s threads.
const HUNK: &str = "@@ -1,2 +1,2 @@\n x = 1\n-y = 2\n+y = 3";

/// The comment `comment` reads as, by `some-reviewer`.
fn read_comment(words: &str) -> ThreadComment {
    ThreadComment {
        id: None,
        comment: Comment {
            author: Some(Login::new("some-reviewer")),
            created_at: moment("2026-11-04T10:00:00Z"),
            body_html: format!("<p>{words}</p>"),
            hidden: None,
        },
        submission: Submission::Submitted,
        body: String::new(),
        draft: None,
        posted: None,
        words: first_words(words),
    }
}

/// Tsugiki's read of a PR with these comments, Reviews and threads.
fn read(comments: Value, reviews: (u32, Value), threads: Value) -> PullRequestContent {
    let pr = pr_content(&json!({
        "comments": { "totalCount": comments.as_array().unwrap().len(), "nodes": comments },
        "reviews": { "totalCount": reviews.0, "nodes": reviews.1 },
        "reviewThreads": { "nodes": threads },
        "headRefOid": "0123abcdef0123abcdef0123abcdef0123abcdef",
    }));
    let (script, _asked) = Scripted::new(vec![pull_request_answer(pr, RATE_LIMIT)]);
    github(script)
        .pull_request_content(&cpython(), 7)
        .unwrap()
        .content
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn reviews_read_oldest_first_each_with_the_threads_it_started() {
    let content = read(
        json!([]),
        (
            2,
            json!([
                review("R2", "APPROVED", "2026-11-04T12:00:00Z", "<p>Thanks</p>"),
                review(
                    "R1",
                    "CHANGES_REQUESTED",
                    "2026-11-04T10:00:00Z",
                    "<p>Some notes</p>"
                ),
            ]),
        ),
        json!([
            thread("R1", 12, "Why not a set?\nIt reads better.", 3),
            null,
            thread("R1", 40, "Typo", 1),
        ]),
    );

    let states: Vec<ReviewState> = content.reviews.iter().map(|review| review.state).collect();
    assert_eq!(
        states,
        [ReviewState::ChangesRequested, ReviewState::Approved]
    );
    let first = &content.reviews[0];
    assert_eq!(first.author, Some(Login::new("some-reviewer")));
    assert_eq!(first.submitted_at, moment("2026-11-04T10:00:00Z"));
    assert_eq!(
        first.commit.as_ref().map(CommitSha::as_str),
        Some("0123abcdef0123abcdef0123abcdef0123abcdef")
    );
    assert_eq!(
        first.threads,
        [
            ThreadLine {
                id: ThreadId::new("T12"),
                path: "Lib/ast.py".to_owned(),
                opening: Opening::Words {
                    words: "Why not a set?".to_owned()
                },
                opening_comment: Some(read_comment("Why not a set?\nIt reads better.")),
                replies: 2,
                resolution: Resolution::Open,
                anchor: Anchor::Current,
                action: None,
                permissions: ThreadPermissions::default(),
                subject: Subject::Line {
                    side: Side::Right,
                    line: Some(12),
                    original: Some(12),
                    start: None,
                },
                comments: vec![read_comment("Why not a set?\nIt reads better.")],
                hunk: DiffHunk::parse(HUNK),
                line_check: None,
            },
            ThreadLine {
                id: ThreadId::new("T40"),
                path: "Lib/ast.py".to_owned(),
                opening: Opening::Words {
                    words: "Typo".to_owned()
                },
                opening_comment: Some(read_comment("Typo")),
                replies: 0,
                resolution: Resolution::Open,
                anchor: Anchor::Current,
                action: None,
                permissions: ThreadPermissions::default(),
                subject: Subject::Line {
                    side: Side::Right,
                    line: Some(40),
                    original: Some(40),
                    start: None,
                },
                comments: vec![read_comment("Typo")],
                hunk: DiffHunk::parse(HUNK),
                line_check: None,
            },
        ]
    );
    assert_eq!(content.reviews[1].threads.len(), 0);
    assert_eq!(content.earlier_reviews, 0);
    assert_eq!(
        content.head.as_ref().map(CommitSha::as_str),
        Some("0123abcdef0123abcdef0123abcdef0123abcdef"),
        "the threads' lines count in this head"
    );
    assert_eq!(first.threads[0].later_comments(), 2);
    assert_eq!(first.threads[1].later_comments(), 0);
}

#[test]
fn each_review_and_thread_comment_keeps_githubs_number_for_it() {
    let mut notes = review("R1", "COMMENTED", "2026-11-04T10:00:00Z", "<p>Notes</p>");
    notes["fullDatabaseId"] = json!("5481796336");
    let mut asked = thread("R1", 12, "Why not a set?", 2);
    asked["comments"]["nodes"] = json!([comment("R1", "Why not a set?"), comment("R2", "Order")]);
    asked["comments"]["nodes"][0]["fullDatabaseId"] = json!("4224108382");
    asked["comments"]["nodes"][1]["fullDatabaseId"] = Value::Null;

    let content = read(
        json!([]),
        (
            2,
            json!([notes, review("R2", "APPROVED", "2026-11-04T12:00:00Z", "")]),
        ),
        json!([asked]),
    );

    let numbers: Vec<Option<ReviewId>> = content.reviews.iter().map(|review| review.id).collect();
    assert_eq!(numbers, [Some(ReviewId::new(5_481_796_336)), None]);
    let comments = &content.reviews[0].threads[0].comments;
    let numbers: Vec<Option<ThreadCommentId>> = comments.iter().map(|comment| comment.id).collect();
    assert_eq!(numbers, [Some(ThreadCommentId::new(4_224_108_382)), None]);
}

#[test]
fn a_thread_holds_its_replies_from_other_reviews_and_its_side() {
    let mut on_the_base = thread("R1", 5, "Why remove this?", 3);
    on_the_base["diffSide"] = json!("LEFT");
    on_the_base["comments"]["nodes"] = json!([
        comment("R1", "Why remove this?"),
        comment("R2", "It was dead code"),
        null,
    ]);
    on_the_base["comments"]["nodes"][1]["isMinimized"] = json!(true);
    on_the_base["comments"]["nodes"][1]["minimizedReason"] = json!("resolved");

    let content = read(
        json!([]),
        (
            1,
            json!([review("R1", "COMMENTED", "2026-11-04T10:00:00Z", "")]),
        ),
        json!([on_the_base]),
    );

    let thread = &content.reviews[0].threads[0];
    assert_eq!(
        thread.subject,
        Subject::Line {
            side: Side::Left,
            line: Some(5),
            original: Some(5),
            start: None,
        }
    );
    let mut reply = read_comment("It was dead code");
    reply.comment.hidden = Some(HiddenReason::Resolved);
    assert_eq!(
        thread.comments,
        [read_comment("Why remove this?"), reply],
        "a reply belongs to the thread, not to the Review that wrote it"
    );
    assert_eq!(thread.later_comments(), 1);
}

#[test]
fn a_bare_approval_stays_and_a_review_that_only_replied_goes() {
    let content = read(
        json!([]),
        (
            5,
            json!([
                review("R1", "APPROVED", "2026-11-04T10:00:00Z", ""),
                review("R2", "COMMENTED", "2026-11-04T11:00:00Z", ""),
                review("R3", "PENDING", "2026-11-04T12:00:00Z", "<p>Draft</p>"),
            ]),
        ),
        json!([]),
    );

    let states: Vec<ReviewState> = content.reviews.iter().map(|review| review.state).collect();
    assert_eq!(states, [ReviewState::Approved]);
    assert_eq!(content.earlier_reviews, 2, "5 Reviews, 3 of them read");
}

#[test]
fn a_hidden_comment_review_or_thread_says_why() {
    let mut hidden_review = review("R1", "COMMENTED", "2026-11-04T10:00:00Z", "<p>Spam</p>");
    hidden_review["isMinimized"] = json!(true);
    hidden_review["minimizedReason"] = json!("spam");
    let mut hidden_thread = thread("R1", 3, "Buy now", 1);
    hidden_thread["comments"]["nodes"][0]["isMinimized"] = json!(true);
    hidden_thread["comments"]["nodes"][0]["minimizedReason"] = json!("off-topic");
    let comments = json!([
        { "author": null, "createdAt": "2026-11-04T09:00:00Z", "bodyHTML": "<p>Old</p>",
          "isMinimized": true, "minimizedReason": "OUTDATED" },
        { "author": null, "createdAt": "2026-11-04T09:30:00Z", "bodyHTML": "<p>Hm</p>",
          "isMinimized": true, "minimizedReason": null },
        { "author": null, "createdAt": "2026-11-04T09:40:00Z", "bodyHTML": "<p>Fine</p>",
          "isMinimized": false, "minimizedReason": null },
        { "author": null, "createdAt": "2026-11-04T09:50:00Z", "bodyHTML": "<p>Mean</p>",
          "isMinimized": true, "minimizedReason": "abuse" },
        { "author": null, "createdAt": "2026-11-04T09:55:00Z", "bodyHTML": "<p>Same</p>",
          "isMinimized": true, "minimizedReason": "duplicate" },
    ]);

    let content = read(
        comments,
        (1, json!([hidden_review])),
        json!([hidden_thread]),
    );

    let hidden: Vec<Option<HiddenReason>> = content
        .conversation
        .comments
        .iter()
        .map(|comment| comment.comment.hidden)
        .collect();
    assert_eq!(
        hidden,
        [
            Some(HiddenReason::Outdated),
            Some(HiddenReason::Unstated),
            None,
            Some(HiddenReason::Abuse),
            Some(HiddenReason::Duplicate),
        ]
    );
    assert_eq!(content.reviews[0].hidden, Some(HiddenReason::Spam));
    assert_eq!(
        content.reviews[0].threads[0].opening,
        Opening::Hidden {
            reason: HiddenReason::OffTopic
        }
    );
}

#[test]
fn an_outdated_thread_keeps_its_old_line_and_a_thread_on_a_file_has_none() {
    let mut outdated = thread("R1", 0, "Gone now", 1);
    outdated["line"] = Value::Null;
    outdated["originalLine"] = json!(7);
    outdated["isOutdated"] = json!(true);
    outdated["isResolved"] = json!(true);
    let mut on_the_file = thread("R1", 0, "Rename this file", 1);
    on_the_file["subjectType"] = json!("FILE");
    on_the_file["line"] = json!(1);
    let mut on_an_earlier_review = thread("R0", 3, "Earlier", 1);
    on_an_earlier_review["path"] = json!("Lib/old.py");
    let started = review("R1", "COMMENTED", "2026-11-04T10:00:00Z", "");

    let content = read(
        json!([]),
        (1, json!([started])),
        json!([outdated, on_the_file, on_an_earlier_review]),
    );

    let threads = &content.reviews[0].threads;
    assert_eq!(
        threads.len(),
        2,
        "a thread whose Review wasn't read has nowhere to go"
    );
    assert_eq!(
        (threads[0].subject, threads[0].anchor, threads[0].resolution),
        (
            Subject::Line {
                side: Side::Right,
                line: None,
                original: Some(7),
                start: None,
            },
            Anchor::Outdated,
            Resolution::Resolved
        ),
        "an Outdated thread keeps the line it began on, and Files can't place it by its line"
    );
    assert_eq!(threads[1].subject, Subject::File);
    assert_eq!(
        (threads[0].hunk.as_ref(), threads[1].hunk.as_ref()),
        (DiffHunk::parse(HUNK).as_ref(), None),
        "an Outdated thread keeps the code it was written against, and a thread on a file has none"
    );
}

#[test]
fn the_users_pending_review_keeps_its_threads_and_its_drafts_in_others_threads() {
    let mut pending = review("R2", "PENDING", "", "");
    pending["submittedAt"] = Value::Null;
    let mut answered = thread("R1", 3, "Why?", 2);
    answered["comments"]["nodes"] = json!([comment("R1", "Why?"), comment("R2", "Because")]);

    let content = read(
        json!([]),
        (
            2,
            json!([
                review("R1", "COMMENTED", "2026-11-04T10:00:00Z", ""),
                pending
            ]),
        ),
        json!([thread("R2", 9, "A draft", 1), answered]),
    );

    let states: Vec<ReviewState> = content.reviews.iter().map(|review| review.state).collect();
    assert_eq!(
        states,
        [ReviewState::Commented],
        "only the user sees a Pending review"
    );
    let drafted: Vec<(&str, Submission)> = content
        .pending
        .iter()
        .flat_map(|thread| &thread.comments)
        .map(|comment| (comment.comment.body_html.as_str(), comment.submission))
        .collect();
    assert_eq!(drafted, [("<p>A draft</p>", Submission::Pending)]);
    let answers: Vec<Submission> = content.reviews[0].threads[0]
        .comments
        .iter()
        .map(|comment| comment.submission)
        .collect();
    assert_eq!(
        answers,
        [Submission::Submitted, Submission::Pending],
        "a draft reply sits in the thread it answers"
    );
    assert_eq!(
        content.reviews[0].threads[0].replies, 0,
        "the Conversation counts no draft among the replies"
    );
}

#[test]
fn the_first_words_are_cut_to_fit_a_line() {
    let long = "word ".repeat(40);
    let content = read(
        json!([]),
        (
            1,
            json!([review("R1", "COMMENTED", "2026-11-04T10:00:00Z", "")]),
        ),
        json!([thread("R1", 1, &format!("\n  \n{long}"), 1)]),
    );

    let Opening::Words { words } = &content.reviews[0].threads[0].opening else {
        panic!("the thread's first comment isn't hidden");
    };
    assert_eq!(words.chars().count(), FIRST_WORDS);
    assert!(words.starts_with("word word"), "{words}");
}

#[test]
fn a_read_says_when_github_last_changed_the_pr_which_dates_its_head() {
    let pr = pr_content(&json!({ "updatedAt": "2026-11-05T12:00:00Z", "headRefOid": "89abcde" }));
    let (script, _asked) = Scripted::new(vec![pull_request_answer(pr, RATE_LIMIT)]);

    let read = github(script).pull_request_content(&cpython(), 7).unwrap();

    assert_eq!(read.updated_at, moment("2026-11-05T12:00:00Z"));
    assert_eq!(read.content.head, CommitSha::parse("89abcde"));
}

#[test]
fn a_pr_github_doesnt_have_is_not_found() {
    let (script, asked) = Scripted::new(vec![pull_request_answer(Value::Null, RATE_LIMIT)]);
    let github = github(script);

    let problem = github.pull_request_content(&cpython(), 7).unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NotFound);
    assert!(problem.message.contains("PR #7"), "{}", problem.message);
    assert_eq!(asked.recv().unwrap().0, "FetchPullRequestContent");
}

/// Reading a Conversation ahead costs a point a PR: GitHub counts a request per connection it walks, so the
/// last 100 threads with their first 100 comments each are about 100 requests, and the rest a few more.
#[test]
fn a_conversation_asks_for_pages_that_cost_about_a_point() {
    let query = Thread::PullRequest.query();

    for page in [
        "comments(last: 30)",
        "reviews(last: 100)",
        "reviewThreads(last: 100)",
        "comments(first: 100)",
        "contexts(first: 100)",
        "files(first: 100)",
    ] {
        assert!(query.contains(page), "{query}");
    }
    assert_eq!(
        query.matches("(last: ").count() + query.matches("(first: ").count(),
        7,
        "{query}"
    );
    for thread in [Thread::PullRequest, Thread::PullRequestConversation] {
        let query = thread.query();
        assert!(query.contains("...ThreadState"), "{query}");
        assert!(query.contains(THREAD_STATE_FRAGMENT), "{query}");
    }
}

/// A recorded CPython PR, as the Conversation lists it: each Review, then a line for each of its threads.
#[test]
fn a_recorded_pr_reads_as_its_reviews_and_their_threads() {
    let github = github(Replayer::new(crate::testing::recordings()));

    let content = github
        .pull_request_content(&cpython(), 152_326)
        .unwrap()
        .content;

    let numbered = content.conversation.comments.iter();
    let numbered = numbered.filter(|comment| comment.id.is_some()).count();
    let mut outline = format!(
        "{} comments, {numbered} with GitHub's number, {} earlier; {} earlier Reviews\n",
        content.conversation.comments.len(),
        content.conversation.earlier_comments,
        content.earlier_reviews
    );
    for review in &content.reviews {
        let commit = review.commit.as_ref().and_then(|sha| sha.as_str().get(..7));
        let said = if review.body_html.is_empty() {
            ""
        } else {
            " with a body"
        };
        let author = review.author.as_ref().map(Login::as_str);
        let number = review.id.map(ReviewId::get);
        writeln!(
            outline,
            "{number:?} {author:?} {:?} at {commit:?}{said}",
            review.state
        )
        .unwrap();
        for thread in &review.threads {
            let opening = match &thread.opening {
                Opening::Words { words } => words.chars().take(30).collect::<String>(),
                Opening::Hidden { reason } => format!("hidden as {reason:?}"),
            };
            let placed = match thread.subject {
                Subject::File => "file".to_owned(),
                Subject::Line {
                    side,
                    line,
                    original,
                    ..
                } => format!("{side:?} {line:?}, began at {original:?}"),
            };
            let first = thread.comments.first().and_then(|comment| comment.id);
            writeln!(
                outline,
                "  {} {opening:?} +{} resolved={} outdated={} at {placed}, {} read from {:?}",
                thread.path,
                thread.replies,
                thread.resolution == Resolution::Resolved,
                thread.anchor == Anchor::Outdated,
                thread.comments.len(),
                first.map(ThreadCommentId::get),
            )
            .unwrap();
        }
    }
    insta::assert_snapshot!(outline);
}

/// A Conversation with these Viewed `files` at `head`, as GitHub answers it.
fn with_files(head: &str, files: Value, next: Option<&str>) -> Value {
    pr_content(&json!({
        "headRefOid": head,
        "files": { "pageInfo": page_info(next), "nodes": files },
    }))
}

/// The nodes of a Viewed files page for `states`, each a path and GitHub's `viewerViewedState`.
fn viewed(states: &[(&str, &str)]) -> Value {
    let nodes: Vec<Value> = states
        .iter()
        .map(|(path, state)| json!({ "path": path, "viewerViewedState": state }))
        .collect();
    json!(nodes)
}

#[test]
fn viewed_files_parse_to_the_three_states_at_the_prs_head() {
    let head = "1111111111111111111111111111111111111111";
    let pr = with_files(
        head,
        viewed(&[
            ("Lib/ast.py", "VIEWED"),
            ("Lib/os.py", "UNVIEWED"),
            ("Lib/news.txt", "DISMISSED"),
        ]),
        None,
    );
    let (script, _asked) = Scripted::new(vec![pull_request_answer(pr, RATE_LIMIT)]);

    let read = github(script).pull_request_content(&cpython(), 7).unwrap();

    assert_eq!(
        read.viewed,
        ViewedRead::Complete(ViewedSnapshot {
            head: CommitSha::parse(head).unwrap(),
            files: BTreeMap::from([
                ("Lib/ast.py".to_owned(), Viewed::Viewed),
                ("Lib/news.txt".to_owned(), Viewed::ChangedSinceViewed),
                ("Lib/os.py".to_owned(), Viewed::Unviewed),
            ]),
        })
    );
}

#[test]
fn a_conversation_without_a_files_page_leaves_viewed_unknown() {
    let pr = pr_content(&json!({}));
    let (script, _asked) = Scripted::new(vec![pull_request_answer(pr, RATE_LIMIT)]);

    let read = github(script).pull_request_content(&cpython(), 7).unwrap();

    assert_eq!(read.viewed, ViewedRead::Unknown);
}

#[test]
fn a_files_page_with_no_valid_head_leaves_viewed_unknown() {
    let pr = with_files("not-a-sha", viewed(&[("a.py", "VIEWED")]), None);
    let (script, _asked) = Scripted::new(vec![pull_request_answer(pr, RATE_LIMIT)]);

    let read = github(script).pull_request_content(&cpython(), 7).unwrap();

    assert_eq!(read.viewed, ViewedRead::Unknown);
}

#[test]
fn a_files_page_whose_head_is_no_commit_is_refused() {
    let (script, _asked) =
        Scripted::new(vec![files_page("not-a-sha", json!([]), None, RATE_LIMIT)]);
    let github = github(script);

    let problem = github
        .pull_request_files_page(&cpython(), 7, Some("c1"))
        .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::QueryRefused);
}

#[test]
fn a_pr_with_more_than_one_page_of_files_reads_each_page_as_a_step_of_its_own() {
    let head = "1111111111111111111111111111111111111111";
    let first = with_files(head, viewed(&[("a.py", "VIEWED")]), Some("c1"));
    let (script, asked) = Scripted::new(vec![
        pull_request_answer(first, RATE_LIMIT),
        files_page(
            head,
            viewed(&[("b.py", "UNVIEWED")]),
            Some("c2"),
            RATE_LIMIT,
        ),
        files_page(head, viewed(&[("c.py", "DISMISSED")]), None, RATE_LIMIT),
    ]);
    let github = github(script);

    let read = github.pull_request_content(&cpython(), 7).unwrap();
    let ViewedRead::Partial(walk) = read.viewed else {
        panic!(
            "a first page with a next cursor leaves a walk: {:?}",
            read.viewed
        );
    };
    let Some(ViewedStep::More(walk)) = walk.read_next(&github, &cpython(), 7).unwrap() else {
        panic!("the second page isn't the last");
    };
    let Some(ViewedStep::Done(snapshot)) = walk.read_next(&github, &cpython(), 7).unwrap() else {
        panic!("the third page is the last");
    };

    assert_eq!(
        snapshot,
        ViewedSnapshot {
            head: CommitSha::parse(head).unwrap(),
            files: BTreeMap::from([
                ("a.py".to_owned(), Viewed::Viewed),
                ("b.py".to_owned(), Viewed::Unviewed),
                ("c.py".to_owned(), Viewed::ChangedSinceViewed),
            ]),
        }
    );
    let asked: Vec<(String, Value)> = asked.try_iter().collect();
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        [
            "FetchPullRequestContent",
            "FetchPullRequestFiles",
            "FetchPullRequestFiles"
        ]
    );
    assert_eq!(asked[1].1["after"], json!("c1"));
    assert_eq!(asked[2].1["after"], json!("c2"));
}

#[test]
fn a_head_that_moves_between_file_pages_discards_the_partial_snapshot_and_starts_over() {
    let old = "1111111111111111111111111111111111111111";
    let new = "2222222222222222222222222222222222222222";
    let first = with_files(old, viewed(&[("a.py", "VIEWED")]), Some("c1"));
    let (script, asked) = Scripted::new(vec![
        pull_request_answer(first, RATE_LIMIT),
        // The next page names the moved head, so its files aren't part of the old head's snapshot.
        files_page(
            new,
            viewed(&[("moved.py", "VIEWED")]),
            Some("c2"),
            RATE_LIMIT,
        ),
        files_page(
            new,
            viewed(&[("a.py", "UNVIEWED"), ("b.py", "DISMISSED")]),
            None,
            RATE_LIMIT,
        ),
    ]);
    let github = github(script);

    let read = github.pull_request_content(&cpython(), 7).unwrap();
    let ViewedRead::Partial(walk) = read.viewed else {
        panic!("no first page walk");
    };
    let Some(ViewedStep::More(walk)) = walk.read_next(&github, &cpython(), 7).unwrap() else {
        panic!("a moved head restarts the walk");
    };
    let Some(ViewedStep::Done(snapshot)) = walk.read_next(&github, &cpython(), 7).unwrap() else {
        panic!("the restarted walk finishes");
    };

    assert_eq!(
        snapshot,
        ViewedSnapshot {
            head: CommitSha::parse(new).unwrap(),
            files: BTreeMap::from([
                ("a.py".to_owned(), Viewed::Unviewed),
                ("b.py".to_owned(), Viewed::ChangedSinceViewed),
            ]),
        }
    );
    let asked: Vec<(String, Value)> = asked.try_iter().collect();
    assert_eq!(asked[2].0, "FetchPullRequestFiles");
    assert_eq!(asked[2].1["after"], Value::Null);
}

#[test]
fn the_same_file_cursor_twice_stops_the_walk() {
    let head = "1111111111111111111111111111111111111111";
    let first = with_files(head, viewed(&[("a.py", "VIEWED")]), Some("c1"));
    let (script, _asked) = Scripted::new(vec![
        pull_request_answer(first, RATE_LIMIT),
        files_page(head, viewed(&[("b.py", "VIEWED")]), Some("c1"), RATE_LIMIT),
    ]);
    let github = github(script);

    let read = github.pull_request_content(&cpython(), 7).unwrap();
    let ViewedRead::Partial(walk) = read.viewed else {
        panic!("no first page walk");
    };

    assert_eq!(walk.read_next(&github, &cpython(), 7).unwrap(), None);
}

#[test]
fn a_viewed_read_back_finds_the_file_across_pages() {
    let head = "1111111111111111111111111111111111111111";
    let (script, asked) = Scripted::new(vec![
        files_page(
            head,
            viewed(&[("a.py", "UNVIEWED")]),
            Some("c1"),
            RATE_LIMIT,
        ),
        files_page(head, viewed(&[("b.py", "VIEWED")]), None, RATE_LIMIT),
    ]);
    let github = github(script);

    let (read_head, state) = github.read_back_file_viewed(&cpython(), 7, "b.py").unwrap();

    assert_eq!(read_head.as_str(), head);
    assert_eq!(state, Viewed::Viewed);
    let asked: Vec<_> = asked.try_iter().collect();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[0].0, "FetchPullRequestFiles");
    assert_eq!(asked[1].0, "FetchPullRequestFiles");
    assert_eq!(asked[0].1["after"], Value::Null);
    assert_eq!(asked[1].1["after"], json!("c1"));
}

#[test]
fn a_viewed_read_back_without_the_file_is_not_found() {
    let head = "1111111111111111111111111111111111111111";
    let (script, _asked) = Scripted::new(vec![files_page(
        head,
        viewed(&[("a.py", "UNVIEWED")]),
        None,
        RATE_LIMIT,
    )]);

    let problem = github(script)
        .read_back_file_viewed(&cpython(), 7, "gone.py")
        .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::NotFound);
}

#[test]
fn a_viewed_read_back_that_finds_the_same_cursor_twice_stops() {
    let head = "1111111111111111111111111111111111111111";
    let (script, _asked) = Scripted::new(vec![
        files_page(
            head,
            viewed(&[("a.py", "UNVIEWED")]),
            Some("c1"),
            RATE_LIMIT,
        ),
        files_page(
            head,
            viewed(&[("a.py", "UNVIEWED")]),
            Some("c1"),
            RATE_LIMIT,
        ),
    ]);

    let problem = github(script)
        .read_back_file_viewed(&cpython(), 7, "b.py")
        .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(
        problem.message,
        "GitHub repeated a page cursor of the PR's files."
    );
}

#[test]
fn a_viewed_read_back_that_keeps_seeing_a_moving_head_stops() {
    let heads = [
        "1111111111111111111111111111111111111111",
        "2222222222222222222222222222222222222222",
    ];
    let mut replies = Vec::new();
    for at in 0..10 {
        let cursor = format!("c{at}");
        replies.push(files_page(
            heads[at % heads.len()],
            viewed(&[("a.py", "UNVIEWED")]),
            Some(&cursor),
            RATE_LIMIT,
        ));
    }
    let (script, _asked) = Scripted::new(replies);

    let problem = github(script)
        .read_back_file_viewed(&cpython(), 7, "b.py")
        .unwrap_err();

    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(
        problem.message,
        "GitHub kept moving the PR's head while its files were read."
    );
}

#[test]
fn recorded_viewed_mutation_answers_name_the_fixture_pr() {
    for file in ["MarkFileAsViewed.json", "UnmarkFileAsViewed.json"] {
        let text = std::fs::read_to_string(crate::testing::recordings().join(file)).unwrap();
        let recording: Value = serde_json::from_str(&text).unwrap();
        let answer: ViewedAnswer =
            serde_json::from_value(recording["body"]["data"].clone()).unwrap();
        let (id, head) = answer.pull_request().unwrap();
        assert_eq!(id, "PR_kwDOVfKsgM8AAAABSrOHKQ", "{file}");
        assert!(head.as_str().len() == 40, "{file}");
    }
}

#[test]
fn recordings_of_the_fixture_pr_read_each_viewed_state() {
    let repository = RepositoryName::parse("tsugiki/tsugiki").unwrap();
    for (state, expected) in [
        ("viewed", Viewed::Viewed),
        ("unviewed", Viewed::Unviewed),
        ("changed", Viewed::ChangedSinceViewed),
    ] {
        let dir = crate::testing::recordings().join("pr-1173").join(state);
        let github = github(Replayer::new(dir));

        let read = github.pull_request_content(&repository, 1173).unwrap();

        let ViewedRead::Complete(snapshot) = read.viewed else {
            panic!(
                "{state} recording has no complete snapshot: {:?}",
                read.viewed
            );
        };
        assert_eq!(
            snapshot.files,
            BTreeMap::from([("test-fixture.txt".to_owned(), expected)]),
            "{state}"
        );
        assert_eq!(
            snapshot.head,
            read.content.head.clone().unwrap(),
            "the snapshot's head is the recorded head"
        );
    }
}

#[test]
fn a_hunk_without_its_start_has_no_rows_and_an_empty_line_is_context() {
    assert_eq!(DiffHunk::parse("@@ nothing here @@\n x"), None);
    assert_eq!(DiffHunk::parse(""), None);
    let rows = DiffHunk::parse("@@ -1,2 +1,2 @@\n\n+y").map(|hunk| hunk.rows().to_vec());
    assert_eq!(
        rows,
        Some(vec![
            CodeRow::Hunk {
                text: "@@ -1,2 +1,2 @@".to_owned()
            },
            CodeRow::Context {
                old: 1,
                new: 1,
                text: String::new()
            },
            CodeRow::Added {
                new: 2,
                text: "y".to_owned()
            },
        ])
    );
}

#[test]
fn a_pr_content_read_carries_base_head_and_mergeable() {
    let base = "1111111111111111111111111111111111111111";
    let head = "2222222222222222222222222222222222222222";
    let read_merge = |with_base: Option<&str>, mergeable: Option<&str>| {
        let mut pr = pr_content(&json!({}));
        pr["headRefOid"] = json!(head);
        if let Some(value) = with_base {
            pr["baseRefOid"] = json!(value);
        }
        if let Some(value) = mergeable {
            pr["mergeable"] = json!(value);
        }
        let (script, _asked) = Scripted::new(vec![pull_request_answer(pr, RATE_LIMIT)]);
        github(script)
            .pull_request_content(&cpython(), 7)
            .unwrap()
            .merge
    };

    assert_eq!(
        read_merge(Some(base), Some("CONFLICTING")),
        MergeObservation {
            head: CommitSha::parse(head),
            base: CommitSha::parse(base),
            mergeable: Some(MergeableState::Conflicting),
        }
    );
    assert_eq!(
        read_merge(Some(base), Some("MERGEABLE")).mergeable,
        Some(MergeableState::Mergeable)
    );
    assert_eq!(
        read_merge(Some(base), Some("UNKNOWN")).mergeable,
        Some(MergeableState::Unknown)
    );
    assert_eq!(
        read_merge(None, None),
        MergeObservation {
            head: CommitSha::parse(head),
            base: None,
            mergeable: None,
        }
    );
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn added_review_thread_answers_read_their_threads_places_and_heads() {
    let head = "0123abcdef0123abcdef0123abcdef0123abcdef";
    for (subject, expected_subject) in [
        (
            json!({
                "path": "Lib/ast.py",
                "line": 12,
                "originalLine": 12,
                "diffSide": "RIGHT",
                "subjectType": "LINE",
            }),
            Subject::Line {
                side: Side::Right,
                line: Some(12),
                original: Some(12),
                start: None,
            },
        ),
        (
            json!({
                "path": "Lib/ast.py",
                "line": 12,
                "originalLine": 12,
                "startLine": 10,
                "startDiffSide": "LEFT",
                "diffSide": "RIGHT",
                "subjectType": "LINE",
            }),
            Subject::Line {
                side: Side::Right,
                line: Some(12),
                original: Some(12),
                start: Some(NewThreadStart {
                    side: Side::Left,
                    line: 10,
                }),
            },
        ),
        (
            json!({
                "path": "Lib/ast.py",
                "line": 1,
                "originalLine": 1,
                "startLine": null,
                "diffSide": "RIGHT",
                "subjectType": "FILE",
            }),
            Subject::File,
        ),
    ] {
        let thread = written_thread(WrittenThread {
            id: "PRRT_1",
            review: "PRR_1",
            review_state: "PENDING",
            head,
            subject,
        });
        let answer: AddedReviewThreadAnswer = serde_json::from_value(json!({
            "addPullRequestReviewThread": { "thread": thread }
        }))
        .unwrap();
        let AcceptedReviewWrite::NewThread {
            thread,
            review,
            head: returned_head,
        } = answer.accepted().unwrap()
        else {
            panic!("a new thread answer gives a new thread");
        };
        assert_eq!(thread.id, ThreadId::new("PRRT_1"));
        assert_eq!(thread.path, "Lib/ast.py");
        assert_eq!(thread.subject, expected_subject);
        assert_eq!(thread.replies, 0);
        assert_eq!(thread.comments.len(), 1);
        assert_eq!(
            thread.comments[0].submission,
            Submission::Pending,
            "the returned state says the comment is a draft"
        );
        assert_eq!(thread.comments[0].id, Some(ThreadCommentId::new(91)));
        assert_eq!(review.id.as_str(), "PRR_1");
        assert_eq!(review.state, ReviewState::Pending);
        assert_eq!(returned_head.as_str(), head);
    }
}

#[test]
fn an_added_review_thread_answer_with_no_thread_or_state_is_refused() {
    for data in [
        json!({ "addPullRequestReviewThread": { "thread": null } }),
        json!({ "addPullRequestReviewThread": null }),
        json!({ "addPullRequestReviewThread": { "thread": {
            "id": "PRRT_1",
            "isResolved": false,
            "viewerCanResolve": false,
            "viewerCanUnresolve": false,
            "isOutdated": false,
            "path": "Lib/ast.py",
            "line": 12,
            "originalLine": 12,
            "diffSide": "RIGHT",
            "subjectType": "LINE",
            "pullRequest": { "headRefOid": "0123abcdef0123abcdef0123abcdef0123abcdef" },
            "comments": { "totalCount": 1, "nodes": [{
                "fullDatabaseId": "91",
                "pullRequestReview": { "id": "PRR_1" },
                "author": { "login": "octocat" },
                "createdAt": "2026-11-04T10:00:00Z",
                "bodyHTML": "<p>A note</p>",
                "bodyText": "A note",
                "isMinimized": false,
                "diffHunk": HUNK,
            }] },
        } } }),
    ] {
        let answer: AddedReviewThreadAnswer = serde_json::from_value(data).unwrap();
        let problem = answer.accepted().unwrap_err();
        assert_eq!(problem.kind, ErrorKind::QueryRefused);
        assert!(
            problem.message.contains("no review thread")
                || problem.message.contains("no review state"),
            "{}",
            problem.message
        );
    }
}

#[test]
fn added_review_reply_answers_take_the_returned_state_over_a_cached_pending_review() {
    let head = "0123abcdef0123abcdef0123abcdef0123abcdef";
    for (review_state, submission) in [
        ("PENDING", Submission::Pending),
        ("COMMENTED", Submission::Submitted),
    ] {
        let mut comment = written_comment("92", "PRR_2", review_state, "Thanks");
        comment["pullRequest"] = json!({ "headRefOid": head });
        let answer: AddedReviewReplyAnswer = serde_json::from_value(json!({
            "addPullRequestReviewThreadReply": { "comment": comment }
        }))
        .unwrap();
        let AcceptedReviewWrite::Reply {
            thread,
            comment,
            review,
            head: returned_head,
        } = answer.accepted(ThreadId::new("PRRT_1")).unwrap()
        else {
            panic!("a reply answer gives a reply");
        };
        assert_eq!(thread, ThreadId::new("PRRT_1"));
        assert_eq!(comment.submission, submission);
        assert_eq!(comment.comment.body_html, "<p>Thanks</p>");
        assert_eq!(review.id.as_str(), "PRR_2");
        assert_eq!(returned_head.as_str(), head);
    }
}

#[test]
fn a_written_comment_without_its_own_state_takes_the_review_state() {
    let head = "0123abcdef0123abcdef0123abcdef0123abcdef";
    for (review_state, submission) in [
        ("PENDING", Submission::Pending),
        ("COMMENTED", Submission::Submitted),
    ] {
        let mut thread = written_thread(WrittenThread {
            id: "PRRT_1",
            review: "PRR_1",
            review_state,
            head,
            subject: json!({
                "path": "Lib/ast.py",
                "line": 12,
                "originalLine": 12,
                "diffSide": "RIGHT",
                "subjectType": "LINE",
            }),
        });
        assert!(
            thread["comments"]["nodes"][0]
                .as_object_mut()
                .unwrap()
                .remove("state")
                .is_some(),
            "the fixture comment starts with its own state"
        );
        let answer: AddedReviewThreadAnswer = serde_json::from_value(json!({
            "addPullRequestReviewThread": { "thread": thread }
        }))
        .unwrap();
        let AcceptedReviewWrite::NewThread { thread, .. } = answer.accepted().unwrap() else {
            panic!("a new thread answer gives a new thread");
        };
        assert_eq!(thread.comments[0].submission, submission);
    }
}

#[test]
fn review_write_answers_without_a_review_or_valid_head_are_refused() {
    let head = "0123abcdef0123abcdef0123abcdef0123abcdef";
    let mut no_review = written_comment("92", "PRR_2", "COMMENTED", "Thanks");
    no_review["pullRequest"] = json!({ "headRefOid": head });
    assert!(
        no_review
            .as_object_mut()
            .unwrap()
            .remove("pullRequestReview")
            .is_some()
    );
    let answer: AddedReviewReplyAnswer = serde_json::from_value(json!({
        "addPullRequestReviewThreadReply": { "comment": no_review }
    }))
    .unwrap();
    let problem = answer.accepted(ThreadId::new("PRRT_1")).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(problem.message, "GitHub returned no review.");

    let mut thread = written_thread(WrittenThread {
        id: "PRRT_1",
        review: "PRR_1",
        review_state: "PENDING",
        head,
        subject: json!({
            "path": "Lib/ast.py",
            "line": 12,
            "originalLine": 12,
            "diffSide": "RIGHT",
            "subjectType": "LINE",
        }),
    });
    assert!(
        thread
            .as_object_mut()
            .unwrap()
            .remove("pullRequest")
            .is_some()
    );
    let answer: AddedReviewThreadAnswer = serde_json::from_value(json!({
        "addPullRequestReviewThread": { "thread": thread }
    }))
    .unwrap();
    let problem = answer.accepted().unwrap_err();
    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(problem.message, "GitHub returned no valid head of the PR.");

    let mut no_head = written_comment("92", "PRR_2", "COMMENTED", "Thanks");
    no_head["pullRequest"] = json!({ "headRefOid": "not-a-sha" });
    let answer: AddedReviewReplyAnswer = serde_json::from_value(json!({
        "addPullRequestReviewThreadReply": { "comment": no_head }
    }))
    .unwrap();
    let problem = answer.accepted(ThreadId::new("PRRT_1")).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(problem.message, "GitHub returned no valid head of the PR.");
}

#[test]
fn an_added_review_reply_answer_with_no_comment_is_refused() {
    for data in [
        json!({ "addPullRequestReviewThreadReply": { "comment": null } }),
        json!({ "addPullRequestReviewThreadReply": null }),
    ] {
        let answer: AddedReviewReplyAnswer = serde_json::from_value(data).unwrap();
        let problem = answer.accepted(ThreadId::new("PRRT_1")).unwrap_err();
        assert_eq!(problem.kind, ErrorKind::QueryRefused);
        assert_eq!(problem.message, "GitHub returned no review comment.");
    }
}

#[test]
fn a_started_review_answer_needs_a_pending_review() {
    let answer: StartedReviewAnswer = serde_json::from_value(json!({
        "addPullRequestReview": { "pullRequestReview": { "id": "PRR_1", "state": "PENDING" } }
    }))
    .unwrap();
    let review = answer.started().unwrap();
    assert_eq!(review.id, NodeId::new("PRR_1".to_owned()));
    assert_eq!(review.state, ReviewState::Pending);
    for (value, message) in [
        (
            json!({ "addPullRequestReview": { "pullRequestReview": null } }),
            "GitHub returned no review.",
        ),
        (
            json!({ "addPullRequestReview": null }),
            "GitHub returned no review.",
        ),
        (
            json!({
                "addPullRequestReview": {
                    "pullRequestReview": { "id": "PRR_2", "state": "COMMENTED" }
                }
            }),
            "GitHub returned a review that isn't pending.",
        ),
    ] {
        let answer: StartedReviewAnswer = serde_json::from_value(value).unwrap();
        let problem = answer.started().unwrap_err();
        assert_eq!(problem.kind, ErrorKind::QueryRefused);
        assert_eq!(problem.message, message);
    }
}

#[test]
fn a_deleted_review_answer_must_name_the_deleted_review() {
    let answer: DeletedReviewAnswer = serde_json::from_value(json!({
        "deletePullRequestReview": { "pullRequestReview": { "id": "PRR_1" } }
    }))
    .unwrap();
    answer.deleted(&NodeId::new("PRR_1".to_owned())).unwrap();
    for (value, message) in [
        (
            json!({ "deletePullRequestReview": { "pullRequestReview": null } }),
            "GitHub returned no deleted review.",
        ),
        (
            json!({ "deletePullRequestReview": null }),
            "GitHub returned no deleted review.",
        ),
        (
            json!({ "deletePullRequestReview": { "pullRequestReview": { "id": "PRR_2" } } }),
            "GitHub deleted another review.",
        ),
    ] {
        let answer: DeletedReviewAnswer = serde_json::from_value(value).unwrap();
        let problem = answer
            .deleted(&NodeId::new("PRR_1".to_owned()))
            .unwrap_err();
        assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
        assert_eq!(problem.message, message);
    }
}

#[test]
fn find_pending_review_returns_the_viewers_pending_review_or_none() {
    let (script, asked) = Scripted::new(vec![
        answer(
            json!({ "repository": { "pullRequest": { "reviews": { "nodes": [
                { "id": "PRR_other", "state": "COMMENTED" },
                null,
                { "id": "PRR_pending", "state": "PENDING" },
            ] } } } }),
            RATE_LIMIT,
        ),
        answer(
            json!({ "repository": { "pullRequest": { "reviews": { "nodes": [] } } } }),
            RATE_LIMIT,
        ),
        answer(json!({ "repository": { "pullRequest": null } }), RATE_LIMIT),
    ]);
    let github = github(script);
    assert_eq!(
        github.find_pending_review(&cpython(), 7).unwrap(),
        Some(NodeId::new("PRR_pending".to_owned()))
    );
    assert_eq!(github.find_pending_review(&cpython(), 7).unwrap(), None);
    let problem = github.find_pending_review(&cpython(), 7).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::NotFound);
    assert_eq!(problem.message, "GitHub has no PR #7 in python/cpython.");
    let asked: Vec<_> = asked.try_iter().collect();
    assert_eq!(
        asked
            .iter()
            .map(|(operation, _)| operation.as_str())
            .collect::<Vec<_>>(),
        ["FindPendingReview"; 3]
    );
}

#[test]
fn recorded_thread_mutation_answers_read_the_changed_thread() {
    for (file, resolution, can_resolve, can_unresolve) in [
        (
            "ResolveReviewThread.json",
            Resolution::Resolved,
            false,
            true,
        ),
        ("UnresolveReviewThread.json", Resolution::Open, true, false),
    ] {
        let text = std::fs::read_to_string(crate::testing::recordings().join(file)).unwrap();
        let recording: Value = serde_json::from_str(&text).unwrap();
        let answer: ThreadAnswer =
            serde_json::from_value(recording["body"]["data"].clone()).unwrap();
        let state = answer.state().unwrap();
        assert_ne!(state.id.as_str().len(), 0);
        assert_eq!(state.resolution, resolution, "{file}");
        assert_eq!(
            state.permissions,
            ThreadPermissions {
                can_resolve,
                can_unresolve,
            },
            "{file}"
        );
    }
}

#[test]
fn a_thread_carries_the_action_github_allows() {
    let mut open = thread("R1", 12, "Why?", 1);
    open["viewerCanResolve"] = json!(true);
    let mut resolved = thread("R1", 13, "Done", 1);
    resolved["isResolved"] = json!(true);
    resolved["viewerCanUnresolve"] = json!(true);
    let neither = thread("R1", 14, "Quiet", 1);
    let mut locked = thread("R1", 15, "Locked", 1);
    locked["isResolved"] = json!(true);
    let started = review("R1", "COMMENTED", "2026-11-04T10:00:00Z", "");

    let content = read(
        json!([]),
        (1, json!([started])),
        json!([open, resolved, neither, locked]),
    );

    let threads = &content.reviews[0].threads;
    assert_eq!(
        threads
            .iter()
            .map(|thread| thread.action)
            .collect::<Vec<_>>(),
        [
            Some(ThreadAction::Resolve),
            Some(ThreadAction::Unresolve),
            None,
            None
        ]
    );
    assert_eq!(
        threads[0].permissions,
        ThreadPermissions {
            can_resolve: true,
            can_unresolve: false,
        }
    );
    assert_eq!(
        threads[1].permissions,
        ThreadPermissions {
            can_resolve: false,
            can_unresolve: true,
        }
    );
    assert_eq!(threads[2].permissions, ThreadPermissions::default());
}

#[test]
fn the_users_pending_thread_can_be_resolved_even_when_github_allows_no_resolve() {
    let mut pending = review("R2", "PENDING", "", "");
    pending["submittedAt"] = Value::Null;
    let draft = thread("R2", 9, "A draft", 1);
    let mut done = thread("R2", 10, "A resolved draft", 1);
    done["isResolved"] = json!(true);
    let content = read(
        json!([]),
        (
            2,
            json!([
                review("R1", "COMMENTED", "2026-11-04T10:00:00Z", ""),
                pending
            ]),
        ),
        json!([draft, done]),
    );

    let actions: Vec<_> = content.pending.iter().map(|thread| thread.action).collect();
    assert_eq!(actions, [Some(ThreadAction::Resolve), None]);
}

#[test]
fn a_thread_mutation_answer_reads_the_changed_thread_or_refuses_an_empty_one() {
    let state = |key: &str, resolved: bool| {
        let answer: ThreadAnswer = serde_json::from_value(json!({
            key: { "thread": {
                "id": "T1",
                "isResolved": resolved,
                "viewerCanResolve": !resolved,
                "viewerCanUnresolve": resolved,
            } }
        }))
        .unwrap();
        answer.state()
    };
    let resolved = |resolution, can_resolve, can_unresolve| ThreadState {
        id: ThreadId::new("T1"),
        resolution,
        permissions: ThreadPermissions {
            can_resolve,
            can_unresolve,
        },
    };
    assert_eq!(
        state("resolveReviewThread", true).unwrap(),
        resolved(Resolution::Resolved, false, true)
    );
    assert_eq!(
        state("unresolveReviewThread", false).unwrap(),
        resolved(Resolution::Open, true, false)
    );

    let empty: ThreadAnswer =
        serde_json::from_value(json!({ "resolveReviewThread": { "thread": null } })).unwrap();
    assert_eq!(empty.state().unwrap_err().kind, ErrorKind::QueryRefused);
}

#[test]
fn reading_back_a_thread_asks_for_it_by_node_id_and_checks_its_identity() {
    let thread = ThreadId::new("T1");
    let (script, asked) = Scripted::new(vec![answer(
        json!({ "node": {
            "__typename": "PullRequestReviewThread",
            "id": "T1",
            "isResolved": false,
            "viewerCanResolve": true,
            "viewerCanUnresolve": false,
        } }),
        RATE_LIMIT,
    )]);
    let state = github(script).read_back_thread(&thread).unwrap();
    assert_eq!(
        state,
        ThreadState {
            id: ThreadId::new("T1"),
            resolution: Resolution::Open,
            permissions: ThreadPermissions {
                can_resolve: true,
                can_unresolve: false,
            },
        }
    );
    assert_eq!(
        asked.recv().unwrap(),
        ("ReadBackThread".to_owned(), json!({ "id": "T1" }))
    );

    let another = github(answered_thread("T2"))
        .read_back_thread(&thread)
        .unwrap_err();
    assert_eq!(another.kind, ErrorKind::QueryRefused);
    for node in [json!({ "__typename": "Issue", "id": "I_1" }), Value::Null] {
        let problem = github(answered_node(node))
            .read_back_thread(&thread)
            .unwrap_err();
        assert_eq!(problem.kind, ErrorKind::NotFound);
    }
}

/// Replays the write fixture under `pr-1173/<scenario>` with `write`, answering as the live write path
/// would, and returns the answer's `data`.
fn replay_review_write(
    scenario: &str,
    write: &crate::github::Write,
    selection: Selection<'_>,
) -> Value {
    use crate::github::Transport as _;
    let dir = crate::testing::recordings().join("pr-1173").join(scenario);
    let replayer = Replayer::new(dir);
    let reply = replayer
        .write(
            &crate::github::testing::token(),
            &crate::github::testing::writable(),
            (write, selection),
        )
        .unwrap();
    let body: Value = serde_json::from_str(&reply.body).unwrap();
    body["data"].clone()
}

#[test]
fn scripted_review_thread_fixtures_replay_as_accepted_threads() {
    use tsugiki_token::{DiffSide, NodeId, ReviewLine, ReviewThreadTarget};

    for (scenario, line, subject_type) in [
        ("thread-single-line", 1, SubjectType::Line),
        ("thread-range", 3, SubjectType::Line),
        ("thread-file", 1, SubjectType::File),
    ] {
        let path = "test-fixture.txt".to_owned();
        let target = match scenario {
            "thread-range" => ReviewThreadTarget::Line {
                path: path.clone(),
                start: Some(ReviewLine {
                    side: DiffSide::Left,
                    line: 2,
                }),
                end: ReviewLine {
                    side: DiffSide::Right,
                    line: 3,
                },
            },
            "thread-file" => ReviewThreadTarget::File { path: path.clone() },
            _ => ReviewThreadTarget::Line {
                path: path.clone(),
                start: None,
                end: ReviewLine {
                    side: DiffSide::Right,
                    line: 1,
                },
            },
        };
        let write = crate::github::Write::AddPullRequestReviewThread {
            pull_request: NodeId::new("PR_1".to_owned()),
            target,
            body: "Fixture thread".to_owned(),
        };
        let data = replay_review_write(scenario, &write, ADDED_REVIEW_THREAD);
        let answer: AddedReviewThreadAnswer = serde_json::from_value(data).unwrap();
        let AcceptedReviewWrite::NewThread {
            thread,
            review,
            head,
        } = answer.accepted().unwrap()
        else {
            panic!("{scenario} should be a new thread");
        };
        assert_eq!(thread.path, "test-fixture.txt", "{scenario}");
        assert!(thread.id.as_str().starts_with("PRRT_"), "{scenario}");
        assert_eq!(review.state, ReviewState::Pending, "{scenario}");
        assert!(!review.id.as_str().is_empty(), "{scenario}");
        assert_eq!(head.as_str().len(), 40, "{scenario}");
        assert_eq!(thread.comments.len(), 1, "{scenario}");
        assert_eq!(thread.comments[0].submission, Submission::Pending);
        match (subject_type, thread.subject) {
            (SubjectType::Line, Subject::Line { line: got, .. }) => {
                assert_eq!(got, Some(line), "{scenario}");
            }
            (SubjectType::File, Subject::File) => {}
            (_, other) => panic!("{scenario} has another subject: {other:?}"),
        }
    }
}

#[test]
fn scripted_review_reply_fixtures_replay_as_submitted_and_pending() {
    use tsugiki_token::NodeId;

    let write = crate::github::Write::AddPullRequestReviewThreadReply {
        review: Some(NodeId::new("PRR_1".to_owned())),
        thread: NodeId::new("PRRT_1".to_owned()),
        body: "Thanks".to_owned(),
    };
    for (scenario, submission, state) in [
        ("reply-start", Submission::Pending, ReviewState::Pending),
        ("reply-pending", Submission::Pending, ReviewState::Pending),
    ] {
        let data = replay_review_write(scenario, &write, ADDED_REVIEW_REPLY);
        let answer: AddedReviewReplyAnswer = serde_json::from_value(data).unwrap();
        let AcceptedReviewWrite::Reply {
            thread,
            comment,
            review,
            head,
        } = answer.accepted(ThreadId::new("PRRT_1")).unwrap()
        else {
            panic!("{scenario} should be a reply");
        };
        assert_eq!(thread, ThreadId::new("PRRT_1"), "{scenario}");
        assert_eq!(comment.submission, submission, "{scenario}");
        assert_eq!(review.state, state, "{scenario}");
        assert!(!review.id.as_str().is_empty(), "{scenario}");
        assert_eq!(head.as_str().len(), 40, "{scenario}");
    }
}

#[test]
fn scripted_null_review_write_fixtures_are_refused() {
    use tsugiki_token::NodeId;

    let thread = crate::github::Write::AddPullRequestReviewThread {
        pull_request: NodeId::new("PR_1".to_owned()),
        target: tsugiki_token::ReviewThreadTarget::File {
            path: "not-in-the-diff.txt".to_owned(),
        },
        body: "Thanks".to_owned(),
    };
    let answer: AddedReviewThreadAnswer = serde_json::from_value(replay_review_write(
        "thread-null",
        &thread,
        ADDED_REVIEW_THREAD,
    ))
    .unwrap();
    let problem = answer.accepted().unwrap_err();
    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(problem.message, "GitHub returned no review thread.");

    let reply = crate::github::Write::AddPullRequestReviewThreadReply {
        review: Some(NodeId::new("PRR_1".to_owned())),
        thread: NodeId::new("PRRT_1".to_owned()),
        body: "Thanks".to_owned(),
    };
    let answer: AddedReviewReplyAnswer = serde_json::from_value(replay_review_write(
        "reply-null",
        &reply,
        ADDED_REVIEW_REPLY,
    ))
    .unwrap();
    let problem = answer.accepted(ThreadId::new("PRRT_1")).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(problem.message, "GitHub returned no review comment.");
}

#[test]
fn scripted_comment_now_fixture_replays_as_a_commented_thread() {
    use tsugiki_token::{NodeId, ReviewLine};

    let write = crate::github::Write::CommentNowPullRequestReview {
        pull_request: NodeId::new("PR_1".to_owned()),
        commit_oid: "8ca3cddf0d72a1dd64ae9978ab6bad133f24695d".to_owned(),
        path: "test-fixture.txt".to_owned(),
        start: None,
        end: ReviewLine {
            side: tsugiki_token::DiffSide::Right,
            line: 1,
        },
        body: "Fixture comment now, single line.".to_owned(),
    };
    let fragments = commented_review_fragments();
    let selection = Selection {
        payload: COMMENTED_REVIEW_PAYLOAD,
        fragments: &fragments,
    };
    let data = replay_review_write("comment-now", &write, selection);
    let answer: CommentNowAnswer = serde_json::from_value(data).unwrap();
    let target = NewThreadTarget::Line {
        path: "test-fixture.txt".to_owned(),
        side: Side::Right,
        line: 1,
        start: None,
        head: CommitSha::parse("8ca3cddf0d72a1dd64ae9978ab6bad133f24695d").unwrap(),
    };
    // The recording names the fixture PR as it scrubbed it: number 1173 under its stand-in owner.
    let repository = RepositoryName::parse("user-3/tsugiki").unwrap();
    let AcceptedReviewWrite::Commented { thread, submitted } = answer
        .commented((
            &target,
            "Fixture comment now, single line.",
            &repository,
            1173,
        ))
        .unwrap()
    else {
        panic!("should be a commented thread");
    };
    assert_eq!(thread.path, "test-fixture.txt");
    assert_eq!(thread.comments.len(), 1);
    assert_eq!(thread.comments[0].body, "Fixture comment now, single line.");
    assert_eq!(submitted.state, ReviewState::Commented);
}

/// A Comment now answer as `commented` reads it, with the comment's and Review's fields open to change.
fn commented_answer_data(comment: Value, review_changes: &Value) -> Value {
    let mut review = json!({
        "id": "PRR_new",
        "fullDatabaseId": "78",
        "state": "COMMENTED",
        "submittedAt": "2026-11-04T10:00:00Z",
        "comments": { "nodes": [comment] },
        "pullRequest": pr_node(1173, &json!({
            "__typename": "PullRequest",
            "repository": {
                "nameWithOwner": "tsugiki/tsugiki",
                "defaultBranchRef": { "name": "main" },
            },
        })),
    });
    for (key, value) in review_changes.as_object().unwrap() {
        review[key] = value.clone();
    }
    json!({ "addPullRequestReview": { "pullRequestReview": review } })
}

fn commented_data_comment() -> Value {
    let comment = read_back_comment(
        "91",
        "Looks good",
        "octocat",
        "2026-11-04T10:00:05Z",
        "COMMENTED",
    );
    let mut comment = stamp_line_comment(comment, "Looks good", "test-fixture.txt", 1);
    comment["pullRequestReview"] =
        json!({ "id": "PRR_new", "fullDatabaseId": "78", "state": "COMMENTED" });
    comment
}

#[expect(
    clippy::too_many_lines,
    reason = "each refusal case is one branch of the confirmation, checked in sequence"
)]
#[test]
fn a_comment_now_answer_confirms_only_a_commented_review_of_the_named_pr() {
    let target = NewThreadTarget::Line {
        path: "test-fixture.txt".to_owned(),
        side: Side::Right,
        line: 1,
        start: None,
        head: CommitSha::parse("8ca3cddf0d72a1dd64ae9978ab6bad133f24695d").unwrap(),
    };
    let repository = RepositoryName::parse("tsugiki/tsugiki").unwrap();
    let asked = |data: Value| {
        let answer: CommentNowAnswer = serde_json::from_value(data).unwrap();
        answer.commented((&target, "Looks good", &repository, 1173))
    };
    let good = || commented_answer_data(commented_data_comment(), &json!({}));

    // A Review still Pending, or one GitHub names no PR for, confirms nothing.
    assert!(
        asked(commented_answer_data(
            commented_data_comment(),
            &json!({ "state": "PENDING" })
        ))
        .is_err()
    );
    assert!(
        asked(commented_answer_data(
            commented_data_comment(),
            &json!({ "pullRequest": Value::Null })
        ))
        .is_err()
    );
    // Another PR's Review, or another Repository's, is not this send's.
    let mut wrong_number = good();
    wrong_number["addPullRequestReview"]["pullRequestReview"]["pullRequest"]["number"] = json!(8);
    assert!(asked(wrong_number).is_err());
    let mut wrong_repository = good();
    wrong_repository["addPullRequestReview"]["pullRequestReview"]["pullRequest"]["repository"] =
        json!({ "nameWithOwner": "someone-else/tsugiki" });
    assert!(asked(wrong_repository).is_err());
    // A whole-file send confirms nothing this way, whatever the answer says.
    let file = NewThreadTarget::File {
        path: "test-fixture.txt".to_owned(),
    };
    let answer: CommentNowAnswer = serde_json::from_value(good()).unwrap();
    assert!(
        answer
            .commented((&file, "Looks good", &repository, 1173))
            .is_err()
    );
    // A comment at another line than the send's confirms nothing, however else it matches.
    let mut wrong_line = commented_data_comment();
    wrong_line["line"] = json!(2);
    wrong_line["originalLine"] = json!(2);
    assert!(asked(commented_answer_data(wrong_line, &json!({}))).is_err());
    // A range whose start only its original line names still confirms: GitHub answers a moved
    // range with the start it moved from.
    let range_target = NewThreadTarget::Line {
        path: "test-fixture.txt".to_owned(),
        side: Side::Right,
        line: 1,
        start: Some(NewThreadStart {
            side: Side::Left,
            line: 1,
        }),
        head: CommitSha::parse("8ca3cddf0d72a1dd64ae9978ab6bad133f24695d").unwrap(),
    };
    let mut moved_start = commented_data_comment();
    moved_start["originalStartLine"] = json!(1);
    let answer: CommentNowAnswer =
        serde_json::from_value(commented_answer_data(moved_start, &json!({}))).unwrap();
    assert!(
        answer
            .commented((&range_target, "Looks good", &repository, 1173))
            .is_ok()
    );
}

#[test]
fn a_comment_now_answer_needs_the_comment_in_its_own_review() {
    let target = NewThreadTarget::Line {
        path: "test-fixture.txt".to_owned(),
        side: Side::Right,
        line: 1,
        start: None,
        head: CommitSha::parse("8ca3cddf0d72a1dd64ae9978ab6bad133f24695d").unwrap(),
    };
    let repository = RepositoryName::parse("tsugiki/tsugiki").unwrap();
    let asked = |data: Value| {
        let answer: CommentNowAnswer = serde_json::from_value(data).unwrap();
        answer.commented((&target, "Looks good", &repository, 1173))
    };

    // A comment in another Reviewmatched the body and place but starts no thread here.
    let mut other_review = commented_data_comment();
    other_review["pullRequestReview"]["id"] = json!("PRR_elsewhere");
    assert!(asked(commented_answer_data(other_review, &json!({}))).is_err());
    // Without the comment's database ID no thread can stand under a key of its own.
    let mut no_id = commented_data_comment();
    no_id["fullDatabaseId"] = Value::Null;
    assert!(asked(commented_answer_data(no_id, &json!({}))).is_err());
    // A minimized comment opens hidden, as a read gives it.
    let mut minimized = commented_data_comment();
    minimized["isMinimized"] = json!(true);
    minimized["minimizedReason"] = json!("OFF_TOPIC");
    let AcceptedReviewWrite::Commented { thread, .. } =
        asked(commented_answer_data(minimized, &json!({}))).unwrap()
    else {
        panic!("should be a commented thread");
    };
    assert_eq!(
        thread.opening,
        Opening::Hidden {
            reason: HiddenReason::OffTopic
        }
    );
    // A whole-file subject starts no thread here, whatever Review the comment sits in: the
    // `threads` input has no such subject, so a send could never have made one.
    let mut file_comment = commented_data_comment();
    file_comment["subjectType"] = json!("FILE");
    let wire: CommentNowCommentWire = serde_json::from_value(file_comment).unwrap();
    assert!(
        wire.thread(&NodeId::new("PRR_new".to_owned()), Side::Right)
            .is_none()
    );
}

#[expect(
    clippy::cognitive_complexity,
    reason = "each candidate case is one branch of the search, checked in sequence"
)]
#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn read_back_commented_thread_skips_incomplete_and_older_candidates() {
    let target = NewThreadTarget::Line {
        path: "Lib/ast.py".to_owned(),
        side: Side::Right,
        line: 12,
        start: None,
        head: CommitSha::parse(READ_BACK_HEAD).unwrap(),
    };
    let account = Login::new("octocat");
    let since = moment("2026-11-04T10:00:00Z");
    let found = |script: Scripted, baseline: Option<ReviewId>| {
        github(script).find_commented_review_thread(
            &NodeId::new("PR_42".to_owned()),
            ReviewThreadMatch {
                body: "Looks good",
                since,
                account: Some(&account),
                target: &target,
            },
            baseline,
        )
    };
    let candidate = |review_database: Option<&str>| {
        let mut comment = read_back_comment(
            "71",
            "Looks good",
            "octocat",
            "2026-11-04T10:00:05Z",
            "COMMENTED",
        );
        comment["pullRequestReview"]["fullDatabaseId"] =
            review_database.map_or(Value::Null, |id| json!(id));
        read_back_thread("PRRT_new", comment)
    };

    // A candidate whose Review names no database ID never confirms against a baseline.
    let no_database = Scripted::new(vec![read_back_threads_page(&[candidate(None)], None)]).0;
    assert!(
        found(no_database, Some(ReviewId::new(77)))
            .unwrap()
            .is_none()
    );
    // With no baseline kept, the same candidate confirms on body, author, anchor and time alone.
    let no_baseline = Scripted::new(vec![read_back_threads_page(&[candidate(None)], None)]).0;
    let (thread, review, _head) = found(no_baseline, None).unwrap().unwrap();
    assert_eq!(thread.id, ThreadId::new("PRRT_new"));
    assert_eq!(review.id.as_str(), "PRR_9");
    // A Review at or before the baseline doesn't confirm, however new the comment is.
    let baseline_review =
        Scripted::new(vec![read_back_threads_page(&[candidate(Some("77"))], None)]).0;
    assert!(
        found(baseline_review, Some(ReviewId::new(77)))
            .unwrap()
            .is_none()
    );
    // A thread with no comments yet is skipped, and one whose first comment predates the send
    // ends the search: nothing older can be this send's either.
    let mut empty = candidate(Some("78"));
    empty["comments"] = json!({ "totalCount": 0, "nodes": [] });
    let empty_page = Scripted::new(vec![read_back_threads_page(&[empty], None)]).0;
    assert!(
        found(empty_page, Some(ReviewId::new(77)))
            .unwrap()
            .is_none()
    );
    let mut older_comment = read_back_comment(
        "70",
        "Looks good",
        "octocat",
        "2026-11-04T09:00:00Z",
        "COMMENTED",
    );
    older_comment["pullRequestReview"]["fullDatabaseId"] = json!("78");
    let older_page = Scripted::new(vec![read_back_threads_page(
        &[read_back_thread("PRRT_old", older_comment)],
        None,
    )])
    .0;
    assert!(
        found(older_page, Some(ReviewId::new(77)))
            .unwrap()
            .is_none()
    );
    // A matching thread whose Review names no state, or whose PR names no head, is skipped,
    // not an error: a later thread may still be this send's.
    let mut no_state = candidate(Some("78"));
    no_state["comments"]["nodes"][0]["pullRequestReview"]["state"] = Value::Null;
    let no_state_page = Scripted::new(vec![read_back_threads_page(&[no_state], None)]).0;
    assert!(
        found(no_state_page, Some(ReviewId::new(77)))
            .unwrap()
            .is_none()
    );
    let mut no_head = candidate(Some("78"));
    no_head["pullRequest"]["headRefOid"] = json!("not-a-sha");
    let no_head_page = Scripted::new(vec![read_back_threads_page(&[no_head], None)]).0;
    assert!(
        found(no_head_page, Some(ReviewId::new(77)))
            .unwrap()
            .is_none()
    );
    // A matching comment in no Review at all cannot be placed, so it is skipped too.
    let mut no_review = candidate(Some("78"));
    no_review["comments"]["nodes"][0]["pullRequestReview"] = Value::Null;
    let no_review_page = Scripted::new(vec![read_back_threads_page(&[no_review], None)]).0;
    assert!(
        found(no_review_page, Some(ReviewId::new(77)))
            .unwrap()
            .is_none()
    );
    // GitHub no longer returning the PR is an error, not a miss.
    for node in [json!({ "__typename": "Issue" }), Value::Null] {
        let problem = found(answered_node(node), None).unwrap_err();
        assert_eq!(problem.kind, ErrorKind::NotFound);
    }
    // A first page with no match pages back once, and the search ends there when it has no page.
    let mut other_body = candidate(Some("78"));
    other_body["comments"]["nodes"][0]["body"] = json!("Another note");
    let paged = Scripted::new(vec![
        read_back_threads_page(&[other_body], Some("older")),
        read_back_threads_page(&[], None),
    ])
    .0;
    assert!(found(paged, None).unwrap().is_none());
    // A candidate in a Pending review is a draft, not this send's submitted Review: skipped,
    // however new.
    let mut pending = candidate(Some("78"));
    pending["comments"]["nodes"][0]["pullRequestReview"]["state"] = json!("PENDING");
    let pending_page = Scripted::new(vec![read_back_threads_page(&[pending], None)]).0;
    assert!(
        found(pending_page, Some(ReviewId::new(77)))
            .unwrap()
            .is_none()
    );
    // A page that offers no earlier cursor, or the cursor just used, ends the search in error
    // rather than looping on it.
    let stuck = Scripted::new(vec![
        read_back_threads_page(&[], Some("same")),
        read_back_threads_page(&[], Some("same")),
    ])
    .0;
    let problem = found(stuck, None).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(
        problem.message,
        "GitHub returned no earlier review thread page."
    );
}

const READ_BACK_HEAD: &str = "2222222222222222222222222222222222222222";

#[expect(
    clippy::too_many_arguments,
    reason = "a test comment names its id, body, author, time and review state in order"
)]
fn read_back_comment(id: &str, body: &str, author: &str, at: &str, review_state: &str) -> Value {
    let state = if review_state == "PENDING" {
        "PENDING"
    } else {
        "SUBMITTED"
    };
    json!({
        "fullDatabaseId": id,
        "state": state,
        "pullRequestReview": { "id": "PRR_9", "state": review_state },
        "author": { "login": author },
        "createdAt": at,
        "body": body,
        "bodyHTML": format!("<p>{body}</p>"),
        "bodyText": body,
        "isMinimized": false,
        "minimizedReason": null,
        "diffHunk": "",
        "viewerDidAuthor": author == "octocat",
    })
}

fn read_back_thread(id: &str, comment: Value) -> Value {
    json!({
        "id": id,
        "isResolved": false,
        "viewerCanResolve": false,
        "viewerCanUnresolve": false,
        "isOutdated": false,
        "path": "Lib/ast.py",
        "line": 12,
        "originalLine": 12,
        "startLine": null,
        "originalStartLine": null,
        "diffSide": "RIGHT",
        "startDiffSide": null,
        "subjectType": "LINE",
        "pullRequest": { "headRefOid": READ_BACK_HEAD },
        "comments": { "totalCount": 1, "nodes": [comment] },
    })
}

fn read_back_reply_page(
    thread: &str,
    nodes: Vec<Value>,
    previous: Option<&str>,
) -> Result<Reply, Unreachable> {
    answer(
        json!({
            "node": {
                "__typename": "PullRequestReviewThread",
                "id": thread,
                "pullRequest": { "headRefOid": READ_BACK_HEAD },
                "comments": {
                    "nodes": nodes,
                    "pageInfo": {
                        "hasPreviousPage": previous.is_some(),
                        "startCursor": previous,
                    },
                },
            },
        }),
        RATE_LIMIT,
    )
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn read_back_finds_a_pending_thread_across_pages_and_normalizes_its_body() {
    let target = NewThreadTarget::Line {
        path: "Lib/ast.py".to_owned(),
        side: Side::Right,
        line: 12,
        start: None,
        head: CommitSha::parse(READ_BACK_HEAD).unwrap(),
    };
    let account = Login::new("octocat");
    let since = moment("2026-11-04T10:00:00Z");
    let older = read_back_thread(
        "PRRT_other",
        read_back_comment(
            "70",
            "Looks good\nsecond line",
            "another-reviewer",
            "2026-11-04T10:00:05Z",
            "PENDING",
        ),
    );
    let matching = read_back_thread(
        "PRRT_new",
        read_back_comment(
            "71",
            "Looks good\nsecond line",
            "octocat",
            "2026-11-04T10:00:05Z",
            "PENDING",
        ),
    );
    let (script, asked) = Scripted::new(vec![
        read_back_threads_page(&[older], Some("older")),
        read_back_threads_page(&[matching], None),
    ]);
    let accepted = github(script)
        .find_posted_review_thread(
            &NodeId::new("PR_42".to_owned()),
            ReviewThreadMatch {
                body: "Looks good  \r\nsecond line  ",
                since,
                account: Some(&account),
                target: &target,
            },
        )
        .unwrap()
        .unwrap();
    let AcceptedReviewWrite::NewThread {
        thread,
        review,
        head,
    } = accepted
    else {
        panic!("expected a new thread");
    };
    assert_eq!(thread.id, ThreadId::new("PRRT_new"));
    assert_eq!(thread.comments.len(), 1);
    assert_eq!(thread.comments[0].id, Some(ThreadCommentId::new(71)));
    assert_eq!(thread.comments[0].submission, Submission::Pending);
    assert_eq!(review.id, NodeId::new("PRR_9".to_owned()));
    assert_eq!(review.state, ReviewState::Pending);
    assert_eq!(head, CommitSha::parse(READ_BACK_HEAD).unwrap());
    assert_eq!(
        asked.try_iter().collect::<Vec<_>>(),
        [
            (
                "ReadBackReviewThread".to_owned(),
                json!({ "id": "PR_42", "before": null }),
            ),
            (
                "ReadBackReviewThread".to_owned(),
                json!({ "id": "PR_42", "before": "older" }),
            ),
        ]
    );
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn read_back_thread_requires_a_complete_pending_review_candidate() {
    let target = NewThreadTarget::Line {
        path: "Lib/ast.py".to_owned(),
        side: Side::Right,
        line: 12,
        start: None,
        head: CommitSha::parse(READ_BACK_HEAD).unwrap(),
    };
    let account = Login::new("octocat");
    let since = moment("2026-11-04T10:00:00Z");
    let submitted = read_back_thread(
        "PRRT_new",
        read_back_comment(
            "71",
            "Looks good",
            "octocat",
            "2026-11-04T10:00:05Z",
            "COMMENTED",
        ),
    );
    let expected = |script: Scripted| {
        github(script).find_posted_review_thread(
            &NodeId::new("PR_42".to_owned()),
            ReviewThreadMatch {
                body: "Looks good",
                since,
                account: Some(&account),
                target: &target,
            },
        )
    };
    assert!(
        expected(github_for_node(json!({
            "__typename": "PullRequest",
            "reviewThreads": {
                "nodes": [submitted],
                "pageInfo": { "hasPreviousPage": false, "startCursor": null },
            },
        })))
        .unwrap()
        .is_none()
    );
    let mut empty = read_back_thread(
        "PRRT_empty",
        read_back_comment(
            "72",
            "Looks good",
            "octocat",
            "2026-11-04T10:00:05Z",
            "PENDING",
        ),
    );
    empty["comments"] = json!({ "totalCount": 0, "nodes": [] });
    let empty_page = Scripted::new(vec![read_back_threads_page(&[empty], None)]).0;
    assert!(expected(empty_page).unwrap().is_none());
    let missing_cursor = answered_node(json!({
        "__typename": "PullRequest",
        "reviewThreads": {
            "nodes": [],
            "pageInfo": { "hasPreviousPage": true, "startCursor": null },
        },
    }));
    let problem = expected(missing_cursor).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    let repeated = Scripted::new(vec![
        read_back_threads_page(&[], Some("same")),
        read_back_threads_page(&[], Some("same")),
    ])
    .0;
    let problem = expected(repeated).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    for node in [json!({ "__typename": "Issue" }), Value::Null] {
        let problem = expected(answered_node(node)).unwrap_err();
        assert_eq!(problem.kind, ErrorKind::NotFound);
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn read_back_finds_a_reply_in_the_thread_and_pages_backwards() {
    let thread = ThreadId::new("PRRT_1");
    let account = Login::new("octocat");
    let since = moment("2026-11-04T10:00:00Z");
    let review = NodeId::new("PRR_9".to_owned());
    let reply = read_back_comment(
        "96",
        "Thanks",
        "octocat",
        "2026-11-04T10:00:05Z",
        "COMMENTED",
    );
    let other = read_back_comment(
        "95",
        "Thanks",
        "another-reviewer",
        "2026-11-04T10:00:05Z",
        "COMMENTED",
    );
    let (script, asked) = Scripted::new(vec![
        read_back_reply_page("PRRT_1", vec![other], Some("older")),
        read_back_reply_page("PRRT_1", vec![reply], None),
    ]);
    let accepted = github(script)
        .find_posted_review_reply(
            &thread,
            ReviewReplyMatch {
                body: "Thanks",
                since,
                account: Some(&account),
                review: Some(&review),
            },
        )
        .unwrap()
        .unwrap();
    let AcceptedReviewWrite::Reply {
        thread: replied,
        comment,
        review,
        head,
    } = accepted
    else {
        panic!("expected a reply");
    };
    assert_eq!(replied, thread);
    assert_eq!(comment.id, Some(ThreadCommentId::new(96)));
    assert_eq!(comment.submission, Submission::Submitted);
    assert_eq!(review.id, NodeId::new("PRR_9".to_owned()));
    assert_eq!(review.state, ReviewState::Commented);
    assert_eq!(head, CommitSha::parse(READ_BACK_HEAD).unwrap());
    assert_eq!(
        asked.try_iter().collect::<Vec<_>>(),
        [
            (
                "ReadBackReviewReply".to_owned(),
                json!({ "id": "PRRT_1", "before": null }),
            ),
            (
                "ReadBackReviewReply".to_owned(),
                json!({ "id": "PRRT_1", "before": "older" }),
            ),
        ]
    );
}

#[test]
fn read_back_matches_a_legacy_reply_that_saved_no_review() {
    let thread = ThreadId::new("PRRT_1");
    let account = Login::new("octocat");
    let since = moment("2026-11-04T10:00:00Z");
    let reply = read_back_comment(
        "96",
        "Thanks",
        "octocat",
        "2026-11-04T10:00:05Z",
        "COMMENTED",
    );
    let (script, _) = Scripted::new(vec![read_back_reply_page("PRRT_1", vec![reply], None)]);
    let accepted = github(script)
        .find_posted_review_reply(
            &thread,
            ReviewReplyMatch {
                body: "Thanks",
                since,
                account: Some(&account),
                review: None,
            },
        )
        .unwrap();
    assert!(accepted.is_some());
}

#[test]
fn read_back_requires_a_comment_with_its_review() {
    let thread = ThreadId::new("PRRT_1");
    let account = Login::new("octocat");
    let since = moment("2026-11-04T10:00:00Z");
    let review = NodeId::new("PRR_9".to_owned());
    let mut reply = read_back_comment(
        "96",
        "Thanks",
        "octocat",
        "2026-11-04T10:00:05Z",
        "COMMENTED",
    );
    reply["pullRequestReview"] = Value::Null;
    let (script, _) = Scripted::new(vec![read_back_reply_page("PRRT_1", vec![reply], None)]);
    let problem = github(script)
        .find_posted_review_reply(
            &thread,
            ReviewReplyMatch {
                body: "Thanks",
                since,
                account: Some(&account),
                review: Some(&review),
            },
        )
        .unwrap_err();
    assert_eq!(problem.kind, ErrorKind::QueryRefused);
}

#[test]
fn read_back_falls_back_to_viewer_did_author_when_no_account_was_saved() {
    let target = NewThreadTarget::Line {
        path: "Lib/ast.py".to_owned(),
        side: Side::Right,
        line: 12,
        start: None,
        head: CommitSha::parse(READ_BACK_HEAD).unwrap(),
    };
    let since = moment("2026-11-04T10:00:00Z");
    let candidate = read_back_thread(
        "PRRT_new",
        read_back_comment(
            "71",
            "Looks good",
            "octocat",
            "2026-11-04T10:00:05Z",
            "PENDING",
        ),
    );
    let (script, _) = Scripted::new(vec![read_back_threads_page(&[candidate], None)]);
    let accepted = github(script)
        .find_posted_review_thread(
            &NodeId::new("PR_42".to_owned()),
            ReviewThreadMatch {
                body: "Looks good",
                since,
                account: None,
                target: &target,
            },
        )
        .unwrap()
        .unwrap();
    let AcceptedReviewWrite::NewThread { thread, .. } = accepted else {
        panic!("expected a new thread");
    };
    assert_eq!(thread.id, ThreadId::new("PRRT_new"));
}

#[test]
fn read_back_reply_rejects_another_thread_and_incomplete_pages() {
    let thread = ThreadId::new("PRRT_1");
    let account = Login::new("octocat");
    let since = moment("2026-11-04T10:00:00Z");
    let review = NodeId::new("PRR_9".to_owned());
    let expected = |script: Scripted| {
        github(script).find_posted_review_reply(
            &thread,
            ReviewReplyMatch {
                body: "Thanks",
                since,
                account: Some(&account),
                review: Some(&review),
            },
        )
    };
    let another = Scripted::new(vec![read_back_reply_page("PRRT_other", vec![], None)]).0;
    assert!(expected(another).unwrap().is_none());
    let mut other_review = read_back_comment(
        "96",
        "Thanks",
        "octocat",
        "2026-11-04T10:00:05Z",
        "COMMENTED",
    );
    other_review["pullRequestReview"]["id"] = json!("PRR_other");
    let another_review = Scripted::new(vec![read_back_reply_page(
        "PRRT_1",
        vec![other_review],
        None,
    )])
    .0;
    assert!(expected(another_review).unwrap().is_none());
    let missing_cursor = answered_node(json!({
        "__typename": "PullRequestReviewThread",
        "id": "PRRT_1",
        "pullRequest": { "headRefOid": READ_BACK_HEAD },
        "comments": {
            "nodes": [],
            "pageInfo": { "hasPreviousPage": true, "startCursor": null },
        },
    }));
    let problem = expected(missing_cursor).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    let repeated = Scripted::new(vec![
        read_back_reply_page("PRRT_1", vec![], Some("same")),
        read_back_reply_page("PRRT_1", vec![], Some("same")),
    ])
    .0;
    let problem = expected(repeated).unwrap_err();
    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    for node in [json!({ "__typename": "Issue" }), Value::Null] {
        let problem = expected(answered_node(node)).unwrap_err();
        assert_eq!(problem.kind, ErrorKind::NotFound);
    }
}

fn answered_thread(id: &str) -> crate::github::testing::Scripted {
    github_for_node(json!({
        "__typename": "PullRequestReviewThread",
        "id": id,
        "isResolved": true,
        "viewerCanResolve": false,
        "viewerCanUnresolve": true,
    }))
}

fn answered_node(node: Value) -> crate::github::testing::Scripted {
    github_for_node(node)
}

fn github_for_node(node: Value) -> crate::github::testing::Scripted {
    Scripted::new(vec![answer(json!({ "node": node }), RATE_LIMIT)]).0
}

/// A written review comment as an edit's mutation returns it, naming draft `id`.
fn edited_comment(id: &str, review: &str, review_state: &str, body: &str) -> Value {
    let mut comment = written_comment("91", review, review_state, body);
    comment["id"] = json!(id);
    comment["body"] = json!(body);
    comment
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn an_updated_review_comment_answer_confirms_only_the_edited_draft() {
    let draft = DraftId::new("PRRC_1");
    let review = NodeId::new("PRR_1".to_owned());
    let accepted = |data: Value, body: &str| {
        let answer: UpdatedReviewCommentAnswer = serde_json::from_value(data).unwrap();
        answer.accepted((&draft, &review, body))
    };

    let comment = edited_comment("PRRC_1", "PRR_1", "PENDING", "A note\nwith spaces");
    let edit = accepted(
        json!({
            "updatePullRequestReviewComment": { "pullRequestReviewComment": comment }
        }),
        "A note\r\nwith spaces  ",
    )
    .unwrap();
    let AcceptedReviewWrite::Edit {
        comment,
        review: returned,
    } = edit
    else {
        panic!("an accepted edit gives an edit");
    };
    assert_eq!(comment.body, "A note\nwith spaces");
    assert_eq!(comment.draft, Some(DraftId::new("PRRC_1")));
    assert_eq!(comment.comment.body_html, "<p>A note\nwith spaces</p>");
    assert_eq!(returned.id, NodeId::new("PRR_1".to_owned()));
    assert_eq!(returned.state, ReviewState::Pending);

    let unconfirmed = |data: Value| {
        let problem = accepted(data, "A note").unwrap_err();
        assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
        assert_eq!(
            problem.message,
            "GitHub returned a comment that doesn't confirm the edit."
        );
    };
    for data in [
        json!({ "updatePullRequestReviewComment": null }),
        json!({ "updatePullRequestReviewComment": { "pullRequestReviewComment": null } }),
    ] {
        unconfirmed(data);
    }
    let with = |changes: &[(&str, Value)]| {
        let mut comment = edited_comment("PRRC_1", "PRR_1", "PENDING", "A note");
        for (key, value) in changes {
            comment[*key] = value.clone();
        }
        json!({ "updatePullRequestReviewComment": { "pullRequestReviewComment": comment } })
    };
    for data in [
        with(&[("id", json!("PRRC_other"))]),
        with(&[("body", json!("Another note"))]),
        with(&[("pullRequestReview", Value::Null)]),
        with(&[(
            "pullRequestReview",
            json!({ "id": "PRR_other", "state": "PENDING" }),
        )]),
        with(&[(
            "pullRequestReview",
            json!({ "id": "PRR_1", "state": "COMMENTED" }),
        )]),
        with(&[("state", json!("SUBMITTED"))]),
    ] {
        unconfirmed(data);
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn reading_back_a_comment_asks_by_draft_id_and_checks_its_identity() {
    let draft = DraftId::new("PRRC_1");
    let node = |id: &str, review: Value| {
        json!({ "node": {
            "__typename": "PullRequestReviewComment",
            "id": id,
            "body": "A note",
            "fullDatabaseId": "91",
            "pullRequestReview": review,
            "author": { "login": "octocat" },
            "createdAt": "2026-11-04T10:00:00Z",
            "bodyHTML": "<p>A note</p>",
            "bodyText": "A note",
            "isMinimized": false,
            "minimizedReason": null,
            "diffHunk": HUNK,
        } })
    };
    let (script, asked) = Scripted::new(vec![answer(
        node("PRRC_1", json!({ "id": "PRR_1", "state": "PENDING" })),
        RATE_LIMIT,
    )]);
    let found = github(script)
        .read_back_review_comment(&draft)
        .unwrap()
        .unwrap();
    assert_eq!(
        asked.recv().unwrap(),
        (
            "ReadBackReviewComment".to_owned(),
            json!({ "id": "PRRC_1" })
        )
    );
    assert_eq!(found.comment.body, "A note");
    assert_eq!(found.comment.draft, Some(DraftId::new("PRRC_1")));
    assert_eq!(found.comment.submission, Submission::Pending);
    assert_eq!(
        found.review,
        Some(ReviewRef {
            id: NodeId::new("PRR_1".to_owned()),
            state: ReviewState::Pending,
        })
    );

    let (script, _) = Scripted::new(vec![answer(node("PRRC_1", Value::Null), RATE_LIMIT)]);
    let found = github(script)
        .read_back_review_comment(&draft)
        .unwrap()
        .unwrap();
    assert_eq!(found.review, None);

    let mismatched = answer(
        node("PRRC_other", json!({ "id": "PRR_1", "state": "PENDING" })),
        RATE_LIMIT,
    );
    let problem = github(Scripted::new(vec![mismatched]).0)
        .read_back_review_comment(&draft)
        .unwrap_err();
    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(problem.message, "GitHub returned another review comment.");

    for node in [json!({ "__typename": "Issue", "id": "I_1" }), Value::Null] {
        assert_eq!(
            github(answered_node(node))
                .read_back_review_comment(&draft)
                .unwrap(),
            None
        );
    }
}

#[test]
fn an_updated_review_comment_answer_confirms_only_the_edited_submitted_comment() {
    let posted = PostedId::new("PRRC_1");
    let accepted = |data: Value, body: &str| {
        let answer: UpdatedReviewCommentAnswer = serde_json::from_value(data).unwrap();
        answer.accepted_submitted((&posted, body))
    };

    let comment = edited_comment("PRRC_1", "PRR_1", "COMMENTED", "A note\nwith spaces");
    let edit = accepted(
        json!({
            "updatePullRequestReviewComment": { "pullRequestReviewComment": comment }
        }),
        "A note\r\nwith spaces  ",
    )
    .unwrap();
    let AcceptedReviewWrite::SubmittedEdit { comment } = edit else {
        panic!("an accepted submitted edit gives a submitted edit");
    };
    assert_eq!(comment.body, "A note\nwith spaces");
    assert_eq!(comment.posted, Some(PostedId::new("PRRC_1")));
    assert_eq!(comment.submission, Submission::Submitted);

    let unconfirmed = |data: Value| {
        let problem = accepted(data, "A note").unwrap_err();
        assert_eq!(problem.kind, ErrorKind::WriteOutcomeUnknown);
        assert_eq!(
            problem.message,
            "GitHub returned a comment that doesn't confirm the edit."
        );
    };
    for data in [
        json!({ "updatePullRequestReviewComment": null }),
        json!({ "updatePullRequestReviewComment": { "pullRequestReviewComment": null } }),
    ] {
        unconfirmed(data);
    }
    let with = |changes: &[(&str, Value)]| {
        let mut comment = edited_comment("PRRC_1", "PRR_1", "COMMENTED", "A note");
        for (key, value) in changes {
            comment[*key] = value.clone();
        }
        json!({ "updatePullRequestReviewComment": { "pullRequestReviewComment": comment } })
    };
    for data in [
        with(&[("id", json!("PRRC_other"))]),
        with(&[("body", json!("Another note"))]),
        with(&[("state", json!("PENDING"))]),
    ] {
        unconfirmed(data);
    }
}

#[test]
fn reading_back_a_submitted_comment_asks_by_posted_id_and_checks_its_identity() {
    let posted = PostedId::new("PRRC_1");
    let node = |id: &str| {
        json!({ "node": {
            "__typename": "PullRequestReviewComment",
            "id": id,
            "body": "A note",
            "fullDatabaseId": "91",
            "state": "SUBMITTED",
            "pullRequestReview": { "id": "PRR_1", "state": "COMMENTED" },
            "author": { "login": "octocat" },
            "createdAt": "2026-11-04T10:00:00Z",
            "bodyHTML": "<p>A note</p>",
            "bodyText": "A note",
            "isMinimized": false,
            "minimizedReason": null,
            "diffHunk": HUNK,
        } })
    };
    let (script, asked) = Scripted::new(vec![answer(node("PRRC_1"), RATE_LIMIT)]);
    let found = github(script)
        .read_back_submitted_comment(&posted)
        .unwrap()
        .unwrap();
    assert_eq!(
        asked.recv().unwrap(),
        (
            "ReadBackSubmittedComment".to_owned(),
            json!({ "id": "PRRC_1" })
        )
    );
    assert_eq!(found.body, "A note");
    assert_eq!(found.posted, Some(PostedId::new("PRRC_1")));
    assert_eq!(found.submission, Submission::Submitted);

    let mismatched = answer(node("PRRC_other"), RATE_LIMIT);
    let problem = github(Scripted::new(vec![mismatched]).0)
        .read_back_submitted_comment(&posted)
        .unwrap_err();
    assert_eq!(problem.kind, ErrorKind::QueryRefused);
    assert_eq!(problem.message, "GitHub returned another review comment.");

    for node in [json!({ "__typename": "Issue", "id": "I_1" }), Value::Null] {
        assert_eq!(
            github(answered_node(node))
                .read_back_submitted_comment(&posted)
                .unwrap(),
            None
        );
    }
}

#[test]
fn a_direct_read_back_without_a_pull_request_confirms_nothing() {
    let gone = answer(
        json!({ "repository": { "pullRequest": Value::Null } }),
        RATE_LIMIT,
    );
    let found = github(Scripted::new(vec![gone]).0)
        .read_back_new_review(
            &cpython(),
            8,
            (None, SubmitEvent::Approve, Some(&Login::new("octocat")), ""),
        )
        .unwrap();
    assert_eq!(found, None);
}

#[test]
fn the_edit_draft_recording_replays_as_an_accepted_edit() {
    let write = crate::github::Write::UpdatePullRequestReviewComment {
        comment: tsugiki_token::NodeId::new("PRRC_kwDOVfKsgM7J4kOl".to_owned()),
        body: "Fixture edited draft.".to_owned(),
    };
    let data = replay_review_write("edit-draft", &write, UPDATED_REVIEW_COMMENT);
    let answer: UpdatedReviewCommentAnswer = serde_json::from_value(data).unwrap();
    let draft = DraftId::new("PRRC_kwDOVfKsgM7J4kOl");
    let review = NodeId::new("PRR_kwDOVfKsgM8AAAABf8DP8Q".to_owned());
    let AcceptedReviewWrite::Edit {
        comment,
        review: returned,
    } = answer
        .accepted((&draft, &review, "Fixture edited draft."))
        .unwrap()
    else {
        panic!("the recording is an edit");
    };
    assert_eq!(comment.body, "Fixture edited draft.");
    assert_eq!(comment.draft, Some(DraftId::new("PRRC_kwDOVfKsgM7J4kOl")));
    assert_eq!(comment.id, Some(ThreadCommentId::new(4_999_672_817)));
    assert_eq!(returned.state, ReviewState::Pending);
    assert_eq!(returned.id.as_str(), "PRR_kwDOVfKsgM8AAAABf8DP8Q");
}

#[test]
fn the_edit_posted_recording_replays_as_an_accepted_edit() {
    use crate::facts::issue_content::CommentId;
    use crate::github::issue_content::{UPDATED_ISSUE_COMMENT, UpdatedIssueCommentAnswer};

    let comment = PostedId::new("IC_kwDOVfKsgM8AAAABsD93Wg");
    let write = crate::github::Write::UpdateIssueComment {
        comment: tsugiki_token::NodeId::new("IC_kwDOVfKsgM8AAAABsD93Wg".to_owned()),
        body: "Fixture edited comment.".to_owned(),
    };
    let data = replay_review_write("edit-posted", &write, UPDATED_ISSUE_COMMENT);
    let answer: UpdatedIssueCommentAnswer = serde_json::from_value(data).unwrap();
    let accepted = answer
        .accepted((&comment, "Fixture edited comment."))
        .unwrap();
    assert_eq!(accepted.body, "Fixture edited comment.");
    assert_eq!(accepted.node, Some(comment));
    assert_eq!(accepted.id, Some(CommentId::new(7_251_916_634)));
}

#[test]
fn the_edit_submitted_recording_replays_as_an_accepted_edit() {
    let posted = PostedId::new("PRRC_kwDOVfKsgM8AAAABKIiJuA");
    let write = crate::github::Write::UpdatePullRequestReviewComment {
        comment: tsugiki_token::NodeId::new("PRRC_kwDOVfKsgM8AAAABKIiJuA".to_owned()),
        body: "Fixture edited submitted comment.".to_owned(),
    };
    let data = replay_review_write("edit-submitted", &write, UPDATED_REVIEW_COMMENT);
    let answer: UpdatedReviewCommentAnswer = serde_json::from_value(data).unwrap();
    let accepted = answer
        .accepted_submitted((&posted, "Fixture edited submitted comment."))
        .unwrap();
    let AcceptedReviewWrite::SubmittedEdit { comment } = accepted else {
        panic!("the recording is a submitted edit");
    };
    assert_eq!(comment.body, "Fixture edited submitted comment.");
    assert_eq!(comment.posted, Some(posted));
    assert_eq!(comment.id, Some(ThreadCommentId::new(4_975_004_088)));
    assert_eq!(comment.submission, Submission::Submitted);
}

#[test]
fn the_edit_item_recording_replays_as_an_accepted_edit() {
    use crate::github::issue_content::{UPDATED_PULL_REQUEST, UpdatedPullRequestAnswer};

    let subject = tsugiki_token::NodeId::new("PR_kwDOVfKsgM8AAAABSrOHKQ".to_owned());
    let write = crate::github::Write::UpdatePullRequest {
        pull_request: subject.clone(),
        title: Some("Permanent GitHub write fixture for tests (edited)".to_owned()),
        body: Some("Fixture edited description.".to_owned()),
    };
    let data = replay_review_write("edit-item", &write, UPDATED_PULL_REQUEST);
    let answer: UpdatedPullRequestAnswer = serde_json::from_value(data).unwrap();
    let accepted = answer
        .accepted((
            &subject,
            "Permanent GitHub write fixture for tests (edited)",
            "Fixture edited description.",
        ))
        .unwrap();
    assert_eq!(
        accepted.title,
        "Permanent GitHub write fixture for tests (edited)"
    );
    assert_eq!(accepted.body, "Fixture edited description.");
    assert!(accepted.can_edit);
}

#[test]
fn recorded_deletions_show_whether_the_pending_review_survived() {
    let subject = NodeId::new("PR_kwDOVfKsgM8AAAABSrOHKQ".to_owned());
    let review = NodeId::new("PRR_kwDOVfKsgM8AAAABgPFLZw".to_owned());
    for (scenario, id, pending) in [
        ("delete-draft", "PRRC_kwDOVfKsgM8AAAABKveiWA", true),
        ("delete-last-draft", "PRRC_kwDOVfKsgM8AAAABKvep9Q", false),
    ] {
        let draft = DraftId::new(id);
        let write = crate::github::Write::DeletePullRequestReviewComment {
            comment: draft.node().clone(),
        };
        let payload = replay_review_write(scenario, &write, DELETED_COMMENT);
        assert_eq!(
            payload["deletePullRequestReviewComment"]["pullRequestReviewComment"]["id"],
            id
        );
        let dir = crate::testing::recordings().join("pr-1173").join(scenario);
        let back = github(Replayer::new(dir))
            .draft_deletion(&subject, &draft, &review)
            .unwrap();
        assert!(
            matches!(back, DraftDeletion::Removed { review_pending } if review_pending == pending)
        );
    }
}

#[test]
fn incomplete_or_mismatched_deletion_reads_cannot_confirm_undo() {
    let pr = json!({"__typename":"PullRequest","id":"PR"});
    let pending = json!({"__typename":"PullRequestReview","id":"review","state":"PENDING"});
    let comment = json!({"__typename":"PullRequestReviewComment","id":"draft","commentState":"PENDING",
        "pullRequestReview":{"id":"review","state":"PENDING"}});
    for (nodes, expected_pending) in [
        (json!([null, null, null]), false),
        (json!([pr, null, pr]), false),
        (json!([pr, pr, pending]), false),
        (json!([pr, comment, pending]), true),
    ] {
        let (script, _) = Scripted::new(vec![answer(json!({"nodes":nodes}), RATE_LIMIT)]);
        let back = github(script).draft_deletion(
            &NodeId::new("PR".to_owned()),
            &DraftId::new("draft"),
            &NodeId::new("review".to_owned()),
        );
        if expected_pending {
            assert!(matches!(back, Ok(DraftDeletion::StillPending)));
        } else {
            assert!(matches!(
                back,
                Err(Error {
                    kind: ErrorKind::QueryRefused,
                    ..
                })
            ));
        }
    }
}
