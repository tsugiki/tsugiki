import { expect, test } from "vitest";
import { artifactSummary } from "./artifact-summary.ts";

test("reports the Windows binary and all finished bundles", async () => {
  const binary = String.raw`X:\Build Folder\tsg.exe`;
  const installer = String.raw`X:\Build Folder\Tsugiki x64.msi`;
  const setup = String.raw`X:\Build Folder\Tsugiki Setup.exe`;
  const { artifacts } = await artifactSummary(
    [
      `\u001b[32m    Built application at: ${binary}\u001b[0m`,
      "    Finished 2 bundles at:",
      `        ${installer} (45.10 MiB)`,
      `        ${setup}`,
      "    Info Shipping",
      "    /some/unrelated/path",
    ],
    "build",
    false,
  );
  expect(artifacts).toEqual([binary, installer, setup]);
});

test("reports macOS bundles, updater archives and signatures", async () => {
  const app = "/Build Folder/Tsugiki.app";
  const dmg = "/Build Folder/Tsugiki 0.3.8.dmg";
  const updater = app + ".tar.gz";
  const signature = updater + ".sig";
  const { artifacts } = await artifactSummary(
    [
      "Finished 1 bundle at:",
      "",
      "Other output",
      "/unrelated",
      "Finished 2 bundles at:",
      app,
      dmg + " (18.00 MB)",
      updater + " (updater) (1023 B)",
      "Finished 1 updater signature at:",
      signature,
    ],
    "build",
    false,
  );
  expect(artifacts).toEqual([app, dmg, updater, signature]);
});

test("reports the portable ZIP with spaces", async () => {
  const zip = String.raw`X:\Build Folder\Tsugiki portable.zip`;
  expect(await artifactSummary(["Other output", zip], "package", false)).toEqual({
    artifacts: [zip],
    excerpt: [],
  });
});

test.each([
  ["build", "error[E0308]: mismatched types", "Error failed to bundle project"],
  ["build", "Error failed to bundle project", "error: build ended"],
  ["package", "tar.exe: Cannot open archive", "tar failed with 1"],
] as const)("reports the first %s diagnostic", async (step, first, later) => {
  const { excerpt } = await artifactSummary(["Compiling", first, later], step, true);
  expect(excerpt).toEqual([first]);
});

test("bounds the fallback for an unfamiliar failure", async () => {
  const long = "x".repeat(300);
  const lines = ["old", ...Array<string>(11).fill("noise"), long + "more"];
  const { excerpt } = await artifactSummary(lines, "build", true);
  expect(excerpt).toEqual([...Array<string>(11).fill("noise"), `${long.slice(0, 239)}…`]);
});
