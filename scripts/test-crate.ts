import { crateTestSummary } from "./crate-test-summary.ts";
import { runLogged } from "./test-log.ts";

const [crate, ...args] = process.argv.slice(2);
if (crate === undefined) throw new Error("Usage: just test-crate <crate> [args]");
await runLogged(
  "test-crate",
  `Crate: ${crate}`,
  ["scripts/test-servers.ts", "cargo", "nextest", "run", "-p", crate, ...args],
  crateTestSummary,
);
