// Captures both output streams of a local recipe in a unique log.
import { spawnSync, type SpawnSyncOptions } from "node:child_process";
import { closeSync, createReadStream, fstatSync, mkdirSync, mkdtempSync, openSync } from "node:fs";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";

/** Creates a unique log file path under `<root>/.temp/scratchpad/<recipe>-<id>/output.log`. */
export function scratchLogPath(recipe: string, root = "."): string {
  const scratch = resolve(root, ".temp/scratchpad");
  mkdirSync(scratch, { recursive: true });
  return join(mkdtempSync(join(scratch, `${recipe}-`)), "output.log");
}

export function loggedCommand(recipe: string, command: string, args: string[], options?: SpawnSyncOptions) {
  return appendLoggedCommand(scratchLogPath(recipe), command, args, options);
}

/** Adds a step to an existing log and records where that step's output begins. */
export function appendLoggedCommand(
  log: string,
  command: string,
  args: string[],
  options?: SpawnSyncOptions,
) {
  const fd = openSync(log, "a");
  const started = performance.now();
  try {
    const offset = fstatSync(fd).size;
    const run = spawnSync(command, args, { ...options, stdio: ["inherit", fd, fd] });
    const seconds = ((performance.now() - started) / 1000).toFixed(1);
    return { log, offset, seconds, exitCode: run.status ?? 1, error: run.error, signal: run.signal };
  } finally {
    closeSync(fd);
  }
}

export function logLines(log: string, start = 0) {
  return createInterface({ input: createReadStream(log, { start }), crlfDelay: Infinity });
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
