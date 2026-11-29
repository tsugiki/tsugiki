import { commandLog, logLines } from "./command-log.ts";
import { crateTestSummary } from "./crate-test-summary.ts";

const [crate, ...args] = process.argv.slice(2);
if (crate === undefined) throw new Error("Usage: just test-crate <crate> [args]");
const log = commandLog("test-crate");
const started = performance.now();
const run = (() => {
  try {
    return log.run(process.execPath, [
      "scripts/test-servers.ts",
      "cargo",
      "nextest",
      "run",
      "-p",
      crate,
      ...args,
    ]);
  } finally {
    log.close();
  }
})();
const seconds = ((performance.now() - started) / 1000).toFixed(1);
const exitCode = run.status ?? 1;
process.exitCode = exitCode;
console.log(
  `Result: ${exitCode === 0 ? "passed" : "failed"} | Crate: ${crate} | Time: ${seconds}s | Exit: ${exitCode}`,
);
console.log(`Log: ${log.path}`);
if (run.error) console.log(run.error.message);
if (run.signal) console.log(`Signal: ${run.signal}`);

const { summary, excerpt } = await crateTestSummary(logLines(log.path), exitCode !== 0);
if (summary) console.log(summary);
if (excerpt.length > 0) console.log(excerpt.join("\n"));
