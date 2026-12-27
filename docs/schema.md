# The database schema

<!-- Written by `just schema` from crates/core/src/store/migrate.rs. Don't edit it by hand. -->

The tables of `tsugiki.db` as its migrations leave them, cache apart from state
([ADR 0010](adr/0010-one-sqlite-database-and-per-repository-mirrors.md)). `PK` marks a table's primary key
and `FK` a column that points at another table's row, and a column that may hold null says so. A line joins
the table that points to the one it points at, and its label names the columns.

## The cache: what GitHub says

### PRs

```mermaid
erDiagram
    pull_requests {
        TEXT repository PK
        INTEGER number PK
        TEXT title
        TEXT state
        INTEGER is_draft
        TEXT author "nullable"
        TEXT target_branch
        TEXT ci "nullable"
        INTEGER updated_at
        TEXT off_default_description "nullable"
        TEXT merge_commit "nullable"
        INTEGER ci_finished_at "nullable"
        INTEGER checks_read_at "nullable"
        TEXT head "nullable"
        TEXT base "nullable"
        INTEGER head_at "nullable"
        TEXT mergeable "nullable"
        TEXT mergeable_head "nullable"
        TEXT mergeable_base "nullable"
        INTEGER mergeable_at "nullable"
        INTEGER additions "nullable"
        INTEGER deletions "nullable"
        INTEGER changed_files "nullable"
        TEXT review_decision "nullable"
    }
    review_requests {
        TEXT repository PK, FK
        INTEGER number PK, FK
        TEXT login PK
    }
    latest_reviews {
        TEXT repository PK, FK
        INTEGER number PK, FK
        TEXT login PK
        TEXT state
    }
    assignees {
        TEXT repository PK, FK
        INTEGER number PK, FK
        TEXT login PK
    }
    pull_request_labels {
        TEXT repository PK, FK
        INTEGER number PK, FK
        TEXT name PK
    }
    closing_references {
        TEXT repository PK, FK
        INTEGER number PK, FK
        INTEGER issue PK
    }
    cherry_picks {
        TEXT repository PK, FK
        INTEGER number PK, FK
        TEXT sha PK
    }
    pr_fixes {
        TEXT repository PK, FK
        INTEGER number PK, FK
        INTEGER issue PK
        TEXT under PK
    }
    pr_origins {
        TEXT repository PK, FK
        INTEGER number PK, FK
        TEXT found_in PK
        INTEGER origin
    }
    link_rules {
        TEXT name PK
    }
    committers {
        TEXT repository PK, FK
        INTEGER number PK, FK
        INTEGER position PK
        TEXT login "nullable"
    }
    failed_checks {
        TEXT repository PK
        INTEGER number PK
        TEXT name PK
    }
    pr_checks {
        TEXT repository PK
        INTEGER number PK
        TEXT head_sha
        TEXT state "nullable"
        TEXT headline
        INTEGER parents
        TEXT checks
    }
    pr_reviews {
        TEXT repository PK, FK
        INTEGER number PK, FK
        INTEGER position PK
        TEXT author "nullable"
        TEXT state
        TEXT commit_sha "nullable"
        INTEGER submitted_at
        TEXT body_html
        TEXT hidden "nullable"
        INTEGER database_id "nullable"
    }
    review_threads {
        TEXT repository PK, FK
        INTEGER number PK, FK
        INTEGER review PK, FK
        INTEGER position PK
        TEXT node_id
        TEXT path
        TEXT side "nullable"
        INTEGER line "nullable"
        INTEGER original_line "nullable"
        TEXT words "nullable"
        TEXT hidden "nullable"
        INTEGER replies
        TEXT resolution
        TEXT anchor
        TEXT diff_hunk "nullable"
        INTEGER can_resolve
        INTEGER can_unresolve
        TEXT line_check "nullable"
        INTEGER start_line "nullable"
        TEXT start_side "nullable"
    }
    review_thread_comments {
        TEXT repository PK, FK
        INTEGER number PK, FK
        INTEGER review PK, FK
        INTEGER thread PK, FK
        INTEGER position PK
        TEXT author "nullable"
        INTEGER created_at
        TEXT body_html
        TEXT hidden "nullable"
        TEXT submission
        INTEGER database_id "nullable"
        TEXT words
        TEXT node_id "nullable"
        TEXT body
        TEXT posted_id "nullable"
    }
    pr_viewed {
        TEXT repository PK, FK
        INTEGER number PK, FK
        TEXT head_sha
    }
    pr_viewed_files {
        TEXT repository PK, FK
        INTEGER number PK, FK
        TEXT path PK
        TEXT state
    }
    patched_commits {
        TEXT repository PK
        TEXT commit_sha PK
        TEXT target_branch PK
    }
    file_patch_ids {
        TEXT repository PK, FK
        TEXT commit_sha PK, FK
        TEXT target_branch PK, FK
        INTEGER position PK
        TEXT path
        TEXT verbatim
        TEXT loose
        INTEGER generated
    }
    unchecked_commits {
        TEXT repository PK
        TEXT commit_sha PK
        TEXT target_branch PK
        TEXT reason
        TEXT git_version "nullable"
        TEXT git_needed "nullable"
    }
    last_checks {
        TEXT repository PK
        INTEGER number PK
        TEXT reviewed_commit
        TEXT head_commit
    }
    stale_reviews {
        TEXT repository PK
        INTEGER number PK
        TEXT reviewed_commit
        TEXT head_commit
        INTEGER found_at
        TEXT acknowledged_head "nullable"
    }
    review_requests }o--|| pull_requests : "repository, number"
    latest_reviews }o--|| pull_requests : "repository, number"
    assignees }o--|| pull_requests : "repository, number"
    pull_request_labels }o--|| pull_requests : "repository, number"
    closing_references }o--|| pull_requests : "repository, number"
    cherry_picks }o--|| pull_requests : "repository, number"
    pr_fixes }o--|| pull_requests : "repository, number"
    pr_origins }o--|| pull_requests : "repository, number"
    committers }o--|| pull_requests : "repository, number"
    pr_reviews }o--|| issue_content : "repository, number"
    review_threads }o--|| pr_reviews : "repository, number, review"
    review_thread_comments }o--|| review_threads : "repository, number, review, thread"
    pr_viewed }o--|| issue_content : "repository, number"
    pr_viewed_files }o--|| pr_viewed : "repository, number"
    file_patch_ids }o--|| patched_commits : "repository, commit_sha, target_branch"
```

