import { stripVTControlCharacters } from "node:util";
import { keepLogTail, previewLine } from "./log-preview.ts";

export async function crateTestSummary(lines: Iterable<string> | AsyncIterable<string>, failed: boolean) {
  const excerpt: string[] = [];
  const tail: string[] = [];
  let summary = "";
  for await (const raw of lines) {
    const line = stripVTControlCharacters(raw);
    const preview = previewLine(line);
    if (/^\s*Summary\s+\[.*\].*tests? run:/.test(line)) summary = preview.trim();
    if (!failed) continue;

    if (excerpt.length === 0 && /^\s*(?:error(?:\[[^\]]+\])?:|FAIL\s+\[)/.test(line)) {
      excerpt.push(...tail.slice(-2), preview);
    } else if (excerpt.length > 0 && excerpt.length < 12) {
      excerpt.push(preview);
    }
    keepLogTail(tail, line);
  }

  return { summary, excerpt: excerpt.length > 0 ? excerpt : tail };
}
