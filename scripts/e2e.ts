import { playwrightSummary } from "./playwright-summary.ts";
import { runLogged } from "./test-log.ts";

const npm = process.env["npm_execpath"];
if (!npm) throw new Error("Usage: just e2e [args]");
await runLogged(
  "e2e",
  "Recipe: just e2e",
  [npm, "run", "e2e", "--", "--workers=2", ...process.argv.slice(2)],
  playwrightSummary,
);
