import { stripVTControlCharacters } from "node:util";

export async function crateTestSummary(
  lines: Iterable<string> | AsyncIterable<string>,
  failed: boolean,
  diagnostic = /^\s*(?:error(?:\[[^\]]+\])?:|FAIL\s+\[)/,
) {
  const excerpt: string[] = [];
  const tail: string[] = [];
  let summary = "";
  for await (const raw of lines) {
    const line = stripVTControlCharacters(raw);
    const preview = line.length > 240 ? `${line.slice(0, 240)}…` : line;
    if (/^\s*Summary\s+\[.*\].*tests? run:/.test(line)) summary = preview.trim();
    if (!failed) continue;

    if (excerpt.length === 0 && diagnostic.test(line)) {
      excerpt.push(...tail.slice(-2), preview);
    } else if (excerpt.length > 0 && excerpt.length < 12) {
      excerpt.push(preview);
    }
    tail.push(preview);
    if (tail.length > 12) tail.shift();
  }

  return { summary, excerpt: excerpt.length > 0 ? excerpt : tail };
}
