// Capping log lines for a readable preview: one shared mechanism for every summary that prints a
// bounded excerpt, counted in grapheme clusters so a cap never splits a flag, a ZWJ emoji, a
// skin-tone sequence, or a base character with its combining marks.

const GRAPHEME = new Intl.Segmenter(undefined, { granularity: "grapheme" });

/**
 * Caps `line` to at most `limit` grapheme clusters, ellipsis included when it ran past. A line whose
 * UTF-16 length already fits the limit has at most that many clusters, so it returns unchanged without
 * segmenting; only a longer line is walked cluster by cluster.
 */
export function previewLine(line: string, limit = 240): string {
  if (line.length <= limit) return line;
  const clusters: string[] = [];
  for (const { segment } of GRAPHEME.segment(line)) {
    clusters.push(segment);
    if (clusters.length > limit) break;
  }
  return clusters.length > limit ? `${clusters.slice(0, limit - 1).join("")}…` : line;
}

export function keepLogTail(tail: string[], line: string): void {
  tail.push(previewLine(line));
  if (tail.length > 12) tail.shift();
}
