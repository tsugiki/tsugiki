import { expect, it } from "vitest";
import { hasText } from "./unsent-text";

it("counts Unsent text that is a draft with words or a check in flight, and nothing else", () => {
  expect([
    hasText(null),
    hasText(undefined),
    hasText({ revision: 1, state: { kind: "draft", body: "", not_sent: false } }),
    hasText({ revision: 1, state: { kind: "draft", body: "Some words", not_sent: false } }),
    hasText({ revision: 1, state: { kind: "checking", body: "" } }),
  ]).toEqual([false, false, false, true, true]);
});
