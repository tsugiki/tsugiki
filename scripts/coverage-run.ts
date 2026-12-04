// Runs a local coverage recipe and keeps its full output on disk.
import { coverageSummary } from "./coverage-summary.ts";
import { logTestRun } from "./test-run-log.ts";

const [recipe] = process.argv.slice(2);
if (recipe !== "vitest" && recipe !== "rust-coverage") {
  throw new Error("Expected vitest or rust-coverage");
}

// On Windows npm is a batch file. Both command strings are fixed.
const command = recipe === "vitest" ? "npm run vitest -- --maxWorkers=2" : "npm run rust-coverage";
const run = logTestRun(recipe, `Recipe: ${recipe}`, command, [], true);
const { counts, details, excerpt } = await coverageSummary(recipe, run.lines, run.failed);
for (const line of [...counts, ...details, ...excerpt]) console.log(line);
