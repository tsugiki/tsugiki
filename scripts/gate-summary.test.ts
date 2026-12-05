import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

import { afterEach, describe, expect, it } from "vitest";

import {
  appendLogLine,
  executeGateRun,
  formatGateSummary,
  gateFailureDetails,
  isGateDiagnostic,
  parseGateRecipe,
  partitionGates,
  RECIPE_GATES,
  resolveBranchJobs,
  visibleLine,
} from "./gate-summary.ts";
import { appendLoggedCommand } from "./logged-command.ts";
import { git, untracked } from "./run.ts";
import { EVERY_JOB } from "./scope.ts";

let tempDir = "";

function makeTempDir(prefix: string): string {
  tempDir = mkdtempSync(join(tmpdir(), prefix));
  return tempDir;
}

afterEach(() => {
  if (tempDir !== "") {
    rmSync(tempDir, { recursive: true, force: true });
    tempDir = "";
  }
});

describe("parseGateRecipe", () => {
  it("accepts preflight and check and rejects anything else", () => {
    expect(parseGateRecipe(["preflight"])).toBe("preflight");
    expect(parseGateRecipe(["check"])).toBe("check");
    expect(parseGateRecipe([])).toBeUndefined();
    expect(parseGateRecipe(["quick"])).toBeUndefined();
    expect(parseGateRecipe(["check", "extra"])).toBeUndefined();
  });
});

describe("resolveBranchJobs and partitionGates", () => {
  it("runs all jobs on main or when git fails, and narrows on a branch", () => {
    expect(resolveBranchJobs(() => "main")).toEqual(EVERY_JOB);
    expect(
      resolveBranchJobs(() => {
        throw new Error("not a repo");
      }),
    ).toEqual(EVERY_JOB);

    const gitRepo = makeTempDir("tsugiki-branch-jobs-");
    git("-C", gitRepo, "init", "-q");
    git("-C", gitRepo, "config", "user.name", "Tester");
    git("-C", gitRepo, "config", "user.email", "tester@example.com");
    writeFileSync(join(gitRepo, "README.md"), "init\n");
    git("-C", gitRepo, "add", "README.md");
    git("-C", gitRepo, "commit", "-q", "-m", "init");
    git("-C", gitRepo, "branch", "origin/main");
    git("-C", gitRepo, "checkout", "-q", "-b", "ui-only");
    writeFileSync(join(gitRepo, "package.json"), "{}\n");
    const repoGit = (...args: string[]) => git("-C", gitRepo, ...args);
    expect(resolveBranchJobs(repoGit, () => untracked(gitRepo))).toEqual(EVERY_JOB);

    const branchNeeded = resolveBranchJobs(
      (...args: string[]) => {
        if (args[0] === "branch") return "ui-only";
        if (args.includes("--name-only")) return "ui/src/App.svelte";
        return "";
      },
      () => [],
    );
    expect(branchNeeded).toEqual(["ui", "e2e"]);
    expect(partitionGates(RECIPE_GATES.preflight, branchNeeded)).toEqual({
      run: ["rustfmt", "prettier", "doc-width", "dupes", "typos", "svelte-check", "vitest"],
      skipped: ["clippy", "rust-coverage"],
    });
  });
});

describe("visibleLine and appendLogLine", () => {
  it("strips ANSI escapes and resolves bare carriage returns", () => {
    expect(visibleLine("\u001b[31merror: bad\u001b[0m")).toBe("error: bad");
    expect(visibleLine("step 1\rstep 2\rfinal line")).toBe("final line");
    expect(visibleLine("\r\r")).toBe("");
  });

  it("starts headers on a fresh line only when the existing log has no trailing newline", () => {
    const dir = makeTempDir("tsugiki-log-line-");
    const log = join(dir, "output.log");
    appendLogLine(log, "first");
    appendLogLine(log, "second");
    writeFileSync(log, `${readFileSync(log, "utf8")}partial`);
    appendLogLine(log, "third");
    expect(readFileSync(log, "utf8")).toBe("first\nsecond\npartial\nthird\n");
  });
});

