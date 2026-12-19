// The Issue on show in the Detail pane.
import {
  commands,
  type CommitReference as CommitReferenceData,
  type HiddenReason as HiddenReasonData,
  type IssueComment_Serialize,
  type IssueContent_Serialize,
  type IssueEvent_Serialize,
  type IssueView_Serialize,
  type Reference as ReferenceData,
} from "$lib/data/bindings";
import { DetailState } from "./detail-view.svelte";

export type IssueComment = IssueComment_Serialize;
/** Why someone hid a comment on GitHub. */
export type HiddenReason = HiddenReasonData;
/** A PR or an Issue an event names, or the PR a hand link connected. */
export type Reference = ReferenceData;
/** A commit an event names. */
export type CommitReference = CommitReferenceData;
/** One event on an Issue, between the comments. */
export type IssueEvent = IssueEvent_Serialize;
/** The description, recent comments and events of an Issue or a PR. */
export type IssueContent = IssueContent_Serialize;
export type IssueView = IssueView_Serialize;

export class IssueViewState extends DetailState<IssueView> {
  /** This visit's scroll position. Changing visits restores the position, and scrolling updates it in
   * place so the pane doesn't fight a smooth scroll. */
  scroll = $state.raw({ top: 0 });
  /** Whether the Issue's fully merged PRs show, unfolded from their line (#588). It stays as the user left
   * it while a PR from the tree hides the view. */
  mergedShown = $state(false);

  toggleMerged() {
    this.mergedShown = !this.mergedShown;
  }

  constructor(repository: string, number: number) {
    super(repository, number, "issue", {
      open: (repository, number) => commands.openIssue(repository, number),
      read: (repository, number) => commands.issue(repository, number),
    });
  }
}
