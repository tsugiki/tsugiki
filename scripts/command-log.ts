import { spawnSync } from "node:child_process";
import { closeSync, createReadStream, mkdirSync, mkdtempSync, openSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";

export function commandLog(recipe: string): string {
  const scratch = resolve(".temp/scratchpad");
  mkdirSync(scratch, { recursive: true });
  const log = join(mkdtempSync(join(scratch, `${recipe}-`)), "output.log");
  writeFileSync(log, "");
  return log;
}

export function logCommand(
  log: string,
  command: string,
  args: string[],
  stdin: "inherit" | "ignore" = "inherit",
) {
  const fd = openSync(log, "a");
  try {
    return spawnSync(command, args, { stdio: [stdin, fd, fd] });
  } finally {
    closeSync(fd);
  }
}

export async function* logLines(log: string, start = 0): AsyncGenerator<string> {
  const input = createReadStream(log, { start });
  try {
    yield* createInterface({ input, crlfDelay: Infinity });
  } finally {
    input.destroy();
  }
}
