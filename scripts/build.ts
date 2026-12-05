import { artifactSummary } from "./artifact-summary.ts";
import { captureCommand, commandLog } from "./command-log.ts";

const recipe = process.argv[2] === "portable-zip" ? "portable-zip" : "build";
const log = commandLog(recipe);
const started = performance.now();
// npm is a batch shim on Windows. The shell command is fixed and takes no interpolated arguments.
const build = captureCommand(log, "npm run build", [], true);
const buildSummary = await artifactSummary(build.lines(), "build", build.exitCode !== 0);
const packaging =
  recipe === "portable-zip" && build.exitCode === 0
    ? captureCommand(log, process.execPath, ["scripts/portable-zip.ts"])
    : undefined;
const last = packaging ?? build;
const summary = packaging
  ? await artifactSummary(packaging.lines(), "package", last.exitCode !== 0)
  : buildSummary;

const { exitCode } = last;
const seconds = ((performance.now() - started) / 1000).toFixed(1);
process.exitCode = exitCode;
console.log(
  `Result: ${exitCode === 0 ? "passed" : "failed"} | Recipe: ${recipe} | Time: ${seconds}s | Exit: ${exitCode}`,
);
console.log(`Log: ${log}`);
if (exitCode === 0) {
  for (const path of new Set([...buildSummary.artifacts, ...summary.artifacts])) {
    console.log(`Artifact: ${path}`);
  }
} else {
  console.log(`Failed step: ${packaging ? "package" : "build"}`);
  if (last.error) console.log(last.error.message);
  if (last.signal) console.log(`Signal: ${last.signal}`);
  if (summary.excerpt.length > 0) console.log(summary.excerpt.join("\n"));
}
