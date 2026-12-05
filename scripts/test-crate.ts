import { crateTestSummary } from "./crate-test-summary.ts";
import { loggedCommand, logLines, printCommandResult } from "./logged-command.ts";

const [crate, ...args] = process.argv.slice(2);
if (crate === undefined) throw new Error("Usage: just test-crate <crate> [args]");
const run = loggedCommand("test-crate", process.execPath, [
  "scripts/test-servers.ts",
  "cargo",
  "nextest",
  "run",
  "-p",
  crate,
  ...args,
]);
printCommandResult(`Crate: ${crate}`, run);
const { summary, excerpt } = await crateTestSummary(logLines(run.log), run.exitCode !== 0);
if (summary) console.log(summary);
if (excerpt.length > 0) console.log(excerpt.join("\n"));