describe("isGateDiagnostic and gateFailureDetails", () => {
  it.each([
    ["rustfmt diff", "Diff in X:\\Work\\gh-rev\\crates\\core\\src\\lib.rs:10:"],
    ["prettier warning", "[warn] src/App.svelte"],
    ["eslint error", "  12:3  error  'x' is unused  @typescript-eslint/no-unused-vars"],
    ["token-deps violation", "crates/token/Cargo.toml depends on reqwest, which isn't on its list."],
    ["doc-width violation", "docs/scope.md:42 is 115 columns"],
    ["dupes violation", "scripts/a.ts:1-8 and scripts/b.ts:1-8 hold the same 55 tokens"],
    ["copies unused allowance", "copies.ts allows a copy of 60 tokens between a and b, which is gone."],
    ["pre-commit failure", "typos....................................................................Failed"],
    ["svelte-check summary error", "svelte-check found 1 error and 0 warnings in 1 file"],
    ["svelte-check error", "Error: Type 'string' is not assignable to type 'number'. (ts)"],
    ["clippy diagnostic counts", "Clippy diagnostic counts | Errors: 1 | Warnings: 0"],
    ["vitest test failure", " FAIL  scripts/gate-summary.test.ts > fails"],
    ["vitest suite failure", "Failed Suites 1"],
    ["vitest coverage threshold", "ERROR: Coverage for lines (98%) does not meet global threshold (100%)"],
    ["clippy error", "error[E0308]: mismatched types"],
    ["rust-coverage test failure", "   FAIL [ 0.1s] core::tests::sample"],
    ["rust-coverage test abort", "  ABORT [ 0.1s] core::tests::aborted"],
    ["rust-coverage threshold", "Coverage for lines (99.5%) failed threshold"],
    ["rust-coverage stale bindings", "bindings.ts is out of date: run `npm run bindings`"],
    ["rust-coverage line gap", "crates/core/src/lib.rs: lines 9/10, functions 2/2"],
    ["rust-coverage footer", "Coverage is below 100%. Look for a closure."],
    ["cargo-deny failure", "advisories FAILED"],
    ["cargo-machete header", "cargo-machete found the following unused dependencies in this workspace:"],
    ["cargo-machete crate", "tsugiki-core -- crates/core/Cargo.toml:"],
    [
      "playwright summary failure",
      "First failure: [chromium] › ui/e2e/layout.test.ts:12:5 › opens workbench",
    ],
    ["playwright block failure", "  1) [chromium] › ui/e2e/layout.test.ts:12:5 › opens workbench"],
    ["assertion error", "AssertionError: expected 1 to equal 2"],
    ["npm error", "npm error code 1"],
  ])("recognizes %s", (_, line) => {
    expect(isGateDiagnostic(line)).toBe(true);
  });

  it("ignores wrapper headers, svelte warnings, and prettier banner", () => {
    expect(isGateDiagnostic("Result: failed | Recipe: vitest | Time: 1.0s | Exit: 1")).toBe(false);
    expect(isGateDiagnostic("Log: X:\\Work\\gh-rev\\.temp\\scratchpad\\vitest-1\\output.log")).toBe(false);
    expect(isGateDiagnostic("Checking formatting...")).toBe(false);
    expect(isGateDiagnostic("[warn] Checking formatting...")).toBe(false);
    expect(isGateDiagnostic("Warn: unused export")).toBe(false);
    expect(isGateDiagnostic("error: recipe `check` failed on line 94 with exit code 1")).toBe(false);
  });

  it("extracts child gateLog and retains the first error with preceding location", async () => {
    const childLog = "X:\\Work\\gh-rev\\.temp\\scratchpad\\svelte-check-1\\output.log";
    const lines = [
      "Result: failed | Recipe: svelte-check | Time: 2.0s | Exit: 1",
      `Log: ${childLog}`,
      "X:\\Work\\gh-rev\\ui\\src\\Warn.svelte:3:1",
      "Warn: minor hint",
      "X:\\Work\\gh-rev\\ui\\src\\Bad.svelte:14:2",
      "Error: Property 'x' does not exist.",
      ...Array<string>(20).fill("source noise"),
    ];
    const details = await gateFailureDetails(lines);
    expect(details.gateLog).toBe(childLog);
    expect(details.excerpt).toHaveLength(12);
    expect(details.excerpt.slice(0, 3)).toEqual([
      "Warn: minor hint",
      "X:\\Work\\gh-rev\\ui\\src\\Bad.svelte:14:2",
      "Error: Property 'x' does not exist.",
    ]);
  });

  it("falls back to bounded tail when expected reporter text is missing", async () => {
    const long = "x".repeat(250);
    const lines = [
      "old line",
      ...Array<string>(10).fill("output detail"),
      long,
      "error: recipe `release-check` failed on line 218 with exit code 1",
    ];
    const details = await gateFailureDetails(lines);
    expect(details.gateLog).toBeUndefined();
    expect(details.excerpt).toHaveLength(12);
    expect(details.excerpt[0]).toBe("output detail");
    expect(details.excerpt[10]).toBe(`${"x".repeat(240)}…`);
    expect(details.excerpt[11]).toBe("error: recipe `release-check` failed on line 218 with exit code 1");
  });
});

