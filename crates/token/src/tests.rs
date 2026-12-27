#![expect(
    clippy::disallowed_methods,
    reason = "these are the tests of `Token::find` itself"
)]

use std::time::Duration;

use rustls::pki_types::UnixTime;

use super::*;
use crate::testing::{NO_GH, SLOW_GH, gh_alone, gh_prints, nothing_set, refusal};

fn example() -> Token {
    Token::find(gh_alone(|| gh_prints("gho_example\n"))).unwrap()
}

const GH_NEVER_RUNS: GhAuthToken = || panic!("gh ran although GH_TOKEN holds a token");

#[test]
fn gh_token_set_gives_its_token_and_runs_no_gh() {
    let token = Token::find(TokenFrom {
        env: || Some("ghp_from_env\n".to_owned()),
        gh: GH_NEVER_RUNS,
    })
    .unwrap();
    assert_eq!(token.bearer(), "Bearer ghp_from_env");
}

#[test]
fn without_gh_token_or_with_it_empty_the_token_comes_from_gh() {
    let unset_or_empty: [ReadEnv; 3] = [
        nothing_set,
        || Some(String::new()),
        || Some(" \n".to_owned()),
    ];
    for env in unset_or_empty {
        let token = Token::find(TokenFrom {
            env,
            gh: || gh_prints("gho_example\n"),
        })
        .unwrap();
        assert_eq!(token.bearer(), "Bearer gho_example");
    }
}

#[test]
fn a_token_from_gh_token_is_hidden_wherever_it_appears() {
    let token = Token::find(TokenFrom {
        env: || Some("0123456789abcdef".to_owned()),
        gh: GH_NEVER_RUNS,
    })
    .unwrap();
    assert_eq!(
        token.hide_in("Bearer 0123456789abcdef refused", "[token]"),
        "Bearer [token] refused"
    );
}

#[test]
fn gh_that_cant_run_gives_no_token_and_says_why() {
    let missing = Token::find(NO_GH);
    assert!(
        matches!(missing, Err(NoToken::GhMissing(cause)) if cause.kind() == io::ErrorKind::NotFound)
    );
}

#[test]
fn gh_that_doesnt_answer_in_time_gives_no_token_and_says_so() {
    let slow = Token::find(SLOW_GH);
    assert!(matches!(slow, Err(NoToken::GhTimedOut)), "{slow:?}");
}

#[test]
fn gh_that_fails_gives_no_token() {
    let failed = Token::find(gh_alone(|| {
        Ok(GhOutput {
            success: false,
            stdout: "gho_example".to_owned(),
        })
    }));
    assert!(matches!(failed, Err(NoToken::GhFailed)));
}

#[test]
fn an_empty_answer_from_gh_is_not_a_token() {
    let empty = Token::find(gh_alone(|| gh_prints(" \n")));
    assert!(matches!(empty, Err(NoToken::GhPrintedNothing)));
}

#[test]
fn printing_a_token_doesnt_show_it() {
    let token = example();
    assert_eq!(format!("{token:?}"), "Token(***)");
    assert_eq!(format!("{:?}", token.clone()), "Token(***)");
}

#[test]
fn a_token_s_prefix_says_its_kind() {
    let kind_of = |text: &'static str| Token(text.to_owned()).kind();
    assert_eq!(kind_of("gho_example"), TokenKind::OAuth);
    assert_eq!(kind_of("ghp_example"), TokenKind::Classic);
    assert_eq!(kind_of("github_pat_example"), TokenKind::FineGrained);
    assert_eq!(kind_of("ghs_example"), TokenKind::Other);
    assert_eq!(kind_of("0123456789abcdef"), TokenKind::Other);
}

#[test]
fn repo_lets_a_token_write_everywhere_and_public_repo_alone_to_public_repositories() {
    assert_eq!(
        WriteScope::from_header("read:org, repo, workflow"),
        WriteScope::Every
    );
    assert_eq!(
        WriteScope::from_header("public_repo,repo"),
        WriteScope::Every
    );
    assert_eq!(
        WriteScope::from_header("gist, public_repo"),
        WriteScope::Public
    );
}

#[test]
fn scopes_without_repo_or_public_repo_let_a_token_write_nothing() {
    for header in [
        "",
        "read:org",
        "repo:status, repo_deployment",
        "public_repo:x",
    ] {
        assert_eq!(
            WriteScope::from_header(header),
            WriteScope::None,
            "{header}"
        );
    }
}

#[test]
fn a_token_is_hidden_wherever_it_appears() {
    let token = Token::find(gh_alone(|| gh_prints("0123456789abcdef"))).unwrap();
    assert_eq!(
        token.hide_in("Bearer 0123456789abcdef, again 0123456789abcdef", "[token]"),
        "Bearer [token], again [token]"
    );
    assert_eq!(token.hide_in("nothing secret", "[token]"), "nothing secret");
}

#[test]
fn text_shaped_like_any_github_token_is_hidden() {
    let text = "gho_abc123 ghp_ABC ghs_a_b ghu_1 ghr_2 github_pat_11A_b0, other";
    assert_eq!(
        hide_token_shapes(text, "[token]"),
        "[token] [token] [token] [token] [token] [token], other"
    );
}

