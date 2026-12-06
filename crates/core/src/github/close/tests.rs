use super::*;
use crate::github::testing::{Canned, RATE_LIMIT, answer, github, issue_item};
use crate::testing::gcmon;

#[test]
fn read_back_requires_a_node_of_the_requested_kind() {
    let subject = NodeId::new("PR_7".to_owned());
    for node in [serde_json::Value::Null, issue_item(7, &gcmon())] {
        let client = github(Canned(answer(json!({ "node": node }), RATE_LIMIT)));
        let result = client.read_back_close(&subject, &Close::PullRequest);
        assert_eq!(result.err().unwrap().kind, ErrorKind::NotFound);
    }
}

#[test]
fn an_issue_payload_does_not_confirm_a_pull_request_close() {
    let response: CloseAnswer =
        serde_json::from_value(json!({ "closeIssue": { "issue": issue_item(7, &gcmon()) } }))
            .unwrap();
    assert!(!Close::PullRequest.matches(&response.facts().unwrap()));
}
