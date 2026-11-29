import { expect, test } from "vitest";
import { gateFailureExcerpt } from "./gate-report.ts";

test("keeps the first Prettier diagnostic when just prints later errors", async () => {
  const warning = "[warn] scripts/gates.ts";
  const lines = ["Checking formatting...", warning, ...Array<string>(20).fill("noise")];
  const excerpt = await gateFailureExcerpt(lines);
  expect(excerpt).toContain(warning);
  expect(excerpt).toHaveLength(12);
});

test("falls back to a bounded tail for an unfamiliar failure", async () => {
  const long = "x".repeat(250);
  const wrapper = "error: recipe `lint` failed on line 10 with exit code 7";
  const excerpt = await gateFailureExcerpt([...Array<string>(15).fill("unknown"), long, wrapper]);
  expect(excerpt).toEqual([...Array<string>(10).fill("unknown"), "x".repeat(240) + "…", wrapper]);
});
