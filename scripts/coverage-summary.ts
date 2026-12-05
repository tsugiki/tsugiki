import { nextestCounts, nextestFailure, summarizeTestOutput, type TestOutput } from "./crate-test-summary.ts";

const reporters = {
  vitest: {
    counts: [/^\s*Test Files\s+/, /^\s*Tests\s+/],
    diagnostics: [/^\s*FAIL\s+/, /^\s*(?:Error:|.*Failed Suites \d+)/],
    details: /^\s*ERROR: Coverage for .* threshold \(/,
  },
  "rust-coverage": {
    counts: [nextestCounts],
    diagnostics: [nextestFailure, /^\s*error(?:\[[^\]]+\])?:/],
    details: /^(?:Coverage for (?:lines|functions) \(|.* is out of date.*: run `npm run bindings`)/,
  },
};

export async function coverageSummary(recipe: keyof typeof reporters, lines: TestOutput, failed: boolean) {
  const { counts, details, excerpt } = await summarizeTestOutput(lines, failed, reporters[recipe]);
  const headlines = new Set([...counts, ...details]);
  return { counts, details, excerpt: excerpt.filter((line) => !headlines.has(line.trim())) };
}
