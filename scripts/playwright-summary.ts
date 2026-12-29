import { resolve } from "node:path";
import { stripVTControlCharacters } from "node:util";
import type { TestOutput } from "./crate-test-summary.ts";
import { keepLogTail, previewLine } from "./log-preview.ts";

type Failure = { diagnostic?: string; trace?: string };

// The footer and numbered blocks use the same test title, with optional step details in the block.
const testTitle = /^(?:\[.+?\] › )?.+:\d+:\d+ › .+/;
const countLine = /^ {2}(\d+ (?:failed|interrupted|flaky|skipped|did not run|passed))(?: \([^)]+\))?$/;

export async function playwrightSummary(lines: TestOutput, failed: boolean) {
  const tail: string[] = [];
  const counts = new Map<string, string>();
  const blocks = new Map<string, Failure>();
  let block: Failure | undefined;
  let traceNext = false;
  let firstFailed = "";
  let readFailedTitle = false;

  for await (const raw of lines) {
    const line = stripVTControlCharacters(raw);
    if (failed) keepLogTail(tail, line);
    const count = countLine.exec(line)?.[1];
    if (count) {
      counts.set(count.replace(/^\d+ /, ""), count);
      readFailedTitle = count.endsWith(" failed");
      block = undefined;
      continue;
    }

    const trimmed = line.trim();
    if (readFailedTitle) {
      const title = trimmed.replace(/\s+─+$/, "");
      if (testTitle.test(title)) firstFailed = title;
      readFailedTitle = false;
    }

    const title = /^ {2}\d+\) (.+?)(?:\s+─+)?\s*$/.exec(line)?.[1];
    if (title && testTitle.test(title)) {
      block = {};
      blocks.set(title, block);
    } else if (block && /^ {4}\S/.test(line)) {
      if (traceNext && trimmed.endsWith(".zip")) block.trace ??= resolve("ui", trimmed);
      if (!/^(?:attachment #|Retry #|Error Context:)/.test(trimmed)) block.diagnostic ??= trimmed;
    }
    traceNext = /^ {4}attachment #\d+: trace \(application\/zip\)/.test(line);
  }

  const summary = [...counts.values()].join(", ");
  if (!failed) return { summary, excerpt: [] };
  if (!firstFailed) return { summary, excerpt: tail };

  const details =
    blocks.get(firstFailed) ?? [...blocks].find(([title]) => title.startsWith(`${firstFailed} › `))?.[1];
  const excerpt = [`First failure: ${firstFailed}`];
  if (details?.diagnostic) excerpt.push(details.diagnostic);
  if (details?.trace) excerpt.push(`Trace: ${details.trace}`);
  return { summary, excerpt: excerpt.map((line) => previewLine(line)) };
}
