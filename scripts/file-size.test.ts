import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { describe, expect, it } from "vitest";

import {
  bandOf,
  describeSized,
  describeStale,
  EXEMPTED,
  type Exempted,
  isMeasured,
  isTest,
  judge,
  lineCount,
  type Sized,
} from "./file-size.ts";

describe("isMeasured", () => {
  it("takes our Rust, TypeScript and Svelte, in every folder we write them in", () => {
    const paths = [
      "crates/core/src/a.rs",
      "crates/app/tests/rules.rs",
      "ui/src/lib/ui/A.svelte",
      "ui/src/lib/state/a.svelte.ts",
      "ui/e2e/pane.spec.ts",
      "ui/eslint/layers.ts",
      "scripts/dupes.ts",
      "crates/core/examples/record.rs",
      "ui/vite.config.ts",
      "ui/eslint.config.ts",
      "ui/playwright.config.ts",
      "ui/svelte.config.js",
      "ui/vite.bench.config.ts",
      "eslint.config.ts",
    ];
    expect(paths.filter(isMeasured)).toEqual(paths);
  });

  it("leaves the ui/ root's settings and generated folders alone", () => {
    const paths = ["ui/package.json", "ui/static/a.ts", "ui/.svelte-kit/a.ts", "ui/node_modules/a.ts"];
    expect(paths.filter(isMeasured)).toEqual([]);
  });

  it("measures a root config in every spelling, and no other root file", () => {
    const configs = [
      "ui/vite.mts",
      "ui/playwright.mjs",
      "ui/eslint.cjs",
      "ui/vite.config.mts",
      "ui/playwright.config.mjs",
      "eslint.config.cjs",
    ];
    // Only the *.config.* spellings are configs on purpose; a scratch root file is not source.
    expect(configs.filter(isMeasured)).toEqual(configs.slice(3));
    expect(["ui/types.ts", "types.js", "ui/.hidden.ts"].filter(isMeasured)).toEqual([]);
  });

  it("leaves generated code, samples, prose, data and lockfiles alone", () => {
    const paths = [
      "ui/src/lib/data/bindings.ts",
      "ui/src/lib/data/keymap.ts",
      "crates/core/src/highlight/samples/rust.rs",
      "docs/a.md",
      "README.md",
      "Cargo.toml",
      "package-lock.json",
      "ui/package.json",
      "a/b.ts",
      ".github/workflows/ci.yml",
    ];
    expect(paths.filter(isMeasured)).toEqual([]);
  });
});

describe("isTest", () => {
  it("takes test files, specs and Rust test modules", () => {
    const paths = [
      "ui/src/lib/ui/A.test.ts",
      "ui/src/routes/page.test.ts",
      "ui/e2e/pr-view.spec.ts",
      "ui/e2e/fixtures.ts",
      "crates/core/src/session/tests.rs",
      "crates/core/src/session/tests/review_thread.rs",
      "crates/core/tests/layers.rs",
      "crates/app/src/wiring/tests.rs",
      "crates/core/benches/store.rs",
      "ui/src/lib/state/a.svelte.bench.ts",
      "ui/src/lib/ui/Foo.test.svelte",
      "ui/src/lib/ui/Foo.spec.svelte",
      "ui/vite.bench.config.ts",
      "scripts/copies.test.ts",
      "ui/eslint/coverage.test.ts",
    ];
    expect(paths.filter(isTest)).toEqual(paths);
  });

  it("takes JavaScript and mts test spellings, and no production helper named for a benchmark", () => {
    const tests = [
      "ui/src/lib/ui/A.test.js",
      "ui/src/lib/ui/A.spec.js",
      "ui/src/lib/ui/A.test.mts",
      "ui/src/lib/ui/A.bench.js",
      "ui/src/lib/state/a.bench.mts",
      "ui/src/lib/state/a.bench.svelte",
    ];
    expect(tests.filter(isTest)).toEqual(tests);
    expect(["ui/src/lib/ui/foo.bench.helpers.ts", "ui/src/lib/ui/bench.ts"].filter(isTest)).toEqual([]);
  });

  it("treats test helpers in a testing file as production, so they answer to the lower limit", () => {
    const paths = [
      "crates/core/src/store/testing.rs",
      "crates/core/src/github/testing.rs",
      "crates/core/src/testing/reads.rs",
      "ui/src/lib/testing/fixtures.ts",
      "crates/core/src/session/github_thread.rs",
      "crates/core/src/session/github_thread/tests.rs",
    ];
    // Only the tests.rs sibling is a test; the testing helpers are production.
    expect(paths.filter(isTest)).toEqual(["crates/core/src/session/github_thread/tests.rs"]);
  });
});

