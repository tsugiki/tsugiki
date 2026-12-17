// The PR header's CI check summary and the grouped list it opens (#1256).
import type { Check, CheckOutcome, PrChecks } from "$lib/state/pr-view.svelte";
import type { CiState } from "$lib/state/workbench.svelte";
import { counted } from "$lib/state/counted";
import { ciTone, ciWord, type StateWord } from "./workbench-row";

const OUTCOME_WORDS: Record<CheckOutcome, string> = {
  queued: "Queued",
  running: "Running",
  waiting: "Waiting",
  pending: "Pending",
  requested: "Requested",
  expected: "Expected",
  passed: "Passed",
  skipped: "Skipped",
  neutral: "Neutral",
  failed: "Failed",
  timed_out: "Timed out",
  cancelled: "Cancelled",
  action_required: "Action required",
  startup_failure: "Startup failure",
  stale: "Stale",
  error: "Error",
};

const FAILED: ReadonlySet<CheckOutcome> = new Set([
  "failed",
  "timed_out",
  "cancelled",
  "action_required",
  "startup_failure",
  "stale",
  "error",
]);

const IN_PROGRESS: ReadonlySet<CheckOutcome> = new Set([
  "queued",
  "running",
  "waiting",
  "pending",
  "requested",
  "expected",
]);

/** One check's outcome in the words its row shows. */
export const checkWords = (outcome: CheckOutcome): string => OUTCOME_WORDS[outcome];

/** Whether a check has finished, as the header's count says. */
export const checkFinished = (outcome: CheckOutcome): boolean => !IN_PROGRESS.has(outcome);

export type CheckGroup = { name: "Failed" | "In progress" | "Finished"; checks: Check[] };

/** The checks under Failed, In progress and Finished, in that order, leaving out empty groups. */
export function checkGroups(checks: Check[]): CheckGroup[] {
  const failed: Check[] = [];
  const progress: Check[] = [];
  const finished: Check[] = [];
  for (const check of checks) {
    if (FAILED.has(check.outcome)) failed.push(check);
    else if (IN_PROGRESS.has(check.outcome)) progress.push(check);
    else finished.push(check);
  }
  return (
    [
      { name: "Failed", checks: failed },
      { name: "In progress", checks: progress },
      { name: "Finished", checks: finished },
    ] as const
  ).filter((group) => group.checks.length > 0);
}

/** The PR header's CI words: GitHub's overall verdict, with progress while checks are pending, or the count
 * once they finish. Nothing when there are no detailed checks, so the header keeps its overall state word. */
export function checksSummary(
  checks: PrChecks | null | undefined,
  ci: CiState | null,
  offline: boolean,
): StateWord | null {
  if (checks == null || checks.checks.length === 0) return null;
  const total = checks.checks.length;
  const finished = checks.checks.filter((check) => checkFinished(check.outcome)).length;
  const verdict = checks.state ?? ci;
  const pending = finished < total;
  const word = pending
    ? verdict === "FAILURE" || verdict === "ERROR"
      ? ciWord(verdict)
      : "CI"
    : verdict
      ? ciWord(verdict)
      : "CI";
  const progress = pending
    ? `${String(finished)} of ${String(total)} checks finished`
    : counted(total, "check", "checks");
  const known = offline ? " · last known" : "";
  return { words: `${word} · ${progress}${known}`, tone: verdict ? ciTone(verdict) : "plain" };
}
