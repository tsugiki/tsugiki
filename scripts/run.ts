// The scripts' helpers for running commands, git and gh, and for stopping with a message for the maintainer.
import { execFileSync, spawnSync } from "node:child_process";
import { closeSync, mkdirSync, mkdtempSync, openSync, writeSync } from "node:fs";
import { join } from "node:path";

/** The folder the scripts keep their scratch files in, under the repo's root. */
export const SCRATCH = ".temp/scratchpad";

/** A path as the scripts print it: with forward slashes, on every platform. */
export function slashed(path: string): string {
  return path.replace(/\\/g, "/");
}

/** A folder of its own under `base`, so each run's files are its own. */
export function scratchFolder(base: string, prefix: string): string {
  mkdirSync(base, { recursive: true });
  return slashed(mkdtempSync(join(base, prefix)));
}

/** What a command left when it ran with its output in a log. */
export interface LoggedRun {
  /** The code it exited with, or 1 when it never started or a signal ended it. */
  exitCode: number;
  /** How long it took, in seconds. */
  seconds: number;
  /** The signal that ended it, or `null` when none did. */
  signal: NodeJS.Signals | null;
}

/**
 * Runs a command with its stdout and stderr in the file at `log`, and gives the code it exited with and the
 * time it took. The log holds everything the command wrote, so a reader can see the whole run.
 */
export function runLogged(command: string, args: string[], log: string): LoggedRun {
  const fd = openSync(log, "w");
  const started = performance.now();
  try {
    const result = spawnSync(command, args, { stdio: ["inherit", fd, fd] });
    if (result.error !== undefined) writeSync(fd, `${result.error.message}\n`);
    return {
      exitCode: result.status ?? 1,
      seconds: (performance.now() - started) / 1000,
      signal: result.signal,
    };
  } finally {
    closeSync(fd);
  }
}

/** Prints `message` and exits with 1. */
export function stop(message: string): never {
  console.error(message);
  process.exit(1);
}

/** Runs a command and returns its output, or stops with `failed` after the command's own message. */
export function run(failed: string, command: string, ...args: string[]): string {
  try {
    return execFileSync(command, args, { encoding: "utf8" }).trim();
  } catch {
    stop(failed);
  }
}

/** Runs the `gh` CLI and returns its output, which can run past Node's default buffer of 1 MiB. */
export function gh(...args: string[]): string {
  return execFileSync("gh", args, { encoding: "utf8", maxBuffer: 2 ** 28 });
}

/** Runs a command and returns its output, or `undefined` when it fails, without printing its message. */
export function attempt(command: string, ...args: string[]): string | undefined {
  try {
    return execFileSync(command, args, { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim();
  } catch {
    return undefined;
  }
}

/** The message of a caught `cause`: an `Error`'s own, or anything else as text. */
export function messageOf(cause: unknown): string {
  return cause instanceof Error ? cause.message : String(cause);
}

/**
 * Runs git and returns its output without the line break after it. It throws when git fails, with git's
 * message in the error. A whole diff of the branch can run past Node's default buffer of 1 MiB.
 */
export function git(...args: string[]): string {
  return execFileSync("git", args, {
    encoding: "utf8",
    maxBuffer: 2 ** 28,
    stdio: ["ignore", "pipe", "pipe"],
  }).replace(/\r?\n$/, "");
}

/**
 * The files in `folder`'s checkout that git doesn't track but would add, relative to `folder`. With `-z`, git
 * prints a path with spaces or non-ASCII letters as it is, where it would otherwise quote it.
 */
export function untracked(folder = "."): string[] {
  return nulSeparated(git("-C", folder, "ls-files", "--others", "--exclude-standard", "-z"));
}

/** The paths in what a git command printed with `-z`. */
export function nulSeparated(listed: string): string[] {
  return listed.split("\0").filter((path) => path !== "");
}
