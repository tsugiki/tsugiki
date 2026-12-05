import { sveltekit } from "@sveltejs/kit/vite";
import { svelteTesting } from "@testing-library/svelte/vite";
import { defineConfig } from "vitest/config";

// Tauri's devUrl expects this port, and a busy port must fail rather than move.
export default defineConfig({
  plugins: [sveltekit(), svelteTesting()],
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  test: {
    environment: "jsdom",
    include: ["src/**/*.test.ts", "eslint/**/*.test.ts", "../scripts/**/*.test.ts"],
    setupFiles: ["src/lib/testing/setup.ts"],
    // TypeScript's coverage gate (ADR 0009). `npm run coverage -w ui` turns it on.
    coverage: {
      provider: "v8",
      // In the ignored .temp beside the other test output; CI hands lcov.info to Codecov from there.
      reportsDirectory: "../.temp/vitest-coverage",
      allowExternal: true,
      include: ["src/**/*.{ts,svelte}", "eslint/**/*.ts", "../scripts/**/*.ts"],
      exclude: [
        // coverage: generated from the Rust commands, and every test mocks it.
        "src/lib/data/bindings.ts",
        // coverage: benchmarks run under CodSpeed, not as tests.
        "src/**/*.bench.ts",
        // coverage: a command line around cargo, with its logic in the files it calls.
        "../scripts/bindings.ts",
        "../scripts/rust-coverage.ts",
        "../scripts/release-check.ts",
        // coverage: scans the real checkout and exits, with its logic in copies.ts.
        "../scripts/dupes.ts",
        // coverage: reads the real manifest and exits, with its logic in token-crate.ts.
        "../scripts/token-deps.ts",
        // coverage: command lines around git, with their logic in the files they call.
        "../scripts/doc-width.ts",
        "../scripts/prose-check.ts",
        "../scripts/changes.ts",
        // coverage: runs the real gates or skips them, with its logic in scope.ts.
        "../scripts/gates.ts",
        // coverage: runs the gate recipes and captures their output on disk.
        "../scripts/report-gates.ts",
        // coverage: gives each real subprocess its own on-disk capture.
        "../scripts/command-log.ts",
        // coverage: asks GitHub about a real PR and deletes a real branch, which no unit test can do.
        "../scripts/merged.ts",
        // coverage: makes and deletes a real worktree and runs npm ci, with its logic in worktrees.ts.
        "../scripts/worktree.ts",
        // coverage: runs `just check`, pushes and opens a real PR, with its logic in pr.ts.
        "../scripts/ship.ts",
        // coverage: make a real branch and run cargo, or push a real tag, with their logic in releasing.ts.
        "../scripts/prepare-release.ts",
        "../scripts/tag-release.ts",
        // coverage: downloads a real ty from GitHub and unpacks it, and asks rustup for rust-analyzer, which
        // no unit test can do; the Rust tests that start them run it.
        "../scripts/test-servers.ts",
        // coverage: runs the real crate tests, with its reporting logic in crate-test-summary.ts.
        "../scripts/test-crate.ts",
        // coverage: runs the real release build and packaging, with reporting in artifact-summary.ts.
        "../scripts/build.ts",
        // coverage: launches the real coverage gates.
        "../scripts/coverage-run.ts",
        // coverage: captures the real commands' output on disk.
        "../scripts/logged-command.ts",
        // coverage: runs the real browser tests, with parsing in playwright-summary.ts.
        "../scripts/e2e.ts",
        // coverage: launches the real type checks.
        "../scripts/typecheck.ts",
        // coverage: lists a real milestone's tickets on GitHub, with its logic in pr.ts and tickets.ts.
        "../scripts/next.ts",
        // coverage: reads the real open issues on GitHub, with its logic in tree.ts.
        "../scripts/print-tree.ts",
        // coverage: reads a real milestone description on GitHub, with its logic in waves.ts.
        "../scripts/print-waves.ts",
        // coverage: reads Claude Code's call from stdin, with its logic in shell-edits.ts.
        "../scripts/shell-edits-hook.ts",
        // coverage: checks the real window with real keys, which no unit test can do.
        "../scripts/smoke.ts",
        // coverage: zips the real build and starts it, which no unit test can do.
        "../scripts/portable-zip.ts",
      ],
      thresholds: { 100: true },
      // lcovonly is for Codecov, with paths from the repo root like the Rust report's.
      reporter: ["text", ["lcovonly", { projectRoot: ".." }]],
    },
  },
});
