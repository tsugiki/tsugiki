import { crateTestSummary } from "./crate-test-summary.ts";
import { logTestRun } from "./test-run-log.ts";

const [crate, ...args] = process.argv.slice(2);
if (crate === undefined) throw new Error("Usage: just test-crate <crate> [args]");
const run = logTestRun("test-crate", `Crate: ${crate}`, process.execPath, [
  "scripts/test-servers.ts",
  "cargo",
  "nextest",
  "run",
  "-p",
  crate,
  ...args,
]);
const { summary, excerpt } = await crateTestSummary(run.lines, run.failed);
if (summary) console.log(summary);
if (excerpt.length > 0) console.log(excerpt.join("\n"));
