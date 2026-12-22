import { expect, it } from "vitest";
import {
  choiceBlockedByOwn,
  NO_PENDING_REASON,
  OFFLINE_REASON,
  OWN_PR_REASON,
  submitBlocker,
  type SubmitChoice,
  UNREAD_PENDING_REASON,
} from "./submit-review";

const CHOICES: SubmitChoice[] = ["comment", "approve", "request_changes"];
const ready = {
  choice: "comment",
  own: false,
  offline: false,
  pending: "ready",
  hasSummary: false,
  hasDrafts: false,
} as const;

it("blocks Approve and Request changes only on the user's own PR", () => {
  expect(CHOICES.map((choice) => choiceBlockedByOwn(true, choice))).toEqual([false, true, true]);
  expect(CHOICES.map((choice) => choiceBlockedByOwn(false, choice))).toEqual([false, false, false]);
});

it("gives the first reason Submit stays off, and none when it may go", () => {
  expect([
    submitBlocker({ ...ready, choice: "approve", own: true, offline: true }),
    submitBlocker({ ...ready, choice: "approve", own: true }),
    submitBlocker({ ...ready, choice: "request_changes", own: true }),
    submitBlocker({ ...ready, pending: "none" }),
    submitBlocker({ ...ready, pending: "unread" }),
    submitBlocker({ ...ready, hasSummary: true }),
    submitBlocker({ ...ready, hasDrafts: true }),
    submitBlocker({ ...ready, choice: "approve" }),
    submitBlocker({ ...ready, choice: "request_changes" }),
    submitBlocker(ready),
  ]).toEqual([
    OFFLINE_REASON,
    OWN_PR_REASON,
    OWN_PR_REASON,
    NO_PENDING_REASON,
    UNREAD_PENDING_REASON,
    undefined,
    undefined,
    undefined,
    "Request changes needs a summary or a draft.",
    "A Comment needs a summary or a draft.",
  ]);
});
