import { expect, it } from "vitest";
import { pieces } from "./spans";

it("cuts a row's text at its spans, and leaves the text between them plain", () => {
  expect(
    pieces("x5 = 'five'", [
      { start: 3, end: 4, highlight: "keyword" },
      { start: 5, end: 11, highlight: "string" },
    ]),
  ).toEqual([
    { text: "x5 ", highlight: null, found: null },
    { text: "=", highlight: "keyword", found: null },
    { text: " ", highlight: null, found: null },
    { text: "'five'", highlight: "string", found: null },
  ]);
});

it("keeps a row with no spans whole, and an empty row empty", () => {
  expect(pieces("line 17", [])).toEqual([{ text: "line 17", highlight: null, found: null }]);
  expect(pieces("", [])).toEqual([]);
});

it("counts in UTF-16 code units, as the core does", () => {
  expect(pieces('"😀" # ü', [{ start: 0, end: 4, highlight: "string" }])).toEqual([
    { text: '"😀"', highlight: "string", found: null },
    { text: " # ü", highlight: null, found: null },
  ]);
});

it("cuts a row's text at the search's matches too, marking the one the tab is on", () => {
  expect(
    pieces(
      "x = 'xyz'",
      [{ start: 4, end: 9, highlight: "string" }],
      [
        { start: 0, end: 1, current: false },
        { start: 2, end: 6, current: true },
      ],
    ),
  ).toEqual([
    { text: "x", highlight: null, found: "match" },
    { text: " ", highlight: null, found: null },
    { text: "= ", highlight: null, found: "current" },
    { text: "'x", highlight: "string", found: "current" },
    { text: "yz'", highlight: "string", found: null },
  ]);
});

it("cuts a row's text at the word the user picked and at the caret, which may sit at the end", () => {
  expect(
    pieces("call(xyz)", [{ start: 0, end: 4, highlight: "function" }], [], { start: 5, end: 8, caret: 6 }),
  ).toEqual([
    { text: "call", highlight: "function", found: null },
    { text: "(", highlight: null, found: null },
    { text: "x", highlight: null, found: null, picked: true },
    { text: "yz", highlight: null, found: null, picked: true, caret: true },
    { text: ")", highlight: null, found: null },
  ]);
  expect(pieces("a xyz", [], [], { start: 2, end: 5, caret: 5 })).toEqual([
    { text: "a ", highlight: null, found: null },
    { text: "xyz", highlight: null, found: null, picked: true },
    { text: "", highlight: null, found: null, caret: true },
  ]);
});

it("draws no caret in a selected word", () => {
  expect(pieces("xyz", [], [{ start: 0, end: 3, current: true }], { start: 0, end: 3, caret: null })).toEqual(
    [{ text: "xyz", highlight: null, found: "current", picked: true }],
  );
});

it("marks other symbol occurrences without overriding the picked word, and clamps invalid ranges", () => {
  expect(
    pieces("i = i + 1", [{ start: 8, end: 9, highlight: "constant" }], [], { start: 0, end: 1, caret: 0 }, [
      { start: 0, end: 1 },
      { start: 4, end: 5 },
      // Empty and past-the-end ranges are ignored or clamped cleanly.
      { start: 2, end: 2 },
      { start: 20, end: 25 },
    ]),
  ).toEqual([
    { text: "i", highlight: null, found: null, picked: true, caret: true },
    { text: " = ", highlight: null, found: null },
    { text: "i", highlight: null, found: null, occurrence: true },
    { text: " + ", highlight: null, found: null },
    { text: "1", highlight: "constant", found: null },
  ]);

  expect(
    pieces("bar + bar", [], [{ start: 6, end: 9, current: false }], undefined, [{ start: 6, end: 9 }]),
  ).toEqual([
    { text: "bar + ", highlight: null, found: null },
    { text: "bar", highlight: null, found: "match", occurrence: true },
  ]);
});

it("draws a standalone caret without a picked word, including on an empty line", () => {
  expect(pieces("a + b", [], [], undefined, [], 2)).toEqual([
    { text: "a ", highlight: null, found: null },
    { text: "+ b", highlight: null, found: null, caret: true },
  ]);
  expect(pieces("", [], [], undefined, [], 0)).toEqual([
    { text: "", highlight: null, found: null, caret: true },
  ]);
});
