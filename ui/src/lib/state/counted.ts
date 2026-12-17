// A count with its noun, as the window words it everywhere.

/** `count` in thousands with commas: "1", "1,204". */
export const grouped = (count: number) => count.toLocaleString("en-US");

/** `count` with the noun `one` or `many` after it, in thousands with commas: "1 file", "1,204 files". */
export const counted = (count: number, one: string, many: string) =>
  `${grouped(count)} ${count === 1 ? one : many}`;
