import { loggedCommand, logLines, printCommandResult } from "./logged-command.ts";
import { playwrightSummary } from "./playwright-summary.ts";

const npm = process.env["npm_execpath"];
if (!npm) throw new Error("Usage: just e2e [args]");
const run = loggedCommand("e2e", process.execPath, [
  npm,
  "run",
  "e2e",
  "--",
  "--workers=2",
  ...process.argv.slice(2),
]);
printCommandResult("Recipe: just e2e", run);
const { summary, excerpt } = await playwrightSummary(logLines(run.log), run.exitCode !== 0);
if (summary) console.log(summary);
if (excerpt.length > 0) console.log(excerpt.join("\n"));
