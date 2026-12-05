// Runs `just preflight` or `just check` gate by gate, capturing full stdout and stderr in a scratchpad log
// and printing a bounded summary. Its logic lives in gate-summary.ts.
import { executeGateRun, parseGateRecipe, resolveBranchJobs } from "./gate-summary.ts";
import { appendLoggedCommand } from "./logged-command.ts";
import { stop } from "./run.ts";

const recipe = parseGateRecipe(process.argv.slice(2));
if (recipe === undefined) {
  stop("Usage: node scripts/gate-run.ts <preflight|check>");
}

const result = await executeGateRun({
  recipe,
  root: ".",
  neededJobs: resolveBranchJobs(),
  runGate: (log, gate) => appendLoggedCommand(log, "just", [gate]),
  now: () => performance.now(),
});

process.exitCode = result.exitCode;
console.log(result.summary);