#[test]
fn words_that_only_start_like_a_token_stay() {
    assert_eq!(hide_token_shapes("gho_ ghost", "[token]"), "gho_ ghost");
}

#[test]
fn a_token_right_after_an_escape_is_hidden() {
    assert_eq!(
        hide_token_shapes(r"see:\ngho_abc %3Dghp_def", "[token]"),
        r"see:\n[token] %3D[token]"
    );
}

#[test]
fn other_text_stays_including_non_ascii() {
    assert_eq!(hide_token_shapes("tsugi木 ok", "[token]"), "tsugi木 ok");
}

#[test]
fn a_rest_path_starts_with_a_slash() {
    let path = RestPath::parse("/repos/python/cpython/issues").unwrap();
    assert_eq!(path.to_string(), "/repos/python/cpython/issues");
    assert_eq!(RestPath::parse("repos/python/cpython"), None);
    assert_eq!(RestPath::parse(""), None);
}

#[test]
fn a_rest_path_refuses_what_could_name_another_host() {
    for text in [
        "/repos@evil.example/x",
        "/repos?next=https://evil.example",
        "/repos#evil.example",
        "/\\evil.example/x",
    ] {
        assert_eq!(RestPath::parse(text), None, "{text}");
    }
}

#[test]
fn a_rest_path_refuses_segments_that_move_it_elsewhere() {
    for text in [
        "/repos/a/b/../../user",
        "/repos/./x",
        "/repos/%2e%2E/user",
        "/repos/.%2e",
        "/repos/..",
    ] {
        assert_eq!(RestPath::parse(text), None, "{text}");
    }
    assert!(RestPath::parse("/repos/python/.github").is_some());
    assert!(RestPath::parse("/repos/a/b...c").is_some());
}

#[test]
fn a_query_is_encoded_so_it_stays_a_query() {
    let path = RestPath::parse("/repos/python/cpython/issues")
        .unwrap()
        .with_query(&[("state", "all"), ("q", "a&b=@#/")]);
    assert_eq!(
        path.to_string(),
        "/repos/python/cpython/issues?state=all&q=a%26b%3D%40%23%2F"
    );
    assert_eq!(
        path.url().unwrap().as_str(),
        "https://api.github.com/repos/python/cpython/issues?state=all&q=a%26b%3D%40%23%2F"
    );
}

#[test]
fn a_path_that_looks_like_a_host_stays_on_github() {
    let url = RestPath::parse("//evil.example/x").unwrap().url().unwrap();
    assert_eq!(url.host_str(), Some("api.github.com"));
}

#[test]
fn only_api_github_com_over_https_counts_as_github() {
    assert!(is_github(&Url::parse(GRAPHQL).unwrap()));
    assert!(is_github(&Url::parse(REST_ROOT).unwrap()));
    for other in [
        "http://api.github.com/graphql",
        "https://evil.example/graphql",
        "https://api.github.com.evil.example/",
        "https://api.github.com:8443/",
        "https://someone@api.github.com/",
        "https://:secret@api.github.com/",
    ] {
        assert!(!is_github(&Url::parse(other).unwrap()), "{other}");
    }
}

/// A handshake that rustls failed, as ureq hands it back.
fn handshake_failed(error: CertificateError) -> ureq::Error {
    let tls = rustls::Error::InvalidCertificate(error);
    ureq::Error::Io(io::Error::new(io::ErrorKind::InvalidData, tls))
}

#[test]
fn a_certificate_outside_its_dates_is_about_the_clock() {
    // webpki's verifier, which ureq uses, gives the two with context.
    #[expect(
        clippy::duration_suboptimal_units,
        reason = "a date in seconds, as the Unix epoch is counted"
    )]
    let time = UnixTime::since_unix_epoch(Duration::from_secs(1_800_000_000));
    let causes = [
        handshake_failed(CertificateError::ExpiredContext {
            time,
            not_after: UnixTime::since_unix_epoch(Duration::from_secs(1_700_000_000)),
        }),
        handshake_failed(CertificateError::NotValidYetContext {
            time,
            not_before: UnixTime::since_unix_epoch(Duration::from_secs(1_900_000_000)),
        }),
        handshake_failed(CertificateError::Expired),
        handshake_failed(CertificateError::NotValidYet),
    ];
    for cause in causes {
        assert_eq!(
            unreachable(&cause),
            Unreachable::CertificateDates(cause.to_string())
        );
    }
}

#[test]
fn any_other_failure_is_offline() {
    let causes = [
        handshake_failed(CertificateError::UnknownIssuer),
        handshake_failed(CertificateError::ExpiredRevocationList),
        ureq::Error::Rustls(rustls::Error::InvalidCertificate(CertificateError::Expired)),
        ureq::Error::Io(io::Error::new(io::ErrorKind::TimedOut, "timed out")),
        ureq::Error::HostNotFound,
    ];
    for cause in causes {
        assert_eq!(unreachable(&cause), Unreachable::Offline(cause.to_string()));
    }
}

