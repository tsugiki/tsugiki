import { spawnSync } from "node:child_process";
import { closeSync, createReadStream, fstatSync, mkdirSync, mkdtempSync, openSync } from "node:fs";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";

export function commandLog(recipe: string): string {
  const scratch = resolve(import.meta.dirname, "../.temp/scratchpad");
  mkdirSync(scratch, { recursive: true });
  return join(mkdtempSync(join(scratch, `${recipe}-`)), "output.log");
}

/** Appends both streams and exposes just this command's output to its reporter. */
export function captureCommand(log: string, command: string, args: string[] = [], shell = false) {
  const fd = openSync(log, "a");
  const started = performance.now();
  try {
    const start = fstatSync(fd).size;
    const run = spawnSync(command, args, { stdio: ["inherit", fd, fd], shell });
    const exitCode = run.status ?? 1;
    const seconds = ((performance.now() - started) / 1000).toFixed(1);
    const end = fstatSync(fd).size;
    return {
      exitCode,
      seconds,
      error: run.error,
      signal: run.signal,
      lines: () =>
        end === start
          ? []
          : createInterface({ input: createReadStream(log, { start, end: end - 1 }), crlfDelay: Infinity }),
    };
  } finally {
    closeSync(fd);
  }
}
