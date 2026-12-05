// Runs the unchanged npm checks and prints a summary of their log.
import { loggedCommand, logLines } from "./logged-command.ts";
import { typecheckSummary } from "./typecheck-summary.ts";

const recipe = process.argv[2];
if (recipe !== "typecheck" && recipe !== "svelte-check" && recipe !== "clippy") {
  throw new Error("Expected typecheck, svelte-check or clippy.");
}
const script = recipe === "typecheck" ? "check" : recipe;
// The shell resolves npm.cmd on Windows. The command contains only the fixed script names above.
const command = loggedCommand(recipe, `npm run ${script}`, [], { shell: true });
const { log, seconds, exitCode, error, signal } = command;
process.exitCode = exitCode;
console.log(
  `Result: ${exitCode === 0 ? "passed" : "failed"} | Recipe: ${recipe} | Time: ${seconds}s | Exit: ${exitCode}`,
);
console.log(`Log: ${log}`);
if (error) console.log(error.message);
if (signal) console.log(`Signal: ${signal}`);
for (const line of await typecheckSummary(logLines(log), recipe, exitCode !== 0)) console.log(line);