describe("lineCount", () => {
  it("never counts the empty string, and counts a last line with no break", () => {
    expect(lineCount("")).toBe(0);
    expect(lineCount("one")).toBe(1);
    expect(lineCount("one\n")).toBe(1);
    expect(lineCount("one\ntwo")).toBe(2);
    expect(lineCount("one\ntwo\n")).toBe(2);
    expect(lineCount("one\r\ntwo\r\n")).toBe(2);
    expect(lineCount("one\rtwo\r")).toBe(2);
    expect(lineCount("one\rtwo")).toBe(2);
  });
});

describe("bandOf", () => {
  it("puts each count in its 500-line band, from 1", () => {
    expect(bandOf(1)).toEqual([1, 500]);
    expect(bandOf(500)).toEqual([1, 500]);
    expect(bandOf(501)).toEqual([501, 1000]);
    expect(bandOf(2281)).toEqual([2001, 2500]);
    expect(bandOf(8778)).toEqual([8501, 9000]);
  });
});

const entry = (file: string, band: readonly [number, number]): Exempted => ({
  file,
  band,
  why: "It stays one file.",
});

const sized = (file: string, lines: number, kind: Sized["kind"]): Sized => ({ file, lines, kind });

describe("judge", () => {
  it("passes files under each limit, and warns past 1,000 lines without failing", () => {
    const files = [
      sized("a.ts", 2000, "production"),
      sized("b.ts", 1001, "production"),
      sized("c.test.ts", 3000, "test"),
      sized("d.test.ts", 1001, "test"),
      sized("e.ts", 1000, "production"),
    ];
    expect(judge(files, [])).toEqual({
      problems: [],
      warnings: [files[0], files[1], files[2], files[3]],
    });
  });

  it("fails a production file past 2,000 lines and a test file past 3,000", () => {
    const production = sized("a.ts", 2001, "production");
    const test = sized("b.test.ts", 3001, "test");
    expect(judge([production, test], [])).toEqual({
      problems: [
        { ...production, problem: "over" },
        { ...test, problem: "over" },
      ],
      warnings: [],
    });
  });

  it("passes an exempted giant inside its band, in either file count", () => {
    const files = [sized("a.ts", 2281, "production"), sized("b.test.ts", 8778, "test")];
    const exempted = [entry("a.ts", [2001, 2500]), entry("b.test.ts", [8501, 9000])];
    expect(judge(files, exempted)).toEqual({ problems: [], warnings: [] });
  });

  it("fails a giant that grew past its band, and names both the file and the stale entry", () => {
    const giant = sized("a.ts", 4538, "production");
    expect(judge([giant], [entry("a.ts", [2501, 3000])]).problems).toEqual([
      { ...giant, problem: "over" },
      {
        file: "a.ts",
        lines: 4538,
        kind: "production",
        problem: "stale",
        band: [2501, 3000],
        measured: true,
      },
    ]);
  });

  it("fails an exemption whose file shrank under its limit, and one whose file is gone", () => {
    const shrunk = sized("a.ts", 1500, "production");
    expect(judge([shrunk], [entry("a.ts", [2001, 2500])]).problems).toEqual([
      {
        file: "a.ts",
        lines: 1500,
        kind: "production",
        problem: "stale",
        band: [2001, 2500],
        measured: true,
      },
    ]);
    expect(judge([], [entry("gone.ts", [2001, 2500])]).problems).toEqual([
      {
        file: "gone.ts",
        lines: 0,
        kind: "production",
        problem: "stale",
        band: [2001, 2500],
        measured: false,
      },
    ]);
    expect(judge([], [entry("gone.test.ts", [3001, 3500])]).problems).toEqual([
      {
        file: "gone.test.ts",
        lines: 0,
        kind: "test",
        problem: "stale",
        band: [3001, 3500],
        measured: false,
      },
    ]);
  });

  it("fails an exemption on a file that fits under its limit in its band", () => {
    const fits = sized("a.ts", 900, "production");
    expect(judge([fits], [entry("a.ts", [501, 1000])]).problems).toEqual([
      {
        file: "a.ts",
        lines: 900,
        kind: "production",
        problem: "stale",
        band: [501, 1000],
        measured: true,
      },
    ]);
  });

  it("reports an emptied exempted file as measured at 0 lines, not as gone", () => {
    const emptied = sized("a.ts", 0, "production");
    expect(judge([emptied], [entry("a.ts", [2001, 2500])]).problems).toEqual([
      {
        file: "a.ts",
        lines: 0,
        kind: "production",
        problem: "stale",
        band: [2001, 2500],
        measured: true,
      },
    ]);
  });
});