describe("formatGateSummary", () => {
  it("formats passing, skipped, gateLog, error, signal, and failed-first-gate summaries", () => {
    expect(
      formatGateSummary({
        recipe: "preflight",
        exitCode: 0,
        seconds: "4.2",
        log: "out.log",
        passed: ["rustfmt", "prettier"],
        skipped: ["clippy", "rust-coverage"],
        failedGate: undefined,
        gateLog: undefined,
        error: undefined,
        signal: null,
        excerpt: [],
      }),
    ).toBe(
      [
        "Result: passed | Recipe: preflight | Time: 4.2s | Exit: 0",
        "Log: out.log",
        "Passed: rustfmt, prettier",
        "Skipped: clippy, rust-coverage",
      ].join("\n"),
    );

    expect(
      formatGateSummary({
        recipe: "check",
        exitCode: 2,
        seconds: "0.3",
        log: "err.log",
        passed: [],
        skipped: [],
        failedGate: "vitest",
        gateLog: "vitest.log",
        error: "spawnSync ENOENT",
        signal: "SIGTERM",
        excerpt: ["bad line"],
      }),
    ).toBe(
      [
        "Result: failed | Recipe: check | Time: 0.3s | Exit: 2",
        "Log: err.log",
        "Passed: none",
        "Failed gate: vitest",
        "Gate log: vitest.log",
        "spawnSync ENOENT",
        "Signal: SIGTERM",
        "bad line",
      ].join("\n"),
    );
  });
});

