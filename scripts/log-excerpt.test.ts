import { expect, test } from "vitest";

import { LogExcerpt } from "./log-excerpt.ts";

function excerptOf(lines: string[], isDiagnostic: (line: string) => boolean): string[] {
  const excerpt = new LogExcerpt(isDiagnostic);
  for (const line of lines) excerpt.add(line);
  return excerpt.lines;
}

const isError = (line: string) => line.startsWith("error:");

test("keeps the first diagnostic, two lines before it and the lines after it", () => {
  const lines = ["a", "b", "c", "error: broken", ...Array<string>(20).fill("noise")];
  expect(excerptOf(lines, isError)).toEqual(["b", "c", "error: broken", ...Array<string>(9).fill("noise")]);
});

test("falls back to the log's last 12 lines when it holds no diagnostic", () => {
  const lines = Array.from({ length: 20 }, (_, i) => `line ${String(i)}`);
  expect(excerptOf(lines, isError)).toEqual(lines.slice(-12));
});

test("strips colour and bounds a long line", () => {
  const long = `\u001b[31m${"x".repeat(250)}\u001b[0m`;
  expect(excerptOf([long], isError)).toEqual([`${"x".repeat(240)}…`]);
});

test("prefers a reporter's failure marker to an earlier generic error", () => {
  const isGeneric = (line: string) => line.startsWith("Error:");
  const isMarker = (line: string) => line.startsWith("FAIL");
  const excerpt = new LogExcerpt(isGeneric, isMarker);
  for (const line of [
    "stderr | a passing test",
    "Error: the passing test wrote this",
    "noise",
    "FAIL src/sample.test.ts > fails",
    ...Array<string>(20).fill("stack"),
    "Error: a later generic error",
  ]) {
    excerpt.add(line);
  }
  expect(excerpt.lines).toEqual([
    "Error: the passing test wrote this",
    "noise",
    "FAIL src/sample.test.ts > fails",
    ...Array<string>(9).fill("stack"),
  ]);
});
