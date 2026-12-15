import { expect, it } from "vitest";
import { charStops, columnOfOffset, offsetAtColumn, samePickedLine, stepOffset, wordAt } from "./pick";

it("finds the identifier around an offset, at its start, inside it and at its end", () => {
  const text = "    return self.max_len + 1";
  expect(wordAt(text, 11)).toEqual({ start: 11, end: 15 });
  expect(wordAt(text, 13)).toEqual({ start: 11, end: 15 });
  expect(wordAt(text, 23)).toEqual({ start: 16, end: 23 });
});

it("finds no word in the spaces and punctuation between words", () => {
  const text = "a  +  b";
  expect(wordAt(text, 3)).toBeUndefined();
  expect(wordAt(text, 4)).toBeUndefined();
  expect(wordAt("", 0)).toBeUndefined();
  expect(wordAt("abc", -1)).toBeUndefined();
});

it("counts letters beyond ASCII, digits and underscores as a word's, in UTF-16 code units", () => {
  expect(wordAt("x = __init__2", 7)).toEqual({ start: 4, end: 13 });
  expect(wordAt("print(größe)", 8)).toEqual({ start: 6, end: 11 });
  expect(wordAt("𝑥𝑦 = 1", 1)).toEqual({ start: 0, end: 4 });
});

it("steps by valid character boundaries without splitting surrogate pairs or combining marks", () => {
  expect(charStops("")).toEqual([0]);
  expect(charStops("a😀b")).toEqual([0, 1, 3, 4]);
  expect(charStops("e\u0301x")).toEqual([0, 2, 3]);

  expect(stepOffset("a😀b", 0, -1)).toBe(0);
  expect(stepOffset("a😀b", 0, 1)).toBe(1);
  expect(stepOffset("a😀b", 1, 1)).toBe(3);
  expect(stepOffset("a😀b", 3, 1)).toBe(4);
  expect(stepOffset("a😀b", 4, 1)).toBe(4);
  expect(stepOffset("a😀b", 4, -1)).toBe(3);
  expect(stepOffset("a😀b", 3, -1)).toBe(1);
  expect(stepOffset("a😀b", 1, -1)).toBe(0);
  expect(stepOffset("", 0, 1)).toBe(0);
  expect(stepOffset("", 0, -1)).toBe(0);
});

it("maps between grapheme columns and UTF-16 offsets, clamping across short and empty lines", () => {
  expect(columnOfOffset("a😀b", 0)).toBe(0);
  expect(columnOfOffset("a😀b", 3)).toBe(2);
  expect(columnOfOffset("a😀b", 4)).toBe(3);
  expect(columnOfOffset("a😀b", 99)).toBe(3);

  expect(offsetAtColumn("a😀b", 0)).toBe(0);
  expect(offsetAtColumn("a😀b", 1)).toBe(1);
  expect(offsetAtColumn("a😀b", 2)).toBe(3);
  expect(offsetAtColumn("a😀b", 10)).toBe(4);
  expect(offsetAtColumn("", 5)).toBe(0);
});

it("compares picked lines by row or expanded file line", () => {
  expect(samePickedLine({ kind: "row", row: 3 }, { kind: "row", row: 3 })).toBe(true);
  expect(samePickedLine({ kind: "row", row: 3 }, { kind: "row", row: 4 })).toBe(false);
  expect(samePickedLine({ kind: "row", row: 3 }, { kind: "line", file: 0, line: 3 })).toBe(false);
  expect(samePickedLine({ kind: "line", file: 0, line: 5 }, { kind: "line", file: 0, line: 5 })).toBe(true);
  expect(samePickedLine({ kind: "line", file: 0, line: 5 }, { kind: "line", file: 1, line: 5 })).toBe(false);
});
