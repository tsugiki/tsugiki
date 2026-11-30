import { stripVTControlCharacters } from "node:util";

// Match tool diagnostics before Just's generic "recipe failed" footer. In its absence, show the log tail.
const DIAGNOSTIC = /^(?:error(?:\[[^\]]+\])?:|npm err(?:or)?|\[error\]|\[warn\]|fail\s|fatal:|diff in )/i;

function isDiagnostic(line: string): boolean {
  const text = line.trimStart();
  return !text.startsWith("error: recipe `") && (DIAGNOSTIC.test(text) || /\berror\s+\S/i.test(text));
}

export async function gateExcerpt(lines: AsyncIterable<string> | Iterable<string>, findDiagnostic: boolean) {
  const limit = findDiagnostic ? 12 : 18;
  const tail: string[] = [];
  const excerpt: string[] = [];
  for await (const raw of lines) {
    const line = stripVTControlCharacters(raw);
    const preview = line.length > 240 ? `${line.slice(0, 240)}…` : line;
    if (findDiagnostic && excerpt.length === 0 && isDiagnostic(line)) {
      excerpt.push(...tail.slice(-2), preview);
    } else if (excerpt.length > 0) {
      excerpt.push(preview);
      if (excerpt.length === limit) break;
    }
    tail.push(preview);
    if (tail.length > limit) tail.shift();
  }
  return excerpt.length === 0 ? tail : excerpt;
}
