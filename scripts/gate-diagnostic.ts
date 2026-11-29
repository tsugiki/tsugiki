import { stripVTControlCharacters } from "node:util";

const DIAGNOSTIC = [
  /^\s*(?:error(?:\[[^\]]+\])?:|FAIL\b|FAILED\b|npm (?:error\b|ERR!)|\[warn\])/i,
  /^\s*\d+:\d+\s+error\s|\berror TS\d+:/,
  /^Diff in .+:\d+:$|(?:\.{3}Failed|:\d+ is \d+ columns| hold the same \d+ tokens)\s*$/,
];
const JUST_FAILURE = /^error: Recipe `[^\x60]+` failed/i;

export async function gateDiagnostic(lines: AsyncIterable<string> | Iterable<string>) {
  const tail: string[] = [];
  const excerpt: string[] = [];
  for await (const raw of lines) {
    const line = stripVTControlCharacters(raw);
    const preview = line.length > 240 ? `${line.slice(0, 240)}…` : line;
    if (excerpt.length > 0) {
      if (excerpt.length === 12 || JUST_FAILURE.test(line)) break;
      excerpt.push(preview);
    } else if (!JUST_FAILURE.test(line) && DIAGNOSTIC.some((pattern) => pattern.test(line))) {
      excerpt.push(...tail.slice(-2), preview);
    }
    tail.push(preview);
    if (tail.length > 12) tail.shift();
  }
  return excerpt.length > 0 ? excerpt : tail;
}
