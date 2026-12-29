// Capping log lines for a readable preview: one shared mechanism for every summary that prints a
// bounded excerpt, counted in Unicode code points so a cap never splits a character that takes two
// UTF-16 units.

/**
 * Caps `line` to at most `limit` code points, with an ellipsis when it ran past. Counts code points, not
 * UTF-16 units, so no character is split.
 */
export function previewLine(line: string, limit = 240): string {
  const points = [...line];
  return points.length > limit ? `${points.slice(0, limit - 1).join("")}…` : line;
}

export function keepLogTail(tail: string[], line: string): void {
  tail.push(previewLine(line));
  if (tail.length > 12) tail.shift();
}
