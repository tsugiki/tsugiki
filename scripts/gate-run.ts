// Runs `just preflight` or `just check` gate by gate, capturing all output in one unique log under
// `.temp/scratchpad/` and printing a concise summary with completed, skipped and failed gates.
import { appendFileSync, writeFileSync } from "node:fs";

import {
  branchJobs,
  executeGatePlan,
  formatGateRunSummary,
  gateFailureExcerpt,
  isGateSuite,
  partitionGates,
  SUITE_GATES,
} from "./gate-summary.ts";
import { appendLoggedCommand, createLogPath, logLines, printCommandResult } from "./logged-command.ts";
import { git, untracked } from "./run.ts";

const suite = process.argv[2];
if (!isGateSuite(suite)) {
  throw new Error("Expected preflight or check.");
}

const log = createLogPath(suite);
const plan = partitionGates(SUITE_GATES[suite], branchJobs(git, untracked));
writeFileSync(log, plan.skipped.length > 0 ? `Skipped gates: ${plan.skipped.join(", ")}\n` : "");

const started = performance.now();
const outcome = executeGatePlan(plan, (gate) => {
  appendFileSync(log, `==> gate: ${gate}\n`);
  return appendLoggedCommand(log, "just", [gate]);
});
const seconds = ((performance.now() - started) / 1000).toFixed(1);

const last = outcome.lastStep;
const exitCode = last?.exitCode ?? 0;
printCommandResult(`Recipe: ${suite}`, {
  log,
  offset: last?.offset ?? 0,
  seconds,
  exitCode,
  error: last?.error,
  signal: last?.signal ?? null,
});

const excerpt =
  outcome.failedGate !== undefined && last !== undefined
    ? await gateFailureExcerpt(logLines(log, last.offset))
    : [];
for (const line of formatGateRunSummary({
  completed: outcome.completed,
  skipped: outcome.skipped,
  failedGate: outcome.failedGate,
  excerpt,
})) {
  console.log(line);
}
