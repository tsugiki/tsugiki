import { readFileSync, rmdirSync, statSync, unlinkSync } from "node:fs";
import { dirname } from "node:path";
import { expect, test } from "vitest";
import { commandLog, logLines } from "./command-log.ts";

test("keeps both streams from successive commands in a unique log", async () => {
  const first = commandLog("capture");
  const second = commandLog("capture");
  try {
    expect(first.path).not.toBe(second.path);
    expect(first.run(process.execPath, ["-e", "console.log('stdout')"]).status).toBe(0);
    const offset = statSync(first.path).size;
    const failure = first.run(process.execPath, ["-e", "console.error('stderr'); process.exit(7)"]);
    expect(failure.status).toBe(7);
    expect(readFileSync(second.path, "utf8")).toBe("");
    expect(await Array.fromAsync(logLines(first.path))).toEqual(["stdout", "stderr"]);
    expect(await Array.fromAsync(logLines(first.path, offset))).toEqual(["stderr"]);
  } finally {
    for (const log of [first, second]) {
      log.close();
      unlinkSync(log.path);
      rmdirSync(dirname(log.path));
    }
  }
});
