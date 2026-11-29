import { isErrorLine, LogExcerpt, preview } from "./log-excerpt.ts";

/** The line that starts Nextest's report of a failure, or a compiler's or test's own error. */
function isDiagnostic(line: string): boolean {
  return isErrorLine(line) || /^\s*FAIL\s+\[/.test(line);
}

/**
 * Nextest's summary line and, when the run failed, the lines worth printing: the first diagnostic with two
 * lines before it, or the log's end when Nextest printed none.
 */
export async function crateTestSummary(lines: Iterable<string> | AsyncIterable<string>, failed: boolean) {
  const excerpt = failed ? new LogExcerpt(isDiagnostic) : undefined;
  let summary = "";
  for await (const raw of lines) {
    const line = preview(raw);
    if (/^\s*Summary\s+\[.*\].*tests? run:/.test(line)) summary = line.trim();
    excerpt?.add(raw);
  }

  return { summary, excerpt: excerpt?.lines ?? [] };
}
