import { expect, it } from "vitest";
import { COMMENT_COUNTER_START_BYTES, COMMENT_MAX_BYTES, commentSize } from "./comment-size";

it("hides the counter through 252,143 bytes and shows it from 252,144 through 262,144 bytes", () => {
  expect(COMMENT_COUNTER_START_BYTES).toBe(252_144);
  expect(COMMENT_MAX_BYTES).toBe(262_144);

  expect(commentSize("")).toEqual({ kind: "under", bytes: 0 });
  expect(commentSize("a".repeat(252_143))).toEqual({ kind: "under", bytes: 252_143 });
  expect(commentSize("a".repeat(252_144))).toEqual({
    kind: "near",
    bytes: 252_144,
    counter: "252,144 of 262,144 bytes",
  });
  expect(commentSize("a".repeat(254_310))).toEqual({
    kind: "near",
    bytes: 254_310,
    counter: "254,310 of 262,144 bytes",
  });
  expect(commentSize("a".repeat(262_144))).toEqual({
    kind: "near",
    bytes: 262_144,
    counter: "262,144 of 262,144 bytes",
  });
});

it("marks bodies over 262,144 UTF-8 bytes as over-limit with singular and plural counts", () => {
  expect(commentSize("a".repeat(262_145))).toEqual({
    kind: "over",
    bytes: 262_145,
    counter: "262,145 of 262,144 bytes",
    message: "262,145 of 262,144 bytes · 1 byte over GitHub's limit",
  });
  expect(commentSize("a".repeat(262_148))).toEqual({
    kind: "over",
    bytes: 262_148,
    counter: "262,148 of 262,144 bytes",
    message: "262,148 of 262,144 bytes · 4 bytes over GitHub's limit",
  });
});

it("counts UTF-8 bytes for 2-byte and 4-byte characters and preserves surrounding whitespace", () => {
  // 2-byte UTF-8: 126,072 * 2 = 252,144 bytes; 131,072 * 2 = 262,144 bytes (half as many JS code units).
  expect(commentSize("é".repeat(126_071) + "a")).toEqual({ kind: "under", bytes: 252_143 });
  expect(commentSize("é".repeat(126_072))).toEqual({
    kind: "near",
    bytes: 252_144,
    counter: "252,144 of 262,144 bytes",
  });
  expect(commentSize("é".repeat(131_072))).toEqual({
    kind: "near",
    bytes: 262_144,
    counter: "262,144 of 262,144 bytes",
  });
  expect(commentSize("é".repeat(131_072) + "a")).toEqual({
    kind: "over",
    bytes: 262_145,
    counter: "262,145 of 262,144 bytes",
    message: "262,145 of 262,144 bytes · 1 byte over GitHub's limit",
  });

  // 4-byte UTF-8: 65,536 * 4 = 262,144 bytes (131,072 JS UTF-16 code units).
  const fourByteAtLimit = "😀".repeat(65_536);
  expect(fourByteAtLimit.length).toBe(131_072);
  expect(commentSize(fourByteAtLimit)).toEqual({
    kind: "near",
    bytes: 262_144,
    counter: "262,144 of 262,144 bytes",
  });
  expect(commentSize(`${fourByteAtLimit} `)).toEqual({
    kind: "over",
    bytes: 262_145,
    counter: "262,145 of 262,144 bytes",
    message: "262,145 of 262,144 bytes · 1 byte over GitHub's limit",
  });
});
