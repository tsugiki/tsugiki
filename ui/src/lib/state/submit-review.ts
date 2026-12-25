// The Submit form's choices and rules (#415): what each choice sends, and why Submit stays off.
import type { SubmitEvent } from "$lib/data/bindings";

export type { SubmitEvent };
export type SubmitChoice = SubmitEvent["kind"];

/** The three choices in the form, in the order it shows them. */
export const SUBMIT_CHOICES: readonly { choice: SubmitChoice; label: string }[] = [
  { choice: "comment", label: "Comment" },
  { choice: "approve", label: "Approve" },
  { choice: "request_changes", label: "Request changes" },
];

export const OWN_PR_REASON = "GitHub doesn't let you approve or request changes on your own PR.";
export const OFFLINE_REASON = "Offline · send it once the connection is back";
export const UNREAD_PENDING_REASON =
  "Tsugiki hasn't read this PR's Pending review from GitHub yet. Open the PR again, and submit once it has.";
export const READ_ONLY_FORM_REPLACEMENT = "Change the token on the Account page";

/** Whether `choice` is off on the user's own PR (#415). */
export function choiceBlockedByOwn(own: boolean, choice: SubmitChoice): boolean {
  return own && choice !== "comment";
}

/** Whether the Pending review is known well enough to submit: none, one kept without its node ID, or one
 * Submit can name. */
export type SubmitPending = "none" | "unread" | "ready";

/** The reason Submit stays off, or undefined when it may go (#415, #1308). The form still locks and
 * blocks an oversized summary of its own. With no Pending review, Comment and Request changes need a
 * summary, as there is no draft to send instead. */
export function submitBlocker(given: {
  choice: SubmitChoice;
  own: boolean;
  offline: boolean;
  pending: SubmitPending;
  hasSummary: boolean;
  hasDrafts: boolean;
}): string | undefined {
  const { choice, own, offline, pending, hasSummary, hasDrafts } = given;
  if (offline) return OFFLINE_REASON;
  if (choiceBlockedByOwn(own, choice)) return OWN_PR_REASON;
  if (pending === "unread") return UNREAD_PENDING_REASON;
  if (hasSummary || choice === "approve") return undefined;
  if (pending === "none")
    return choice === "request_changes" ? "Request changes needs a summary." : "A Comment needs a summary.";
  if (hasDrafts) return undefined;
  return choice === "request_changes"
    ? "Request changes needs a summary or a draft."
    : "A Comment needs a summary or a draft.";
}