### Issues, their timelines, the viewer and the open counts

```mermaid
erDiagram
    viewer {
        INTEGER id PK
        TEXT login
    }
    open_items {
        TEXT repository PK
        INTEGER issues
        INTEGER prs
    }
    issues {
        TEXT repository PK
        INTEGER number PK
        TEXT title
        TEXT author "nullable"
        INTEGER updated_at
        TEXT state "nullable"
        INTEGER created_at "nullable"
    }
    issue_assignees {
        TEXT repository PK, FK
        INTEGER number PK, FK
        TEXT login PK
    }
    issue_labels {
        TEXT repository PK, FK
        INTEGER number PK, FK
        TEXT name PK
    }
    issueless_numbers {
        TEXT repository PK
        INTEGER number PK
    }
    issue_content {
        TEXT repository PK
        INTEGER number PK
        TEXT body_html
        INTEGER earlier_comments
        INTEGER earlier_reviews
        TEXT head_sha "nullable"
        INTEGER opened_at "nullable"
        TEXT node_id "nullable"
        INTEGER earlier_events
        TEXT pending_review_id "nullable"
        INTEGER pending_review_start_unknown
        TEXT body
        INTEGER can_edit
    }
    issue_comments {
        TEXT repository PK, FK
        INTEGER number PK, FK
        INTEGER position PK
        TEXT author "nullable"
        INTEGER created_at
        TEXT body_html
        TEXT hidden "nullable"
        INTEGER database_id "nullable"
        TEXT node_id "nullable"
        TEXT body
    }
    issue_events {
        TEXT repository PK, FK
        INTEGER number PK, FK
        INTEGER position PK
        TEXT event
    }
    activity {
        TEXT repository PK
        INTEGER number PK
        TEXT kind PK
        TEXT target PK
        TEXT who PK
        INTEGER at PK
        INTEGER noticed_at
    }
    issue_assignees }o--|| issues : "repository, number"
    issue_labels }o--|| issues : "repository, number"
    issue_comments }o--|| issue_content : "repository, number"
    issue_events }o--|| issue_content : "repository, number"
```

