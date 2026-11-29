import { spawnSync } from "node:child_process";
import { closeSync, createReadStream, mkdirSync, mkdtempSync, openSync } from "node:fs";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";

export function commandLog(recipe: string) {
  const scratch = resolve(".temp/scratchpad");
  mkdirSync(scratch, { recursive: true });
  const path = join(mkdtempSync(join(scratch, recipe + "-")), "output.log");
  const fd = openSync(path, "w");
  return {
    path,
    run(command: string, args: string[]) {
      return spawnSync(command, args, { stdio: ["inherit", fd, fd] });
    },
    close() {
      closeSync(fd);
    },
  };
}

export function logLines(path: string, start = 0) {
  return createInterface({ input: createReadStream(path, { start }), crlfDelay: Infinity });
}
