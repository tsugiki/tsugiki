import { crateTestSummary } from "./crate-test-summary.ts";
import { loggedCommand, logLines } from "./logged-command.ts";

const [crate, ...args] = process.argv.slice(2);
if (crate === undefined) throw new Error("Usage: just test-crate <crate> [args]");
const { log, seconds, exitCode, error, signal } = loggedCommand("test-crate", process.execPath, [
  "scripts/test-servers.ts",
  "cargo",
  "nextest",
  "run",
  "-p",
  crate,
  ...args,
]);
process.exitCode = exitCode;
console.log(
  `Result: ${exitCode === 0 ? "passed" : "failed"} | Crate: ${crate} | Time: ${seconds}s | Exit: ${exitCode}`,
);
console.log(`Log: ${log}`);
if (error) console.log(error.message);
if (signal) console.log(`Signal: ${signal}`);

const { summary, excerpt } = await crateTestSummary(logLines(log), exitCode !== 0);
if (summary) console.log(summary);
if (excerpt.length > 0) console.log(excerpt.join("\n"));
