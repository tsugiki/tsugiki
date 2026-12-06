// Summarizes the default human reporters used by npm check.
import { stripVTControlCharacters } from "node:util";
import { keepLogTail, previewLine } from "./log-preview.ts";

const svelteTotals = /^svelte-check found \d+ errors? and \d+ warnings?(?: in \d+ files?)?$/;
const pathLocation = /^(?:[A-Za-z]:[\\/]|\/).+:\d+:\d+$/;
const rustTotals =
  /^(?:warning: `[^`]+`.* generated \d+ warnings?\b|error: could not compile `[^`]+`.* due to \d+ previous errors?\b)/;

function keepDistinct(lines: Set<string>, line: string): void {
  if (lines.size < 6) lines.add(previewLine(line));
}

export async function typecheckSummary(
  lines: Iterable<string> | AsyncIterable<string>,
  recipe: "typecheck" | "svelte-check" | "clippy",
  failed: boolean,
): Promise<string[]> {
  const errors = new Set<string>();
  const warnings = new Set<string>();
  const cargoTotals = new Set<string>();
  const tail: string[] = [];
  let runningClippy = recipe === "clippy";
  let svelteSummary: string | undefined;
  let svelteLocation: string | undefined;
  let rustMessage: string | undefined;
  let rustMessages = errors;
  let rustErrors = 0;
  let rustWarnings = 0;
  let rustFinished = false;
  let sawSvelteError = false;
  let sawRustErrorTotal = false;

  for await (const raw of lines) {
    const line = stripVTControlCharacters(raw);
    if (failed) keepLogTail(tail, line);
    if (recipe === "typecheck" && line === "> clippy") runningClippy = true;
    if (!runningClippy) {
      const diagnostic = /^(Error|Warn): (.+)$/.exec(line);
      if (svelteLocation && diagnostic) {
        const isError = diagnostic[1] === "Error";
        const severity = isError ? "error" : "warning";
        keepDistinct(isError ? errors : warnings, `${severity}: ${svelteLocation}: ${diagnostic[2]}`);
        sawSvelteError ||= isError;
      }
      if (svelteTotals.test(line)) {
        svelteSummary = line;
        // npm may hide its script headings at a quieter log level.
        runningClippy = recipe === "typecheck" && line.startsWith("svelte-check found 0 errors");
      }
      svelteLocation = pathLocation.test(line) ? line : undefined;
      continue;
    }

    const location = /^\s*--> (.+:\d+:\d+)$/.exec(line);
    if (rustMessage && location) {
      keepDistinct(rustMessages, `${rustMessage} at ${location[1]}`);
      rustMessage = undefined;
    }
    if (!line || /^\s/.test(line)) {
      rustFinished ||= /^\s+Finished\s/.test(line);
      continue;
    }
    if (rustMessage) keepDistinct(rustMessages, rustMessage);
    rustMessage = undefined;
    if (rustTotals.test(line)) {
      keepDistinct(cargoTotals, line);
      sawRustErrorTotal ||= line.startsWith("error:");
      continue;
    }
    const diagnostic = /^(warning|error)(?:\[[^\]]+\])?: .+$/.exec(line);
    if (diagnostic) {
      rustMessage = line;
      if (diagnostic[1] === "error") {
        rustMessages = errors;
        rustErrors++;
      } else {
        rustMessages = warnings;
        rustWarnings++;
      }
    }
  }
  if (rustMessage) keepDistinct(rustMessages, rustMessage);
  const rustReported = rustErrors + rustWarnings > 0 || cargoTotals.size > 0;
  const rustSummary =
    runningClippy && (rustReported || rustFinished)
      ? [`Clippy diagnostic counts | Errors: ${rustErrors} | Warnings: ${rustWarnings}`, ...cargoTotals]
      : [];
  const messages = [...errors, ...warnings].slice(0, 6);
  const summary = [...(svelteSummary ? [svelteSummary] : []), ...rustSummary, ...messages];
  const recognized = runningClippy ? rustErrors > 0 || sawRustErrorTotal : sawSvelteError;
  return failed && !recognized ? [...summary, ...tail] : summary;
}