## State: the user's and the sync's

### Filters

```mermaid
erDiagram
    filter_matches {
        TEXT repository PK
        TEXT query PK
        INTEGER number PK
    }
    filter_problems {
        TEXT repository PK
        TEXT query PK
        TEXT problem
    }
    filter_searches {
        TEXT repository PK
        TEXT query PK
        INTEGER cut_off
        INTEGER rebuild
    }
    inbox_search_hits {
        TEXT repository PK
        TEXT query PK
        INTEGER position PK
        INTEGER number
        TEXT kind
        INTEGER updated_at
    }
    inbox_searches {
        TEXT repository PK
        TEXT query PK
        INTEGER total
        INTEGER cut_off
    }
```

### Last seen, Marked unseen and the sync's place

```mermaid
erDiagram
    last_seen {
        TEXT repository PK
        INTEGER number PK
        INTEGER at
        INTEGER acknowledged_at "nullable"
    }
    marked_unseen {
        TEXT repository PK
        INTEGER number PK
        INTEGER at
    }
    archived {
        TEXT repository PK
        TEXT kind PK
        INTEGER number PK
        INTEGER at
        INTEGER archived_at
    }
    muted {
        TEXT repository PK
        TEXT kind PK
        INTEGER number PK
        INTEGER at
    }
    muted_authors {
        TEXT repository PK
        TEXT login PK
        INTEGER at
    }
    show_muted {
        TEXT repository PK
    }
    pinned {
        INTEGER id PK
        TEXT repository
        INTEGER number
        INTEGER tree_read
    }
    action_history {
        INTEGER id PK
        TEXT repository
        TEXT action
        TEXT target_kind
        INTEGER item_number "nullable"
        TEXT author "nullable"
        INTEGER at
        INTEGER undone_at "nullable"
    }
    read_only {
        TEXT repository PK
        TEXT token_kind
        INTEGER token_expires_at "nullable"
    }
    closings {
        TEXT repository PK
        INTEGER number PK
    }
    openings {
        TEXT repository PK
        INTEGER number PK
    }
    brought_back {
        TEXT repository PK
        INTEGER number PK
    }
    first_syncs {
        TEXT repository PK
        INTEGER started_at
    }
    sync_state {
        TEXT repository PK
        INTEGER started_at
        INTEGER finished_at
        INTEGER refresh_under_way
        INTEGER small
        TEXT etag "nullable"
    }
    first_sync_place {
        TEXT repository PK
        TEXT place
    }
    read_ahead {
        TEXT repository PK
        INTEGER number PK
    }
    unsent_text {
        TEXT repository PK
        TEXT place PK
        TEXT body "nullable"
        INTEGER revision
        INTEGER not_sent
        INTEGER needs_placement
    }
    pending_comment_checks {
        TEXT repository PK
        TEXT place PK
        INTEGER revision
        TEXT subject
        INTEGER since
        TEXT body
        TEXT account "nullable"
        INTEGER sent_at "nullable"
        TEXT close_action "nullable"
        TEXT target "nullable"
    }
    pending_comment_closes {
        TEXT repository PK
        INTEGER number PK
        TEXT action
        INTEGER sent_at
        TEXT phase
        TEXT subject "nullable"
        TEXT canonical "nullable"
        TEXT error "nullable"
        INTEGER resets_at "nullable"
    }
```
