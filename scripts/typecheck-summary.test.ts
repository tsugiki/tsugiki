import { expect, test } from "vitest";
import { typecheckSummary } from "./typecheck-summary.ts";

const clean = "svelte-check found 0 errors and 0 warnings";
const svelteFile = String.raw`X:\work tree\ui\src\Example.svelte:2:7`;

test("reports the clean combined check", async () => {
  expect(
    await typecheckSummary([clean, "    Checking project", "    Finished dev"], "typecheck", false),
  ).toEqual([clean, "Clippy diagnostic counts | Errors: 0 | Warnings: 0"]);
});

test("keeps warning-only Svelte totals and one copy of each diagnostic", async () => {
  const totals = "svelte-check found 0 errors and 2 warnings in 1 file";
  const diagnostic = [
    svelteFile,
    "\u001b[33mWarn\u001b[0m: Visible elements must have a role (svelte)",
    "<div>",
  ];
  expect(await typecheckSummary([...diagnostic, ...diagnostic, totals], "svelte-check", false)).toEqual([
    totals,
    `warning: ${svelteFile}: Visible elements must have a role (svelte)`,
  ]);
});

test("reports a Svelte error before Clippy starts", async () => {
  const totals = "svelte-check found 1 error and 0 warnings in 1 file";
  const file = "/work/ui/src/App.svelte:3:8";
  expect(
    await typecheckSummary(
      [file, "Error: Cannot find name 'value'. (ts)", "  {value}", totals],
      "typecheck",
      true,
    ),
  ).toEqual([totals, `error: ${file}: Cannot find name 'value'. (ts)`]);
});

test("keeps Clippy's per-target totals and the primary diagnostic location", async () => {
  const warnings = "warning: `example` (lib) generated 1 warning";
  const errors = "error: could not compile `example` (lib test) due to 1 previous error";
  const location = String.raw`C:\work tree\lib.rs:4:8`;
  expect(
    await typecheckSummary(
      [
        clean,
        "> clippy",
        "    Checking example",
        "warning: unused import",
        warnings,
        "error[E0308]: mismatched types",
        `  --> ${location}`,
        "   |",
        " 4 | let x: u32 = true;",
        errors,
      ],
      "typecheck",
      true,
    ),
  ).toEqual([
    clean,
    "Clippy diagnostic counts | Errors: 1 | Warnings: 1",
    warnings,
    errors,
    `error[E0308]: mismatched types at ${location}`,
    "warning: unused import",
  ]);
});

test("bounds diagnostics and keeps the Clippy error after many Svelte warnings", async () => {
  const svelte = Array.from({ length: 10 }, (_, index) => [svelteFile, `Warn: message ${index}`]).flat();
  const error = "error: " + "x".repeat(300);
  const output = await typecheckSummary([...svelte, "> clippy", error], "typecheck", true);
  expect(output).toHaveLength(7);
  expect(output[1]).toBe(error.slice(0, 240) + "…");
  expect(output[6]).toContain("message 4");
});

test("falls back to a bounded log tail for an unrecognized failure during Clippy setup", async () => {
  const long = "x".repeat(300);
  const tail = Array<string>(11).fill("setup");
  expect(await typecheckSummary([clean, "> clippy", ...tail, long], "typecheck", true)).toEqual([
    clean,
    ...tail,
    long.slice(0, 240) + "…",
  ]);
  expect(await typecheckSummary(["npm setup failed"], "svelte-check", true)).toEqual(["npm setup failed"]);
  expect(await typecheckSummary(["unrecognized"], "clippy", false)).toEqual([]);
});
