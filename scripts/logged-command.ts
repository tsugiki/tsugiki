// Captures both output streams of a local recipe in a unique log.
import { spawnSync, type SpawnSyncOptions } from "node:child_process";
import {
  appendFileSync,
  closeSync,
  createReadStream,
  fstatSync,
  mkdirSync,
  mkdtempSync,
  openSync,
  readSync,
} from "node:fs";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";

export function createLogPath(recipe: string): string {
  const scratch = resolve(".temp/scratchpad");
  mkdirSync(scratch, { recursive: true });
  return join(mkdtempSync(join(scratch, `${recipe}-`)), "output.log");
}

type LogOptions = Omit<SpawnSyncOptions, "stdio"> & { stdin?: "inherit" | "ignore" };

export function loggedCommand(recipe: string, command: string, args: string[], options?: LogOptions) {
  return appendLoggedCommand(createLogPath(recipe), command, args, options);
}

/** Adds a step to an existing log and records where that step's output begins. */
export function appendLoggedCommand(log: string, command: string, args: string[], options?: LogOptions) {
  const { stdin = "inherit", ...spawnOptions } = options ?? {};
  const fd = openSync(log, "a");
  const started = performance.now();
  try {
    const offset = fstatSync(fd).size;
    const run = spawnSync(command, args, { ...spawnOptions, stdio: [stdin, fd, fd] });
    const seconds = ((performance.now() - started) / 1000).toFixed(1);
    return { log, offset, seconds, exitCode: run.status ?? 1, error: run.error, signal: run.signal };
  } finally {
    closeSync(fd);
  }
}

/** Appends a header on a fresh line even when the previous command left no newline. */
export function appendLogLine(log: string, line: string): void {
  const fd = openSync(log, "a+");
  try {
    const size = fstatSync(fd).size;
    const tail = Buffer.alloc(1);
    const needsNewline = size > 0 && readSync(fd, tail, 0, 1, size - 1) === 1 && tail[0] !== 10;
    appendFileSync(fd, `${needsNewline ? "\n" : ""}${line}\n`);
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