describe("describeSized and describeStale", () => {
  it("names the file, its count, its limit and its band", () => {
    expect(describeSized(sized("a.ts", 2281, "production"))).toBe(
      "a.ts is 2281 lines, past the production limit of 2000 (its band is 2001-2500)",
    );
  });

  it("names a stale band, a shrink under the limit, and a missing file", () => {
    expect(
      describeStale({
        file: "a.ts",
        lines: 4538,
        kind: "production",
        problem: "stale",
        band: [2501, 3000],
        measured: true,
      }),
    ).toBe(
      "a.ts is 4538 lines, outside the 2501-3000 band its exemption in file-size.ts names. " +
        "Put it in the band it sits in now, with why it stays one file.",
    );
    expect(
      describeStale({
        file: "a.ts",
        lines: 1500,
        kind: "production",
        problem: "stale",
        band: [2001, 2500],
        measured: true,
      }),
    ).toBe(
      "a.ts is 1500 lines, under its production limit of 2000, so its exemption in file-size.ts is " +
        "stale. Remove it.",
    );
    expect(
      describeStale({
        file: "a.ts",
        lines: 0,
        kind: "production",
        problem: "stale",
        band: [2001, 2500],
        measured: true,
      }),
    ).toBe(
      "a.ts is 0 lines, under its production limit of 2000, so its exemption in file-size.ts is stale. " +
        "Remove it.",
    );
    expect(
      describeStale({
        file: "gone.ts",
        lines: 0,
        kind: "production",
        problem: "stale",
        band: [2001, 2500],
        measured: false,
      }),
    ).toBe(
      "gone.ts is exempted in file-size.ts but the gate did not measure it: it is gone, renamed, or " +
        "no longer a source file. Remove its exemption.",
    );
  });
});

describe("EXEMPTED", () => {
  it("says why each giant stays one file, and names a file that exists in its band over its limit", () => {
    for (const { file, band, why } of EXEMPTED) {
      expect(why.trim(), file).not.toBe("");
      expect(existsSync(join("..", file)), file).toBe(true);
      const lines = lineCount(readFileSync(join("..", file), "utf8"));
      expect(lines, `${file} (${String(lines)} lines)`).toBeGreaterThanOrEqual(band[0]);
      expect(lines, `${file} (${String(lines)} lines)`).toBeLessThanOrEqual(band[1]);
      expect(lines, file).toBeGreaterThan(isTest(file) ? 3000 : 2000);
    }
    expect(new Set(EXEMPTED.map(({ file }) => file)).size).toBe(EXEMPTED.length);
  });

  it("names the giants the blockers left: github_thread, pr-files and store/mod, not write.rs", () => {
    const files = EXEMPTED.map(({ file }) => file);
    expect(files).toContain("crates/core/src/session/github_thread.rs");
    expect(files).toContain("crates/core/src/session/github_thread/read_back.rs");
    expect(files).toContain("ui/src/lib/state/pr-files.svelte.ts");
    expect(files).toContain("crates/core/src/settings.rs");
    expect(files).toContain("crates/core/src/store/mod.rs");
    // #1357 brought it under 2,000 lines, so an exemption would be stale.
    expect(files).not.toContain("crates/core/src/session/write.rs");
  });
});
