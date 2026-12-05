import { summarizeTestOutput } from "./crate-test-summary.ts";

const diagnostic =
  /^\s*(?!error: recipe `)(?:error(?:\[[^\]]+\])?:|(?:FAIL|FAILED)\s|\[warn\]|×\s|.+\b\d+:\d+\s+error\b)/i;

export async function gateFailureExcerpt(lines: Iterable<string> | AsyncIterable<string>) {
  const { excerpt } = await summarizeTestOutput(lines, true, { counts: [], diagnostics: [diagnostic] });
  return excerpt;
}
