import { artifactSummary } from "./artifact-summary.ts";
import { appendLoggedCommand, loggedCommand, logLines, printCommandResult } from "./logged-command.ts";

const recipe = process.argv[2] === "portable-zip" ? "portable-zip" : "build";
const started = performance.now();
// npm is a batch shim on Windows. The shell command is fixed and takes no interpolated arguments.
const build = loggedCommand(recipe, "npm run build", [], { shell: true });
const buildSummary = await artifactSummary(logLines(build.log), "build", build.exitCode !== 0);
const packaging =
  recipe === "portable-zip" && build.exitCode === 0
    ? appendLoggedCommand(build.log, process.execPath, ["scripts/portable-zip.ts"])
    : undefined;
const last = packaging ?? build;
const summary = packaging
  ? await artifactSummary(logLines(packaging.log, packaging.offset), "package", packaging.exitCode !== 0)
  : buildSummary;

const { exitCode } = last;
const seconds = ((performance.now() - started) / 1000).toFixed(1);
printCommandResult(`Recipe: ${recipe}`, { ...last, seconds });
if (exitCode === 0) {
  for (const path of new Set([...buildSummary.artifacts, ...summary.artifacts])) {
    console.log(`Artifact: ${path}`);
  }
} else {
  console.log(`Failed step: ${packaging ? "package" : "build"}`);
  if (summary.excerpt.length > 0) console.log(summary.excerpt.join("\n"));
}
