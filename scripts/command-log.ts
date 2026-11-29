import { closeSync, mkdirSync, mkdtempSync, openSync } from "node:fs";
import { join, resolve } from "node:path";

export function captureLog<T>(name: string, run: (fd: number) => T) {
  const scratch = resolve(".temp/scratchpad");
  mkdirSync(scratch, { recursive: true });
  const log = join(mkdtempSync(join(scratch, `${name}-`)), "output.log");
  const fd = openSync(log, "w");
  const started = performance.now();
  try {
    const result = run(fd);
    return { log, result, seconds: ((performance.now() - started) / 1000).toFixed(1) };
  } finally {
    closeSync(fd);
  }
}
