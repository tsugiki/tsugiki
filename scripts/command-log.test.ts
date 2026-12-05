import { readFileSync } from "node:fs";
import { expect, test } from "vitest";
import { captureCommand, commandLog } from "./command-log.ts";

test("preserves both streams, step boundaries and exit codes in a unique log", async () => {
  const log = commandLog("capture-test");
  expect(commandLog("capture-test")).not.toBe(log);
  const build = captureCommand(log, process.execPath, ["-e", "console.log('out'); console.error('err')"]);
  const packaging = captureCommand(log, process.execPath, [
    "-e",
    "console.error('zip'); process.exitCode = 23",
  ]);
  expect(build.exitCode).toBe(0);
  expect(packaging.exitCode).toBe(23);
  const lines: string[] = [];
  for await (const line of build.lines()) lines.push(line);
  expect(lines).toEqual(["out", "err"]);
  for await (const line of packaging.lines()) lines.push(line);
  expect(lines).toEqual(["out", "err", "zip"]);
  expect(readFileSync(log, "utf8")).toBe("out\nerr\nzip\n");
});

test("reports a launch error with an empty log", () => {
  const log = commandLog("capture-test");
  const run = captureCommand(log, log + ".missing");
  expect(run.error?.message).toContain("ENOENT");
  expect(run.exitCode).toBe(1);
  expect(run.lines()).toEqual([]);
});
