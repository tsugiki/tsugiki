// The words for a review thread's line range, as its composer and draft card name it (#407).
import type { NewThreadStart } from "$lib/state/pr-files.svelte";

/** The sign of `side`'s line, as github.com writes a line on either side of the diff. */
export const sign = (side: NewThreadStart["side"]) => (side === "LEFT" ? "−" : "+");

/** The lines a range covers, as `−12 to +14` for a mixed range and `+12–14` on one side. */
export function rangeWords(start: NewThreadStart, end: NewThreadStart): string {
  return start.side === end.side
    ? `${sign(start.side)}${String(start.line)}–${String(end.line)}`
    : `${sign(start.side)}${String(start.line)} to ${sign(end.side)}${String(end.line)}`;
}

/** The range as a composer or draft card names it: `Lines −12 to +14`. */
export function rangeLabel(start: NewThreadStart, end: NewThreadStart): string {
  return `Lines ${rangeWords(start, end)}`;
}
