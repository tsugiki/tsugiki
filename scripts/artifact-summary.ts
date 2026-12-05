import { isAbsolute, win32 } from "node:path";
import { stripVTControlCharacters } from "node:util";

type Step = "build" | "package";

function absolutePath(path: string): boolean {
  return isAbsolute(path) || win32.isAbsolute(path);
}

export async function artifactSummary(
  lines: Iterable<string> | AsyncIterable<string>,
  step: Step,
  failed: boolean,
) {
  const artifacts = new Set<string>();
  const tail: string[] = [];
  let diagnostic: string | undefined;
  let readingBundles = false;
  for await (const raw of lines) {
    const line = stripVTControlCharacters(raw).trim();
    if (failed) {
      const preview = line.length > 240 ? `${line.slice(0, 240)}…` : line;
      const error =
        step === "build"
          ? /^(?:error(?:\[[^\]]+\])?:|error\s|failed to (?:build|bundle)\b)/i
          : /^(?:tar(?:\.exe)?:|tar failed\b|E[A-Z]+:|error\b)|doesn't exist\. Run /i;
      if (error.test(line)) diagnostic ??= preview;
      tail.push(preview);
      if (tail.length > 12) tail.shift();
      continue;
    }

    if (step === "package") {
      if (absolutePath(line) && line.endsWith(".zip")) artifacts.add(line);
      continue;
    }

    const binary = /^Built application at: (.+)$/.exec(line)?.[1];
    if (binary) artifacts.add(binary);
    if (/^Finished \d+ (?:bundles?|updater signatures?) at:$/.test(line)) {
      readingBundles = true;
    } else if (line && readingBundles) {
      if (absolutePath(line)) {
        // Tauri appends the updater label and the size to some bundle paths.
        artifacts.add(line.replace(/(?: \(updater\))?(?: \(\d+(?:\.\d+)? [KMGTPE]?i?B\))?$/, ""));
      } else {
        readingBundles = false;
      }
    }
  }
  return { artifacts: [...artifacts], excerpt: diagnostic ? [diagnostic] : tail };
}
