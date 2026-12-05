// Captures both output streams of a local recipe in a unique log.
import { spawnSync, type SpawnSyncOptions } from "node:child_process";
import { closeSync, createReadStream, mkdirSync, mkdtempSync, openSync } from "node:fs";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";

export function loggedCommand(recipe: string, command: string, args: string[], options?: SpawnSyncOptions) {
  const scratch = resolve(".temp/scratchpad");
  mkdirSync(scratch, { recursive: true });
  const log = join(mkdtempSync(join(scratch, `${recipe}-`)), "output.log");
  const fd = openSync(log, "w");
  const started = performance.now();
  const run = (() => {
    try {
      return spawnSync(command, args, { ...options, stdio: ["inherit", fd, fd] });
    } finally {
      closeSync(fd);
    }
  })();
  const seconds = ((performance.now() - started) / 1000).toFixed(1);
  return { log, seconds, exitCode: run.status ?? 1, error: run.error, signal: run.signal };
}

export function logLines(log: string) {
  return createInterface({ input: createReadStream(log), crlfDelay: Infinity });
}

export function printCommandResult(
  label: string,
  { log, seconds, exitCode, error, signal }: ReturnType<typeof loggedCommand>,
) {
  process.exitCode = exitCode;
  console.log(
    `Result: ${exitCode === 0 ? "passed" : "failed"} | ${label} | Time: ${seconds}s | Exit: ${exitCode}`,
  );
  console.log(`Log: ${log}`);
  if (error) console.log(error.message);
  if (signal) console.log(`Signal: ${signal}`);
}
