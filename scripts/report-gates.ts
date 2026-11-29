// `just check` and `just preflight` pass their gate lists in order. Capture the whole run before starting
// the first gate, then read only the failed gate's part of the log for its diagnostic.
import { spawnSync } from "node:child_process";
import { createReadStream, fstatSync, writeSync } from "node:fs";
import { createInterface } from "node:readline";
import { captureLog } from "./command-log.ts";
import { gateDiagnostic } from "./gate-diagnostic.ts";
import { gateSelection } from "./gates.ts";

const [recipe, ...gates] = process.argv.slice(2);
if (recipe !== "preflight" && recipe !== "check") throw new Error("Expected preflight or check.");

const selected = gateSelection();
const {
  log,
  seconds,
  result: failure,
} = captureLog(recipe, (fd) => {
  for (const gate of gates) {
    if (!selected(gate)) {
      console.log(`Skipped: ${gate} (branch scope)`);
      writeSync(fd, `\nSkipped: ${gate} (branch scope)\n`);
      continue;
    }
    writeSync(fd, `\n=== just ${gate} ===\n`);
    const start = fstatSync(fd).size;
    const run = spawnSync("just", [gate], { stdio: ["inherit", fd, fd] });
    if (run.status !== 0) return { gate, start, run };
    console.log(`Passed: ${gate}`);
  }
});
const exitCode = failure ? (failure.run.status ?? 1) : 0;
process.exitCode = exitCode;
console.log(
  `Result: ${failure ? "failed" : "passed"} | Recipe: just ${recipe} | Time: ${seconds}s | Exit: ${exitCode}`,
);
console.log(`Log: ${log}`);
if (failure) {
  console.log(`Failed: ${failure.gate}`);
  if (failure.run.error) console.log(failure.run.error.message);
  if (failure.run.signal) console.log(`Signal: ${failure.run.signal}`);
  const input = createReadStream(log, { start: failure.start });
  const lines = createInterface({ input, crlfDelay: Infinity });
  try {
    const excerpt = await gateDiagnostic(lines);
    if (excerpt.length > 0) console.log(excerpt.join("\n"));
  } finally {
    input.destroy();
  }
}
