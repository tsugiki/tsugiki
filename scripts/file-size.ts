// The rule of `just filesize`: how long a file may run, and the giants that stay past it until they are
// split. A file grows a subsystem at a time, so the gate fails early, while its subsystems are still
// separable, and warns before that, so the split is considered in time.

/** The most lines a production file may hold before `just filesize` fails it. */
export const PRODUCTION_LIMIT = 2000;
/** The most lines a test file may hold before `just filesize` fails it. */
export const TEST_LIMIT = 3000;
/** Past this many lines a file of either kind is named as a warning, without failing the gate. */
export const WARN_FROM = 1000;

/** How far past a limit, or below it, a band runs: growth past a band fails, and so does a shrink below it.
 */
const BAND = 500;

/** The source folders and extensions the gate reads. Everything else is data, a lockfile or prose. */
const FOLDERS = ["crates/", "ui/src/", "ui/e2e/", "ui/eslint/", "scripts/"];
const EXTENSIONS = new Set(["rs", "ts", "svelte"]);

/** Generated from the Rust commands and the core's key table, so their size is nobody's to split. */
const GENERATED = new Set(["ui/src/lib/data/bindings.ts", "ui/src/lib/data/keymap.ts"]);

/** The highlighter's samples: code in each language it reads, written to be highlighted, not ours. */
const SAMPLES = "crates/core/src/highlight/samples/";

/** Whether `path` is a file the gate measures: our source, and not generated code or a sample. */
export function isMeasured(path: string): boolean {
  const extension = path.slice(path.lastIndexOf(".") + 1);
  return (
    FOLDERS.some((folder) => path.startsWith(folder)) &&
    EXTENSIONS.has(extension) &&
    !GENERATED.has(path) &&
    !path.startsWith(SAMPLES)
  );
}

/** Whether `path` holds tests: a test suite, a spec, or a Rust test module and its folder. */
export function isTest(path: string): boolean {
  return (
    path.includes(".test.ts") ||
    path.includes(".spec.ts") ||
    path.startsWith("ui/e2e/") ||
    path.includes("/tests/") ||
    path.endsWith("/tests.rs") ||
    path.includes("/benches/") ||
    path.endsWith(".bench.ts")
  );
}

/** The lines in `source`, however its last line ends. */
export function lineCount(source: string): number {
  if (source === "") {
    return 0;
  }
  const lines = source.split(/\r?\n/).length;
  return /(?:\r?\n)$/.test(source) ? lines - 1 : lines;
}

/** The 500-line band `lines` sits in, as `[from, to]`: 2,281 lines sit in `[2001, 2500]`. */
export function bandOf(lines: number): readonly [number, number] {
  const from = Math.floor((lines - 1) / BAND) * BAND + 1;
  return [from, from + BAND - 1];
}

/** What kind of file `path` is, which limit it answers to. */
export type Kind = "production" | "test";

/** The limit `kind` answers to, and the band below it whose files are only warned about. */
export function limitOf(kind: Kind): number {
  return kind === "production" ? PRODUCTION_LIMIT : TEST_LIMIT;
}

/**
 * A file allowed past its limit for now: its path, the band it sits in today, why it stays one file, and
 * the ticket that will shrink it where one exists. The band ties an entry to the file it was written for: a
 * shrink below it or a growth past it fails the gate until someone looks again, as `ALLOWED` in copies.ts
 * does for a copy.
 */
export interface Exempted {
  file: string;
  /** The `[from, to]` band the file sits in, in lines. */
  band: readonly [number, number];
  why: string;
  /** The ticket that shrinks the file, where one exists. */
  ticket?: string;
}

/** One file the gate measured: where it is, how long it runs, and which limit it answers to. */
export interface Sized {
  file: string;
  lines: number;
  kind: Kind;
}

/** A file past its limit with no exemption, or an exemption its file no longer matches. */
export interface Problem {
  file: string;
  lines: number;
  kind: Kind;
  problem: "over" | "stale";
  /** The band the exemption named, for a stale one. */
  band?: readonly [number, number];
}

