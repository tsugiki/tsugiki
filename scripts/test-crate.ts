import { spawnSync } from "node:child_process";
import { createReadStream } from "node:fs";
import { createInterface } from "node:readline";
import { captureLog } from "./command-log.ts";
import { crateTestSummary } from "./crate-test-summary.ts";

const [crate, ...args] = process.argv.slice(2);
if (crate === undefined) throw new Error("Usage: just test-crate <crate> [args]");
const {
  log,
  seconds,
  result: run,
} = captureLog("test-crate", (fd) =>
  spawnSync(process.execPath, ["scripts/test-servers.ts", "cargo", "nextest", "run", "-p", crate, ...args], {
    stdio: ["inherit", fd, fd],
  }),
);
const exitCode = run.status ?? 1;
process.exitCode = exitCode;
console.log(
  `Result: ${exitCode === 0 ? "passed" : "failed"} | Crate: ${crate} | Time: ${seconds}s | Exit: ${exitCode}`,
);
console.log(`Log: ${log}`);
if (run.error) console.log(run.error.message);
if (run.signal) console.log(`Signal: ${run.signal}`);

const lines = createInterface({ input: createReadStream(log), crlfDelay: Infinity });
const { summary, excerpt } = await crateTestSummary(lines, exitCode !== 0);
if (summary) console.log(summary);
if (excerpt.length > 0) console.log(excerpt.join("\n"));
