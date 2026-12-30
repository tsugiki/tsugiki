import {
  commands,
  type CloseAction,
  type CloseInput_Deserialize as CloseInput,
  type DiscardReviewInput,
  type Error_Serialize,
  type FileViewedInput,
  type ReviewThreadInput_Deserialize as ReviewThreadInput,
  type ReviewThreadReplyInput_Deserialize as ReviewThreadReplyInput,
  type SaveOutcome,
  type SendMode,
  type SavedCommentClose_Serialize as SavedCommentClose,
  type SavedUnsent,
  type SubmitEvent,
  type SubmitReviewInput_Deserialize as SubmitReviewInput,
  type SubmitTarget,
  type ThreadAction,
  type ThreadResolutionInput,
  type UnsentKey_Deserialize as UnsentKey,
  type UnsentRevision,
  type UnsentState,
  type UpdateItemInput,
  type UpdatePostedCommentInput,
  type UpdateReviewCommentInput,
  type UpdateSubmittedCommentInput,
  type SavedPostedUnsent,
  type ViewedAction,
} from "$lib/data/bindings";
import { Channel } from "$lib/data/channel";
import { ask } from "./answer";

export type {
  CloseAction,
  DiscardReviewInput,
  FileViewedInput,
  ReviewThreadInput,
  ReviewThreadReplyInput,
  SaveOutcome,
  SendMode,
  SavedCommentClose,
  SavedUnsent,
  SubmitEvent,
  SubmitReviewInput,
  SubmitTarget,
  ThreadAction,
  ThreadResolutionInput,
  UnsentKey,
  UnsentRevision,
  UnsentState,
  UpdateReviewCommentInput,
  ViewedAction,
};

/** Saves or clears a composer's Unsent text straight on the Store thread (#394), only from the
 * `basedOn` revision the composer last acknowledged (#1400). A save issued from before the Store moved
 * underneath it comes back `kept` with the state that stands, instead of landing over it. */
export function saveUnsentText(
  key: UnsentKey,
  body: string | null,
  revision: UnsentRevision,
  basedOn: UnsentRevision,
) {
  return ask(() => commands.saveUnsentText(key, body, revision, basedOn));
}

/** Moves stranded Unsent text to the place the user clicked, straight on the Store thread (#420). Returns
 * the destination revision the text landed at, or why it kept its place. */
export function moveUnsentText(source: UnsentKey, destination: UnsentKey, revision: UnsentRevision) {
  return ask(() => commands.moveUnsentText(source, destination, revision));
}

/** Posts the draft to the selected Issue or PR, recording any Comment and close action before transport and
 * returning its submission timestamp once kept. */
export function postComment(
  repository: string,
  number: number,
  body: string,
  revision: UnsentRevision,
  onChecking: () => void,
  close?: CloseAction,
) {
  const input =
    close === undefined
      ? { repository, number, body, revision }
      : { repository, number, body, revision, close };
  return withWriteCheck((checking) => commands.postComment(input, checking), onChecking);
}

/** Closes the selected item and passes on any wait to confirm GitHub's answer. */
export function closeItem(input: CloseInput, onChecking: () => void) {
  return withWriteCheck((checking) => commands.closeOnGithub(input, checking), onChecking);
}

/** Posts a new review thread at its target, keeping the checking callback informed while a read-back
 * waits. */
export function postReviewThread(input: ReviewThreadInput, onChecking: () => void) {
  return withWriteCheck((checking) => commands.postReviewThread(input, checking), onChecking);
}

/** Replies in review thread `thread`, keeping the checking callback informed while a read-back waits
 * (#409). */
export function replyToReviewThread(input: ReviewThreadReplyInput, onChecking: () => void) {
  return withWriteCheck((checking) => commands.replyToReviewThread(input, checking), onChecking);
}

/** Submits the Pending review the form showed, or a new Review when it showed none, keeping the
 * checking callback informed while a read-back waits (#402, #415, #1308). */
export function submitReview(input: SubmitReviewInput, onChecking: () => void) {
  return withWriteCheck((checking) => commands.submitReview(input, checking), onChecking);
}

/** Discards the Pending review the confirmation showed, keeping the checking callback informed while a
 * read-back waits (#416). */
export function discardReview(input: DiscardReviewInput, onChecking: () => void) {
  return withWriteCheck((checking) => commands.discardReview(input, checking), onChecking);
}

/** Edits a draft review comment, keeping the checking callback informed while a read-back waits (#417). */
export function updateReviewComment(input: UpdateReviewCommentInput, onChecking: () => void) {
  return withWriteCheck((checking) => commands.updateReviewComment(input, checking), onChecking);
}

/** Edits a posted Conversation comment, keeping the checking callback informed while a read-back waits
 * (#1327). */
export function updatePostedComment(input: UpdatePostedCommentInput, onChecking: () => void) {
  return withWriteCheck((checking) => commands.updatePostedComment(input, checking), onChecking);
}

/** Edits a submitted review comment, keeping the checking callback informed while a read-back waits
 * (#1327). */
export function updateSubmittedComment(input: UpdateSubmittedCommentInput, onChecking: () => void) {
  return withWriteCheck((checking) => commands.updateSubmittedComment(input, checking), onChecking);
}

export type { SavedPostedUnsent, UpdateItemInput, UpdatePostedCommentInput, UpdateSubmittedCommentInput };

/** Edits an item's title and body at once, keeping the checking callback informed while a read-back
 * waits (#1328). */
export function updateItem(input: UpdateItemInput, onChecking: () => void) {
  return withWriteCheck((checking) => commands.updateItem(input, checking), onChecking);
}

/** Deletes one draft and waits until its absence has been confirmed. */
export function deleteReviewComment(
  repository: string,
  number: number,
  draft: string,
  original: string,
  checking: () => void,
) {
  return withWriteCheck(
    (channel) =>
      commands.deleteReviewComment({ repository, number, draft, original_body: original }, channel),
    checking,
  );
}

/** Resolves or unresolves a review thread while keeping the checking callback informed. */
export function setThreadResolution(input: ThreadResolutionInput, onChecking: () => void) {
  return withWriteCheck((checking) => commands.setThreadResolution(input, checking), onChecking);
}

/** Marks a file Viewed, or takes the mark off, while keeping the checking callback informed. */
export function setFileViewed(input: FileViewedInput, onChecking: () => void) {
  return withWriteCheck((checking) => commands.setFileViewed(input, checking), onChecking);
}

function withWriteCheck<T>(
  send: (
    checking: Channel<boolean>,
  ) => Promise<{ status: "ok"; data: T } | { status: "error"; error: Error_Serialize }>,
  onChecking: () => void,
) {
  return ask(() => {
    const checking = new Channel<boolean>();
    checking.onmessage = onChecking;
    return send(checking);
  });
}