/** Whether an entry for `file` covers a file of `lines` lines: its band holds the count. */
function covers(entry: Exempted, lines: number): boolean {
  const [from, to] = entry.band;
  return lines >= from && lines <= to;
}

/**
 * The problems in `measured` against `exempted`: each file past its limit that no entry covers, and each
 * entry whose file is missing, sits outside its band, or would fit under its limit without it. `warnings`
 * names each file past the warn line, exempted or not, so the split is considered early.
 */
export function judge(
  measured: readonly Sized[],
  exempted: readonly Exempted[],
): { problems: Problem[]; warnings: Sized[] } {
  const byFile = new Map(measured.map((sized) => [sized.file, sized]));
  const problems: Problem[] = [];
  for (const sized of measured) {
    if (sized.lines <= limitOf(sized.kind)) {
      continue;
    }
    const entry = exempted.find((each) => each.file === sized.file);
    if (entry === undefined || !covers(entry, sized.lines)) {
      problems.push({ file: sized.file, lines: sized.lines, kind: sized.kind, problem: "over" });
    }
  }
  for (const entry of exempted) {
    const sized = byFile.get(entry.file);
    if (sized === undefined || sized.lines <= limitOf(sized.kind) || !covers(entry, sized.lines)) {
      problems.push({
        file: entry.file,
        lines: sized?.lines ?? 0,
        kind: isTest(entry.file) ? "test" : "production",
        problem: "stale",
        band: entry.band,
      });
    }
  }
  const warnings = measured.filter((sized) => sized.lines > WARN_FROM && sized.lines <= limitOf(sized.kind));
  return { problems, warnings };
}

/**
 * What the gate says about one `problem` or warning: where the file is, how long it runs, and what to do
 * about it. A warning names the band it would sit in, so growing an exemption later starts there.
 */
export function describeSized(sized: Sized): string {
  const limit = limitOf(sized.kind);
  const [from, to] = bandOf(sized.lines);
  return (
    `${sized.file} is ${String(sized.lines)} lines, past the ${sized.kind} limit of ${String(limit)} ` +
    `(its band is ${String(from)}-${String(to)})`
  );
}

/**
 * The giants allowed past their limit, each with why it stays one file and, where one exists, the ticket
 * that shrinks it. #1356 and #1358 already split their files once and left these remainders; #1357 brought
 * `session/write.rs` under its limit, so it needs no entry. The gate fails a band the file has left.
 */