describe("executeGateRun at the recipe boundary", () => {
  it("captures all gate output on success and never marks scope-skipped gates as passed", async () => {
    const root = makeTempDir("tsugiki-gate-pass-");
    let tick = 1000;
    const ran: string[] = [];
    const result = await executeGateRun({
      recipe: "preflight",
      root,
      neededJobs: ["ui", "e2e"],
      now: () => {
        tick += 500;
        return tick;
      },
      runGate: (log, gate) => {
        ran.push(gate);
        return appendLoggedCommand(log, process.execPath, [
          "-e",
          `process.stdout.write("ok:${gate}"); console.error("err:${gate}");`,
        ]);
      },
    });

    expect(result.exitCode).toBe(0);
    expect(ran).toEqual(["rustfmt", "prettier", "doc-width", "dupes", "typos", "svelte-check", "vitest"]);
    expect(result.passed).toEqual(ran);
    expect(result.skipped).toEqual(["clippy", "rust-coverage"]);
    expect(result.summary).toContain("Result: passed | Recipe: preflight | Time: 0.5s | Exit: 0");
    expect(result.summary).toContain("Skipped: clippy, rust-coverage");
    const logText = readFileSync(result.log, "utf8");
    expect(logText).toContain("==> gate: rustfmt\nok:rustfmt");
    expect(logText).toContain("==> skipped: clippy\n");
  });

  it("stops on early failure, skips remaining gates, preserves exit code, and uses bounded tail fallback", async () => {
    const root = makeTempDir("tsugiki-gate-fail-");
    const laterMarker = join(root, "later-ran.txt");
    const ran: string[] = [];
    let tick = 0;

    const result = await executeGateRun({
      recipe: "check",
      root,
      neededJobs: ["ui", "e2e"],
      now: () => {
        tick += 1200;
        return tick;
      },
      runGate: (log, gate) => {
        ran.push(gate);
        if (gate === "doc-width") {
          return appendLoggedCommand(log, process.execPath, [
            "-e",
            "console.error('unexpected failure detail'); process.exit(4);",
          ]);
        }
        return appendLoggedCommand(log, process.execPath, [
          "-e",
          gate === "lint"
            ? "process.stdout.write('lint ok');"
            : `require('node:fs').writeFileSync(${JSON.stringify(laterMarker)}, 'ran');`,
        ]);
      },
    });

    expect(result.exitCode).toBe(4);
    expect(ran).toEqual(["lint", "doc-width"]);
    expect(existsSync(laterMarker)).toBe(false);
    expect(result.passed).toEqual(["lint"]);
    expect(result.skipped).toEqual([]);
    expect(result.failedGate).toBe("doc-width");
    expect(result.excerpt).toEqual(["unexpected failure detail"]);
    expect(result.summary).toContain("Failed gate: doc-width");
    expect(result.summary).toContain(`Log: ${result.log}`);
    expect(readFileSync(result.log, "utf8")).toContain(
      "lint ok\n==> gate: doc-width\nunexpected failure detail\n",
    );
  });

  it("records spawn error and signal exits into the log and summary", async () => {
    const root = makeTempDir("tsugiki-gate-signal-");
    let tick = 0;
    const result = await executeGateRun({
      recipe: "preflight",
      root,
      neededJobs: EVERY_JOB,
      now: () => {
        tick += 100;
        return tick;
      },
      runGate: () => ({
        offset: 0,
        exitCode: 1,
        error: new Error("spawn failed"),
        signal: "SIGTERM",
      }),
    });

    expect(result.exitCode).toBe(1);
    expect(result.failedGate).toBe("rustfmt");
    expect(result.error).toBe("spawn failed");
    expect(result.signal).toBe("SIGTERM");
    expect(readFileSync(result.log, "utf8")).toContain("spawn failed\nSignal: SIGTERM\n");
  });
});

describe("justfile agreement", () => {
  it("keeps preflight and check gates aligned with quick and rust-gates without duplicates", () => {
    const justfile = readFileSync(resolve(import.meta.dirname, "../justfile"), "utf8");
    const recipeBody = (name: string): { deps: string[]; body: string } => {
      const match = new RegExp(`^${name}:(.*)\\r?\\n((?:    .*\\r?\\n)*)`, "m").exec(justfile);
      expect(match, name).not.toBeNull();
      return {
        deps: (match?.[1] ?? "").trim().split(/\s+/).filter(Boolean),
        body: (match?.[2] ?? "").trim(),
      };
    };

    const preflight = recipeBody("preflight");
    const check = recipeBody("check");
    const quick = recipeBody("quick");
    const rustGates = recipeBody("rust-gates");

    expect(preflight.deps).toEqual([]);
    expect(preflight.body).toBe("@node scripts/gate-run.ts preflight{{native_exit}}");
    expect(check.deps).toEqual([]);
    expect(check.body).toBe("@node scripts/gate-run.ts check{{native_exit}}");

    const rustGateNames = rustGates.body.replace("node scripts/gates.ts ", "").split(/\s+/);
    expect(RECIPE_GATES.preflight).toEqual([
      ...quick.deps,
      "svelte-check",
      "vitest",
      "clippy",
      "rust-coverage",
    ]);
    expect(RECIPE_GATES.check).toEqual([
      "lint",
      "doc-width",
      "dupes",
      "svelte-check",
      "vitest",
      ...rustGateNames,
      "release-check",
      "e2e",
    ]);
    expect(new Set(RECIPE_GATES.preflight).size).toBe(RECIPE_GATES.preflight.length);
    expect(new Set(RECIPE_GATES.check).size).toBe(RECIPE_GATES.check.length);
  });
});
