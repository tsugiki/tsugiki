// `just filesize`: fails when a production file runs past 2,000 lines or a test file past 3,000, unless
// file-size.ts exempts it, and warns past 1,000 lines. It reads what git tracks and what git would add,
// so a new oversized file counts before its first commit.
import { existsSync, readFileSync } from "node:fs";

import {
  describeSized,
  describeStale,
  EXEMPTED,
  isMeasured,
  isTest,
  judge,
  lineCount,
  PRODUCTION_LIMIT,
  TEST_LIMIT,
  WARN_FROM,
  type Sized,
} from "./file-size.ts";
import { git, nulSeparated, untracked } from "./run.ts";

const listed = [...nulSeparated(git("ls-files", "--cached", "-z")), ...untracked()];
const measured: Sized[] = listed
  .filter((path) => isMeasured(path) && existsSync(path))
  .map((file) => ({
    file,
    lines: lineCount(readFileSync(file, "utf8")),
    kind: isTest(file) ? "test" : "production",
  }));

const { problems, warnings } = judge(measured, EXEMPTED);
for (const warning of warnings) {
  console.log(`warning: ${warning.file} is ${String(warning.lines)} lines, past ${String(WARN_FROM)}`);
}
for (const problem of problems) {
  console.error(problem.problem === "over" ? describeSized(problem) : describeStale(problem));
}
if (problems.length > 0) {
  const files = new Set(problems.map((problem) => problem.file)).size;
  const count = problems.length;
  console.error(
    `${String(files)} ${files === 1 ? "file needs" : "files need"} splitting or an exemption ` +
      `(${String(count)} ${count === 1 ? "problem" : "problems"}). Split each past ` +
      `${String(PRODUCTION_LIMIT)} production lines or ${String(TEST_LIMIT)} test lines, or add it to ` +
      "EXEMPTED in scripts/file-size.ts with its band and why it stays one file.",
  );
  process.exit(1);
}
console.log(
  `${String(measured.length)} files fit: production fits in ${String(PRODUCTION_LIMIT)} lines, ` +
    `tests in ${String(TEST_LIMIT)}, besides the ${String(EXEMPTED.length)} exemptions.`,
);