export const EXEMPTED: readonly Exempted[] = [
  {
    file: "crates/core/src/session/github_thread.rs",
    band: [4501, 5000],
    why:
      "The GitHub thread's loop and send dispatch, joined by shared plumbing; #1356 moved settlement " +
      "out, and the rest has no split ticket yet.",
    ticket: "#1356",
  },
  {
    file: "crates/core/src/settings.rs",
    band: [3001, 3500],
    why:
      "One owner over both settings files: reading, validating and saving stay together, so a file " +
      "that can't be used keeps the last good values (ADR 0014).",
  },
  {
    file: "crates/core/src/store/mod.rs",
    band: [3001, 3500],
    why:
      "One owner over one SQLite connection: `Store` and `StoreReader`, their jobs and the schema " +
      "stay together (ADR 0010, ADR 0018).",
  },
  {
    file: "crates/core/src/session/github_thread/read_back.rs",
    band: [2501, 3000],
    why:
      "Write settlement #1356 split out: its settlers and queue are one subsystem, split further when " +
      "a settler family grows.",
    ticket: "#1356",
  },
  {
    file: "ui/src/lib/ui/RepositoryHome.svelte",
    band: [2501, 3000],
    why:
      "One component over the home lists, the detail visits and their history, held together by the " +
      "`$state` its templates read; split a pane when it next changes.",
  },
  {
    file: "crates/core/src/github/pull_request_content.rs",
    band: [2501, 3000],
    why:
      "One PR's Conversation: its wire types turn into facts in one pass; split wire from facts when " +
      "either next changes.",
  },
  {
    file: "ui/src/lib/state/pr-files.svelte.ts",
    band: [2001, 2500],
    why:
      "The Files tab itself: #1358 extracted the composers, DiffPick and DefinitionPeek, leaving the " +
      "tab's loading, layout and one-line delegates.",
    ticket: "#1358",
  },
  {
    file: "crates/core/src/mirror.rs",
    band: [2001, 2500],
    why:
      "One worker thread over every Repository's Mirror, cloning and fetching in turn (ADR 0002); " +
      "split upkeep from cloning when either next changes.",
  },
  {
    file: "ui/src/lib/ui/RepositoryHome.test.ts",
    band: [8501, 9000],
    why: "RepositoryHome's scenario suites stay in one file (#831); split a suite when it next changes.",
  },
  {
    file: "ui/src/lib/state/pr-files.svelte.test.ts",
    band: [7501, 8000],
    why:
      "PrFilesState's and its composers' suites stay in one file (#831); split a suite when it " +
      "next changes.",
  },
  {
    file: "ui/src/lib/ui/FilesTab.test.ts",
    band: [6501, 7000],
    why: "FilesTab's scenario suites stay in one file (#831); split a suite when it next changes.",
  },
  {
    file: "crates/core/src/session/tests.rs",
    band: [6501, 7000],
    why:
      "The session's own suites, beside the module they drive (#831); split a suite when it next " +
      "changes.",
  },
  {
    file: "crates/core/src/settings/tests.rs",
    band: [5001, 5500],
    why: "Settings' suites, beside the module they drive (#831); split a suite when it next changes.",
  },
  {
    file: "crates/core/src/session/tests/review_thread.rs",
    band: [4001, 4500],
    why: "Thread writes and their read-backs stay in one file (#831); split a family when it next changes.",
  },
  {
    file: "crates/core/src/sync/refresh/tests.rs",
    band: [4001, 4500],
    why: "Refresh's phases stay in one file (#831); split a phase when it next changes.",
  },
  {
    file: "crates/app/src/wiring/tests.rs",
    band: [3501, 4000],
    why: "The app wiring's suites stay in one file (#831); split a suite when it next changes.",
  },
  {
    file: "crates/core/src/definitions/tests.rs",
    band: [3001, 3500],
    why: "Real-server and fake-server suites stay in one file (#831); split a suite when it next changes.",
  },
  {
    file: "crates/core/src/store/pull_request_content/tests.rs",
    band: [3001, 3500],
    why: "The saved Conversation's suites stay in one file (#831); split a suite when it next changes.",
  },
  {
    file: "ui/src/routes/page.test.ts",
    band: [3001, 3500],
    why: "The whole page's scenario suites stay in one file (#831); split a suite when it next changes.",
  },
  {
    file: "ui/src/lib/state/workbench.svelte.test.ts",
    band: [3001, 3500],
    why: "The Workbench state's suites stay in one file (#831); split a suite when it next changes.",
  },
];

/** What the gate says about a stale exemption: the band it named, or that its file is gone. */
export function describeStale(problem: Problem): string {
  if (problem.lines === 0) {
    return (
      `${problem.file} is exempted in file-size.ts but the gate did not measure it: it is gone, ` +
      "renamed, or no longer a source file. Remove its exemption."
    );
  }
  if (problem.band !== undefined && problem.lines <= limitOf(problem.kind)) {
    return (
      `${problem.file} is ${String(problem.lines)} lines, under its ${problem.kind} limit of ` +
      `${String(limitOf(problem.kind))}, so its exemption in file-size.ts is stale. Remove it.`
    );
  }
  const [from, to] = problem.band ?? bandOf(problem.lines);
  return (
    `${problem.file} is ${String(problem.lines)} lines, outside the ${String(from)}-${String(to)} band ` +
    "its exemption in file-size.ts names. Put it in the band it sits in now, with why it stays one file."
  );
}
