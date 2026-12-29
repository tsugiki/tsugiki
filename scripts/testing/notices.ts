// Shared spies for the scripts tests: what a fallback printed to stderr, and silencing the console.
// Only test files import this; production entry points never do, so it stays out of every bundle.
import { vi } from "vitest";

/** Silences `console.error` with a spy the test can read back through `notices`. */
export function silenceConsoleError(): void {
  vi.spyOn(console, "error").mockImplementation(() => undefined);
}

/** What the milestone fallbacks printed to stderr, where a test spies on `console.error`. */
export function notices(): string[] {
  return vi.mocked(console.error).mock.calls.map(([line]) => String(line));
}
