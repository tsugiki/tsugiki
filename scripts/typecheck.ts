// Runs the unchanged npm checks and prints a summary of their log.
import { loggedCommand, logLines, printCommandResult } from "./logged-command.ts";
import { typecheckSummary } from "./typecheck-summary.ts";

const recipe = process.argv[2];
if (recipe !== "typecheck" && recipe !== "svelte-check" && recipe !== "clippy") {
  throw new Error("Expected typecheck, svelte-check or clippy.");
}
const script = recipe === "typecheck" ? "check" : recipe;
// The shell resolves npm.cmd on Windows. The command contains only the fixed script names above.
const run = loggedCommand(recipe, `npm run ${script}`, [], { shell: true });
printCommandResult(`Recipe: ${recipe}`, run);
for (const line of await typecheckSummary(logLines(run.log), recipe, run.exitCode !== 0)) console.log(line);
