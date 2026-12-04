import { stripVTControlCharacters } from "node:util";

export type TestOutput = Iterable<string> | AsyncIterable<string>;

export const nextestCounts = /^\s*Summary\s+\[.*\].*tests? run:/;
export const nextestFailure = /^\s*(?:FAIL|ABORT|TIMEOUT)\s+\[/;

interface Reporter {
  counts: RegExp[];
  diagnostics: RegExp[];
  details?: RegExp;
}

export async function summarizeTestOutput(lines: TestOutput, failed: boolean, reporter: Reporter) {
  const counts = reporter.counts.map(() => "");
  const windows = reporter.diagnostics.map((pattern) => ({ pattern, excerpt: [] as string[] }));
  const details: string[] = [];
  const tail: string[] = [];
  for await (const raw of lines) {
    const line = stripVTControlCharacters(raw);
    const preview = line.length > 240 ? `${line.slice(0, 240)}…` : line;
    const count = reporter.counts.findIndex((pattern) => pattern.test(line));
    if (count !== -1) counts[count] = preview.trim();
    if (!failed) continue;

    if (reporter.details?.test(line) && details.length < 8) details.push(preview.trim());
    for (const { pattern, excerpt } of windows) {
      if (excerpt.length === 0 && pattern.test(line)) {
        excerpt.push(...tail.slice(-2), preview);
      } else if (excerpt.length > 0 && excerpt.length < 12) {
        excerpt.push(preview);
      }
    }
    tail.push(preview);
    if (tail.length > 12) tail.shift();
  }

  return {
    counts: counts.filter(Boolean),
    details,
    excerpt: windows.find(({ excerpt }) => excerpt.length > 0)?.excerpt ?? (details.length > 0 ? [] : tail),
  };
}

export async function crateTestSummary(lines: TestOutput, failed: boolean) {
  const { counts, excerpt } = await summarizeTestOutput(lines, failed, {
    counts: [nextestCounts],
    diagnostics: [/^\s*(?:error(?:\[[^\]]+\])?:|FAIL\s+\[)/],
  });
  return { summary: counts[0] ?? "", excerpt };
}
