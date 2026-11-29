import { spawnSync } from "node:child_process";
import { closeSync, createReadStream, mkdirSync, mkdtempSync, openSync } from "node:fs";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { crateTestSummary } from "./crate-test-summary.ts";

const [crate, ...args] = process.argv.slice(2);
if (crate === undefined) throw new Error("Usage: just test-crate <crate> [args]");
const scratch = resolve(".temp/scratchpad");
mkdirSync(scratch, { recursive: true });
const log = join(mkdtempSync(join(scratch, "test-crate-")), "output.log");
const fd = openSync(log, "w");
const started = performance.now();
const run = (() => {
  try {
    return spawnSync(
      process.execPath,
      ["scripts/test-servers.ts", "cargo", "nextest", "run", "-p", crate, ...args],
      { stdio: ["inherit", fd, fd] },
    );
  } finally {
    closeSync(fd);
  }
})();
const seconds = ((performance.now() - started) / 1000).toFixed(1);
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
