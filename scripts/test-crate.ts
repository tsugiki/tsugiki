import { spawnSync } from "node:child_process";
import { closeSync, createReadStream, mkdirSync, mkdtempSync, openSync } from "node:fs";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { stripVTControlCharacters } from "node:util";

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

const excerpt: string[] = [];
const tail: string[] = [];
let summary = "";
for await (const raw of createInterface({ input: createReadStream(log), crlfDelay: Infinity })) {
  const line = stripVTControlCharacters(raw);
  const preview = line.length > 240 ? `${line.slice(0, 240)}…` : line;
  if (/^\s*Summary\s+\[.*\].*tests? run:/.test(line)) summary = preview.trim();
  if (exitCode === 0) continue;

  if (excerpt.length === 0 && /^\s*(?:error(?:\[[^\]]+\])?:|FAIL\s+\[)/.test(line)) {
    excerpt.push(...tail.slice(-2), preview);
  } else if (excerpt.length > 0 && excerpt.length < 12) {
    excerpt.push(preview);
  }
  tail.push(preview);
  if (tail.length > 12) tail.shift();
}
if (summary) console.log(summary);
if (exitCode !== 0) console.log((excerpt.length > 0 ? excerpt : tail).join("\n"));
