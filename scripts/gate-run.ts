// Runs `just preflight`, `just ticket-gates` or `just check` gate by gate, capturing all output in one
// unique log under `.temp/scratchpad/` and printing a concise summary with completed, skipped and failed
// gates.
import { execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";

import {
  branchJobs,
  executeGatePlan,
  formatGateRunSummary,
  gateFailureExcerpt,
  partitionGates,
} from "./gate-summary.ts";
import {
  appendLogLine,
  appendLoggedCommand,
  createLogPath,
  logLines,
  printCommandResult,
} from "./logged-command.ts";
import { git, untracked } from "./run.ts";

const [suite, ...gates] = process.argv.slice(2);
if ((suite !== "preflight" && suite !== "ticket-gates" && suite !== "check") || gates.length === 0) {
  throw new Error("Expected preflight, ticket-gates or check.");
}

const log = createLogPath(suite);
const recipes = suite === "preflight" ? [...quickGates(), ...gates] : gates;
const plan = partitionGates([...new Set(recipes)], branchJobs(git, untracked));
writeFileSync(log, plan.skipped.length > 0 ? `Skipped gates: ${plan.skipped.join(", ")}\n` : "");

const started = performance.now();
const outcome = executeGatePlan(plan, (gate) => {
  appendLogLine(log, `==> gate: ${gate}`);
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

/** Keep quick's dependency deduplication when it runs alongside other recipes. */
function quickGates(): string[] {
  const { recipes } = JSON.parse(
    execFileSync("just", ["--dump", "--dump-format", "json"], {
      encoding: "utf8",
    }),
  ) as { recipes: { quick: { dependencies: { recipe: string }[] } } };
  return recipes.quick.dependencies.map(({ recipe }) => recipe);
}
