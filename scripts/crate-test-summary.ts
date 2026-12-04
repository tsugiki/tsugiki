import { excerptLines, LogTail, plainLines, previewLine } from "./log-excerpt.ts";

export async function crateTestSummary(lines: Iterable<string> | AsyncIterable<string>, failed: boolean) {
  const excerpt: string[] = [];
  const tail = new LogTail();
  let summary = "";
  for await (const line of plainLines(lines)) {
    const preview = previewLine(line);
    if (/^\s*Summary\s+\[.*\].*tests? run:/.test(line)) summary = preview.trim();
    if (!failed) continue;

    if (excerpt.length === 0 && /^\s*(?:error(?:\[[^\]]+\])?:|FAIL\s+\[)/.test(line)) {
      excerpt.push(...tail.lines.slice(-2), preview);
    } else if (excerpt.length > 0 && excerpt.length < excerptLines) {
      excerpt.push(preview);
    }
    tail.add(line);
  }

  return { summary, excerpt: excerpt.length > 0 ? excerpt : tail.lines };
}