/// A GraphQL body of `query` with no variables.
fn body_of(query: &str) -> String {
    serde_json::json!({ "query": query, "variables": null }).to_string()
}

#[test]
fn a_read_goes_out_as_the_crate_writes_it_again() {
    let body = r#"{ "variables" : { "n" : 3 }, "query" : "query Op($n: Int!) { a(n: $n) }" }"#;
    assert_eq!(
        checked_read(body).unwrap(),
        r#"{"query":"query Op($n: Int!) { a(n: $n) }","variables":{"n":3}}"#
    );
}

#[test]
fn a_query_that_holds_mutation_anywhere_is_refused() {
    let write = "mutation { deleteRef(input: { refId: \"R\" }) { clientMutationId } }";
    let queries = [
        write.to_owned(),
        format!("query A {{ viewer {{ login }} }} {write}"),
        "query { viewer { login } # mutation\n }".to_owned(),
        "query { search(query: \"mutation\", type: ISSUE, first: 1) { issueCount } }".to_owned(),
        "query { mutations: viewer { login } }".to_owned(),
    ];
    for query in queries {
        assert_eq!(
            checked_read(&body_of(&query)),
            Err(NotARead::Mutation),
            "{query}"
        );
    }
}

#[test]
fn a_body_with_another_key_or_a_key_twice_is_refused() {
    let read = "query { viewer { login } }";
    let bodies = [
        format!(r#"{{"query":"{read}","variables":null,"operationName":"Op"}}"#),
        // Variables written as `null, "query": "mutation …"` by a builder that pastes them in.
        format!(r#"{{"query":"{read}","variables":null, "query": "mutation {{ a }}"}}"#),
        format!(r#"{{"query":"{read}","variables":null,"variables":{{}}}}"#),
        format!(r#"{{"query":"{read}","variables":null}}{{"query":"mutation {{ a }}"}}"#),
        format!(r#"{{"query":"{read}"}}"#),
        "[]".to_owned(),
    ];
    for body in bodies {
        assert!(
            matches!(checked_read(&body), Err(NotARead::Unparsed(_))),
            "{body}"
        );
    }
}

#[test]
fn a_key_twice_inside_the_variables_goes_out_once() {
    let body = r#"{"query":"query Op($n: Int!) { a(n: $n) }","variables":{"n":1,"n":2}}"#;
    let sent = checked_read(body).unwrap();
    assert_eq!(sent.matches(r#""n""#).count(), 1, "{sent}");
    assert!(sent.contains(r#""n":2"#), "{sent}");
}

#[test]
fn a_refusal_says_why() {
    let mutation = refusal(&body_of("mutation { a }")).unwrap();
    assert!(mutation.contains("`mutation`"), "{mutation}");
    let unparsed = refusal(r#"{"query":"","variables":null,"extra":1}"#).unwrap();
    assert!(unparsed.contains("unknown field `extra`"), "{unparsed}");
    assert_eq!(refusal(&body_of("query { viewer { login } }")), None);
}

#[test]
fn a_refused_body_is_refused_not_offline_and_says_why() {
    let refused = checked_read(&body_of("mutation { a }")).map_err(Unreachable::from);
    assert_eq!(
        refused,
        Err(Unreachable::Refused(NotARead::Mutation.to_string()))
    );
}

/// A comment on the Issue whose ID is `I_1`, with text that the selection may not hold.
fn a_comment() -> Write {
    Write::AddComment {
        subject: NodeId::new("I_1".to_owned()),
        body: "Looks good \"to me\" # } mutation".to_owned(),
    }
}

/// A selection whose payload is `payload`, with one fragment it may spread.
fn asking(payload: &str) -> Selection<'_> {
    Selection {
        payload,
        fragments: "fragment C on IssueComment { id author { login } }",
    }
}

#[test]
fn add_comment_composes_add_comment_with_the_cores_selection() {
    let selection = asking(" { commentEdge { node { ...C } } }\n");
    let body: Value = serde_json::from_str(&write_body(&a_comment(), selection).unwrap()).unwrap();
    assert_eq!(
        body,
        serde_json::json!({
            "query": "mutation AddComment($input: AddCommentInput!) { addComment(input: $input) \
                      { commentEdge { node { ...C } } } } \
                      fragment C on IssueComment { id author { login } }",
            "variables": {
                "input": { "subjectId": "I_1", "body": "Looks good \"to me\" # } mutation" },
            },
        })
    );
    assert_eq!(a_comment().operation(), "AddComment");
}

#[test]
fn close_mutations_use_githubs_close_schema() {
    // The inputs and payloads returned by GitHub's GraphQL introspection.
    let schema: Value = serde_json::from_str(include_str!("tests/close-schema.json")).unwrap();
    let subject = NodeId::new("source".to_owned());
    let canonical = NodeId::new("canonical".to_owned());
    let issue_reasons = [
        IssueCloseReason::Completed,
        IssueCloseReason::NotPlanned,
        IssueCloseReason::Duplicate {
            canonical: canonical.clone(),
        },
    ];
    let issue_selection = Selection {
        payload: "{ issue { stateReason duplicateOf { id } } }",
        fragments: "",
    };
    for (index, reason) in issue_reasons.into_iter().enumerate() {
        let expected = if index == 2 {
            serde_json::json!({
                "issueId": subject, "stateReason": schema["issueReasons"][index],
                "duplicateIssueId": canonical
            })
        } else {
            serde_json::json!({ "issueId": subject, "stateReason": schema["issueReasons"][index] })
        };
        let write = Write::CloseIssue {
            subject: subject.clone(),
            reason,
        };
        assert_eq!(write.variables()["input"], expected);
        for field in expected.as_object().unwrap().keys() {
            assert!(schema["issueInput"].get(field).is_some());
        }
        assert_eq!(
            write.query(issue_selection).unwrap(),
            "mutation CloseIssue($input: CloseIssueInput!) { closeIssue(input: $input) \
             { issue { stateReason duplicateOf { id } } } }"
        );
    }

    let write = Write::ClosePullRequest {
        subject: subject.clone(),
    };
    let variables = write.variables();
    assert_eq!(
        variables,
        serde_json::json!({ "input": { "pullRequestId": subject } })
    );
    assert_eq!(
        write
            .query(Selection {
                payload: "{ pullRequest { state } }",
                fragments: ""
            })
            .unwrap(),
        "mutation ClosePullRequest($input: ClosePullRequestInput!) { closePullRequest(input: $input) \
         { pullRequest { state } } }"
    );
}

#[test]
fn thread_resolution_mutations_use_githubs_schema() {
    let thread = NodeId::new("PRRT_1".to_owned());
    let selection = Selection {
        payload: "{ thread { id isResolved viewerCanResolve viewerCanUnresolve } }",
        fragments: "fragment ThreadState on PullRequestReviewThread { id isResolved viewerCanResolve \
                    viewerCanUnresolve }",
    };
    for (write, operation, input, field) in [
        (
            Write::ResolveReviewThread {
                thread: thread.clone(),
            },
            "ResolveReviewThread",
            "ResolveReviewThreadInput",
            "resolveReviewThread",
        ),
        (
            Write::UnresolveReviewThread {
                thread: thread.clone(),
            },
            "UnresolveReviewThread",
            "UnresolveReviewThreadInput",
            "unresolveReviewThread",
        ),
    ] {
        assert_eq!(write.operation(), operation);
        assert_eq!(
            write.variables(),
            serde_json::json!({ "input": { "threadId": thread } })
        );
        assert_eq!(
            write.query(selection).unwrap(),
            format!(
                "mutation {operation}($input: {input}!) {{ {field}(input: $input) \
                 {{ thread {{ id isResolved viewerCanResolve viewerCanUnresolve }} }} }} \
                 fragment ThreadState on PullRequestReviewThread {{ id isResolved viewerCanResolve \
                 viewerCanUnresolve }}"
            )
        );
    }
}

#[test]
fn viewed_mutations_use_githubs_schema() {
    let schema: Value = serde_json::from_str(include_str!("tests/close-schema.json")).unwrap();
    let pull_request = NodeId::new("PR_1".to_owned());
    let path = "src/lib.rs".to_owned();
    let selection = Selection {
        payload: "{ pullRequest { id } }",
        fragments: "",
    };
    for (write, operation, input, field, schema_input) in [
        (
            Write::MarkFileAsViewed {
                pull_request: pull_request.clone(),
                path: path.clone(),
            },
            "MarkFileAsViewed",
            "MarkFileAsViewedInput",
            "markFileAsViewed",
            "markFileViewedInput",
        ),
        (
            Write::UnmarkFileAsViewed {
                pull_request: pull_request.clone(),
                path: path.clone(),
            },
            "UnmarkFileAsViewed",
            "UnmarkFileAsViewedInput",
            "unmarkFileAsViewed",
            "unmarkFileViewedInput",
        ),
    ] {
        assert_eq!(write.operation(), operation);
        let variables = write.variables();
        assert_eq!(
            variables,
            serde_json::json!({ "input": { "pullRequestId": pull_request, "path": path } })
        );
        for field_name in variables["input"].as_object().unwrap().keys() {
            assert!(
                schema[schema_input].get(field_name).is_some(),
                "{schema_input}.{field_name}"
            );
        }
        assert_eq!(
            write.query(selection).unwrap(),
            format!(
                "mutation {operation}($input: {input}!) {{ {field}(input: $input) \
                 {{ pullRequest {{ id }} }} }}"
            )
        );
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn review_thread_mutations_use_githubs_schema() {
    let schema: Value = serde_json::from_str(include_str!("tests/close-schema.json")).unwrap();
    let pull_request = NodeId::new("PR_1".to_owned());
    let review = NodeId::new("PRR_1".to_owned());
    let thread = NodeId::new("PRRT_1".to_owned());
    let selection = Selection {
        payload: "{ thread { id } }",
        fragments: "",
    };
    let side = DiffSide::Right;
    let left = DiffSide::Left;
    for (write, operation, input, field, schema_input, expected) in [
        (
            Write::AddPullRequestReviewThread {
                pull_request: pull_request.clone(),
                target: ReviewThreadTarget::Line {
                    path: "src/lib.rs".to_owned(),
                    start: None,
                    end: ReviewLine { side, line: 12 },
                },
                body: "Looks good".to_owned(),
            },
            "AddPullRequestReviewThread",
            "AddPullRequestReviewThreadInput",
            "addPullRequestReviewThread",
            "addReviewThreadInput",
            serde_json::json!({
                "pullRequestId": pull_request,
                "path": "src/lib.rs",
                "body": "Looks good",
                "line": 12,
                "side": schema["diffSides"][1],
            }),
        ),
        (
            Write::AddPullRequestReviewThread {
                pull_request: pull_request.clone(),
                target: ReviewThreadTarget::Line {
                    path: "src/lib.rs".to_owned(),
                    start: Some(ReviewLine {
                        side: left,
                        line: 10,
                    }),
                    end: ReviewLine { side, line: 12 },
                },
                body: "Looks good".to_owned(),
            },
            "AddPullRequestReviewThread",
            "AddPullRequestReviewThreadInput",
            "addPullRequestReviewThread",
            "addReviewThreadInput",
            serde_json::json!({
                "pullRequestId": pull_request,
                "path": "src/lib.rs",
                "body": "Looks good",
                "line": 12,
                "side": schema["diffSides"][1],
                "startLine": 10,
                "startSide": schema["diffSides"][0],
            }),
        ),
        (
            Write::AddPullRequestReviewThread {
                pull_request: pull_request.clone(),
                target: ReviewThreadTarget::File {
                    path: "src/lib.rs".to_owned(),
                },
                body: "Looks good".to_owned(),
            },
            "AddPullRequestReviewThread",
            "AddPullRequestReviewThreadInput",
            "addPullRequestReviewThread",
            "addReviewThreadInput",
            serde_json::json!({
                "pullRequestId": pull_request,
                "path": "src/lib.rs",
                "body": "Looks good",
                "subjectType": schema["threadSubjectTypes"][1],
            }),
        ),
        (
            Write::StartPendingPullRequestReview {
                pull_request: pull_request.clone(),
                commit_oid: None,
            },
            "AddPullRequestReview",
            "AddPullRequestReviewInput",
            "addPullRequestReview",
            "addPullRequestReviewInput",
            serde_json::json!({ "pullRequestId": pull_request }),
        ),
        (
            Write::StartPendingPullRequestReview {
                pull_request: pull_request.clone(),
                commit_oid: Some("0123456789abcdef0123456789abcdef01234567".to_owned()),
            },
            "AddPullRequestReview",
            "AddPullRequestReviewInput",
            "addPullRequestReview",
            "addPullRequestReviewInput",
            serde_json::json!({
                "pullRequestId": pull_request,
                "commitOID": "0123456789abcdef0123456789abcdef01234567",
            }),
        ),
        (
            Write::AddPullRequestReviewThreadReply {
                review: Some(review.clone()),
                thread: thread.clone(),
                body: "Thanks".to_owned(),
            },
            "AddPullRequestReviewThreadReply",
            "AddPullRequestReviewThreadReplyInput",
            "addPullRequestReviewThreadReply",
            "addReviewThreadReplyInput",
            serde_json::json!({
                "pullRequestReviewId": review,
                "pullRequestReviewThreadId": thread,
                "body": "Thanks",
            }),
        ),
    ] {
        assert_eq!(write.operation(), operation);
        let variables = write.variables();
        assert_eq!(variables["input"], expected);
        for (field_name, value) in expected.as_object().unwrap() {
            let kind = &schema[schema_input][field_name];
            assert_ne!(kind, &Value::Null, "{schema_input}.{field_name}");
            if let Some(enum_values) = kind.as_str().and_then(|kind| schema.get(kind)) {
                assert!(
                    enum_values.as_array().unwrap().contains(value),
                    "{schema_input}.{field_name}: {value}"
                );
            }
        }
        assert_eq!(
            write.query(selection).unwrap(),
            format!(
                "mutation {operation}($input: {input}!) {{ {field}(input: $input) \
                 {{ thread {{ id }} }} }}"
            )
        );
    }
}

#[test]
fn delete_review_mutation_uses_githubs_schema() {
    let review = NodeId::new("PRR_1".to_owned());
    let write = Write::DeletePendingPullRequestReview {
        review: review.clone(),
    };
    assert_eq!(write.operation(), "DeletePullRequestReview");
    assert_eq!(
        write.variables(),
        serde_json::json!({ "input": { "pullRequestReviewId": review } })
    );
    let selection = Selection {
        payload: "{ pullRequestReview { id } }",
        fragments: "",
    };
    assert_eq!(
        write.query(selection).unwrap(),
        "mutation DeletePullRequestReview($input: DeletePullRequestReviewInput!) \
         { deletePullRequestReview(input: $input) { pullRequestReview { id } } }"
    );
}

#[test]
fn delete_review_comment_mutation_uses_githubs_schema() {
    let comment = NodeId::new("PRRC_1".to_owned());
    let write = Write::DeletePullRequestReviewComment {
        comment: comment.clone(),
    };
    assert_eq!(write.operation(), "DeletePullRequestReviewComment");
    assert_eq!(
        write.variables(),
        serde_json::json!({ "input": { "id": comment } })
    );
    let selection = Selection {
        payload: "{ pullRequestReviewComment { id } pullRequestReview { id } }",
        fragments: "",
    };
    assert_eq!(
        write.query(selection).unwrap(),
        "mutation DeletePullRequestReviewComment($input: DeletePullRequestReviewCommentInput!) \
         { deletePullRequestReviewComment(input: $input) \
         { pullRequestReviewComment { id } pullRequestReview { id } } }"
    );
}

#[test]
fn update_review_comment_mutation_uses_githubs_schema() {
    let comment = NodeId::new("PRRC_1".to_owned());
    let write = Write::UpdatePullRequestReviewComment {
        comment: comment.clone(),
        body: "Changed text".to_owned(),
    };
    assert_eq!(write.operation(), "UpdatePullRequestReviewComment");
    assert_eq!(
        write.variables(),
        serde_json::json!({ "input": {
            "pullRequestReviewCommentId": comment,
            "body": "Changed text",
        } })
    );
    let selection = Selection {
        payload: "{ pullRequestReviewComment { id } }",
        fragments: "",
    };
    assert_eq!(
        write.query(selection).unwrap(),
        "mutation UpdatePullRequestReviewComment($input: UpdatePullRequestReviewCommentInput!) \
         { updatePullRequestReviewComment(input: $input) { pullRequestReviewComment { id } } }"
    );
}

#[test]
fn update_issue_comment_mutation_uses_githubs_schema() {
    let comment = NodeId::new("IC_1".to_owned());
    let write = Write::UpdateIssueComment {
        comment: comment.clone(),
        body: "Changed text".to_owned(),
    };
    assert_eq!(write.operation(), "UpdateIssueComment");
    assert_eq!(
        write.variables(),
        serde_json::json!({ "input": { "id": comment, "body": "Changed text" } })
    );
    let selection = Selection {
        payload: "{ issueComment { id } }",
        fragments: "",
    };
    assert_eq!(
        write.query(selection).unwrap(),
        "mutation UpdateIssueComment($input: UpdateIssueCommentInput!) \
         { updateIssueComment(input: $input) { issueComment { id } } }"
    );
}

#[test]
fn update_issue_mutation_uses_githubs_schema() {
    let issue = NodeId::new("I_1".to_owned());
    let write = Write::UpdateIssue {
        subject: issue.clone(),
        title: Some("New title".to_owned()),
        body: None,
    };
    assert_eq!(write.operation(), "UpdateIssue");
    assert_eq!(
        write.variables(),
        serde_json::json!({ "input": { "id": issue, "title": "New title" } })
    );
    let selection = Selection {
        payload: "{ issue { id } }",
        fragments: "",
    };
    assert_eq!(
        write.query(selection).unwrap(),
        "mutation UpdateIssue($input: UpdateIssueInput!) \
         { updateIssue(input: $input) { issue { id } } }"
    );
}

#[test]
fn update_pull_request_mutation_uses_githubs_schema() {
    let pull_request = NodeId::new("PR_1".to_owned());
    let write = Write::UpdatePullRequest {
        pull_request: pull_request.clone(),
        title: None,
        body: Some("New body".to_owned()),
    };
    assert_eq!(write.operation(), "UpdatePullRequest");
    assert_eq!(
        write.variables(),
        serde_json::json!({ "input": { "pullRequestId": pull_request, "body": "New body" } })
    );
    let selection = Selection {
        payload: "{ pullRequest { id } }",
        fragments: "",
    };
    assert_eq!(
        write.query(selection).unwrap(),
        "mutation UpdatePullRequest($input: UpdatePullRequestInput!) \
         { updatePullRequest(input: $input) { pullRequest { id } } }"
    );
}

#[expect(
    clippy::too_many_lines,
    reason = "the scenario runs end to end, so its setup, steps, and checks stay together"
)]
#[test]
fn submit_review_mutation_uses_githubs_schema() {
    let schema: Value = serde_json::from_str(include_str!("tests/close-schema.json")).unwrap();
    let pull_request = NodeId::new("PR_1".to_owned());
    let review = NodeId::new("PRR_1".to_owned());
    let selection = Selection {
        payload: "{ pullRequestReview { id state } }",
        fragments: "",
    };
    for (event, spelling) in [
        (SubmitReviewEvent::Comment, "COMMENT"),
        (SubmitReviewEvent::Approve, "APPROVE"),
        (SubmitReviewEvent::RequestChanges, "REQUEST_CHANGES"),
    ] {
        let write = Write::SubmitPendingPullRequestReview {
            pull_request: pull_request.clone(),
            review: review.clone(),
            event,
            body: Some("Looks good".to_owned()),
        };
        assert_eq!(write.operation(), "SubmitPullRequestReview");
        assert_eq!(
            write.variables(),
            serde_json::json!({ "input": {
                "pullRequestId": pull_request,
                "pullRequestReviewId": review,
                "event": spelling,
                "body": "Looks good",
            } })
        );
        assert_eq!(schema["submitReviewInput"]["pullRequestId"], "ID");
        assert_eq!(schema["submitReviewInput"]["pullRequestReviewId"], "ID");
        assert_eq!(
            schema["submitReviewInput"]["event"],
            "PullRequestReviewEvent!"
        );
        assert_eq!(schema["submitReviewInput"]["body"], "String");
        assert!(
            schema["submitReviewEvents"]
                .as_array()
                .unwrap()
                .iter()
                .any(|known| known == spelling),
            "{spelling} is a PullRequestReviewEvent"
        );
        assert_eq!(
            schema["submitReviewPayload"]["pullRequestReview"],
            "PullRequestReview"
        );
        assert_eq!(
            write.query(selection).unwrap(),
            "mutation SubmitPullRequestReview($input: SubmitPullRequestReviewInput!) \
             { submitPullRequestReview(input: $input) \
             { pullRequestReview { id state } } }"
        );
    }
    let bare = Write::SubmitPendingPullRequestReview {
        pull_request: pull_request.clone(),
        review: review.clone(),
        event: SubmitReviewEvent::Approve,
        body: None,
    };
    assert_eq!(
        bare.variables(),
        serde_json::json!({ "input": {
            "pullRequestId": pull_request,
            "pullRequestReviewId": review,
            "event": "APPROVE",
        } }),
        "a Submit with no summary sends no body"
    );
}

#[test]
fn a_direct_review_mutation_uses_githubs_schema() {
    let schema: Value = serde_json::from_str(include_str!("tests/close-schema.json")).unwrap();
    let pull_request = NodeId::new("PR_1".to_owned());
    let selection = Selection {
        payload: "{ pullRequestReview { id state } }",
        fragments: "",
    };
    for (event, spelling) in [
        (SubmitReviewEvent::Comment, "COMMENT"),
        (SubmitReviewEvent::Approve, "APPROVE"),
        (SubmitReviewEvent::RequestChanges, "REQUEST_CHANGES"),
    ] {
        let write = Write::AddAndSubmitPullRequestReview {
            pull_request: pull_request.clone(),
            event,
            body: Some("Looks good".to_owned()),
        };
        assert_eq!(write.operation(), "AddPullRequestReview");
        assert_eq!(
            write.variables(),
            serde_json::json!({ "input": {
                "pullRequestId": pull_request,
                "event": spelling,
                "body": "Looks good",
            } })
        );
        assert!(
            schema["submitReviewEvents"]
                .as_array()
                .unwrap()
                .iter()
                .any(|known| known == spelling),
            "{spelling} is a PullRequestReviewEvent"
        );
        assert_eq!(
            write.query(selection).unwrap(),
            "mutation AddPullRequestReview($input: AddPullRequestReviewInput!) \
             { addPullRequestReview(input: $input) \
             { pullRequestReview { id state } } }"
        );
    }
    let bare = Write::AddAndSubmitPullRequestReview {
        pull_request: pull_request.clone(),
        event: SubmitReviewEvent::Approve,
        body: None,
    };
    assert_eq!(
        bare.variables(),
        serde_json::json!({ "input": {
            "pullRequestId": pull_request,
            "event": "APPROVE",
        } }),
        "a direct Approve with no summary sends no body"
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one case checks the single-line and range variables together"
)]
fn a_comment_now_review_submits_one_thread_as_a_comment() {
    let schema: Value = serde_json::from_str(include_str!("tests/close-schema.json")).unwrap();
    let pull_request = NodeId::new("PR_1".to_owned());
    let selection = Selection {
        payload: "{ pullRequestReview { id state } }",
        fragments: "",
    };
    let commit_oid = "0123456789abcdef0123456789abcdef01234567";
    for (start, threads) in [
        (
            None,
            serde_json::json!([{
                "path": "src/lib.rs",
                "body": "Looks good",
                "line": 12,
                "side": "RIGHT",
            }]),
        ),
        (
            Some((10, DiffSide::Left)),
            serde_json::json!([{
                "path": "src/lib.rs",
                "body": "Looks good",
                "line": 12,
                "side": "RIGHT",
                "startLine": 10,
                "startSide": "LEFT",
            }]),
        ),
    ] {
        let write = Write::CommentNowPullRequestReview {
            pull_request: pull_request.clone(),
            commit_oid: commit_oid.to_owned(),
            path: "src/lib.rs".to_owned(),
            start: start.map(|(line, side)| ReviewLine { side, line }),
            end: ReviewLine {
                side: DiffSide::Right,
                line: 12,
            },
            body: "Looks good".to_owned(),
        };
        assert_eq!(write.operation(), "AddPullRequestReview");
        assert_eq!(
            write.variables(),
            serde_json::json!({ "input": {
                "pullRequestId": pull_request,
                "commitOID": commit_oid,
                "event": "COMMENT",
                "threads": threads,
            } }),
            "the body goes in the thread, never as the summary"
        );
        for thread in threads.as_array().unwrap() {
            for field_name in thread.as_object().unwrap().keys() {
                let kind = &schema["draftReviewThreadInput"][field_name];
                assert_ne!(kind, &Value::Null, "draftReviewThreadInput.{field_name}");
            }
        }
        assert_eq!(
            write.query(selection).unwrap(),
            "mutation AddPullRequestReview($input: AddPullRequestReviewInput!) \
             { addPullRequestReview(input: $input) \
             { pullRequestReview { id state } } }"
        );
    }
}

#[test]
fn a_reply_with_no_review_named_omits_the_review() {
    let thread = NodeId::new("PRRT_1".to_owned());
    let write = Write::AddPullRequestReviewThreadReply {
        review: None,
        thread: thread.clone(),
        body: "Thanks".to_owned(),
    };
    assert_eq!(write.operation(), "AddPullRequestReviewThreadReply");
    assert_eq!(
        write.variables(),
        serde_json::json!({ "input": {
            "pullRequestReviewThreadId": thread,
            "body": "Thanks",
        } }),
        "no review named is sent straight out"
    );
}

#[test]
fn a_selection_with_no_fragments_goes_out() {
    let selection = Selection {
        payload: "{ clientMutationId }",
        fragments: "",
    };
    assert_eq!(
        a_comment().query(selection).unwrap(),
        "mutation AddComment($input: AddCommentInput!) { addComment(input: $input) \
         { clientMutationId } }"
    );
}

#[test]
fn a_selection_that_holds_mutation_a_quote_or_a_comment_is_refused() {
    let in_fragments = |fragments| Selection {
        payload: "{ clientMutationId }",
        fragments,
    };
    let cases = [
        (
            asking("{ mutationId: clientMutationId }"),
            BadSelection::Mutation,
        ),
        (
            in_fragments("fragment mutationFields on IssueComment { id }"),
            BadSelection::Mutation,
        ),
        (
            asking(r#"{ comment(x: "}") { id } }"#),
            BadSelection::StringOrComment,
        ),
        (
            asking("{ clientMutationId # }\n }"),
            BadSelection::StringOrComment,
        ),
        (
            in_fragments("# }\nfragment C on IssueComment { id }"),
            BadSelection::StringOrComment,
        ),
    ];
    for (selection, refused) in cases {
        assert_eq!(
            write_body(&a_comment(), selection),
            Err(refused),
            "{selection:?}"
        );
    }
}

#[test]
fn a_payload_that_closes_before_its_end_or_never_is_refused() {
    let second_field = "deleteRef(input: { refId: 1 }) { clientMutationId }";
    for payload in [
        format!("{{ clientMutationId }} {second_field}"),
        format!("{{ clientMutationId }} }} {second_field} {{"),
        "{ clientMutationId } }".to_owned(),
        "{ commentEdge { node { id } }".to_owned(),
        "clientMutationId".to_owned(),
        "} clientMutationId {".to_owned(),
        String::new(),
    ] {
        assert_eq!(
            write_body(&a_comment(), asking(&payload)),
            Err(BadSelection::PayloadBraces),
            "{payload}"
        );
    }
}

#[test]
fn fragments_whose_braces_dont_pair_up_are_refused() {
    for fragments in [
        "fragment C on IssueComment { id } }",
        "} fragment C on IssueComment { id {",
        "fragment C on IssueComment { id",
    ] {
        let selection = Selection {
            payload: "{ commentEdge { node { ...C } } }",
            fragments,
        };
        assert_eq!(
            write_body(&a_comment(), selection),
            Err(BadSelection::FragmentBraces),
            "{fragments}"
        );
    }
}

#[test]
fn a_refused_selection_is_refused_not_offline_and_says_why() {
    let refused = write_body(&a_comment(), asking("{ a } b")).map_err(Unreachable::from);
    assert_eq!(
        refused,
        Err(Unreachable::Refused(
            BadSelection::PayloadBraces.to_string()
        ))
    );
    for (refused, says) in [
        (BadSelection::Mutation, "`mutation`"),
        (BadSelection::StringOrComment, "`#`"),
        (BadSelection::PayloadBraces, "one selection set"),
        (BadSelection::FragmentBraces, "fragments"),
    ] {
        assert!(refused.to_string().contains(says), "{refused:?}");
    }
}

#[test]
fn a_write_distinguishes_a_refused_connection_from_a_dropped_one() {
    use crate::live::write_unreachable;
    let refused = std::io::Error::from(std::io::ErrorKind::ConnectionRefused);
    let dropped = std::io::Error::from(std::io::ErrorKind::ConnectionReset);

    assert!(matches!(
        write_unreachable(&ureq::Error::Io(refused)),
        Unreachable::Offline(_)
    ));
    assert!(matches!(
        write_unreachable(&ureq::Error::Io(dropped)),
        Unreachable::WriteOutcomeUnknown(_)
    ));
}

#[test]
fn a_write_doesnt_pass_as_a_read() {
    let body = write_body(&a_comment(), asking("{ clientMutationId }")).unwrap();
    assert_eq!(checked_read(&body), Err(NotARead::Mutation));
}
