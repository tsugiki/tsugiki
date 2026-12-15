// The word the user picks in the diff with a click or a double-click (#437), which Go to definition and the
// Definition peek look up.

/** A line of code in the diff that takes a pick: row `row` of the diff, or line `line` at the head of the
 * file `file` among the diff's files, shown by expanding a gap. */
export type PickedLine = { kind: "row"; row: number } | { kind: "line"; file: number; line: number };

/** The half of a side-by-side row a line shows on, as a line of context shows on both. Unified, null. */
export type Column = "left" | "right" | null;

/** The commit a line is at: the PR's base for a removed line, its head for the rest. */
export type Side = "base" | "head";

/** The pick's place in a line's text: its word from `start` to `end` in UTF-16 code units, and the caret, or
 * null once a double-click selected the word. */
export type Picked = { start: number; end: number; caret: number | null };

/** The caret's place in the diff: its line of code, its half side-by-side (or null unified), its UTF-16
 * offset in the line's text, and the preferred column in characters kept across short lines (#1240). */
export type Caret = {
  at: PickedLine;
  column: Column;
  offset: number;
  preferred: number;
};

/** Another occurrence of the picked symbol in a line, from `start` to `end` in UTF-16 code units (#839). */
export type Occurrence = { start: number; end: number };

/** The word the user picked, and its place in its line's text. `file`, `side` and `line` say where a lookup
 * finds it: the file's place among the diff's files, the commit, and the line's number at that commit. */
export type Pick = Picked & {
  at: PickedLine;
  column: Column;
  file: number;
  side: Side;
  line: number;
  word: string;
};

const WORD = /[\p{L}\p{M}\p{N}_]+/gu;
const GRAPHEME = new Intl.Segmenter(undefined, { granularity: "grapheme" });

/** Whether two picked lines name the same row or expanded line of the diff. */
export function samePickedLine(one: PickedLine, other: PickedLine): boolean {
  return one.kind === "row"
    ? other.kind === "row" && one.row === other.row
    : other.kind === "line" && one.file === other.file && one.line === other.line;
}

/** Valid UTF-16 character boundary offsets in `text`, from `0` through `text.length` inclusive. */
export function charStops(text: string): number[] {
  const stops: number[] = [];
  for (const { index } of GRAPHEME.segment(text)) stops.push(index);
  stops.push(text.length);
  return stops;
}

/** Moves `offset` one character left (`-1`) or right (`1`) within `text`, stopping at its ends. */
export function stepOffset(text: string, offset: number, step: 1 | -1): number {
  const stops = charStops(text);
  return step === 1
    ? (stops.find((stop) => stop > offset) ?? text.length)
    : (stops.findLast((stop) => stop < offset) ?? 0);
}

/** The character column of UTF-16 `offset` in `text`, counted in grapheme clusters. */
export function columnOfOffset(text: string, offset: number): number {
  const stops = charStops(text);
  let column = 0;
  for (let i = 1; i < stops.length && (stops[i] as number) <= offset; i++) column = i;
  return column;
}

/** The UTF-16 offset in `text` at character `column`, clamped to the end of `text`. */
export function offsetAtColumn(text: string, column: number): number {
  const stops = charStops(text);
  return stops[Math.min(column, stops.length - 1)] as number;
}

/** The identifier around offset `offset` of `text`, in UTF-16 code units: letters, digits and underscores.
 * An offset at either end of a word is on it. */
export function wordAt(text: string, offset: number): { start: number; end: number } | undefined {
  for (const match of text.matchAll(WORD)) {
    const end = match.index + match[0].length;
    if (match.index > offset) return undefined;
    if (offset <= end) return { start: match.index, end };
  }
  return undefined;
}
