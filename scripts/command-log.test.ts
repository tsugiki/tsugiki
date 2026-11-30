// @vitest-environment node
import { readFileSync, rmdirSync, rmSync } from "node:fs";
import { dirname } from "node:path";
import { expect, test } from "vitest";
import { commandLog, logCommand, logLines } from "./command-log.ts";

test("keeps both streams in order across commands and reads the failing command from its offset", async () => {
  const log = commandLog("test-command-log");
  const other = commandLog("test-command-log");
  try {
    expect(other).not.toBe(log);
    const first = 'console.log("first stdout"); console.error("first stderr");';
    expect(logCommand(log, process.execPath, ["-e", first]).status).toBe(0);

    const prefix = readFileSync(log);
    const second = 'console.log("second stdout"); console.error("second stderr"); process.exitCode = 7;';
    expect(logCommand(log, process.execPath, ["-e", second], "ignore").status).toBe(7);
    expect(await Array.fromAsync(logLines(log, prefix.length))).toEqual(["second stdout", "second stderr"]);
    expect(await Array.fromAsync(logLines(log))).toEqual([
      "first stdout",
      "first stderr",
      "second stdout",
      "second stderr",
    ]);
    expect(readFileSync(other, "utf8")).toBe("");
  } finally {
    rmSync(log);
    rmSync(other);
    rmdirSync(dirname(log));
    rmdirSync(dirname(other));
  }
});
