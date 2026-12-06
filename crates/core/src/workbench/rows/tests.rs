use crate::facts::pull_requests::{CiState, PrState, PullRequestFacts};
use crate::work::{SeenMark, WorkReason, YourReview};
use crate::workbench::testing::{at, me, mine, workbench};
use crate::workbench::{MuteAuthor, PrTree, Seen, SeenState, WorkbenchItem, WorkbenchRow};

#[test]
fn a_row_carries_what_the_list_shows() {
    let found = workbench(
        vec![PullRequestFacts {
            is_draft: true,
            ci: Some(CiState::Pending),
            updated_at: at(3),
            ..mine(3)
        }],
        vec![],
    );
    assert_eq!(
        found.items[0].item,
        WorkbenchItem::StandalonePr(PrTree {
            row: WorkbenchRow {
                number: 3,
                title: "PR 3".to_owned(),
                author: Some(me()),
                state: PrState::Open,
                is_draft: true,
                target_branch: "main".to_owned(),
                ci: Some(CiState::Pending),
                merge_conflicts: false,
                updated_at: at(3),
                reasons: vec![WorkReason::OwnPr],
                your_review: YourReview::Unreviewed,
                seen: Seen {
                    mark: SeenMark {
                        numbers: vec![3],
                        up_to: Some(at(3)),
                        findings: vec![],
                    },
                    state: SeenState::Seen,
                },
                mute_author: MuteAuthor::Off,
            },
            backports: vec![],
        })
    );
}

#[test]
fn merge_conflicts_show_on_open_and_draft_prs_without_changing_attention_or_order() {
    use crate::facts::pull_requests::{Mergeability, Mergeable};
    use crate::login::Login;
    use crate::testing::{pr_facts, sha};

    let conflicting = Some(Mergeability {
        state: Mergeable::Conflicting,
        head: sha("1111111111111111111111111111111111111111"),
        base: sha("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
    });
    let open_draft = PullRequestFacts {
        is_draft: true,
        ci: Some(CiState::Success),
        updated_at: at(5),
        mergeability: conflicting.clone(),
        ..mine(10)
    };
    let clean_own = PullRequestFacts {
        ci: Some(CiState::Success),
        updated_at: at(6),
        mergeability: None,
        ..mine(11)
    };
    let closed_conflict = PullRequestFacts {
        state: PrState::Closed,
        updated_at: at(4),
        mergeability: conflicting.clone(),
        ..mine(12)
    };
    let colleague_conflict = PullRequestFacts {
        author: Some(Login::new("colleague")),
        updated_at: at(7),
        mergeability: conflicting,
        ..pr_facts(13)
    };

    let found = workbench(vec![open_draft, clean_own, closed_conflict], vec![]);
    let rows: Vec<(u32, bool, bool)> = found
        .items
        .iter()
        .map(|listed| {
            let WorkbenchItem::StandalonePr(tree) = &listed.item else {
                panic!("expected standalone PR, got {:?}", listed.item);
            };
            (
                tree.row.number,
                tree.row.merge_conflicts,
                listed.attention.is_some(),
            )
        })
        .collect();
    // Order stays by update time (11 then 10), and merge conflicts do not trigger Needs attention.
    assert_eq!(rows, vec![(11, false, false), (10, true, false)]);
    assert!(!colleague_conflict.is_draft);
    assert!(colleague_conflict.has_merge_conflicts());
}
