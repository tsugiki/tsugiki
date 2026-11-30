import { createReadStream } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { crateTestSummary } from "./crate-test-summary.ts";
import { runLogged, SCRATCH, scratchFolder, slashed } from "./run.ts";

const [crate, ...args] = process.argv.slice(2);
if (crate === undefined) throw new Error("Usage: just test-crate <crate> [args]");
const log = slashed(join(scratchFolder(SCRATCH, "test-crate-"), "output.log"));
const run = runLogged(
  process.execPath,
  ["scripts/test-servers.ts", "cargo", "nextest", "run", "-p", crate, ...args],
  log,
);
const exitCode = run.exitCode;
process.exitCode = exitCode;
console.log(
  `Result: ${exitCode === 0 ? "passed" : "failed"} | Crate: ${crate} | Time: ${run.seconds.toFixed(1)}s | Exit: ${exitCode}`,
);
console.log(`Log: ${log}`);
if (run.signal !== null) console.log(`Signal: ${run.signal}`);

const lines = createInterface({ input: createReadStream(log), crlfDelay: Infinity });
const { summary, excerpt } = await crateTestSummary(lines, exitCode !== 0);
if (summary) console.log(summary);
if (excerpt.length > 0) console.log(excerpt.join("\n"));
