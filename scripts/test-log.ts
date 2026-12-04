import { spawnSync } from "node:child_process";
import { closeSync, createReadStream, mkdirSync, mkdtempSync, openSync } from "node:fs";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";

type Summary = {
  summary: string;
  excerpt: string[];
};

export async function runLogged(
  recipe: string,
  label: string,
  args: string[],
  summarize: (lines: AsyncIterable<string>, failed: boolean) => Promise<Summary>,
) {
  const scratch = resolve(".temp/scratchpad");
  mkdirSync(scratch, { recursive: true });
  const log = join(mkdtempSync(join(scratch, `${recipe}-`)), "output.log");
  const fd = openSync(log, "w");
  const started = performance.now();
  let run;
  try {
    run = spawnSync(process.execPath, args, { stdio: ["inherit", fd, fd] });
  } finally {
    closeSync(fd);
  }

  const seconds = ((performance.now() - started) / 1000).toFixed(1);
  const exitCode = run.status ?? 1;
  process.exitCode = exitCode;
  const outcome = exitCode === 0 ? "passed" : "failed";
  console.log(`Result: ${outcome} | ${label} | Time: ${seconds}s | Exit: ${exitCode}`);
  console.log(`Log: ${log}`);
  if (run.error) console.log(run.error.message);
  if (run.signal) console.log(`Signal: ${run.signal}`);

  const lines = createInterface({ input: createReadStream(log), crlfDelay: Infinity });
  const { summary, excerpt } = await summarize(lines, exitCode !== 0);
  if (summary) console.log(summary);
  if (excerpt.length > 0) console.log(excerpt.join("\n"));
}
